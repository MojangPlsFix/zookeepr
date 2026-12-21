//! E2E-13's full-tier M3 journeys: resume after terminal loss (AC-RESUME-24) and the install dir (AC-UPG-02).

use super::*;

zk_journey! {
    id = "E2E-13", milestone = "M3", platforms = "windows", tier = "full",
    fn e2e_13_resume_after_daemon_kill_full(j) {
        let inst = j.instance(|b| b.fake_harnesses(&["claude"]));
        inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
        inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
        inst.start_daemon_direct();
        let cwd = inst.path("src/w");
        inst.add_folder(&cwd);
        let cwd = cwd.to_string_lossy().into_owned();
        let launches = |t: &str| -> Vec<serde_json::Value> {
            inst.fake()
                .launches()
                .into_iter()
                .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
                .collect()
        };
        let pid_of = |l: &serde_json::Value| u32::try_from(l["pid"].as_u64().expect("pid")).expect("pid");

        j.step(
            "core and holders killed: no claude.exe of the old tree survives, so exactly one resume runs after the next start",
            &["AC-RESUME-24"],
            || {
                let r = inst.cli().args(["agent", "spawn", "claude", "--cwd", &cwd]).run().assert_ok().clone();
                let t = r["terminal"]["id"].as_str().expect("terminal id").to_owned();
                let u = r["session_id"].as_str().expect("session id").to_owned();
                let first = wait_for("the first launch", PATIENCE, || launches(&t).first().cloned());
                let old = pid_of(&first);
                let old_start = procs::start_time(old).expect("the first claude.exe runs");
                let transcript = zookeepr_testkit::fake_harness::claude_transcript(
                    &inst.path("providers/claude"), std::path::Path::new(&cwd), &u,
                );
                wait_for("the first Claude transcript", PATIENCE, || transcript.is_file().then_some(()));

                let mut daemon = inst.daemon();
                daemon.kill9_with_holders();
                daemon.wait_exit(PATIENCE);
                inst.start_daemon_direct();
                let resumed = wait_for("the resume launch", PATIENCE, || launches(&t).get(1).cloned());
                let args = zookeepr_testkit::fake_harness::launch_argv(&resumed);
                assert_eq!((resumed["name"].as_str(), args), (Some("claude"), vec!["--resume".to_owned(), u]));
                assert!(!procs::alive(old, old_start), "the old claude.exe {old} survived terminal loss");
                let new = pid_of(&resumed);
                assert!(procs::start_time(new).is_some_and(|s| procs::alive(new, s)), "the resumed claude.exe runs");
                assert_eq!(launches(&t).len(), 2, "exactly one resume");
            },
        );
        inst.assert_sentinels_untouched();
    }
}

zk_journey! {
    id = "E2E-13", milestone = "M2", platforms = "windows", tier = "full",
    fn e2e_13_install_dir_full(j) {
        use zookeepr_proto::msg::Reply;
        use zookeepr_testkit::wire::RawConn;

        let inst = j.instance(|b| b);
        inst.project();
        let core = inst.daemon();

        j.step(
            "the install-dir exe is overwritten and then deleted while the daemon serves",
            &["AC-UPG-02"],
            || {
                let exe = inst.zookeepr();
                let original = std::fs::read(&exe).expect("read the install-dir exe");
                let status = || {
                    let mut conn = RawConn::connect_as(inst.socket(), "cli").expect("connect to the daemon");
                    matches!(conn.call("core.status", json!({})).expect("core.status"), Reply::Ok(_))
                };
                assert!(status());
                // The harness installs a hard link to the shared test binary, which another instance's running
                // bridge pins; a release install is its own file. Make it one first.
                std::fs::remove_file(&exe).expect("detach the hard link");
                std::fs::write(&exe, &original).expect("install a private copy");
                let mut longer = original.clone();
                longer.push(0);
                std::fs::write(&exe, &longer).expect("overwrite the install-dir exe");
                assert!(core.is_alive() && status(), "the daemon serves after the overwrite");
                std::fs::remove_file(&exe).expect("delete the install-dir exe");
                assert!(core.is_alive() && status(), "the daemon serves after the delete");
                // Put it back: the harness stops the daemon through it.
                std::fs::write(&exe, &original).expect("restore the install-dir exe");
            },
        );
        inst.assert_sentinels_untouched();
    }
}
