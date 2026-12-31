//! AC-TRAY-24 (unit): `app.start_at_login` defaults to false; true registers the login launch `<exe> --background`,
//! which starts tray-only (no window) when a tray host exists; false removes the registration. Exercised with the
//! app's own filesystem store at the isolated location (`ZOOKEEPR_HOME/autostart/`, AC-PKG-19), never the real
//! login registration.

use std::path::PathBuf;

use zookeepr_app::{
    ui::window::LoginStore,
    vm::{
        autostart::{self, BACKGROUND_FLAG, Facts, Location, Os, Step},
        close::TrayHost,
        config,
        tray::Lifecycle,
    },
};

use crate::harness::case;

const OS: Os = if cfg!(windows) { Os::Windows } else { Os::Linux };

#[test]
fn ac_tray_24_start_at_login_registers_a_tray_only_launch() {
    case(
        "ac_tray_24_start_at_login_registers_a_tray_only_launch",
        Some("AC-TRAY-24"),
        "s-tray-only",
        "unit",
        || {
            let defaults = config::Config::default();
            assert!(!defaults.app.start_at_login, "only for who turns it on");
            let on = config::check("[app]\nstart_at_login = true\n", &defaults, &[])
                .expect("config.toml")
                .config;
            assert!(on.app.start_at_login);

            let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
                .join("ui-homes")
                .join(format!("ac-tray-24-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&home);
            let at = autostart::location(
                OS,
                &Facts {
                    zookeepr_home: Some(&home),
                    ..Facts::default()
                },
            )
            .expect("an isolated location");
            let Location::File(file) = &at else {
                panic!("isolated registration is a file: {at:?}")
            };
            assert!(file.starts_with(&home));
            let exe = if cfg!(windows) {
                r"C:\Program Files\zookeepr\zookeepr-app.exe"
            } else {
                "/opt/zookeepr/zookeepr-app"
            };
            let mut store = LoginStore;

            // true: registered, with the background flag.
            let step = autostart::reconcile(&mut store, OS, &at, on.app.start_at_login, exe).expect("write");
            assert_eq!(step, Step::Write);
            let text = std::fs::read_to_string(file).expect("the registration exists");
            // The folder is new here, which the Linux entry notes for the uninstaller.
            let made = if cfg!(windows) {
                String::new()
            } else {
                format!("{}\n", autostart::MADE_FOLDER)
            };
            assert_eq!(text, autostart::entry(OS, exe) + &made);
            let launch = text
                .lines()
                .find(|l| l.starts_with("Exec=") || l.contains(exe))
                .expect("the launch line");
            assert!(
                launch.trim_end().ends_with(&format!(" {BACKGROUND_FLAG}")),
                "{launch:?}"
            );
            assert_eq!(
                autostart::reconcile(&mut store, OS, &at, true, exe).expect("keep"),
                Step::Keep,
                "reconciled again: unchanged"
            );

            // The registered launch starts tray-only: no window while a tray host exists.
            let (tray_only, effects) = Lifecycle::start(true, TrayHost::Present);
            assert!(!tray_only.window_open() && effects.is_empty(), "{effects:?}");
            assert!(
                Lifecycle::start(false, TrayHost::Present).0.window_open(),
                "a plain launch opens it"
            );

            // The default: removed, also what a release registered by itself.
            let step = autostart::reconcile(&mut store, OS, &at, defaults.app.start_at_login, exe).expect("remove");
            assert_eq!(step, Step::Remove);
            assert!(!file.exists(), "the registration is gone");
            assert_eq!(
                autostart::reconcile(&mut store, OS, &at, false, exe).expect("keep"),
                Step::Keep
            );
            let _ = std::fs::remove_dir_all(&home);
        },
    );
}
