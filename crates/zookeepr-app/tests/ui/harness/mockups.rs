//! The scenario set of the generic criteria ("all mockup scenarios except `f3-tray-toast`", ACCEPTANCE
//! §Scenarios **Availability**): every mockup scenario whose `Avail.` the milestone in progress has reached.

use super::{repo_root, scenario::Fixture};

/// `M<n>` → n; `—` and anything else → `None`.
pub fn milestone(text: &str) -> Option<u32> {
    text.trim().strip_prefix('M')?.parse().ok()
}

/// The milestone in progress, as `ci/coverage_common.py` computes it: the highest one with a ticked
/// `- [x] **M<n>.…**` task in `docs/ROADMAP.md`.
pub fn reached() -> u32 {
    let path = repo_root().join("docs/ROADMAP.md");
    let roadmap = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    roadmap
        .lines()
        .filter_map(|line| line.strip_prefix("- [x] **M"))
        .filter_map(|rest| rest.split('.').next()?.parse().ok())
        .max()
        .unwrap_or(0)
}

/// Whether `id` names a mockup scenario (ACCEPTANCE §Mockup scenarios: `c3-*`, `f3-*`, `s4-*`).
pub fn is_mockup(id: &str) -> bool {
    ["c3-", "f3-", "s4-"].iter().any(|p| id.starts_with(p))
}

/// The mockup scenarios with a fixture, available at the milestone in progress, except `f3-tray-toast` (drawn
/// by the OS), sorted by id.
pub fn mockup_scenarios() -> Vec<String> {
    let now = reached();
    Fixture::all()
        .into_iter()
        .filter(|f| is_mockup(&f.id) && f.id != "f3-tray-toast")
        .filter(|f| milestone(&f.available).is_some_and(|m| m <= now))
        .map(|f| f.id)
        .collect()
}

/// Fails unless `covered` (the per-scenario tests of a generic criterion) lists exactly [`mockup_scenarios`]: a
/// mockup fixture added later needs its own test.
pub fn assert_covers_every_mockup(ac: &str, covered: &[&str]) {
    let mut covered: Vec<String> = covered.iter().map(|s| s.to_string()).collect();
    covered.sort();
    assert_eq!(
        covered,
        mockup_scenarios(),
        "{ac} runs on every available mockup scenario: add a test per new fixture"
    );
}
