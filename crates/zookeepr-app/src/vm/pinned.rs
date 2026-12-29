//! What the user pinned (AC-PANEL-59): a section of its own on top of the panel, one row for each agent or plain terminal of any
//! environment. The order is the user's, by dragging or the keyboard, and the app's (`ui.json` `pinned_order`), as the pins
//! of several cores stand in one list; what he never moved comes after it, as the environments list it.

use crate::vm::agents::Session;

/// The name of `session` in the order.
fn key(session: &Session) -> String {
    format!("{}/{}", session.env, session.tab)
}

/// The pinned ones of `sessions` as they stand.
pub fn pinned<'a>(sessions: &'a [Session], order: &[String]) -> Vec<&'a Session> {
    let mut rows: Vec<(usize, &Session)> = sessions
        .iter()
        .filter(|s| s.pinned)
        .map(|s| {
            let of = key(s);
            let at = order.iter().position(|row| *row == of);
            (at.unwrap_or(order.len()), s)
        })
        .collect();
    rows.sort_by_key(|(at, _)| *at);
    rows.into_iter().map(|(_, s)| s).collect()
}

/// Where row `at` of `count` lands when it is let go at `y`, counted in rows from the top of the first: the row it lands
/// above, and its place then. `None` where it stays.
pub fn landing(count: usize, at: usize, y: f32) -> Option<(usize, usize)> {
    let above = (0..count).filter(|row| *row as f32 + 0.5 < y).count();
    let to = if above > at { above - 1 } else { above };
    (to != at).then_some((above, to))
}

/// The order once row `at` of `rows` stands at `to`; `None` when there is no such place.
pub fn moved(rows: &[&Session], at: usize, to: usize) -> Option<Vec<String>> {
    if at == to || at >= rows.len() || to >= rows.len() {
        return None;
    }
    let mut order: Vec<String> = rows.iter().map(|s| key(s)).collect();
    let row = order.remove(at);
    order.insert(to, row);
    Some(order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::agents::{EnvLists, sessions, tests::tab};

    const UB: &str = "wsl:Ubuntu";

    fn listed(pins: &[&str]) -> Vec<Session> {
        let mut terminals = ["t_1", "t_2", "t_3", "t_4"].map(|id| tab(UB, id, "/src/zookeepr", id, None, None));
        for t in &mut terminals {
            t.pinned = pins.contains(&t.id.as_str());
        }
        sessions(&[EnvLists {
            id: UB,
            label: "WSL · Ubuntu",
            stale: false,
            known_ms: 0,
            projects: &[],
            worktrees: &[],
            terminals: &terminals,
        }])
    }

    fn tabs(rows: &[&Session]) -> Vec<String> {
        rows.iter().map(|s| s.tab.clone()).collect()
    }

    #[test]
    fn pins_stand_as_the_user_put_them_and_new_ones_after() {
        let all = listed(&["t_1", "t_2", "t_4"]);
        let rows = pinned(&all, &[]);
        assert_eq!(tabs(&rows), ["t_1", "t_2", "t_4"]);
        let order = moved(&rows, 2, 0).expect("a place");
        assert_eq!(tabs(&pinned(&all, &order)), ["t_4", "t_1", "t_2"]);
        // One more, and one that went.
        let later = listed(&["t_2", "t_3", "t_4"]);
        assert_eq!(tabs(&pinned(&later, &order)), ["t_4", "t_2", "t_3"]);
        let other = [format!("native/{}", "t_2")];
        assert_eq!(
            tabs(&pinned(&all, &other)),
            ["t_1", "t_2", "t_4"],
            "another environment's"
        );
        assert_eq!(moved(&rows, 0, 0), None);
        assert_eq!(moved(&rows, 0, 3), None);
        assert_eq!(moved(&rows, 3, 0), None);
    }

    #[test]
    fn a_dragged_pin_lands_by_the_half_it_is_over() {
        let at = |y| landing(3, 1, y);
        assert_eq!(at(0.4), Some((0, 0)));
        assert_eq!(at(0.6), None);
        assert_eq!(at(2.4), None);
        assert_eq!(at(2.6), Some((3, 2)));
        assert_eq!(at(-9.0), Some((0, 0)));
        assert_eq!(at(9.0), Some((3, 2)));
        assert_eq!(landing(1, 0, 5.0), None);
    }
}
