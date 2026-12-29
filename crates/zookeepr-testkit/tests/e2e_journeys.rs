//! E2E journeys (testing/E2E.md §3), one module per journey. In M1 they drive the daemon at wire level
//! (`TestApp`, `Mirror`, `Cli`, `DaemonHandle`); the window, tray and banner steps join with `AppDriver` (M2.X4).
//! They run the `test-hooks` binaries of `target/e2e/bin/`: `just e2e-build`, then `just e2e [E2E-nn…]`.
#![cfg(any(target_os = "linux", windows))]

#[path = "journeys/app_steps.rs"]
mod app_steps;
#[path = "journeys/e2e_01.rs"]
mod e2e_01;
#[path = "journeys/e2e_02.rs"]
mod e2e_02;
#[path = "journeys/e2e_03.rs"]
mod e2e_03;
#[path = "journeys/e2e_04.rs"]
mod e2e_04;
#[path = "journeys/e2e_06.rs"]
mod e2e_06;
#[path = "journeys/e2e_07.rs"]
mod e2e_07;
#[path = "journeys/e2e_08.rs"]
mod e2e_08;
#[path = "journeys/e2e_09.rs"]
mod e2e_09;
#[path = "journeys/e2e_11.rs"]
mod e2e_11;
#[path = "journeys/e2e_12.rs"]
mod e2e_12;
#[cfg(windows)]
#[path = "journeys/e2e_13.rs"]
mod e2e_13;
#[path = "journeys/e2e_14.rs"]
mod e2e_14;
#[path = "journeys/e2e_16.rs"]
mod e2e_16;
#[path = "journeys/e2e_17.rs"]
mod e2e_17;
#[path = "journeys/git_steps.rs"]
mod git_steps;
// Two environments, the mouse and the app invariants (E2E-18); later journey batches add their modules below.
#[path = "journeys/e2e_18.rs"]
mod e2e_18;
#[path = "journeys/env_steps.rs"]
mod env_steps;
// batch A: two environments (E2E-15, E2E-30).
#[cfg(target_os = "linux")]
#[path = "journeys/e2e_15.rs"]
mod e2e_15;
#[path = "journeys/e2e_30_env_switch.rs"]
mod e2e_30_env_switch;
#[path = "journeys/envs2_steps.rs"]
mod envs2_steps;

// batch C: lifecycle and resume (E2E-05, E2E-32)
#[path = "journeys/e2e_05.rs"]
mod e2e_05;
#[path = "journeys/e2e_32_resume_app.rs"]
mod e2e_32_resume_app;
// The app's own update (E2E-35).
#[cfg(target_os = "linux")]
#[path = "journeys/e2e_36_update.rs"]
mod e2e_36_update;
// Agents updated before their sessions come back, and with them open (E2E-37).
#[path = "journeys/e2e_37_update_first.rs"]
mod e2e_37_update_first;
// A server over SSH that goes away and comes back (E2E-39).
#[cfg(target_os = "linux")]
#[path = "journeys/e2e_38_server.rs"]
mod e2e_38_server;
#[cfg(target_os = "linux")]
#[path = "journeys/e2e_39_server_away.rs"]
mod e2e_39_server_away;
// Two entries for one server, and the programs of a package (E2E-40).
#[cfg(target_os = "linux")]
#[path = "journeys/e2e_40_server_twice.rs"]
mod e2e_40_server_twice;
// Two computers on one server (E2E-41).
#[cfg(target_os = "linux")]
#[path = "journeys/e2e_41_two_computers.rs"]
mod e2e_41_two_computers;
// A program's pictures, in a distro and over SSH (E2E-42).
#[cfg(target_os = "linux")]
#[path = "journeys/e2e_42_pictures.rs"]
mod e2e_42_pictures;
// The user adds a distro (E2E-43).
#[path = "journeys/e2e_43_add_distro.rs"]
mod e2e_43_add_distro;
#[path = "journeys/life_steps.rs"]
mod life_steps;
#[cfg(target_os = "linux")]
#[path = "journeys/server_steps.rs"]
mod server_steps;

// batch B: overlays by mouse (E2E-31).
#[path = "journeys/e2e_31_overlays.rs"]
mod e2e_31_overlays;
#[path = "journeys/mouse_steps.rs"]
mod mouse_steps;

// batch D: paths and keys (E2E-33, E2E-34).
#[path = "journeys/e2e_33_paths.rs"]
mod e2e_33_paths;
#[path = "journeys/e2e_34_layout.rs"]
mod e2e_34_layout;
#[path = "journeys/keys_steps.rs"]
mod keys_steps;

// batch M4.X1: usage (E2E-10).
#[path = "journeys/e2e_10.rs"]
mod e2e_10;

// Errors: the count at the gear, the list and `zookeepr errors` (E2E-35).
#[path = "journeys/e2e_35_errors.rs"]
mod e2e_35_errors;
