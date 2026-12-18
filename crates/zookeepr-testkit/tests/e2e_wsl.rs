//! The WSL journeys (testing/E2E.md §3.3), one module per journey, from the Windows side against the throwaway distros
//! of `ci/wsl/setup.ps1` (`ZOOKEEPR_TEST_WSL_DISTRO`, `_SECOND`, `_NOINTEROP`). A test with platform `wsl` runs under
//! WSL1 (CI's `e2e-wsl`) and WSL2; one with `wsl2` (`_wsl2` in its name) needs WSL2 and runs only in the local
//! `just win-e2e-wsl2`. They need the musl binaries of `target/e2e/bin/linux/` (`just e2e-build-wsl`): `just e2e-wsl`.
#![cfg(windows)]

// The step modules of `e2e_journeys`, shared: this binary uses a part of each.
#[allow(dead_code)]
#[path = "journeys/app_steps.rs"]
mod app_steps;
#[allow(dead_code)]
#[path = "journeys/env_steps.rs"]
mod env_steps;
#[allow(dead_code)]
#[path = "journeys/envs2_steps.rs"]
mod envs2_steps;
#[allow(dead_code)]
#[path = "journeys/git_steps.rs"]
mod git_steps;

#[allow(dead_code)]
#[path = "wsl/steps.rs"]
mod steps;

#[path = "wsl/e2e_20.rs"]
mod e2e_20;

#[path = "wsl/e2e_22.rs"]
mod e2e_22;

#[path = "wsl/e2e_21.rs"]
mod e2e_21;

#[path = "wsl/e2e_23.rs"]
mod e2e_23;

#[path = "wsl/variants.rs"]
mod variants;
