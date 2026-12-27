//! STATE banners from a fake bridge (`s-degraded`, `s-update-refused`) and their layout on every banner
//! (AC-STATE-11 probe part, AC-STATE-20): the bridge is `zk-emit` writing the core's handshake frame, then
//! `zk-test-block` holding the link open, as a core that answers nothing else.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use zookeepr_app::conn::Launch;
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_proto::frame::encode_msg;
use zookeepr_proto::handshake::{EnvInfo, EnvKind, Handshake, PROTO, Persistence, Refused, RefusedCode, Welcome};

use crate::harness::{Spec, case, render::Shot, test_bin};
use crate::state::{App, GLYPH_SPAN, copy, hued};

/// One handshake frame, written by `zk-emit` before `zk-test-block` holds the link open.
fn fake_bridge(handshake: &Handshake) -> Launch {
    fake_bridge_logging(handshake, None)
}

/// As [`fake_bridge`], but on Unix the client's frames are collected in `log` instead of being discarded.
fn fake_bridge_logging(handshake: &Handshake, log: Option<&Path>) -> Launch {
    let mut frame = Vec::new();
    encode_msg(&mut frame, handshake).expect("encode the handshake");
    scripted_bridge(&frame, log)
}

/// A core that sends `handshake` and ends the link.
fn closing_bridge(handshake: &Handshake) -> Launch {
    let mut frame = Vec::new();
    encode_msg(&mut frame, handshake).expect("encode the handshake");
    let text: String = frame.iter().map(|b| format!("\\x{b:02x}")).collect();
    Launch {
        program: test_bin("zk-emit"),
        args: vec!["--text".into(), text.into()],
        ..fake_bridge(handshake)
    }
}

/// The build of the scripted core: that of `zk-emit`, the binary that plays it, as a real core's is the build of its
/// `zookeepr` (M5.D1). A welcome of [`SCRIPTED_BUILD`] is current; any other build takes the update flow.
static SCRIPTED_BUILD: LazyLock<String> = LazyLock::new(|| {
    let emit = test_bin("zk-emit");
    zookeepr_app::wsl_deploy::core_build_of(&emit, zookeepr_app::conn::BUILD)
        .unwrap_or_else(|e| panic!("read {}: {e}", emit.display()))
});

/// A core that sends `frame` (encoded daemon frames) and then answers nothing: `zk-emit` writes it, then
/// `zk-test-block` holds the link open. With `log` (Unix) it reads the client's frames into that file instead (the
/// app's end of the pipe stays open on descriptor 3). Its build is [`SCRIPTED_BUILD`].
pub(crate) fn scripted_bridge(frame: &[u8], log: Option<&Path>) -> Launch {
    let text: String = frame.iter().map(|b| format!("\\x{b:02x}")).collect();
    let (emit, block) = (test_bin("zk-emit"), test_bin("zk-test-block"));
    let (program, args): (PathBuf, Vec<OsString>) = if cfg!(windows) {
        let line = format!("{} --text {text} && {}", emit.display(), block.display());
        ("cmd.exe".into(), vec!["/d".into(), "/c".into(), line.into()])
    } else {
        match log {
            Some(log) => (
                "/bin/sh".into(),
                vec![
                    "-c".into(),
                    r#""$0" --text "$1" && exec cat 3>&1 > "$2""#.into(),
                    emit.into(),
                    text.into(),
                    log.into(),
                ],
            ),
            None => (
                "/bin/sh".into(),
                vec![
                    "-c".into(),
                    r#""$0" --text "$1" && exec "$2""#.into(),
                    emit.into(),
                    text.into(),
                    block.into(),
                ],
            ),
        }
    };
    Launch {
        label: "fake".into(),
        program,
        args,
        env: Vec::new(),
        clear_env: false,
        deploy: None,
        zookeepr: Some(test_bin("zk-emit")),
    }
}

fn degraded_welcome() -> Handshake {
    welcome(Persistence::Degraded, false)
}

/// A core that crashed repeatedly: it resumed nothing (D41).
pub(crate) fn safe_mode_welcome() -> Handshake {
    welcome(Persistence::Durable, true)
}

pub(crate) fn welcome(persistence: Persistence, safe_mode: bool) -> Handshake {
    welcome_with(persistence, safe_mode, &[])
}

/// A welcome reporting the agent `harnesses` on the core's PATH.
pub(crate) fn welcome_with(persistence: Persistence, safe_mode: bool, harnesses: &[&str]) -> Handshake {
    Handshake::Welcome(Box::new(Welcome {
        proto: PROTO,
        build: SCRIPTED_BUILD.clone(),
        pid: 1,
        started_ms: 0,
        env: EnvInfo {
            id: "wsl:Ubuntu".into(),
            kind: EnvKind::Wsl,
            home: "/home/u".into(),
            shell: "/bin/sh".into(),
            uid: Some(1000),
            automount_root: None,
        },
        ghostty: "1.1.0".into(),
        features: Vec::new(),
        safe_mode,
        live_terminals: 0,
        persistence,
        warnings: if safe_mode {
            Vec::new()
        } else {
            vec!["no_interop".into()]
        },
        harnesses: harnesses.iter().map(|h| (*h).to_owned()).collect(),
        harness_descriptors: Vec::new(),
    }))
}

