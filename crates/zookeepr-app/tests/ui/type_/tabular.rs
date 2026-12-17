//! AC-TYPE-05 (M3.U1, M3.U2): the Agents and Attention times are set in tabular numerals, so their right edges
//! line up whatever digits they show.

use crate::harness::{Scenario, case};

/// `2m`, `38m`, `5d`: digits, then one unit letter (`vm::new_worktree::age`).
fn is_age(text: &str) -> bool {
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && text[digits..].len() == 1 && text[digits..].chars().all(|c| "mhdwy".contains(c))
}

#[test]
fn ac_type_05_times_are_tabular_and_share_one_right_edge() {
    case(
        "ac_type_05_times_are_tabular_and_share_one_right_edge",
        Some("AC-TYPE-05"),
        "c3-main",
        "layout",
        || {
            let shot = Scenario::new("c3-main").render();
            let tol = shot.layout_tolerance();
            let mut edges = Vec::new();
            for (panel, times) in [
                ("panel.agents", "panel.agents.row.time:"),
                ("panel.attention", "panel.attention.row.time:"),
            ] {
                let labels = shot.ids_matching(times);
                assert!(labels.len() >= 2, "{panel}: {} time labels", labels.len());
                for label in labels {
                    shot.assert_inside(&label.id, panel);
                    edges.push((label.id.clone(), label.bounds.right()));
                }
            }
            let (first, x) = &edges[0];
            for (id, right) in &edges {
                assert!((right - x).abs() <= tol, "{id} ends at {right}, {first} at {x}");
            }
            // The labels' font has `tnum`.
            let ages: Vec<_> = shot.text().text_runs().filter(|run| is_age(&run.text)).collect();
            assert!(!ages.is_empty(), "no time label in {:?}", shot.text().strings());
            for run in ages {
                assert!(run.tabular, "{:?} is set in proportional numerals", run.text);
            }
        },
    );
}
