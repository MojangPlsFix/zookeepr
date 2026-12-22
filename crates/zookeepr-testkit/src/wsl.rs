//! Real WSL distros for the WSL journeys (testing/E2E.md §3.3, §5.3), driven from the Windows side through `wsl.exe`.
//!
//! [`Distro`] is one throwaway distro of `ci/wsl/setup.ps1`, named by `ZOOKEEPR_TEST_WSL_DISTRO`, `_SECOND` or
//! `_NOINTEROP` (`just e2e-wsl` sets them); a name that does not start with `zk-e2e-` or `zk-ci-` is refused, so a
//! developer's own distro is never touched. [`WslSide`] is the Linux half of one [`TestHome`]: the instance root the
//! app deploys into for that home (`$HOME/.zookeepr-home/<hash8 of the Windows <h>>`, D52, AC-WSL-31), prepared with
//! the musl test helpers of `target/e2e/bin/linux/` (`just e2e-build-wsl`) in `<root>/fakebin/` and a
//! `<root>/test/bootstrap.toml` (the only way a daemon-side hook reaches the autostarted core), and removed with every
//! process that refers to it when the side drops.

mod held;

use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use zookeepr_proto::layout::wsl_instance_root;

use crate::fake::json_lines;
use crate::instance::{TestHome, render_bootstrap};
use crate::{Must, PATIENCE, bin_dir, journey, sh_quote, wait_for};

pub use held::{Held, hold};

/// The distro variables `just e2e-wsl` sets.
pub const DISTRO_VAR: &str = "ZOOKEEPR_TEST_WSL_DISTRO";
pub const SECOND_VAR: &str = "ZOOKEEPR_TEST_WSL_SECOND";
pub const NOINTEROP_VAR: &str = "ZOOKEEPR_TEST_WSL_NOINTEROP";
/// `wsl --shutdown` steps run only with this set (`just win-e2e-wsl2`, detached from WSL).
pub const ALLOW_SHUTDOWN_VAR: &str = "ZOOKEEPR_TEST_ALLOW_WSL_SHUTDOWN";
/// The only distro names the testkit touches (`ci/wsl/setup.ps1` imports them).
pub const PREFIXES: [&str; 2] = ["zk-e2e-", "zk-ci-"];
/// The helpers piped into a side's `fakebin/` when `just e2e-build-wsl` built them.
pub const LINUX_HELPERS: [&str; 4] = ["zk-fake-harness", "zk-test-block", "zk-probe", "zk-emit"];

/// `wsl.exe`.
pub fn wsl_exe() -> std::path::PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    Path::new(&root).join("System32").join("wsl.exe")
}

/// A `wsl.exe` command that prints UTF-8 (`WSL_UTF8=1`) and opens no console window.
pub fn wsl_command() -> Command {
    let mut c = Command::new(wsl_exe());
    c.env("WSL_UTF8", "1").stdin(Stdio::null());
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// The names `wsl.exe -l --running -q` prints: the distros running now (none boots by asking).
pub fn running() -> Vec<String> {
    let out = wsl_command()
        .args(["--list", "--running", "--quiet"])
        .output()
        .must("run wsl.exe --list --running");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_owned())
        .filter(|l| !l.is_empty())
        .collect()
}

/// `C:\a\b` as the distro sees it under the default automount root (`/mnt/c/a/b`).
pub fn linux_path(path: &Path) -> String {
    let s = path.to_str().must("UTF-8 path").replace('\\', "/");
    let s = s.strip_prefix("//?/").unwrap_or(&s);
    match s.as_bytes() {
        [d, b':', rest @ ..] if d.is_ascii_alphabetic() => {
            format!(
                "/mnt/{}{}",
                char::from(*d).to_ascii_lowercase(),
                String::from_utf8_lossy(rest)
            )
        }
        _ => panic!("{} is not on a drive", path.display()),
    }
}

/// One throwaway test distro.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Distro {
    name: String,
}

