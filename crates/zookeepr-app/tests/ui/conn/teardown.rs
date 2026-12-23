//! What a real core's home leaves running once it is over: nothing.

use std::time::{Duration, Instant};

use zookeepr_testkit::procs::{self, ProcInfo};

use super::{App, Home};

/// What runs for `home`. Its core and PTY holders run a copy of `zookeepr` inside it.
fn of_home(home: &Home) -> Vec<ProcInfo> {
    let mut found = procs::scan(&home.root, false);
    found.retain(|p| procs::alive(p.pid, p.stat.start));
    found
}

/// A case that killed its core leaves a PTY holder behind. The home's end stops it while the home still exists, so
/// that it cannot be the holder noticing its home is gone (which Windows does not give it the chance to).
#[test]
fn harness_a_home_ends_the_holder_its_killed_core_left() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    let core = app.connected(&mut home);
    app.new_tab_and_run("echo hi", "hi");
    // The core alone: on Windows, killing its tree would take the holder along.
    assert!(procs::kill9(core, procs::start_time(core).expect("the core runs")));
    let running = of_home(&home);
    assert!(
        running.iter().any(|p| p.cmdline.contains(" core holder ")),
        "the holder outlives its core:\n{}",
        procs::render(&running)
    );
    drop(app);

    home.end_processes();

    // A stopped holder may take a moment to exit.
    let start = Instant::now();
    while !of_home(&home).is_empty() && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let left = of_home(&home);
    assert!(left.is_empty(), "left running:\n{}", procs::render(&left));
}