fn refused() -> Handshake {
    Handshake::Refused(Refused {
        code: RefusedCode::ProtoMismatch,
        have: PROTO - 2,
        build: "old".into(),
        live_terminals: 4,
        // A core of N−2 predates the PTY holder: its restart ends its terminals.
        features: Vec::new(),
    })
}

/// The root over a fake bridge answering `handshake`, once its banner `key` shows.
fn banner_app(scenario: &str, handshake: &Handshake, key: &str) -> App {
    banner_app_on(scenario, fake_bridge(handshake), key)
}

pub(crate) fn banner_app_on(scenario: &str, launch: Launch, key: &str) -> App {
    let mut app = open_on(scenario, launch);
    app.wait(&format!("term.banner:{key}"), |a| {
        a.banner().is_some_and(|b| b.key() == key)
    });
    app
}

/// The root over the bridge `launch` as `wsl:Ubuntu`, without waiting for anything.
pub(crate) fn open_on(scenario: &str, launch: Launch) -> App {
    let env = EnvSpec {
        id: "wsl:Ubuntu".into(),
        name: "Ubuntu".into(),
        launch: Some(launch),
    };
    App::open(scenario, env)
}

/// AC-STATE-11 (probe part): in `term.banner:degraded` only the glyph is coloured.
#[test]
fn ac_state_11_degraded_banner_colours_only_its_glyph() {
    case(
        "ac_state_11_degraded_banner_colours_only_its_glyph",
        Some("AC-STATE-11"),
        "s-degraded",
        "probe",
        || {
            let mut app = banner_app("s-degraded", &degraded_welcome(), "degraded");
            let dump = app.driver.text_dump();
            assert!(
                dump.has("Terminals in Ubuntu won't survive closing WSL windows"),
                "{:?}",
                dump.strings()
            );
            let shot = app.driver.capture();
            let banner = shot.bounds_of("term.banner:degraded");
            app.kill_bridge_trees();
            if shot.backend.has_pixels() {
                let hue = hued(&shot, banner);
                assert!(!hue.is_empty(), "the glyph is coloured");
                let limit = shot.device_point((banner.x + GLYPH_SPAN, banner.y)).0;
                let stray: Vec<_> = hue.iter().filter(|(x, _)| *x > limit).collect();
                assert!(
                    stray.is_empty(),
                    "only the leading glyph is hued: {:?}",
                    &stray[..stray.len().min(5)]
                );
            }
        },
    );
}

/// AC-STATE-20: banners span the work column directly under `tabs` on `colors.bg` with a `colors.line` bottom
/// hairline; only the glyph is coloured, the text is `type.roles.row`, actions are text, not filled buttons.
pub(crate) fn assert_banner_layout(
    shot: &Shot,
    dump: &crate::harness::text::TextDump,
    key: &str,
    text: &str,
    actions: &[String],
) {
    let id = format!("term.banner:{key}");
    let (banner, tabs, term) = (shot.bounds_of(&id), shot.bounds_of("tabs"), shot.bounds_of("term"));
    let tol = shot.layout_tolerance();
    assert!(
        (banner.x - term.x).abs() <= tol && (banner.w - term.w).abs() <= tol,
        "{id} spans the work column"
    );
    assert!(
        (banner.y - tabs.bottom()).abs() <= tol,
        "{id} directly under the strip: {banner:?} {tabs:?}"
    );
    let row = &Spec::get().raw["type"]["roles"]["row"];
    let run = dump
        .text_runs()
        .find(|r| r.line.trim() == text)
        .unwrap_or_else(|| panic!("{text:?} not painted: {:?}", dump.strings()));
    assert_eq!(
        run.size,
        row["size"].as_integer().unwrap_or(0) as f32,
        "{text}: type.roles.row size"
    );
    assert_eq!(
        i64::from(run.weight()),
        row["weight"].as_integer().unwrap_or(0),
        "{text}: row weight"
    );
    for action in actions {
        assert!(dump.has(action), "action {action:?} is text: {:?}", dump.strings());
        assert!(shot.has_id(&format!("term.banner.action:{action}")));
    }
    if shot.backend.has_pixels() {
        let spec = Spec::get();
        shot.probe_hairline(&id, crate::harness::probe::Edge::Bottom, spec.color("line"));
        let inner = banner.inset(2.0);
        // `bg` everywhere except text ink: no fill behind the row or its actions.
        shot.probe_px((inner.x, inner.y), spec.color("bg"));
        for action in actions {
            let b = shot.bounds_of(&format!("term.banner.action:{action}"));
            // The action's own corners are `bg`: no button fill behind its text.
            for corner in [(b.x + 0.5, b.y + 0.5), (b.right() - 0.5, b.bottom() - 0.5)] {
                let (x, y) = shot.device_point(corner);
                assert_eq!(shot.pixel(x, y), spec.color("bg"), "{action}: no fill at ({x}, {y})");
            }
            assert!(hued(shot, b).is_empty(), "{action}: uncoloured text");
        }
        let limit = shot.device_point((banner.x + GLYPH_SPAN, banner.y)).0;
        let stray: Vec<_> = hued(shot, banner).into_iter().filter(|(x, _)| *x > limit).collect();
        assert!(stray.is_empty(), "{id}: only the glyph is hued");
    }
}

