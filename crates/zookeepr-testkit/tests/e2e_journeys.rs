//! E2E journeys (testing/E2E.md §3), one module per journey. In M1 they drive the daemon at wire level
//! (`TestApp`, `Mirror`, `Cli`, `DaemonHandle`); the window, tray and banner steps join with `AppDriver` (M2.X4).
//! They run the `test-hooks` binaries of `target/e2e/bin/`: `just e2e-build`, then `just e2e [E2E-nn…]`.
#![cfg(any(target_os = "linux", windows))]

#[path = "journeys/e2e_03.rs"]
mod e2e_03;
#[path = "journeys/e2e_04.rs"]
mod e2e_04;
#[path = "journeys/e2e_11.rs"]
mod e2e_11;
