//! Starting a data base's FakeCore: one real core per connected `[[env]]`, each seeded with that environment's
//! projects and tabs on the core's virtual clock, so every status carries the fixture's `since`.

use std::{collections::HashMap, path::PathBuf};

use serde_json::json;
use zookeepr_app::{conn::Launch, vm::rail::EnvState};

use super::{
    Env, EnvCore, Expect, FakeCore, apply_delta, base_path, child_argv,
    client::{Client, reap_at_exit},
    screen_lines, screen_path,
    seed::{Base, FixtureWorktree, Project, Seed, Tab, styled},
    setup, split_key,
};
use crate::harness::{
    core_env, fake_harnesses, git_fixture::Git, test_bin, test_home, usage_fixture::unix_ms, with_fakebin, zookeepr_bin,
};

/// How a picture starts in a screen that sends and shows it at once (kitty graphics).
const PICTURE: &str = "\x1b_Ga=T,";

impl FakeCore {
    pub(super) fn start(key: &str) -> FakeCore {
        let (base_id, scenario) = split_key(key);
        let path = base_path(base_id);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let mut table: toml::Table = toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if let Some(scenario) = scenario {
            for delta in super::super::scenario::Fixture::load(scenario).deltas() {
                apply_delta(&mut table, &delta, scenario);
            }
        }
        let base: Base = toml::Value::Table(table)
            .try_into()
            .unwrap_or_else(|e| panic!("{key}: {e}"));
        let seeding = Seeding {
            setup: scenario.map(setup::rows).unwrap_or_default(),
            base_id,
            base: &base,
            now_ms: unix_ms(&base.clock.now),
        };
        let states: Vec<EnvState> = base
            .env
            .iter()
            .map(|env| match env.state.as_str() {
                "connected" => EnvState::Connected,
                "starting" => EnvState::Starting,
                "stopped" => EnvState::Stopped,
                other => panic!("{base_id}: {} has state {other:?}", env.id),
            })
            .collect();
        // The cores share nothing, so they start and fill side by side: every case of the base waits for this.
        let seeded: Vec<Option<Seeded>> = std::thread::scope(|scope| {
            let threads: Vec<_> = base
                .env
                .iter()
                .zip(&states)
                .map(|(env, &state)| (state == EnvState::Connected).then(|| scope.spawn(|| seeding.env(&env.id))))
                .collect();
            threads
                .into_iter()
                .map(|thread| thread.map(|t| t.join().unwrap_or_else(|why| std::panic::resume_unwind(why))))
                .collect()
        });
        let (mut ids, mut collapsed) = (HashMap::new(), Vec::new());
        let envs: Vec<Env> = base
            .env
            .iter()
            .zip(states)
            .zip(seeded)
            .map(|((env, state), seeded)| Env {
                id: env.id.clone(),
                name: env.distro.clone().unwrap_or_else(|| env.name.clone()),
                state,
                core: seeded.map(|seeded| {
                    ids.extend(seeded.ids);
                    collapsed.extend(seeded.collapsed);
                    seeded.core
                }),
            })
            .collect();
        let selected = envs
            .iter()
            .position(|e| e.id == base.app.selected_env && e.core.is_some())
            .unwrap_or_else(|| {
                panic!(
                    "{base_id}: the selected {} is not a connected env",
                    base.app.selected_env
                )
            });
        FakeCore {
            envs,
            selected,
            env_order: base.app.env_order.clone(),
            collapsed,
            ids,
            counters: Default::default(),
        }
    }
}

/// Seeding one data base's environments, each into its own core.
struct Seeding<'a> {
    base_id: &'a str,
    base: &'a Base,
    /// The harnesses the scenario gives its environments.
    setup: Vec<setup::Row>,
    /// `[clock] now` in Unix ms.
    now_ms: i64,
}

/// One environment's core, with its part of [`FakeCore`]'s ids and folded rows.
struct Seeded {
    core: EnvCore,
    /// Fixture id → the core's id.
    ids: HashMap<String, String>,
    collapsed: Vec<String>,
}