#[test]
fn ac_state_20_banners_span_the_work_column() {
    case(
        "ac_state_20_banners_span_the_work_column",
        Some("AC-STATE-20"),
        "s-disconnected",
        "probe",
        || {
            // A core that says its welcome and ends the link: the banner of a lost connection (the real loss is
            // `ac_state_08`'s).
            let mut lost = banner_app_on("s-disconnected", closing_bridge(&degraded_welcome()), "disconnected");
            // The first reconnect of a welcomed link waits 0 s, so the banner comes and goes with each welcome until
            // the attempts of one minute are used up. Lost with no bridge running, the next one waits for the clock.
            lost.wait("the last reconnect", |a| {
                a.banner().is_some_and(|b| b.key() == "disconnected") && a.read(|r, _| r.bridge_pids().is_empty())
            });
            let (dump, shot) = (lost.driver.text_dump(), lost.driver.capture());
            assert_banner_layout(&shot, &dump, "disconnected", "Core disconnected, reconnecting", &[]);
        },
    );
}

#[test]
fn ac_state_20_the_degraded_banner_spans_the_work_column() {
    case(
        "ac_state_20_the_degraded_banner_spans_the_work_column",
        Some("AC-STATE-20"),
        "s-degraded",
        "probe",
        || {
            let mut app = banner_app("s-degraded", &degraded_welcome(), "degraded");
            let (dump, shot) = (app.driver.text_dump(), app.driver.capture());
            app.kill_bridge_trees();
            let text = "Terminals in Ubuntu won't survive closing WSL windows";
            assert_banner_layout(&shot, &dump, "degraded", text, &[]);
        },
    );
}

#[test]
fn ac_state_20_the_update_banner_spans_the_work_column() {
    case(
        "ac_state_20_the_update_banner_spans_the_work_column",
        Some("AC-STATE-20"),
        "s-update-refused",
        "probe",
        || {
            let mut app = banner_app("s-update-refused", &refused(), "update");
            let (dump, shot) = (app.driver.text_dump(), app.driver.capture());
            app.kill_bridge_trees();
            let action = copy("restart_core_ends_action").replace("{n}", "4");
            assert_banner_layout(&shot, &dump, "update", &copy("update_pending_title"), &[action]);
        },
    );
}

/// AC-STATE-22 (s-safe-mode): the safe-mode banner follows the banner layout, with `Resume all` as a text action.
#[test]
fn ac_state_22_safe_mode_banner_follows_the_banner_layout() {
    case(
        "ac_state_22_safe_mode_banner_follows_the_banner_layout",
        Some("AC-STATE-22"),
        "s-safe-mode",
        "probe",
        || {
            let mut app = banner_app("s-safe-mode", &safe_mode_welcome(), "safe_mode");
            let (dump, shot) = (app.driver.text_dump(), app.driver.capture());
            app.kill_bridge_trees();
            assert_banner_layout(
                &shot,
                &dump,
                "safe_mode",
                "Core crashed repeatedly",
                &["Resume all".to_owned()],
            );
        },
    );
}

/// AC-STATE-14 (s-safe-mode): `Resume all` sends `core.resume_all` to the core, and the banner reads
/// `Core crashed repeatedly`. The fake bridge keeps what the app sends (Unix; Windows checks the banner only).
#[test]
fn ac_state_14_resume_all_sends_core_resume_all() {
    case(
        "ac_state_14_resume_all_sends_core_resume_all",
        Some("AC-STATE-14"),
        "s-safe-mode",
        "interact",
        || {
            let log = std::env::temp_dir().join(format!("zk-safe-mode-{}.frames", std::process::id()));
            let _ = std::fs::remove_file(&log);
            let mut app = banner_app_on(
                "s-safe-mode",
                fake_bridge_logging(&safe_mode_welcome(), Some(&log)),
                "safe_mode",
            );
            let banner = app.banner().expect("the banner");
            assert_eq!(banner.text(), "Core crashed repeatedly");
            assert_eq!(banner.actions(), ["Resume all"]);
            app.driver.capture();
            let sent = |text: &str| std::fs::read(&log).is_ok_and(|b| String::from_utf8_lossy(&b).contains(text));
            assert!(!sent("core.resume_all"), "nothing is sent before the click");
            app.driver.click("term.banner.action:Resume all");
            if cfg!(unix) {
                app.wait("core.resume_all", |_| sent("core.resume_all"));
            }
            app.kill_bridge_trees();
            let _ = std::fs::remove_file(&log);
        },
    );
}
