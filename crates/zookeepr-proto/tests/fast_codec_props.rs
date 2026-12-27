//! INT-01 codec properties (testing/E2E.md §4.1): round trips, arbitrary chunking, arbitrary bytes,
//! kind/stream rules, arbitrary JSON on stream 0 and exact-match negotiation.

use std::collections::BTreeSet;
use std::path::Path;

use proptest::prelude::*;
use serde_json::{Map, Value, json};
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::frame::{Decoder, Frame, FrameError, HEADER_LEN, Header, Kind, MAX_PAYLOAD, Origin};
use zookeepr_proto::handshake::{ConnState, Hello, HelloDecision, RefusedCode, Role, decide_hello};
use zookeepr_proto::mgmt::{CoreRestartResult, CoreStopResult, is_management};
use zookeepr_proto::msg::{ClientMsg, Request, decode_client_msg};

fn origin() -> impl Strategy<Value = Origin> {
    prop_oneof![Just(Origin::Client), Just(Origin::Daemon)]
}

/// Mostly tiny payloads, so headers are a large part of a stream; now and then a full 64 KiB chunk or any length up
/// to it.
fn payload() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        18 => proptest::collection::vec(any::<u8>(), 0..=64),
        1 => Just(vec![0xA5; 65_536]),
        1 => proptest::collection::vec(any::<u8>(), 0..=65_536),
    ]
}

/// A valid frame for `origin`: an allowed kind, the stream rule and the fixed payload length.
fn valid_frame(origin: Origin, payload: impl Strategy<Value = Vec<u8>>) -> impl Strategy<Value = Frame> {
    let kinds: Vec<Kind> = Kind::ALL.into_iter().filter(|k| k.sent_by(origin)).collect();
    (proptest::sample::select(kinds), 1..=u32::MAX, payload).prop_map(|(kind, stream, mut payload)| {
        if let Some(len) = kind.fixed_len() {
            payload.resize(len, 0);
        }
        let stream = if kind == Kind::Msg { 0 } else { stream };
        Frame::new(stream, kind, payload).expect("under the cap")
    })
}

fn frames_for(origin: Origin, max: usize) -> impl Strategy<Value = Vec<Frame>> {
    proptest::collection::vec(valid_frame(origin, payload()), 0..max)
}

/// Bytes close to a frame stream: mostly valid frames, some headers with any stream and a kind or length off the
/// rules, and a tail that may end inside a frame.
fn near_stream(origin: Origin) -> impl Strategy<Value = Vec<u8>> {
    let near = (
        prop_oneof![Just(0u32), Just(1u32), any::<u32>()],
        0u8..=10,
        0u32..16,
        proptest::collection::vec(any::<u8>(), 0..16),
    )
        .prop_map(|(stream, kind, len, payload)| {
            let mut bytes = stream.to_le_bytes().to_vec();
            bytes.push(kind);
            bytes.extend(len.to_le_bytes());
            bytes.extend(payload);
            bytes
        });
    let piece = prop_oneof![
        4 => valid_frame(origin, proptest::collection::vec(any::<u8>(), 0..16)).prop_map(|f| f.to_bytes()),
        1 => near,
    ];
    (
        proptest::collection::vec(piece, 0..8),
        proptest::collection::vec(any::<u8>(), 0..2 * HEADER_LEN),
    )
        .prop_map(|(pieces, tail)| [pieces.concat(), tail].concat())
}

fn decode(origin: Origin, chunks: &[&[u8]]) -> Result<Vec<Frame>, FrameError> {
    let mut dec = Decoder::new(origin);
    let mut out = Vec::new();
    for chunk in chunks {
        dec.feed(chunk);
        while let Some(frame) = dec.next_frame()? {
            out.push(frame);
        }
    }
    dec.finish()?;
    Ok(out)
}

