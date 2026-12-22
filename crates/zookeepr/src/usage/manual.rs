//! The manual reload decision (M4.Q3; PLAN §Scheduler and triggers, D50). Pure: for each requested provider,
//! fetch it, join the fetch already running, report why it is throttled, or report it disabled. A manual reload
//! bypasses the visible/focused watch, never the provider switch, the 30 s minimum or a `Retry-After`.

use zookeepr_proto::msg::UsageSwitches;
use zookeepr_proto::usage::{Provider, ThrottleReason, Throttled};

/// Minimum time between two manual sends to one provider.
pub const MIN_GAP_MS: i64 = 30_000;

/// Whether `usage.<p>.enabled` is on.
pub fn enabled(switches: &UsageSwitches, provider: Provider) -> bool {
    match provider {
        Provider::Claude => switches.claude.enabled,
        Provider::Codex => switches.codex.enabled,
        Provider::Copilot => switches.copilot.enabled,
        Provider::Unknown => false,
    }
}

/// What the plan knows about one provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    pub provider: Provider,
    pub enabled: bool,
    pub in_flight: bool,
    /// Unix ms of the last manual send.
    pub last_manual_ms: Option<i64>,
    /// Unix ms before which nothing may be sent (`Retry-After`, backoff the provider asked for).
    pub retry_at_ms: Option<i64>,
}

/// The outcome of a manual reload request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub fetch: Vec<Provider>,
    /// Already being fetched: the request waits for that result instead of sending another.
    pub join: Vec<Provider>,
    pub throttled: Vec<Throttled>,
    pub disabled: Vec<Provider>,
}

/// Plans a reload of `facts` at `now_ms`. Order: switch, in-flight, `Retry-After`, then the 30 s gap.
pub fn plan(facts: &[Facts], now_ms: i64) -> Plan {
    let mut plan = Plan::default();
    for f in facts {
        let provider = f.provider;
        if !f.enabled {
            plan.disabled.push(provider);
        } else if f.in_flight {
            plan.join.push(provider);
        } else if let Some(until_ms) = f.retry_at_ms.filter(|at| *at > now_ms) {
            plan.throttled.push(Throttled {
                provider,
                until_ms,
                reason: ThrottleReason::RetryAfter,
            });
        } else if let Some(until_ms) = f
            .last_manual_ms
            .map(|at| at.saturating_add(MIN_GAP_MS))
            .filter(|until| *until > now_ms)
        {
            plan.throttled.push(Throttled {
                provider,
                until_ms,
                reason: ThrottleReason::MinInterval,
            });
        } else {
            plan.fetch.push(provider);
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000;

    fn facts(provider: Provider) -> Facts {
        Facts {
            provider,
            enabled: true,
            in_flight: false,
            last_manual_ms: None,
            retry_at_ms: None,
        }
    }

    #[test]
    fn switches_map_to_their_provider() {
        let mut s = UsageSwitches::default();
        assert!(Provider::ALL.iter().all(|p| enabled(&s, *p)));
        s.claude.enabled = false;
        assert_eq!(Provider::ALL.map(|p| enabled(&s, p)), [false, true, true]);
        s.claude.enabled = true;
        s.codex.enabled = false;
        assert_eq!(Provider::ALL.map(|p| enabled(&s, p)), [true, false, true]);
        s.codex.enabled = true;
        s.copilot.enabled = false;
        assert_eq!(Provider::ALL.map(|p| enabled(&s, p)), [true, true, false]);
    }

    #[test]
    fn plain_request_fetches() {
        let p = plan(&[facts(Provider::Claude), facts(Provider::Codex)], NOW);
        assert_eq!(
            p,
            Plan {
                fetch: vec![Provider::Claude, Provider::Codex],
                ..Plan::default()
            }
        );
    }

    #[test]
    fn disabled_beats_everything() {
        let f = Facts {
            enabled: false,
            in_flight: true,
            retry_at_ms: Some(NOW + 5),
            last_manual_ms: Some(NOW),
            ..facts(Provider::Codex)
        };
        let p = plan(&[f], NOW);
        assert_eq!(
            p,
            Plan {
                disabled: vec![Provider::Codex],
                ..Plan::default()
            }
        );
    }

    #[test]
    fn in_flight_joins_even_inside_the_gap() {
        let f = Facts {
            in_flight: true,
            last_manual_ms: Some(NOW - 1),
            ..facts(Provider::Claude)
        };
        assert_eq!(plan(&[f], NOW).join, [Provider::Claude]);
    }

    #[test]
    fn retry_after_wins_over_the_gap_and_ends_exactly_at_its_time() {
        let f = Facts {
            retry_at_ms: Some(NOW + 120_000),
            last_manual_ms: Some(NOW - 1),
            ..facts(Provider::Claude)
        };
        let t = plan(&[f], NOW).throttled;
        assert_eq!(
            t,
            [Throttled {
                provider: Provider::Claude,
                until_ms: NOW + 120_000,
                reason: ThrottleReason::RetryAfter
            }]
        );
        assert_eq!(plan(&[f], NOW + 120_000).fetch, [Provider::Claude]);
    }

    #[test]
    fn gap_is_thirty_seconds_from_the_last_send() {
        let f = Facts {
            last_manual_ms: Some(NOW - MIN_GAP_MS + 1),
            ..facts(Provider::Copilot)
        };
        let p = plan(&[f], NOW);
        assert_eq!(
            p.throttled,
            [Throttled {
                provider: Provider::Copilot,
                until_ms: NOW + 1,
                reason: ThrottleReason::MinInterval
            }]
        );
        let f = Facts {
            last_manual_ms: Some(NOW - MIN_GAP_MS),
            ..facts(Provider::Copilot)
        };
        assert_eq!(plan(&[f], NOW).fetch, [Provider::Copilot]);
    }
}
