//! Resolved instance layout: state, sockets, unit names, deploy and credential roots (M1.D1, D45, D52, D54).
//!
//! The pure resolver over injected env values and filesystem facts is `zookeepr_proto::layout`; `sys` reads the
//! real process env and filesystem, feeds them to it, and creates the run dir.

mod sys;

pub use sys::{
    DRVFS_MAGICS, RealFacts, current_platform, is_drvfs_magic, prepare_run_dir, process_env, resolve_current,
};