impl Distro {
    /// The distro the variable `var` names; panics without it (run through `just e2e-wsl`) or for a name outside
    /// [`PREFIXES`].
    #[track_caller]
    pub fn from_env(var: &str) -> Distro {
        let name = std::env::var(var)
            .ok()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| panic!("{var} names no test distro: run the WSL tests with `just e2e-wsl`"));
        assert!(
            PREFIXES.iter().any(|p| name.starts_with(p)),
            "{var}={name}: the WSL tests only touch distros named {PREFIXES:?}*"
        );
        Distro { name }
    }

    /// `ZOOKEEPR_TEST_WSL_DISTRO`: the default distro.
    #[track_caller]
    pub fn main() -> Distro {
        Distro::from_env(DISTRO_VAR)
    }

    /// `ZOOKEEPR_TEST_WSL_SECOND`: a second distro (E2E-23).
    #[track_caller]
    pub fn second() -> Distro {
        Distro::from_env(SECOND_VAR)
    }

    /// `ZOOKEEPR_TEST_WSL_NOINTEROP`: interop off (E2E-21 step 5).
    #[track_caller]
    pub fn nointerop() -> Distro {
        Distro::from_env(NOINTEROP_VAR)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// `wsl:<name>`.
    pub fn env_id(&self) -> String {
        format!("wsl:{}", self.name)
    }

    /// `/bin/sh -c script` in the distro as its default user (`root` with `as_root`), output as it came; the default
    /// user's through the held shell while there is one ([`hold`]).
    pub fn exec(&self, script: &str, as_root: bool) -> Output {
        if !as_root && let Some(out) = held::run(&self.name, script) {
            return out;
        }
        let mut c = wsl_command();
        c.args(["--distribution", &self.name]);
        if as_root {
            c.args(["--user", "root"]);
        }
        c.args(["--exec", "/bin/sh", "-c", script])
            .output()
            .must(format!("wsl.exe -d {}", self.name))
    }

    /// [`Distro::exec`] as the default user, which must succeed; its stdout.
    #[track_caller]
    pub fn sh(&self, script: &str) -> String {
        let out = self.exec(script, false);
        assert!(
            out.status.success(),
            "in {}: {script}\nexit {:?}\nstdout: {}\nstderr: {}",
            self.name,
            out.status.code(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// [`Distro::sh`] as root.
    #[track_caller]
    pub fn root_sh(&self, script: &str) -> String {
        let out = self.exec(script, true);
        assert!(out.status.success(), "as root in {}: {script}: {out:?}", self.name);
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Whether `wsl.exe -l --running -q` lists it.
    pub fn is_running(&self) -> bool {
        running().iter().any(|n| n.eq_ignore_ascii_case(&self.name))
    }

    /// `wsl.exe --terminate`: every process of the distro ends; returns once it is no longer running.
    #[track_caller]
    pub fn terminate(&self) {
        journey::record("wsl", serde_json::json!({"terminate": self.name}));
        let status = wsl_command()
            .args(["--terminate", &self.name])
            .stdout(Stdio::null())
            .status()
            .must("wsl.exe --terminate");
        assert!(status.success(), "wsl --terminate {}: {status}", self.name);
        wait_for(&format!("{} stopped", self.name), PATIENCE, || {
            (!self.is_running()).then_some(())
        });
    }

    /// The default user's `$HOME`.
    pub fn home(&self) -> String {
        self.sh("printf %s \"$HOME\"")
    }
}

/// `wsl.exe --shutdown` (every distro and the WSL2 VM). Only `_wsl2` tests call it, and only with
/// [`ALLOW_SHUTDOWN_VAR`]: on a developer's PC it also ends their own distros.
#[track_caller]
pub fn shutdown() {
    assert!(
        std::env::var(ALLOW_SHUTDOWN_VAR).is_ok_and(|v| v == "1"),
        "wsl --shutdown needs {ALLOW_SHUTDOWN_VAR}=1 (just win-e2e-wsl2 sets it for its detached run)"
    );
    journey::record("wsl", serde_json::json!({"shutdown": true}));
    let status = wsl_command().arg("--shutdown").status().must("wsl.exe --shutdown");
    assert!(status.success(), "wsl --shutdown: {status}");
}

/// The Linux half of one [`TestHome`] in one distro.
pub struct WslSide {
    distro: Distro,
    root: String,
}

impl WslSide {
    /// The instance root the app deploys into for `home` (nothing is created yet).
    pub fn of(home: &TestHome, distro: &Distro) -> WslSide {
        let windows_home = home.root().to_str().must("UTF-8 <h>");
        WslSide {
            root: wsl_instance_root(&distro.home(), windows_home),
            distro: distro.clone(),
        }
    }

    /// [`WslSide::of`], then a fresh `<root>` holding `fakebin/` with the Linux helpers (the fake harness also under
    /// each of `fakes`), `fake/`, and `test/bootstrap.toml` with `PATH=<root>/fakebin:…`, `TZ=UTC` and `extra`.
    pub fn prepare(home: &TestHome, distro: &Distro, fakes: &[&str], extra: &[(&str, &str)]) -> WslSide {
        let side = WslSide::of(home, distro);
        let linux = bin_dir().join("linux");
        let mut script = format!(
            "set -eu\nrm -rf {r}\nmkdir -p {r}/fakebin {r}/fake {r}/test\n",
            r = sh_quote(&side.root)
        );
        for helper in LINUX_HELPERS {
            let from = linux.join(helper);
            if from.is_file() {
                script.push_str(&format!(
                    "cp {} {}/fakebin/{helper}\n",
                    sh_quote(&linux_path(&from)),
                    sh_quote(&side.root)
                ));
            }
        }
        for name in fakes {
            script.push_str(&format!(
                "ln -s zk-fake-harness {}/fakebin/{name}\n",
                sh_quote(&side.root)
            ));
        }
        script.push_str(&format!("chmod 755 {}/fakebin/*\n", sh_quote(&side.root)));
        let mut entries = vec![
            (
                "PATH".to_owned(),
                format!("{}/fakebin:/usr/local/bin:/usr/bin:/bin", side.root),
            ),
            ("TZ".to_owned(), "UTC".to_owned()),
        ];
        entries.extend(extra.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())));
        side.write("test/bootstrap.toml", &render_bootstrap(&entries), &mut script);
        distro.sh(&script);
        side
    }

    fn write(&self, rel: &str, text: &str, script: &mut String) {
        script.push_str(&format!(
            "cat > {}/{rel} <<'ZK_EOF'\n{text}ZK_EOF\n",
            sh_quote(&self.root)
        ));
    }

    pub fn distro(&self) -> &Distro {
        &self.distro
    }

    /// `<root>`, absolute in the distro.
    pub fn root(&self) -> &str {
        &self.root
    }

    /// `<root>/<rel>`.
    pub fn path(&self, rel: &str) -> String {
        format!("{}/{rel}", self.root)
    }

    /// The file `<root>/<rel>` (empty when it does not exist).
    pub fn read(&self, rel: &str) -> String {
        self.distro
            .sh(&format!("cat {} 2>/dev/null || true", sh_quote(&self.path(rel))))
    }

    /// The deployed CLI (`<root>/bin/zookeepr`, unmanaged, `ZOOKEEPR_HOME=<root>`) with `args`; its exit status and
    /// parsed stdout (`Value::Null` when it printed no JSON).
    pub fn cli(&self, args: &[&str]) -> (i32, Value) {
        let words: Vec<String> = args.iter().map(|a| sh_quote(a)).collect();
        let out = self.distro.exec(
            &format!(
                "ZOOKEEPR_HOME={r} exec {r}/bin/zookeepr {}",
                words.join(" "),
                r = sh_quote(&self.root)
            ),
            false,
        );
        let text = String::from_utf8_lossy(&out.stdout);
        journey::record(
            "cli",
            serde_json::json!({"wsl": self.distro.name, "argv": args, "exit": out.status.code()}),
        );
        (
            out.status.code().unwrap_or(-1),
            serde_json::from_str(text.trim()).unwrap_or(Value::Null),
        )
    }

    /// [`WslSide::cli`], which must succeed; its `result`.
    #[track_caller]
    pub fn ok(&self, args: &[&str]) -> Value {
        let (code, out) = self.cli(args);
        assert!(
            code == 0 && out["ok"] == true,
            "zookeepr {args:?} in {}: exit {code}, {out}",
            self.distro.name
        );
        out["result"].clone()
    }

    /// The launches of the fake harnesses of this side (`<root>/fake.log`).
    pub fn launches(&self) -> Vec<Value> {
        json_lines(&self.read("fake.log"))
    }

    /// Waits for a launch whose environment names terminal `tab`.
    #[track_caller]
    pub fn launch_of(&self, tab: &str) -> Value {
        wait_for(&format!("the fake launch of {tab}"), PATIENCE, || {
            self.launches()
                .into_iter()
                .rev()
                .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == tab)
        })
    }

    /// Writes the fake harness plan (`<root>/fake/plan.toml`) and scripts (`<root>/fake/<name>`).
    pub fn fake_plan(&self, plan: &str, scripts: &[(&str, &str)]) {
        let mut script = String::from("set -eu\n");
        self.write("fake/plan.toml", plan, &mut script);
        for (name, text) in scripts {
            self.write(&format!("fake/{name}"), text, &mut script);
        }
        self.distro.sh(&script);
    }

    /// Sends one line to the control FIFO of fake launch `pid` once it listens.
    #[track_caller]
    pub fn ctl(&self, pid: u64, line: &str) {
        let fifo = sh_quote(&self.path(&format!("fake/{pid}.ctl")));
        let line = sh_quote(line);
        wait_for(&format!("fake {pid} listening"), PATIENCE, || {
            self.distro
                .exec(
                    &format!("[ -p {fifo} ] && timeout 2 sh -c 'printf \"%s\\n\" \"$1\" > \"$2\"' x {line} {fifo}"),
                    false,
                )
                .status
                .success()
                .then_some(())
        });
    }

    /// `pid cmdline` of every process of the distro whose command line or environment names `<root>`.
    pub fn processes(&self) -> Vec<(u32, String)> {
        let script = format!(
            "r={r}; for d in /proc/[0-9]*; do p=${{d#/proc/}}; [ \"$p\" = \"$$\" ] && continue; \
             c=$(tr '\\0' ' ' < $d/cmdline 2>/dev/null) || continue; \
             case \"$c\" in *\"$r\"*) echo \"$p $c\"; continue;; esac; \
             tr '\\0' '\\n' < $d/environ 2>/dev/null | grep -q -F \"$r\" && echo \"$p $c\"; done; true",
            r = sh_quote(&self.root)
        );
        self.distro
            .sh(&script)
            .lines()
            .filter_map(|l| {
                let (pid, cmd) = l.split_once(' ')?;
                Some((pid.parse().ok()?, cmd.trim().to_owned()))
            })
            .filter(|(_, cmd)| !cmd.contains("/proc/[0-9]*"))
            .collect()
    }

    /// The pids of `processes` whose command line contains `needle` (`core serve`, `core keepalive`).
    pub fn pids(&self, needle: &str) -> Vec<u32> {
        self.processes()
            .into_iter()
            .filter(|(_, c)| c.contains(needle))
            .map(|(p, _)| p)
            .collect()
    }

    /// `kill -9` of `pid` in the distro.
    pub fn kill9(&self, pid: u32) {
        journey::record("wsl", serde_json::json!({"kill9": pid, "distro": self.distro.name}));
        self.distro.sh(&format!("kill -9 {pid} 2>/dev/null || true"));
    }
}

impl Drop for WslSide {
    /// Stops the side's core, kills whatever still refers to `<root>`, and removes it (E2E.md §2.13 step 4). A
    /// stopped distro is left alone: its processes are gone, and its root goes with the distro's next import.
    fn drop(&mut self) {
        if !self.distro.is_running() {
            return;
        }
        let r = sh_quote(&self.root);
        let script = format!(
            "[ -x {r}/bin/zookeepr ] && ZOOKEEPR_HOME={r} timeout 5 {r}/bin/zookeepr core stop >/dev/null 2>&1; \
             for d in /proc/[0-9]*; do p=${{d#/proc/}}; [ \"$p\" = \"$$\" ] && continue; \
             if tr '\\0' ' ' < $d/cmdline 2>/dev/null | grep -q -F {r} || tr '\\0' '\\n' < $d/environ 2>/dev/null | grep -q -F {r}; \
             then kill -9 \"$p\" 2>/dev/null; fi; done; rm -rf {r}; true"
        );
        let _ = self.distro.exec(&script, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_paths_of_windows_paths() {
        assert_eq!(
            linux_path(Path::new(r"C:\dev\zk\target\e2e\bin\linux\zk")),
            "/mnt/c/dev/zk/target/e2e/bin/linux/zk"
        );
        assert_eq!(linux_path(Path::new(r"\\?\D:\x")), "/mnt/d/x");
    }
}
