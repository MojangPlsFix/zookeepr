//! The statusline reporter's decisions (M4.Q10, D44, D48): `zookeepr usage report-claude [--chain <b64>]` reads
//! Claude's statusline JSON, forwards its `rate_limits` to the daemon and prints the chained user statusline.
//! Pure: what to send and when; `reporter_sys` does the IO.

use std::time::Duration;

use serde_json::Value;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::usage::{RateWindow, Statusline};

use super::b64;

/// The most stdin that is looked at; a larger input is passed to the chain but never sent.
pub const MAX_STDIN: usize = 1 << 20;
/// At most one post per terminal this often.
pub const THROTTLE: Duration = Duration::from_secs(15);
/// How long the post may take; the daemon being slow never delays the statusline further.
pub const TIMEOUT: Duration = Duration::from_millis(200);

const NEEDLE: &[u8] = b"\"rate_limits\"";

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn window(rate_limits: &Value, key: &str) -> Option<RateWindow> {
    rate_limits
        .get(key)
        .and_then(|w| serde_json::from_value(w.clone()).ok())
}

/// The post of statusline input `input` for terminal `terminal`; `None` when nothing is to be sent: input over
/// [`MAX_STDIN`], no `"rate_limits"` text, not a JSON object, no usable window, or an id that is no terminal id.
pub fn post(input: &[u8], terminal: Option<&str>, config_dir: Option<&str>) -> Option<Statusline> {
    if input.len() > MAX_STDIN || !contains(input, NEEDLE) {
        return None;
    }
    let terminal = TerminalId::try_from(terminal?.to_owned()).ok()?;
    let value: Value = serde_json::from_slice(input).ok()?;
    let limits = value.get("rate_limits")?;
    let (five_hour, seven_day) = (window(limits, "five_hour"), window(limits, "seven_day"));
    if five_hour.is_none() && seven_day.is_none() {
        return None;
    }
    Some(Statusline {
        terminal,
        config_dir: config_dir.filter(|d| !d.is_empty()).map(str::to_owned),
        five_hour,
        seven_day,
    })
}

/// Whether a stamp `age` old, if there is one, still holds this terminal's next post back.
pub fn throttled(age: Option<Duration>) -> bool {
    age.is_some_and(|age| age < THROTTLE)
}

/// The chained command of the arguments after `report-claude`: `--chain <base64>`, when it decodes to text.
pub fn chain(args: &[String]) -> Option<String> {
    let at = args.iter().position(|a| a == "--chain")?;
    let bytes = b64::decode(args.get(at + 1)?)?;
    String::from_utf8(bytes).ok().filter(|c| !c.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const T: &str = "t_9f2c1a00";

    fn input(limits: &str) -> Vec<u8> {
        format!(r#"{{"model":{{"id":"x"}},"rate_limits":{limits}}}"#).into_bytes()
    }

    #[test]
    fn forwards_both_windows() {
        let body = input(
            r#"{"five_hour":{"used_percentage":23.5,"resets_at":1738425600},"seven_day":{"used_percentage":41.2}}"#,
        );
        let got = post(&body, Some(T), Some("/home/u/.claude")).unwrap();
        assert_eq!(got.terminal.as_str(), T);
        assert_eq!(got.config_dir.as_deref(), Some("/home/u/.claude"));
        assert_eq!(
            got.five_hour,
            Some(RateWindow {
                used_percentage: 23.5,
                resets_at: Some(1_738_425_600.0)
            })
        );
        assert_eq!(
            got.seven_day.map(|w| (w.used_percentage, w.resets_at)),
            Some((41.2, None))
        );
    }

    #[test]
    fn one_window_is_enough_and_empty_config_dir_is_none() {
        let body = input(r#"{"seven_day":{"used_percentage":1}}"#);
        let got = post(&body, Some(T), Some("")).unwrap();
        assert_eq!((got.five_hour, got.config_dir), (None, None));
        assert!(got.seven_day.is_some());
    }

    #[test]
    fn nothing_to_send() {
        let ok = input(r#"{"five_hour":{"used_percentage":1}}"#);
        assert!(post(&ok, Some(T), None).is_some());
        assert!(post(b"", Some(T), None).is_none());
        assert!(post(b"not json rate_limits", Some(T), None).is_none());
        assert!(post(br#"{"model":1}"#, Some(T), None).is_none());
        assert!(post(br#"{"rate_limit":{"five_hour":{"used_percentage":1}}}"#, Some(T), None).is_none());
        assert!(post(&input("{}"), Some(T), None).is_none());
        // The prefilter looks at the bytes, not the parsed keys: an escaped key is not seen.
        let escaped = br#"{"\u0072ate_limits":{"five_hour":{"used_percentage":1}}}"#;
        assert!(post(escaped, Some(T), None).is_none());
        assert!(post(&input(r#"{"five_hour":{"used_percentage":"x"}}"#), Some(T), None).is_none());
        assert!(post(&input("null"), Some(T), None).is_none());
        assert!(post(b"[\"rate_limits\"]", Some(T), None).is_none());
        for terminal in [None, Some(""), Some("x_1"), Some("t_")] {
            assert!(post(&ok, terminal, None).is_none(), "{terminal:?}");
        }
    }

    #[test]
    fn size_cap_is_one_mebibyte_inclusive() {
        let head = br#"{"rate_limits":{"five_hour":{"used_percentage":1}},"pad":""#;
        let tail = b"\"}";
        let build = |total: usize| {
            let mut v = head.to_vec();
            v.resize(total - tail.len(), b'a');
            v.extend_from_slice(tail);
            v
        };
        assert!(post(&build(MAX_STDIN), Some(T), None).is_some());
        assert!(post(&build(MAX_STDIN + 1), Some(T), None).is_none());
    }

    #[test]
    fn throttle_is_fifteen_seconds() {
        assert!(!throttled(None));
        assert!(throttled(Some(Duration::ZERO)));
        assert!(throttled(Some(Duration::from_millis(14_999))));
        assert!(!throttled(Some(Duration::from_secs(15))));
        assert!(!throttled(Some(Duration::from_secs(60))));
    }

    #[test]
    fn chain_argument() {
        let args = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let coded = b64::encode("echo \"ü $HOME\"\n".as_bytes());
        assert_eq!(
            chain(&args(&["--chain", &coded])).as_deref(),
            Some("echo \"ü $HOME\"\n")
        );
        assert_eq!(
            chain(&args(&["x", "--chain", &coded, "y"])).as_deref(),
            Some("echo \"ü $HOME\"\n")
        );
        assert_eq!(chain(&args(&[])), None);
        assert_eq!(chain(&args(&["--chain"])), None);
        assert_eq!(chain(&args(&["--chain", "!!"])), None);
        assert_eq!(chain(&args(&["--chain", &b64::encode(b"  ")])), None);
        assert_eq!(chain(&args(&["--chain", &b64::encode(&[0xff, 0xfe])])), None);
    }
}
