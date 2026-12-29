//! From the bytes of a client message to the message.

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::msg::{BadMessage, ClientMsg, decode_client_msg};

/// Deepest JSON nesting a client message may have. Decoding recurses per level, and client threads run on
/// 128 KiB stacks (PLAN §Threading model); protocol messages nest only a few levels.
pub const MAX_JSON_DEPTH: usize = 32;

/// Whether `json` nests at most `max` arrays/objects deep. A linear scan that skips string contents (`"` and
/// `\` never occur inside a multi-byte UTF-8 sequence); malformed input is left to the decoder.
pub fn within_depth(json: &[u8], max: usize) -> bool {
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    for &byte in json {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                if depth > max {
                    return false;
                }
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    true
}

/// Decodes a client `MSG` payload, refusing nesting deeper than [`MAX_JSON_DEPTH`] before any recursion.
pub fn decode(payload: &[u8]) -> Result<ClientMsg, BadMessage> {
    if !within_depth(payload, MAX_JSON_DEPTH) {
        return Err(BadMessage {
            id: None,
            error: ErrorBody::bad_request(format!("message nests deeper than {MAX_JSON_DEPTH} levels")),
        });
    }
    decode_client_msg(payload)
}