/// The rules of PLAN §Frames, restated independently of the codec.
fn header_ok(stream: u32, kind: u8, len: u32, origin: Origin) -> bool {
    let client_only = matches!(kind, 2 | 4 | 5 | 9);
    let daemon_only = matches!(kind, 6..=8);
    let fixed = match kind {
        2 => Some(4),
        4 | 8 => Some(8),
        5 => Some(1),
        _ => None,
    };
    kind <= 9
        && len as usize <= MAX_PAYLOAD
        && (kind == 0) == (stream == 0)
        && !(origin == Origin::Daemon && client_only)
        && !(origin == Origin::Client && daemon_only)
        && fixed.is_none_or(|n| n == len)
}

fn json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<u64>().prop_map(Value::from),
        "[a-z_.]{0,8}".prop_map(Value::from),
    ];
    leaf.prop_recursive(3, 24, 4, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            proptest::collection::btree_map("[a-z_]{0,6}", inner, 0..4)
                .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

proptest! {
    /// 1. encode → decode round-trips every valid frame, byte-identically.
    #[test]
    fn round_trip((origin, frames) in origin().prop_flat_map(|o| (Just(o), frames_for(o, 6)))) {
        let mut bytes = Vec::new();
        for frame in &frames {
            frame.encode_into(&mut bytes);
        }
        let decoded = decode(origin, &[&bytes]).expect("valid");
        prop_assert_eq!(&decoded, &frames);
        let reencoded: Vec<u8> = decoded.iter().flat_map(Frame::to_bytes).collect();
        prop_assert_eq!(reencoded, bytes);
    }

    /// 2. Any chunking of a valid stream, including splits inside a header, decodes identically.
    #[test]
    fn arbitrary_chunking(frames in frames_for(Origin::Daemon, 8), cuts in proptest::collection::vec(any::<prop::sample::Index>(), 0..12),
                          header_cuts in proptest::collection::vec((any::<prop::sample::Index>(), 1..HEADER_LEN), 1..6)) {
        let mut starts = Vec::new();
        let mut bytes = Vec::new();
        for frame in &frames {
            starts.push(bytes.len());
            frame.encode_into(&mut bytes);
        }
        let mut points: Vec<usize> = cuts.iter().map(|i| i.index(bytes.len() + 1)).collect();
        if !starts.is_empty() {
            points.extend(header_cuts.iter().map(|(frame, at)| starts[frame.index(starts.len())] + at));
        }
        points.sort_unstable();
        let mut chunks = Vec::new();
        let mut at = 0;
        for point in points {
            chunks.push(&bytes[at..point]);
            at = point;
        }
        chunks.push(&bytes[at..]);
        prop_assert_eq!(decode(Origin::Daemon, &chunks).expect("valid"), frames);
    }

    /// 3. Arbitrary bytes never panic; whatever decodes obeys the rules, and nothing is buffered beyond the input.
    #[test]
    fn arbitrary_bytes((origin, bytes) in origin().prop_flat_map(|o| (Just(o), near_stream(o))), step in 1usize..64) {
        let mut dec = Decoder::new(origin);
        let mut fed = 0;
        let mut consumed = 0;
        'outer: for chunk in bytes.chunks(step) {
            dec.feed(chunk);
            fed += chunk.len();
            loop {
                match dec.next_frame() {
                    Ok(Some(frame)) => {
                        prop_assert!(bytes[consumed..].starts_with(&frame.to_bytes()), "not the next frame of the input");
                        consumed += HEADER_LEN + frame.payload().len();
                        let header = Header { stream: frame.stream(), kind: frame.kind(), len: frame.payload().len() as u32 };
                        prop_assert!(header_ok(header.stream, header.kind.as_u8(), header.len, origin));
                    }
                    Ok(None) => break,
                    Err(_) => {
                        prop_assert!(fed - consumed >= HEADER_LEN, "an error needs a whole header");
                        break 'outer;
                    }
                }
            }
            prop_assert_eq!(dec.buffered(), fed - consumed);
        }
    }

    /// 4. A header parses exactly when it follows the kind/stream/direction/length rules.
    #[test]
    fn header_rules(origin in origin(), stream in prop_oneof![Just(0u32), 1..=u32::MAX], kind in any::<u8>(),
                    len in prop_oneof![0u32..16, Just(16_777_216), Just(16_777_217), any::<u32>()]) {
        let mut raw = [0u8; HEADER_LEN];
        raw[..4].copy_from_slice(&stream.to_le_bytes());
        raw[4] = kind;
        raw[5..].copy_from_slice(&len.to_le_bytes());
        let parsed = Header::parse(&raw, origin);
        prop_assert_eq!(parsed.is_ok(), header_ok(stream, kind, len, origin), "{:?}", parsed);
        if let Ok(header) = parsed {
            prop_assert_eq!(header.encode(), raw);
        }
    }

    /// 5. Arbitrary JSON on stream 0 is a hello, a request or a bad_request; unknown request fields are ignored.
    #[test]
    fn arbitrary_json(value in json_value(), id in any::<u64>(), method in "[a-z]{1,8}\\.[a-z]{1,8}", extra in proptest::collection::btree_map("x_[a-z]{1,6}", json_value(), 0..4)) {
        let bytes = serde_json::to_vec(&value).expect("json");
        match decode_client_msg(&bytes) {
            Ok(ClientMsg::Request(req)) => prop_assert_eq!(serde_json::to_value(&req).expect("json")["id"].clone(), value["id"].clone()),
            Ok(ClientMsg::Hello(_)) => prop_assert!(value.get("hello").is_some()),
            Err(bad) => prop_assert_eq!(bad.error.code, ErrorCode::BadRequest),
        }

        let mut obj: Map<String, Value> = extra.into_iter().collect();
        obj.insert("id".into(), json!(id));
        obj.insert("m".into(), json!(method));
        obj.insert("p".into(), json!({}));
        let decoded = decode_client_msg(&serde_json::to_vec(&obj).expect("json"));
        prop_assert_eq!(decoded, Ok(ClientMsg::Request(Request { id, m: method, p: json!({}) })));
    }

    /// 6. Negotiation over any offered proto is exact-match only, for every role; management stays admitted after a refusal.
    #[test]
    fn exact_match_handshake(daemon in any::<u32>(), offered in any::<u32>(), role in prop_oneof![Just(Role::App), Just(Role::Cli), Just(Role::Keepalive), Just(Role::Reporter)], method in "[a-z]{1,6}(\\.[a-z]{1,8})?") {
        let hello = Hello { proto: offered, client: role, build: "b".into(), features: vec![], caller: None, app: None };
        let decision = decide_hello(daemon, &hello, false);
        if offered == daemon {
            prop_assert_eq!(decision, HelloDecision::Welcome(role));
        } else {
            prop_assert_eq!(decision, HelloDecision::Refuse(RefusedCode::ProtoMismatch));
            let mut conn = ConnState::default();
            conn.on_hello(daemon, &hello, false).expect("first hello");
            let admitted = conn.admit(&method);
            prop_assert_eq!(admitted.is_ok(), is_management(&method));
            if let Err(err) = admitted {
                prop_assert_eq!(err.code, ErrorCode::ProtoMismatch);
            }
        }
    }

    /// 6b. Management results always serialize with the frozen fixture's keys.
    #[test]
    fn management_results_keep_frozen_keys(flag in any::<bool>(), terminals in any::<u32>()) {
        let keys = |v: Value| v.as_object().map(|o| o.keys().cloned().collect::<BTreeSet<_>>()).unwrap_or_default();
        let stop = serde_json::to_value(CoreStopResult { stopped: flag, terminals, ended: Vec::new() }).expect("json");
        prop_assert_eq!(keys(stop), keys(fixture("core_stop.response.json")["ok"].clone()));
        let restart = serde_json::to_value(CoreRestartResult { restarted: flag, terminals }).expect("json");
        prop_assert_eq!(keys(restart), keys(fixture("core_restart.response.json")["ok"].clone()));
    }
}

fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/envelope/proto1")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).expect("fixture")).expect("json")
}
