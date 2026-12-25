//! The app's side of `zookeepr ssh-ask` (`zookeepr_proto::ssh_ask`): starts it for one sign-in, tells `ssh` how to reach it
//! and carries questions and answers. IO shell; what they mean is decided in `vm/ask.rs`.

use std::ffi::OsString;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::ChildStdin;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use zookeepr_proto::ssh_ask::{FromAsk, SOCKET_VAR, TOKEN_VAR, ToAsk, VERB};

use super::{Launch, THREAD_STACK};
use crate::signal::Signal;

/// What the listener told, for the one task that waits for it.
#[derive(Clone, Default)]
pub struct Told(Arc<Mutex<Vec<FromAsk>>>, Signal);

impl Told {
    fn push(&self, message: FromAsk) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(message);
        self.1.set();
    }

    /// Everything told since the last call, once there is something.
    pub async fn next(&self) -> Vec<FromAsk> {
        self.1.next().await;
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The variables that name `zookeepr` (absolute) as the program `ssh` asks with.
///
/// Windows' `ssh` reads its variables in the system's code page and takes the bytes for UTF-8, so a path with a letter
/// beyond ASCII (a user's name) leads nowhere. It gets the bare name then, and the folder in front of `path` (`PATH`), where
/// Windows itself looks.
fn askpass(windows: bool, zookeepr: &Path, path: Option<OsString>) -> Vec<(OsString, OsString)> {
    let readable = !windows || zookeepr.as_os_str().is_ascii();
    match (zookeepr.parent(), zookeepr.file_name()) {
        (Some(dir), Some(name)) if !readable => {
            let mut dirs = dir.as_os_str().to_owned();
            if let Some(path) = path {
                dirs.push(";");
                dirs.push(path);
            }
            vec![("SSH_ASKPASS".into(), name.into()), ("PATH".into(), dirs)]
        }
        _ => vec![("SSH_ASKPASS".into(), zookeepr.into())],
    }
}

/// A running listener. Dropping it ends it: its socket goes, and whoever still asks there gets no answer.
pub struct Asker {
    stdin: ChildStdin,
    vars: Vec<(OsString, OsString)>,
    told: Told,
}

impl Asker {
    /// Starts the `zookeepr` of this computer's own bridge, in the same environment, and waits until it listens.
    pub fn start(native: &Launch) -> io::Result<Asker> {
        let zookeepr = std::path::absolute(&native.program)?;
        let mut child = Launch {
            label: VERB.to_owned(),
            args: vec![VERB.into()],
            ..native.clone()
        }
        .start()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("no stdio pipes"));
        };
        let mut lines = BufReader::new(stdout).lines();
        let first = lines.next().transpose()?.unwrap_or_default();
        let Ok(FromAsk::Ready { socket, token }) = serde_json::from_str(&first) else {
            drop(stdin);
            let _ = child.wait();
            return Err(io::Error::other(format!(
                "{} {VERB} does not listen",
                zookeepr.display()
            )));
        };
        let told = Told::default();
        let tell = told.clone();
        thread::Builder::new()
            .name("zk-conn-ask".to_owned())
            .stack_size(THREAD_STACK)
            .spawn(move || {
                for line in lines.map_while(Result::ok) {
                    match serde_json::from_str(&line) {
                        Ok(message) => tell.push(message),
                        Err(err) => tracing::warn!(target: "bridge", "{VERB}: {err}"),
                    }
                }
                let _ = child.wait();
            })?;
        let mut vars = askpass(cfg!(windows), &zookeepr, std::env::var_os("PATH"));
        vars.extend([
            // Also where `ssh` finds a terminal, and where it finds no display.
            ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
            (SOCKET_VAR.into(), socket.into()),
            (TOKEN_VAR.into(), token.into()),
        ]);
        Ok(Asker { stdin, vars, told })
    }

    /// `launch` with the variables that bring the questions of its `ssh` here.
    pub fn serve(&self, mut launch: Launch) -> Launch {
        launch.env.extend(self.vars.iter().cloned());
        launch
    }

    pub fn told(&self) -> Told {
        self.told.clone()
    }

    /// Passes the user's answer on. A listener that is gone has nobody waiting for it.
    pub fn send(&mut self, message: &ToAsk) {
        let _ = self.stdin.write_all(&message.line());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-SSH-27. That Windows' own programs then find it: `tests/ssh_ask_windows.rs`.
    #[test]
    fn windows_ssh_is_told_of_a_path_it_cannot_read_by_path() {
        let vars = |windows, zookeepr: &str, path: Option<&str>| {
            askpass(windows, Path::new(zookeepr), path.map(OsString::from))
                .into_iter()
                .map(|(k, v)| format!("{}={}", k.display(), v.display()))
                .collect::<Vec<_>>()
        };
        let (plain, other) = ("C:/Users/a b/zookeepr.exe", "C:/Users/Zoë/zookeepr.exe");
        assert_eq!(vars(true, plain, Some("C:/x")), [format!("SSH_ASKPASS={plain}")]);
        assert_eq!(
            vars(true, other, Some("C:/x;C:/y")),
            ["SSH_ASKPASS=zookeepr.exe", "PATH=C:/Users/Zoë;C:/x;C:/y"]
        );
        assert_eq!(vars(true, other, None)[1], "PATH=C:/Users/Zoë");
        assert_eq!(
            vars(false, "/home/Zoë/zookeepr", Some("/x")),
            ["SSH_ASKPASS=/home/Zoë/zookeepr"]
        );
    }
}