impl Seeding<'_> {
    /// A core for environment `env`, under its own temp `ZOOKEEPR_HOME` and fake `HOME`, holding the environment's
    /// projects and the tabs of their worktrees. The core runs on the virtual clock: it starts at the oldest status
    /// change, moves to each tab's `since` before that tab reports its status, and ends at `[clock] now`.
    fn env(&self, env: &str) -> Seeded {
        let (base_id, base) = (self.base_id, self.base);
        // One home per environment, pruned by the next run if this process dies before its reaper cleans up.
        let home = test_home();
        // The fake `HOME` is the `ZOOKEEPR_HOME` itself, so the isolated core's setup files (`<ZOOKEEPR_HOME>/skills/…`)
        // read `~/skills/…` on every machine instead of this checkout's temp path (the s4-skills frames).
        let user_home = home.clone();
        // `~/…`, or the fixture user's Windows profile (`C:\Users\nokafor\…`), under the fake `HOME`.
        let expand = |p: &str| -> PathBuf {
            let rest = p
                .strip_prefix("~/")
                .or_else(|| {
                    p.get(1..)?
                        .strip_prefix(r":\Users\")?
                        .split_once('\\')
                        .map(|(_, rest)| rest)
                })
                .unwrap_or_else(|| panic!("{base_id}: path {p:?} is not under ~/ or a Windows profile"));
            rest.split(['/', '\\'])
                .fold(user_home.clone(), |path, part| path.join(part))
        };
        let mut launch = Launch::native(zookeepr_bin());
        launch.env = core_env(&home, &user_home);
        let own: Vec<&setup::Row> = self.setup.iter().filter(|r| r.env == env).collect();
        let harnesses: Vec<&str> = own.iter().map(|r| r.harness.as_str()).collect();
        let mut own_fakes = None;
        if !harnesses.is_empty() {
            // In a home of their own: an isolated core runs nothing of its `HOME`, which is its own home here.
            let fakes = test_home();
            fake_harnesses(&fakes, &user_home, &harnesses);
            launch.env = with_fakebin(launch.env, &fakes);
            // Windows knows the user's own installs, which are updated, by the user's folders: they are in this one.
            if let Some((_, own)) = launch.env.iter_mut().find(|(key, _)| key == "LOCALAPPDATA") {
                *own = fakes.clone().into();
            }
            own_fakes = Some(fakes);
        }
        launch.clear_env = true;

        let selected = base.app.selected.get(env);
        let projects: Vec<&Project> = base.project.iter().filter(|p| p.env == env).collect();
        if let Some(selected) = selected {
            assert!(
                projects.iter().any(|p| p.id == selected.project),
                "{base_id}: selected project {} is not in {env}",
                selected.project
            );
            assert!(
                base.worktree.iter().any(|w| w.id == selected.worktree),
                "{base_id}: no worktree {}",
                selected.worktree
            );
        }
        let tabs = selected.map_or(0, |s| base.tab.iter().filter(|t| t.worktree == s.worktree).count());
        assert!(
            tabs > 0 || selected.is_none() || env != base.app.selected_env,
            "{base_id}: the selected worktree has no tabs"
        );
        let worktrees: Vec<&FixtureWorktree> = base
            .worktree
            .iter()
            .filter(|w| projects.iter().any(|p| p.id == w.project))
            .collect();
        let with_status = worktrees
            .iter()
            .filter(|w| {
                projects
                    .iter()
                    .any(|p| p.id == w.project && p.kind.as_deref() == Some("git"))
            })
            .count();
        // Every tab of the environment's worktrees, in the order of its time on the core's clock: each program
        // reports its status (OSC 7501) as it starts, at its `since`; a tab without one starts (its last activity:
        // the screen it prints) at its `last_active`, else with the first status, before the tab reporting it.
        let mut seeded: Vec<&Tab> = base
            .tab
            .iter()
            .filter(|t| worktrees.iter().any(|w| w.id == t.worktree))
            .collect();
        let since = |tab: &Tab| tab.status.as_ref().and(tab.since.as_deref()).map(unix_ms);
        let first_status = seeded.iter().filter_map(|t| since(t)).min().unwrap_or(self.now_ms);
        let at = |tab: &Tab| {
            since(tab)
                .or_else(|| tab.last_active.as_deref().map(unix_ms))
                .unwrap_or(first_status)
        };
        seeded.sort_by_key(|t| (at(t), t.status.is_some()));
        let mut clock = seeded.first().map_or(self.now_ms, |t| at(t)).min(self.now_ms);
        // The autostarted daemon takes the clock hook from `test/bootstrap.toml` and starts at `test/clock.json`.
        let test = home.join("test");
        let hook = [("ZOOKEEPR_TEST_CLOCK".to_owned(), "virtual".to_owned())];
        std::fs::create_dir_all(&test).unwrap_or_else(|e| panic!("create {}: {e}", test.display()));
        for (file, text) in [
            ("bootstrap.toml", zookeepr_testkit::instance::render_bootstrap(&hook)),
            ("clock.json", format!("{{\"now_ms\":{clock}}}\n")),
        ] {
            std::fs::write(test.join(file), text).unwrap_or_else(|e| panic!("write {file}: {e}"));
        }
        setup::publish(&home, &own);
        super::seed::publish_comments(&home, &worktrees, expand);

        let mut client = Client::open(&launch, home.join("state/core.log"));
        reap_at_exit(&launch, client.pid, &home);
        let mut seed = Seed {
            base,
            git: Git::new(&user_home),
            origins: home.join("origins"),
            expand: &expand,
            ids: HashMap::new(),
            collapsed: Vec::new(),
        };
        for project in &projects {
            seed.project(&mut client, project);
        }
        let emit = test_bin("zk-emit");
        let (mut screens, mut pictures) = (HashMap::new(), HashMap::new());
        let mut agents = 0;
        let mut advance = |client: &mut Client, to: i64| {
            if to > clock {
                client.call("test.clock", json!({ "advance_ms": to - clock }));
                clock = to;
            }
        };
        for tab in &seeded {
            let worktree = worktrees
                .iter()
                .find(|w| w.id == tab.worktree)
                .unwrap_or_else(|| panic!("{base_id}: no worktree {}", tab.worktree));
            let cwd = expand(&worktree.path);
            let mut screen = screen_path(&tab.screen);
            assert!(screen.is_file(), "{base_id}: no screen {}", screen.display());
            let report = tab.status_report();
            let report_sent = report.is_some();
            let note = tab.resume_note();
            if tab.osc_title.is_some() || report.is_some() || note.is_some() {
                // The program sets its title (OSC 0) and reports its status, then draws the fixture screen; on a
                // resumed command's fresh (cleared) screen the core's note line comes first.
                let mut bytes = tab
                    .osc_title
                    .as_ref()
                    .map(|title| format!("\x1b]0;{title}\x07").into_bytes())
                    .unwrap_or_default();
                bytes.extend(report.iter().flatten());
                bytes.extend(std::fs::read(&screen).unwrap_or_else(|e| panic!("read {}: {e}", screen.display())));
                bytes.extend(note.iter().flat_map(|n| n.bytes()));
                let own = home.join("screens").join(format!("{}.vt", tab.id));
                std::fs::create_dir_all(home.join("screens")).unwrap_or_else(|e| panic!("create screens: {e}"));
                std::fs::write(&own, bytes).unwrap_or_else(|e| panic!("write {}: {e}", own.display()));
                screen = own;
            }
            let argv = match &tab.foreground_child {
                Some(child) => child_argv(&home, &emit, child, &screen),
                None => json!([emit, "--screen", screen]),
            };
            let mut params = json!({ "cwd": cwd, "argv": argv });
            // A program that sets its own title (OSC) gets no user title, which would win over it.
            if tab.osc_title.is_none() {
                params["title"] = json!(tab.title);
            }
            advance(&mut client, at(tab));
            let made = client.call("terminal.new", params);
            let id = made["id"]
                .as_str()
                .unwrap_or_else(|| panic!("terminal.new: {made}"))
                .to_owned();
            let vt = std::fs::read_to_string(&screen).unwrap_or_else(|e| panic!("screen {}: {e}", screen.display()));
            screens.insert(id.clone(), screen_lines(&vt));
            if vt.contains(PICTURE) {
                pictures.insert(id.clone(), vt.matches(PICTURE).count());
            }
            if report_sent {
                agents += 1;
                client.await_status(&id);
                if tab.seen == Some(true) {
                    client.call("terminal.update", json!({ "id": id, "seen": true }));
                }
            }
            if tab.pinned {
                client.call("terminal.update", json!({ "id": id, "pinned": true }));
            }
            if tab.icon.is_some() || tab.color.is_some() {
                let mut change = json!({ "id": id });
                styled(&mut change, tab.icon.as_deref(), tab.color.as_deref());
                client.call("terminal.update", change);
            }
            seed.ids.insert(tab.id.clone(), id);
        }
        advance(&mut client, self.now_ms);
        // Each worktree's tabs in the fixture's order.
        for worktree in &worktrees {
            let own: Vec<&Tab> = base.tab.iter().filter(|t| t.worktree == worktree.id).collect();
            for (order, tab) in own.iter().enumerate().skip_while(|_| own.len() < 2) {
                let id = &seed.ids[&tab.id];
                client.call("terminal.update", json!({ "id": id, "order": order }));
            }
        }
        // A step may show another worktree (`click panel.tree.row:w_login`): its own tabs are then listed. Keyed
        // as the core reports a terminal's worktree (its path).
        let mut worktree_tabs: HashMap<String, usize> = HashMap::new();
        for listed in client.call("terminal.list", json!({})).as_array().into_iter().flatten() {
            let worktree = listed["worktree"].as_str().unwrap_or_default().to_owned();
            *worktree_tabs.entry(worktree).or_default() += 1;
        }
        let real = |fixture: &str| seed.ids.get(fixture).cloned();
        let selection =
            selected.and_then(|s| Some((real(&s.project)?, real(&s.worktree)?, s.tab.as_deref().and_then(real))));
        let expect = Expect {
            projects: projects.len(),
            worktrees: worktrees.len(),
            with_status,
            current: selected.and_then(|s| real(&s.worktree)),
            tabs,
            worktree_tabs,
            agents,
            screens,
            pictures,
        };
        let dirty = worktrees.iter().filter(|w| w.git.dirty || w.files.is_some());
        let dirty = dirty.map(|w| seed.ids[&w.id].clone()).collect();
        Seeded {
            core: EnvCore {
                home,
                fakes: own_fakes,
                launch,
                expect,
                selection,
                dirty,
            },
            ids: seed.ids,
            collapsed: seed.collapsed,
        }
    }
}
