//! STATE banners from a fake bridge (`s-degraded`, `s-update-refused`) and their layout on every banner
//! (AC-STATE-11 probe part, AC-STATE-20): the bridge is `zk-emit` writing the core's handshake frame, then
//! `zk-test-block` holding the link open, as a core that answers nothing else.

use std::ffi::OsString;
use std::path::PathBuf;

use zookeepr_app::conn::Launch;
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_proto::frame::encode_msg;
use zookeepr_proto::handshake::{EnvInfo, EnvKind, Handshake, PROTO, Persistence, Refused, RefusedCode, Welcome};

use crate::harness::{Spec, case, render::Shot, test_bin};
use crate::state::{App, GLYPH_SPAN, copy, disconnected, hued};

/// One handshake frame, written by `zk-emit` before `zk-test-block` holds the link open.
fn fake_bridge(handshake: &Handshake) -> Launch {
    let mut frame = Vec::new();
    encode_msg(&mut frame, handshake).expect("encode the handshake");
    let text: String = frame.iter().map(|b| format!("\\x{b:02x}")).collect();
    let (emit, block) = (test_bin("zk-emit"), test_bin("zk-test-block"));
    let (program, args): (PathBuf, Vec<OsString>) = if cfg!(windows) {
        let line = format!("{} --text {text} && {}", emit.display(), block.display());
        ("cmd.exe".into(), vec!["/d".into(), "/c".into(), line.into()])
    } else {
        let script = r#""$0" --text "$1" && exec "$2""#;
        (
            "/bin/sh".into(),
            vec!["-c".into(), script.into(), emit.into(), text.into(), block.into()],
        )
    };
    Launch {
        label: "fake".into(),
        program,
        args,
        env: Vec::new(),
        clear_env: false,
        deploy: None,
    }
}

fn degraded_welcome() -> Handshake {
    Handshake::Welcome(Box::new(Welcome {
        proto: PROTO,
        build: "fake".into(),
        pid: 1,
        started_ms: 0,
        env: EnvInfo {
            id: "wsl:Ubuntu".into(),
            kind: EnvKind::Wsl,
            home: "/home/u".into(),
            shell: "/bin/sh".into(),
            uid: Some(1000),
        },
        ghostty: "1.1.0".into(),
        features: Vec::new(),
        safe_mode: false,
        live_terminals: 0,
        persistence: Persistence::Degraded,
        warnings: vec!["no_interop".into()],
        harnesses: Vec::new(),
    }))
}

fn refused() -> Handshake {
    Handshake::Refused(Refused {
        code: RefusedCode::ProtoMismatch,
        have: PROTO - 2,
        build: "old".into(),
        live_terminals: 4,
    })
}

/// The root over a fake bridge answering `handshake`, once its banner `key` shows.
fn banner_app(scenario: &str, handshake: &Handshake, key: &str) -> App {
    let env = EnvSpec {
        id: "wsl:Ubuntu".into(),
        name: "Ubuntu".into(),
        launch: Some(fake_bridge(handshake)),
    };
    let mut app = App::open(scenario, env);
    app.wait(&format!("term.banner:{key}"), |a| {
        a.banner().is_some_and(|b| b.key() == key)
    });
    app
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
fn assert_banner_layout(shot: &Shot, dump: &crate::harness::text::TextDump, key: &str, text: &str, actions: &[String]) {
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
            {
                let mut t = disconnected("s-disconnected");
                let dump = t.app.driver.text_dump();
                assert_banner_layout(&t.lost, &dump, "disconnected", "Core disconnected, reconnecting", &[]);
            }
            let mut app = banner_app("s-degraded", &degraded_welcome(), "degraded");
            let (dump, shot) = (app.driver.text_dump(), app.driver.capture());
            app.kill_bridge_trees();
            let text = "Terminals in Ubuntu won't survive closing WSL windows";
            assert_banner_layout(&shot, &dump, "degraded", text, &[]);
            let mut app = banner_app("s-update-refused", &refused(), "update");
            let (dump, shot) = (app.driver.text_dump(), app.driver.capture());
            app.kill_bridge_trees();
            let action = copy("restart_core_action").replace("{n}", "4");
            assert_banner_layout(&shot, &dump, "update", &copy("update_pending_title"), &[action]);
        },
    );
}
