//! `zookeepr-app`: the GUI (D13). Reaches every environment by spawning `zookeepr core connect`.
//!
//! Entry point only: everything else lives in the library (`src/lib.rs`).
//!
//! On Windows the app is a GUI-subsystem program (D13): no console window opens or flashes. Console output
//! (`--version`, `--smoke`, usage errors) goes to inherited handles or the parent's console ([`console`]).

#![cfg_attr(windows, windows_subsystem = "windows")]
#![warn(clippy::print_stderr, clippy::print_stdout)]

/// Before the first console output: on Windows, the parent's console when no handle was inherited.
fn console() {
    #[cfg(windows)]
    zookeepr_app::tray_sys::windows::attach_parent_console();
}

#[expect(
    clippy::print_stderr,
    clippy::print_stdout,
    reason = "`--version` and the usage are a command's output"
)]
fn main() {
    #[cfg(target_os = "linux")]
    zookeepr_app::run_sys::sys_keep_exit_codes();
    // The processes that draw an SVG or the pages of a PDF: nothing of the app is started in them.
    match std::env::args_os().nth(1) {
        Some(arg) if arg == zookeepr_app::svg_sys::FLAG => zookeepr_app::svg_sys::serve(),
        Some(arg) if arg == zookeepr_app::pdf_sys::FLAG => zookeepr_app::pdf_sys::serve(),
        _ => {}
    }
    // Before any thread exists (D25a).
    zookeepr_app::dozen::reexec_without_dozen();
    // The E2E control channel (testing/E2E.md §2.6): `--e2e-control stdio`, with or without `--background`.
    #[cfg(feature = "test-hooks")]
    {
        let all: Vec<String> = std::env::args().skip(1).collect();
        match zookeepr_app::vm::e2e_control::control_args(&all) {
            None => {}
            Some(Ok(background)) => {
                start_log();
                zookeepr_app::e2e_control::run(background);
            }
            Some(Err(usage)) => {
                console();
                eprintln!("{usage}");
                std::process::exit(2);
            }
        }
    }
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => {
            start_log();
            zookeepr_app::ui::window::run(false, zookeepr_app::wsl::discover_app);
        }
        // The login launch (M1.U24, AC-PKG-20): tray-only when a tray host exists.
        Some(zookeepr_app::vm::autostart::BACKGROUND_FLAG) => {
            start_log();
            zookeepr_app::ui::window::run(true, zookeepr_app::wsl::discover_app);
        }
        Some("--version") => {
            console();
            println!("zookeepr-app {}", env!("CARGO_PKG_VERSION"));
        }
        // The release smoke test (M5.B4): one frame of the main window, no state, no core.
        Some("--smoke") => {
            console();
            std::process::exit(zookeepr_app::ui::smoke::run());
        }
        // Dev-only UI fixture window (ui/TEST-PLAN.md §10); absent without the `ui-test` feature.
        #[cfg(feature = "ui-test")]
        Some("--fixture") => {
            let Some(scenario) = args.next() else {
                console();
                eprintln!("usage: zookeepr-app --fixture <scenario>");
                std::process::exit(2);
            };
            zookeepr_app::ui::fixture::run(scenario);
        }
        Some(other) => {
            console();
            eprintln!(
                "zookeepr-app: unknown argument {other:?}; usage: zookeepr-app [--background | --smoke | --version]"
            );
            std::process::exit(2);
        }
    }
}

/// `app.log` in the app state dir (M1.D2); without it the app still runs and says so on stderr.
#[expect(clippy::print_stderr, reason = "there is no log to write to")]
fn start_log() {
    let started = zookeepr_app::ui::window::state_dir().and_then(|dir| {
        zookeepr_app::ui::window::prepare_state_dir(&dir).map_err(|e| e.to_string())?;
        let keep = zookeepr_app::ui::window::keep_errors(&dir);
        zookeepr_app::applog::init(&dir, Some(keep)).map_err(|e| e.to_string())
    });
    match started {
        Ok(()) => tracing::info!("zookeepr-app {} started", env!("CARGO_PKG_VERSION")),
        Err(e) => eprintln!("zookeepr-app: ERROR no {}: {e}", zookeepr_app::applog::LOG_FILE),
    }
}
