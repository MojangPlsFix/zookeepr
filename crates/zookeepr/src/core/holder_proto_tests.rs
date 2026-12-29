use std::io::{self, Read};

use super::*;

#[test]
fn a_frame_round_trips_with_its_header_little_endian() {
    let bytes = frame(OUTPUT, 0x0102_0304, b"hi");
    assert_eq!(bytes, [104, 4, 3, 2, 1, 2, 0, 0, 0, b'h', b'i']);
    let got = read(&mut bytes.as_slice()).unwrap().unwrap();
    assert_eq!(
        got,
        Frame {
            kind: OUTPUT,
            id: 0x0102_0304,
            payload: b"hi".to_vec()
        }
    );
    let empty = frame(DONE, 0, &[]);
    assert_eq!(empty.len(), HEADER);
    assert_eq!(read(&mut empty.as_slice()).unwrap().unwrap().payload, Vec::<u8>::new());
}

#[test]
fn frames_read_back_to_back_then_a_clean_end() {
    let mut stream = frame(INPUT, 1, b"a");
    stream.extend(frame(INPUT, 2, b"bc"));
    let mut r = stream.as_slice();
    assert_eq!(read(&mut r).unwrap().unwrap().id, 1);
    assert_eq!(read(&mut r).unwrap().unwrap().payload, b"bc");
    assert_eq!(read(&mut r).unwrap(), None);
}

/// A reader that hands out one byte per call, and an interruption before each.
struct Trickle<'a>(&'a [u8], bool);

impl Read for Trickle<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.1 = !self.1;
        if self.1 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let Some((first, rest)) = self.0.split_first() else {
            return Ok(0);
        };
        buf[0] = *first;
        self.0 = rest;
        Ok(1)
    }
}

#[test]
fn a_header_in_pieces_and_interrupted_reads_still_frame() {
    let bytes = frame(RESIZE, 7, b"{}");
    let got = read(&mut Trickle(&bytes, false)).unwrap().unwrap();
    assert_eq!((got.kind, got.id, got.payload.as_slice()), (RESIZE, 7, &b"{}"[..]));
}

#[test]
fn a_stream_cut_inside_a_frame_is_an_error() {
    let bytes = frame(OUTPUT, 1, b"abcdef");
    for cut in [1, HEADER - 1, HEADER, bytes.len() - 1] {
        let err = read(&mut &bytes[..cut]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof, "cut at {cut}");
    }
}

