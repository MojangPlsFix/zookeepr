//! Standard padded base64 (RFC 4648 §4) for binary payloads in JSON messages (`terminal.put_file`'s `data`).

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `bytes` as padded base64.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n + (u32::from(b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn value(c: u8) -> Option<u32> {
    let v = match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    };
    Some(u32::from(v))
}

/// The bytes of padded base64 `text`; `None` for anything else (a length that is not a multiple of 4, a character
/// outside the alphabet, padding before the end, non-zero bits under the padding).
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let text = text.as_bytes();
    if !text.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let groups = text.len() / 4;
    for (g, group) in text.chunks(4).enumerate() {
        let pad = group.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && g + 1 != groups) {
            return None;
        }
        let mut n = 0u32;
        for (i, &c) in group[..4 - pad].iter().enumerate() {
            n |= value(c)? << (18 - 6 * i);
        }
        let keep = 3 - pad;
        // The bits under the padding must be zero, so every byte string has exactly one encoding.
        if n & ((1 << (8 * pad)) - 1) != 0 {
            return None;
        }
        out.extend_from_slice(&n.to_be_bytes()[1..=keep]);
    }
    Some(out)
}

/// The value of each character, and [`NONE`] for those outside the alphabet.
const VALUES: [u8; 256] = {
    let mut values = [NONE; 256];
    let mut i = 0;
    while i < ALPHABET.len() {
        values[ALPHABET[i] as usize] = i as u8;
        i += 1;
    }
    values
};
const NONE: u8 = 0xff;

/// Two parts of a byte that share no bit.
fn joined(high: u8, low: u8) -> u8 {
    high | low
}

/// Appends what `text` stands for to `out`, as programs write it: padding may be missing, and the bits under it may be
/// anything. False, with some of it appended, for what is no base64.
pub fn decode_onto(text: &[u8], out: &mut Vec<u8>) -> bool {
    let pad = text.iter().rev().take(2).take_while(|&&c| c == b'=').count();
    let (groups, rest) = text[..text.len() - pad].as_chunks::<4>();
    out.reserve(text.len());
    let mut seen = 0;
    for group in groups {
        let [a, b, c, d] = group.map(|c| VALUES[usize::from(c)]);
        seen |= a | b | c | d;
        out.extend_from_slice(&[joined(a << 2, b >> 4), joined(b << 4, c >> 2), joined(c << 6, d)]);
    }
    match rest.iter().map(|&c| VALUES[usize::from(c)]).collect::<Vec<_>>()[..] {
        [] => {}
        [a, b] => {
            seen |= a | b;
            out.push(joined(a << 2, b >> 4));
        }
        [a, b, c] => {
            seen |= a | b | c;
            out.extend_from_slice(&[joined(a << 2, b >> 4), joined(b << 4, c >> 2)]);
        }
        _ => return false,
    }
    // A value has six bits; only NONE has the seventh.
    seen & 0x40 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_programs_write_reads_with_and_without_padding() {
        let loose = |text: &str| {
            let mut out = b"-".to_vec();
            decode_onto(text.as_bytes(), &mut out).then_some(out)
        };
        let all: Vec<u8> = (0..=255).collect();
        for len in [0, 1, 2, 3, 4, 254, 255, 256] {
            let coded = encode(&all[..len]);
            let want = [b"-", &all[..len]].concat();
            assert_eq!(loose(&coded).as_ref(), Some(&want), "{len}");
            assert_eq!(loose(coded.trim_end_matches('=')).as_ref(), Some(&want), "{len} bare");
        }
        assert_eq!(loose("Zh==").as_deref(), Some(&b"-f"[..]), "bits under the padding");
        assert_eq!(loose("TWE").as_deref(), Some(&b"-Ma"[..]));
        // Two that are none do not make up for each other.
        for bad in ["!!AA", "A!!A", "AA!!", "!!", "!!A", "A!!", "!AA", "A!A", "AA!"] {
            assert_eq!(loose(bad), None, "{bad:?}");
        }
        for bad in [
            "Z", "Zm9vZ", "Zm 9", "Zm9!", "!m9v", "Zm=v", "Z===", "Z!==", "Zm!=", "\u{e9}Zm",
        ] {
            assert_eq!(loose(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn rfc4648_vectors_round_trip() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(encode(plain.as_bytes()), coded, "{plain:?}");
            assert_eq!(decode(coded).as_deref(), Some(plain.as_bytes()), "{coded:?}");
        }
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(decode(&encode(&all)), Some(all));
        assert_eq!(encode(&[0xfb, 0xff, 0xfe]), "+//+");
        assert_eq!(decode("+//+"), Some(vec![0xfb, 0xff, 0xfe]));
    }

    #[test]
    fn malformed_text_is_refused() {
        for bad in [
            "Zg", "Zg=", "Z===", "Zg==Zg==", "Zh==", "Zm9=", "Zm9v!A==", "Zm 9", "====", "Zm=v",
        ] {
            assert_eq!(decode(bad), None, "{bad:?}");
        }
    }
}
