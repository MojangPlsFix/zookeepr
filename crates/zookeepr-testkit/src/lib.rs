//! Test-only harness: isolated `ZOOKEEPR_HOME` instances, daemon and app drivers, fakes and journeys (D18b).
//!
//! Boundary: `publish = false`, used only as a `[dev-dependencies]` entry and never linked into a release binary.
//! Drives the `zookeepr` and `zookeepr-app` binaries, never their crates; no async runtime.

use zookeepr_proto as _;
use zookeepr_vt as _;
