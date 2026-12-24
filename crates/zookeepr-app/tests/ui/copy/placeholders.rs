//! COPY placeholders are the copy strings (AC-COPY-08). One test per scenario, each within `limits.max_test_ms`.

use super::*;

/// The shot of `render` paints `placeholder`, which is short, and no chord in any field: the scenarios paint no key
/// legend at all.
fn painted(name: &str, scenario: &str, placeholder: &str, render: impl FnOnce() -> std::sync::Arc<Shot>) {
    case(name, Some("AC-COPY-08"), scenario, "text", || {
        let max = Spec::get().raw["limits"]["placeholder_max_chars"]
            .as_integer()
            .expect("limits.placeholder_max_chars") as usize;
        let placeholder = copy(placeholder);
        assert!(
            placeholder.chars().count() <= max,
            "{placeholder:?} is longer than {max} characters"
        );
        let flow = render().text().flow();
        assert!(
            flow.contains(&placeholder),
            "{scenario}: {placeholder:?} not painted in {flow:?}"
        );
        let chords: Vec<&String> = flow.iter().filter(|l| l.split_whitespace().any(chord)).collect();
        assert!(chords.is_empty(), "{scenario}: chords {chords:?}");
    });
}

#[test]
fn ac_copy_08_the_search_placeholder_is_its_copy_string() {
    painted(
        "ac_copy_08_the_search_placeholder_is_its_copy_string",
        "c3-main",
        "search_placeholder",
        || Scenario::new("c3-main").render(),
    );
}

#[test]
fn ac_copy_08_the_filter_placeholder_is_its_copy_string() {
    painted(
        "ac_copy_08_the_filter_placeholder_is_its_copy_string",
        "s-filter-focus-empty",
        "panel_filter_placeholder",
        || Scenario::new("s-filter-focus-empty").render(),
    );
}

/// The branch field's placeholder shows before anything is typed: `f3-new-worktree` up to its first step.
#[test]
fn ac_copy_08_the_branch_placeholder_is_its_copy_string() {
    painted(
        "ac_copy_08_the_branch_placeholder_is_its_copy_string",
        "f3-new-worktree",
        "branch_placeholder",
        || {
            let mut empty = Scenario::new("f3-new-worktree");
            empty.fixture.step.truncate(1);
            empty.step("query empty", |_| {}).render()
        },
    );
}

#[test]
fn ac_copy_08_a_typed_branch_name_replaces_the_placeholder() {
    case(
        "ac_copy_08_a_typed_branch_name_replaces_the_placeholder",
        Some("AC-COPY-08"),
        "f3-new-worktree",
        "text",
        || {
            let shot = Scenario::new("f3-new-worktree").render();
            assert!(!shot.text().has(&copy("branch_placeholder")));
        },
    );
}