#[test]
fn an_oversized_payload_is_refused_before_it_is_read() {
    let mut header = vec![OUTPUT, 0, 0, 0, 0];
    header.extend_from_slice(&u32::try_from(MAX_PAYLOAD + 1).unwrap().to_le_bytes());
    let err = read(&mut header.as_slice()).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    let mut at_limit = vec![OUTPUT, 0, 0, 0, 0];
    at_limit.extend_from_slice(&u32::try_from(MAX_PAYLOAD).unwrap().to_le_bytes());
    // Exactly the limit is accepted; the stream then ends inside the payload.
    assert_eq!(
        read(&mut at_limit.as_slice()).unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
}

#[test]
fn an_oversized_screen_costs_only_itself() {
    let mut bytes = frame(SCREEN, 3, &vec![0; MAX_PAYLOAD + 1]);
    bytes.extend(frame(DONE, 0, &[]));
    let mut stream = bytes.as_slice();
    let screen = read(&mut stream).unwrap().unwrap();
    assert_eq!((screen.kind, screen.id), (SCREEN, 3));
    assert!(Screen::decode(&screen.payload).is_none());
    assert_eq!(read(&mut stream).unwrap().unwrap().kind, DONE);
    let cut = read(&mut &bytes[..MAX_PAYLOAD]).unwrap_err();
    assert_eq!(cut.kind(), io::ErrorKind::UnexpectedEof);
}

#[test]
fn spawn_carries_any_bytes_as_hex() {
    let spawn = Spawn {
        name: "t_1".to_owned(),
        argv: vec![b"/bin/sh".to_vec(), vec![0xff, 0x00, b'x']],
        cwd: b"/tmp/\xc3\xa9".to_vec(),
        env: vec![(b"K".to_vec(), vec![0x80, 0xfe])],
        cols: 80,
        rows: 24,
        cell: (9, 18),
        below: false,
    };
    let bytes = json(SPAWN, 3, &spawn);
    let text = String::from_utf8(bytes[HEADER..].to_vec()).unwrap();
    assert!(text.contains("\"ff0078\""), "{text}");
    assert!(text.contains("[\"4b\",\"80fe\"]"), "{text}");
    let got = read(&mut bytes.as_slice()).unwrap().unwrap();
    assert_eq!(got.parse::<Spawn>().unwrap(), spawn);
}

#[test]
fn bad_hex_is_refused() {
    for bad in ["\"abc\"", "\"zz\"", "\"AB\""] {
        let text = format!(r#"{{"name":"t","argv":[{bad}],"cwd":"","env":[],"cols":1,"rows":1}}"#);
        let frame = Frame {
            kind: SPAWN,
            id: 0,
            payload: text.into_bytes(),
        };
        assert_eq!(
            frame.parse::<Spawn>().unwrap_err().kind(),
            io::ErrorKind::InvalidData,
            "{bad}"
        );
    }
    let ok = r#"{"name":"t","argv":["00ff"],"cwd":"2f","env":[["61","62"]],"cols":1,"rows":2}"#;
    let parsed: Spawn = serde_json::from_str(ok).unwrap();
    assert_eq!(parsed.argv, [vec![0, 255]]);
    assert_eq!(parsed.cwd, b"/");
    assert_eq!(parsed.env, [(b"a".to_vec(), b"b".to_vec())]);
    for bad_cwd in [r#""2""#, r#""2g""#] {
        let text = format!(r#"{{"name":"t","argv":[],"cwd":{bad_cwd},"env":[],"cols":1,"rows":1}}"#);
        assert!(serde_json::from_str::<Spawn>(&text).is_err(), "{bad_cwd}");
    }
    let bad_env = r#"{"name":"t","argv":[],"cwd":"","env":[["6","62"]],"cols":1,"rows":1}"#;
    assert!(serde_json::from_str::<Spawn>(bad_env).is_err());
    let bad_value = r#"{"name":"t","argv":[],"cwd":"","env":[["61","6"]],"cols":1,"rows":1}"#;
    assert!(serde_json::from_str::<Spawn>(bad_value).is_err());
}

#[test]
fn every_hex_digit_round_trips() {
    let all: Vec<u8> = (0..=255).collect();
    let hex = to_hex(&all);
    assert_eq!(&hex[..8], "00010203");
    assert_eq!(&hex[hex.len() - 4..], "feff");
    assert_eq!(from_hex(&hex).unwrap(), all);
    assert_eq!(from_hex("9a").unwrap(), [0x9a]);
    assert_eq!(from_hex(""), Some(Vec::new()));
    assert_eq!(from_hex("g0"), None);
    assert_eq!(from_hex("/0"), None);
    assert_eq!(from_hex(":0"), None);
    assert_eq!(from_hex("`0"), None);
}

#[test]
fn welcome_round_trips_and_new_fields_default() {
    let welcome = Welcome {
        version: VERSION,
        build: "0.1.0+abcd1234".to_owned(),
        pid: 42,
        instance: "i".to_owned(),
        previous: Previous::Handover,
        draining: true,
        clears: true,
        terminals: vec![Held {
            id: 1,
            name: "t_9".to_owned(),
            pid: 7,
            cols: 80,
            rows: 24,
            cell: (9, 18),
            exit: Some(ExitMsg {
                code: Some(3),
                signal: None,
            }),
            raw_offset: 10,
            saved_offset: 20,
            screen: true,
        }],
        next_id: 9,
    };
    let bytes = json(WELCOME, 0, &welcome);
    assert_eq!(
        read(&mut bytes.as_slice())
            .unwrap()
            .unwrap()
            .parse::<Welcome>()
            .unwrap(),
        welcome
    );
    // An older holder never sent `draining`; unknown fields of a newer one are ignored.
    let old = r#"{"version":1,"build":"b","pid":1,"instance":"x","previous":"crash","terminals":[],"later":5}"#;
    let parsed: Welcome = serde_json::from_str(old).unwrap();
    assert!(!parsed.draining && !parsed.clears);
    assert_eq!(parsed.next_id, 0);
    // The answer to a hello of another version is read by any version: only its kind and fields stay.
    let mismatch = json(
        MISMATCH,
        0,
        &Mismatch {
            version: 1,
            build: "b".to_owned(),
            terminals: vec!["t_1".to_owned()],
        },
    );
    assert_eq!(
        mismatch[..HEADER],
        [111, 0, 0, 0, 0, 45, 0, 0, 0],
        "kind 111, a 45-byte payload"
    );
    assert_eq!(&mismatch[HEADER..], br#"{"version":1,"build":"b","terminals":["t_1"]}"#);
    let future: Mismatch = serde_json::from_str(r#"{"version":7,"later":true}"#).unwrap();
    assert_eq!((future.version, future.terminals.len()), (7, 0));
    assert_eq!(parsed.previous, Previous::Crash);
    assert_eq!(Previous::default(), Previous::None);
    let hello: Hello = serde_json::from_str(r#"{"version":1,"token":"t"}"#).unwrap();
    assert_eq!(hello.build, "");
    assert_eq!(serde_json::to_string(&Goodbye::Handover).unwrap(), "\"handover\"");
    assert_eq!(serde_json::to_string(&Goodbye::Shutdown).unwrap(), "\"shutdown\"");
}

#[test]
fn a_screen_carries_its_size_before_the_paint() {
    let screen = Screen {
        cols: 0x0102,
        rows: 0x0304,
        paint: b"\x1b[H".to_vec(),
    };
    let bytes = screen.encode();
    assert_eq!(bytes, [2, 1, 4, 3, 0x1b, b'[', b'H']);
    assert_eq!(Screen::decode(&bytes), Some(screen));
    assert_eq!(Screen::decode(&[1, 2, 3]), None);
    assert_eq!(
        Screen::decode(&[80, 0, 24, 0]),
        Some(Screen {
            cols: 80,
            rows: 24,
            paint: Vec::new()
        })
    );
}

/// A reader that fails with `kind` on its first call.
struct Failing(io::ErrorKind);

impl Read for Failing {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(self.0.into())
    }
}

#[test]
fn a_read_error_other_than_an_interruption_ends_the_read() {
    assert_eq!(
        read(&mut Failing(io::ErrorKind::ConnectionReset)).unwrap_err().kind(),
        io::ErrorKind::ConnectionReset
    );
}
