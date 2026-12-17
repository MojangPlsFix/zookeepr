//! The WSL journeys (testing/E2E.md §3.3), one module per journey, from the Windows side against the throwaway distros
//! of `ci/wsl/setup.ps1` (`ZOOKEEPR_TEST_WSL_DISTRO`, `_SECOND`, `_NOINTEROP`). A test with platform `wsl` runs under
//! WSL1 (CI's `e2e-wsl`) and WSL2; one with `wsl2` (`_wsl2` in its name) needs WSL2 and runs only in the local
//! `just win-e2e-wsl2`. They need the musl binaries of `target/e2e/bin/linux/` (`just e2e-build-wsl`): `just e2e-wsl`.
#![cfg(windows)]
