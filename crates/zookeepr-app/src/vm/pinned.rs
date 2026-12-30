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

/// The order once row `at` of the pinned ones stands at `to`; `None` when there is no such place. `order` is the one before:
/// the pins of an environment nothing is listed of, as a hidden one, keep their places in it.
pub fn moved(sessions: &[Session], order: &[String], at: usize, to: usize) -> Option<Vec<String>> {
    let mut rows: Vec<String> = pinned(sessions, order).into_iter().map(key).collect();
    if at == to || at >= rows.len() || to >= rows.len() {
        return None;
    }
    let away = |row: &&String| {
        let of = |s: &Session| {
            row.strip_prefix(s.env.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        };
        !sessions.iter().any(of)
    };
    let kept = order.iter().filter(|row| rows.contains(row) || away(row));
    let mut all: Vec<String> = kept.cloned().collect();
    all.extend(rows.iter().filter(|row| !order.contains(row)).cloned());
    let row = rows.remove(at);
    all.retain(|other| *other != row);
    // Behind the row above it, or before the first.
    let place = |row: &String| all.iter().position(|other| other == row);
    let place = match to.checked_sub(1) {
        Some(above) => place(&rows[above])? + 1,
        None => place(&rows[0])?,
    };
    all.insert(place, row);
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::agents::{EnvLists, sessions, tests::tab};

    const UB: &str = "wsl:Ubuntu";

    fn listed(pins: &[&str]) -> Vec<Session> {
        listed_in(UB, pins)
    }

    fn listed_in(env: &str, pins: &[&str]) -> Vec<Session> {
        let mut terminals = ["t_1", "t_2", "t_3", "t_4"].map(|id| tab(env, id, "/src/zookeepr", id, None, None));
        for t in &mut terminals {
            t.pinned = pins.contains(&t.id.as_str());
        }
        sessions(&[EnvLists {
            id: env,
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
        let order = moved(&all, &[], 2, 0).expect("a place");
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
        assert_eq!(moved(&all, &[], 0, 0), None);
        assert_eq!(moved(&all, &[], 0, 3), None);
        assert_eq!(moved(&all, &[], 3, 0), None);
    }

    #[test]
    fn the_pins_of_a_hidden_environment_keep_their_places() {
        const ARCH: &str = "wsl:Arch";
        let (here, there) = (listed(&["t_1", "t_2", "t_3"]), listed_in(ARCH, &["t_1", "t_4"]));
        let both = [here.clone(), there].concat();
        let key = |env: &str, tab: &str| format!("{env}/{tab}");
        let order = [
            key(UB, "t_1"),
            key(ARCH, "t_1"),
            key(UB, "t_2"),
            key(ARCH, "t_4"),
            key(UB, "t_3"),
        ];
        let shown = |order: &[String]| -> Vec<String> {
            let rows = pinned(&both, order);
            rows.iter().map(|s| s.env[4..5].to_owned() + &s.tab[2..]).collect()
        };
        assert_eq!(shown(&order), ["U1", "A1", "U2", "A4", "U3"]);
        // Arch is hidden while its neighbours move.
        let up = moved(&here, &order, 2, 0).expect("a place");
        assert_eq!(shown(&up), ["U3", "U1", "A1", "U2", "A4"]);
        let down = moved(&here, &order, 0, 1).expect("a place");
        assert_eq!(shown(&down), ["A1", "U2", "U1", "A4", "U3"]);
        // Of one that is listed only what is pinned is kept.
        let fewer = listed(&["t_1", "t_3"]);
        let kept = moved(&fewer, &order, 1, 0).expect("a place");
        assert!(!kept.contains(&key(UB, "t_2")) && kept.contains(&key(ARCH, "t_4")));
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
