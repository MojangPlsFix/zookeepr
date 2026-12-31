//! The harnesses whose entry is deleted (the `zk-add-harness` skill, "Retire a harness"): their key and name, so that old
//! tabs say what they were, and how their hook was installed and where, so that a start, a Remove and the uninstall
//! still take it out. A row stays for good: a user may come from any release, and nobody knows of the last one.

use super::Mark;

pub(super) const GONE: &[Mark] = &[];
