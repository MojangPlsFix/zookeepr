//! E2E-42 · A program's pictures: a picture of 5 MB printed in a shell of a distro (`wsl:Fake`) and of a server over SSH is
//! drawn in the window. It is there again after another environment and back, a restart of the core and one of the app, and
//! while it comes the shell takes what is typed.

use std::path::Path;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{Must as _, zk_journey};

use crate::app_steps::connected;
use crate::env_steps::{
    FAKE, echo_product, launch_two, live_shell, main_worktree, open_worktree, select_env, two_envs,
};
use crate::git_steps::{ok, until};

/// 1250 × 1000 pixels, as `cat` prints them: the protocol's commands of 4 KiB each, then a line of text.
fn picture(dir: &Path) {
    let pixels: Vec<u8> = (0..1250u32 * 1000 * 3)
        .map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let mut out = Vec::new();
    for (n, part) in pixels.chunks(3072).enumerate() {
        let keys = if n == 0 {
            "a=T,f=24,s=1250,v=1000,c=40,r=10,q=2,"
        } else {
            ""
        };
        out.extend(format!("\x1b_G{keys}m=1;{}\x1b\\", zookeepr_proto::base64::encode(part)).as_bytes());
    }
    out.extend(b"\x1b_Gm=0;\x1b\\\n");
    std::fs::write(dir.join("picture"), out).must("write the picture");
}

/// 32 × 32 pixels of one colour, and more bytes than one part: noise after the picture's end, which no reader minds.
fn icon(dir: &Path) -> String {
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAIAAAD8GO2jAAAAKklEQVR42mNQOOBAU8QwasGoBaMWjFowasGoBaMWjFowasGoBaMWDBULACVngD1iCym4AAAAAElFTkSuQmCC";
    let mut file = zookeepr_proto::base64::decode(PNG).must("a picture");
    file.resize(200_000, 7);
    let path = dir.join("icon.png");
    std::fs::write(&path, file).must("write the icon");
    path.to_string_lossy().into_owned()
}

/// Waits until `count` pictures of other environments are here to be drawn as icons.
#[track_caller]
fn icons(app: &mut AppDriver, count: usize) {
    until(app, &format!("{count} icons"), |state: &Value| {
        (state["icon_pictures"] == count).then_some(())
    });
}

/// Prints it, and types on meanwhile. As the programs that show pictures do, the shell's echo is off: it would land in the
/// middle of the picture.
fn show(app: &mut AppDriver) {
    app.type_text("stty -echo; cat picture; stty echo\n");
    echo_product(app, 6, 7);
}

/// Waits until the last paint of tab `tab`, which is shown, drew `count` pictures.
#[track_caller]
fn drawn(app: &mut AppDriver, tab: &str, count: usize) {
    until(app, &format!("{count} pictures"), |state: &Value| {
        let tabs = state["tabs"].as_array()?;
        let shown = tabs.iter().find(|t| t["id"] == tab && t["active"] == true)?;
        (shown["pictures"] == count && state["phase"] == "connected").then_some(())
    });
}

zk_journey! {
    id = "E2E-42", milestone = "M5", platforms = "linux", tier = "fast",
    fn e2e_42_pictures_in_a_distro(j) {
        let t = two_envs(j);
        let lib = ok(&t.b, &["worktree", "list", "--project", "lib"]);
        picture(Path::new(lib[0]["path"].as_str().must("its folder")));
        ok(&t.a, &["project", "add", crate::git_steps::s(&t.repo_a.root)]);
        let (wt_a, wt_b) = (main_worktree(&t.a, "app"), main_worktree(&t.b, "lib"));
        let mut app = launch_two(&t);
        connected(&mut app);
        open_worktree(&mut app, &wt_a);
        select_env(&mut app, FAKE);
        open_worktree(&mut app, &wt_b);
        let tab = live_shell(&mut app);

        j.step("a program shows a picture, and the shell answers", &["AC-TERM-26"], || {
            show(&mut app);
            drawn(&mut app, &tab, 1);
        });
        j.step("the picture of a project comes over the bridge", &["AC-PROJ-44"], || {
            icons(&mut app, 0);
            let folder = lib[0]["path"].as_str().must("its folder");
            ok(&t.b, &["project", "rename", "lib", "--icon", &icon(Path::new(folder))]);
            icons(&mut app, 1);
        });
        j.step("another environment and back", &["AC-TERM-26"], || {
            select_env(&mut app, "native");
            select_env(&mut app, FAKE);
            drawn(&mut app, &tab, 1);
        });
        j.step("the next core has it", &["AC-TERM-26", "AC-CORE-63"], || {
            let old = app.query()["core_pid"].clone();
            ok(&t.b, &["core", "restart"]);
            until(&mut app, "the next core", |s| {
                (s["phase"] == "connected" && s["core_pid"] != old && s["input_held"] == false).then_some(())
            });
            drawn(&mut app, &tab, 1);
            echo_product(&mut app, 7, 8);
        });
        j.step("the app starts again", &["AC-TERM-26"], || {
            app.kill();
            app.relaunch();
            until(&mut app, "the tab", |s| (s["facts"]["env"] == FAKE && s["active_tab"] == tab.as_str()).then_some(()));
            drawn(&mut app, &tab, 1);
        });
        j.step("cleared, it is gone", &["AC-TERM-26"], || {
            app.type_text("printf '\\033[2J\\033[H'\n");
            drawn(&mut app, &tab, 0);
            app.wait(json!({"path": "$.phase", "eq": "connected"}));
        });
    }
}

zk_journey! {
    id = "E2E-42", milestone = "M5", platforms = "linux", tier = "fast",
    fn e2e_42_pictures_over_ssh(j) {
        use crate::server_steps::{furnish, launch, on_server, with_server, work};
        let sshd = match zookeepr_testkit::Sshd::start() {
            Ok(sshd) => sshd,
            Err(why) => return zookeepr_testkit::skip_without("sshd", &why),
        };
        let home = furnish(&sshd).0;
        picture(&home.join("work"));
        let inst = with_server(j);
        let mut app = launch(&inst, &sshd);
        connected(&mut app);
        on_server(&mut app);
        let tab = work(&mut app);

        j.step("a picture of a program on a server", &["AC-TERM-26"], || {
            show(&mut app);
            drawn(&mut app, &tab, 1);
        });
        j.step("the picture of a tab there", &["AC-PROJ-44"], || {
            icon(&home.join("work"));
            app.type_text("zookeepr terminal rename $ZOOKEEPR_TERMINAL_ID --icon ~/work/icon.png\n");
            icons(&mut app, 1);
        });
    }
}
