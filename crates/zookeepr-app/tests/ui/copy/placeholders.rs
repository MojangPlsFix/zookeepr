//! COPY placeholders are the copy strings (AC-COPY-08).

use super::*;

#[test]
fn ac_copy_08_placeholders_are_the_copy_strings() {
    case(
        "ac_copy_08_placeholders_are_the_copy_strings",
        Some("AC-COPY-08"),
        "c3-main",
        "text",
        || {
            let max = Spec::get().raw["limits"]["placeholder_max_chars"]
                .as_integer()
                .expect("limits.placeholder_max_chars") as usize;
            // The branch field's placeholder shows before anything is typed: f3-new-worktree up to its first step.
            let mut empty = Scenario::new("f3-new-worktree");
            empty.fixture.step.truncate(1);
            let cases = [
                (Scenario::new("c3-main").render(), copy("search_placeholder")),
                (
                    Scenario::new("s-filter-focus-empty").render(),
                    copy("panel_filter_placeholder"),
                ),
                (empty.step("query empty", |_| {}).render(), copy("branch_placeholder")),
            ];
            for (shot, placeholder) in &cases {
                assert!(
                    placeholder.chars().count() <= max,
                    "{placeholder:?} is longer than {max} characters"
                );
                let flow = shot.text().flow();
                assert!(
                    flow.contains(placeholder),
                    "{}: {placeholder:?} not painted in {flow:?}",
                    shot.scenario
                );
                // No chord in any field: the scenarios paint no key legend at all.
                let chords: Vec<&String> = flow.iter().filter(|l| l.split_whitespace().any(chord)).collect();
                assert!(chords.is_empty(), "{}: chords {chords:?}", shot.scenario);
            }
            let f3 = Scenario::new("f3-new-worktree").render();
            assert!(
                !f3.text().has(&copy("branch_placeholder")),
                "the placeholder stays once a branch name is typed"
            );
        },
    );
}
