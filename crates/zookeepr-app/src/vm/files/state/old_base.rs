//! Whether the branch that is compared with is old here.

use zookeepr_proto::files::{Against, Behind};

use super::Files;
use crate::vm::old_branch;

impl Files {
    /// The branch it is compared with, where that one is far behind the one it follows: what was merged since looks new.
    pub fn old_base(&self) -> Option<&Behind> {
        let Against::Branch(base) = &self.of.against else {
            return None;
        };
        let bases = self.bases.as_ref()?;
        // An older core counts the usual base alone.
        let known = bases.compared.iter().chain(&bases.behind);
        known
            .filter(|behind| behind.count >= old_branch::FAR)
            .find(|behind| behind.branch == *base)
    }
}
