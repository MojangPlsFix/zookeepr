//! Frame codec (AC-PROTO-01 to AC-PROTO-04): layout, split reads, payload cap, kind/stream/direction rules and
//! malformed frames.

use std::io::{self, Cursor, Read};

use zookeepr_proto::frame::{
    CREDIT_WINDOW, CloseReason, DATA_CHUNK, Decoder, Frame, FrameError, HEADER_LEN, Header, Kind, LIVE_BACKLOG_MAX,
    MAX_INPUT, MAX_PAYLOAD, Origin, PaintBegin, PaintEnd, Payload, ReadError, SizeMsg, encode_data, encode_msg,
    read_frame, write_frame,
};

fn raw_header(stream: u32, kind: u8, len: u32) -> [u8; HEADER_LEN] {
    let mut h = [0; HEADER_LEN];
    h[..4].copy_from_slice(&stream.to_le_bytes());
    h[4] = kind;
    h[5..].copy_from_slice(&len.to_le_bytes());
    h
}

fn decode_all(origin: Origin, bytes: &[u8]) -> Vec<Frame> {
    let mut dec = Decoder::new(origin);
    dec.feed(bytes);
    let mut out = Vec::new();
    while let Some(frame) = dec.next_frame().expect("valid stream") {
        out.push(frame);
    }
    dec.finish().expect("no partial frame left");
    out
}

/// One valid frame of every kind, with the side that sends it.
fn one_of_each() -> Vec<(Origin, Frame)> {
    let size = SizeMsg {
        seq: 4,
        cols: 120,
        rows: 40,
    };
    let paint = PaintBegin {
        paint_seq: 1,
        cols: 130,
        rows: 48,
        history_lines: 2,
        recovery: false,
    };
    vec![
        (
            Origin::Client,
            Frame::new(0, Kind::Msg, br#"{"id":1,"m":"status","p":{}}"#.to_vec()).expect("frame"),
        ),
        (
            Origin::Daemon,
            Frame::new(7, Kind::Data, b"hi".to_vec()).expect("frame"),
        ),
        (Origin::Client, Frame::credit(7, 65_536)),
        (Origin::Daemon, Frame::close(7, Some(&CloseReason::Exited { code: 3 }))),
        (Origin::Client, Frame::resize(7, size)),
        (Origin::Client, Frame::focus(7, true)),
        (Origin::Daemon, Frame::paint_begin(7, &paint)),
        (Origin::Daemon, Frame::paint_end(7, &PaintEnd { paint_seq: 1 })),
        (Origin::Daemon, Frame::size_applied(7, size)),
        (
            Origin::Client,
            Frame::new(7, Kind::Wheel, b"\x1b[A".to_vec()).expect("frame"),
        ),
    ]
}

#[test]
fn header_layout_le() {
    let frame = Frame::new(7, Kind::Data, b"hi".to_vec()).expect("frame");
    assert_eq!(frame.to_bytes(), [0x07, 0, 0, 0, 0x01, 0x02, 0, 0, 0, 0x68, 0x69]);

    let mut written = Vec::new();
    write_frame(&mut written, 7, Kind::Data, b"hi").expect("write");
    assert_eq!(written, frame.to_bytes());

    let wide = Header {
        stream: 0x0403_0201,
        kind: Kind::SizeApplied,
        len: 0x0807_0605,
    };
    assert_eq!(wide.encode(), [1, 2, 3, 4, 8, 5, 6, 7, 8]);

    let frames = one_of_each();
    assert_eq!(frames.len(), 10);
    for (byte, (origin, frame)) in frames.iter().enumerate() {
        assert_eq!(usize::from(frame.kind().as_u8()), byte);
        assert_eq!(Kind::from_u8(frame.kind().as_u8()), Some(frame.kind()));
        let bytes = frame.to_bytes();
        let decoded = decode_all(*origin, &bytes);
        assert_eq!(decoded, vec![frame.clone()]);
        assert_eq!(
            decoded[0].to_bytes(),
            bytes,
            "{:?} re-encodes byte-identically",
            frame.kind()
        );
        let mut cursor = Cursor::new(&bytes);
        assert_eq!(read_frame(&mut cursor, *origin).expect("read"), Some(frame.clone()));
        assert_eq!(read_frame(&mut cursor, *origin).expect("clean EOF"), None);
    }
}

#[test]
fn typed_payloads_round_trip() {
    let size = SizeMsg {
        seq: 4,
        cols: 120,
        rows: 40,
    };
    let parsed: Vec<_> = one_of_each()
        .into_iter()
        .map(|(_, f)| format!("{:?}", f.parse_payload().expect("payload")))
        .collect();
    assert_eq!(
        parsed,
        [
            format!("{:?}", Payload::Msg(br#"{"id":1,"m":"status","p":{}}"#)),
            format!("{:?}", Payload::Data(b"hi")),
            format!("{:?}", Payload::Credit(65_536)),
            format!("{:?}", Payload::Close(Some(CloseReason::Exited { code: 3 }))),
            format!("{:?}", Payload::Resize(size)),
            format!("{:?}", Payload::Focus(true)),
            format!(
                "{:?}",
                Payload::PaintBegin(PaintBegin {
                    paint_seq: 1,
                    cols: 130,
                    rows: 48,
                    history_lines: 2,
                    recovery: false
                })
            ),
            format!("{:?}", Payload::PaintEnd(PaintEnd { paint_seq: 1 })),
            format!("{:?}", Payload::SizeApplied(size)),
            format!("{:?}", Payload::Wheel(b"\x1b[A")),
        ]
    );

    assert_eq!(Frame::credit(1, 0x0403_0201).payload(), [1, 2, 3, 4]);
    assert_eq!(
        Frame::resize(
            1,
            SizeMsg {
                seq: 0x0403_0201,
                cols: 0x0605,
                rows: 0x0807
            }
        )
        .payload(),
        [1, 2, 3, 4, 5, 6, 7, 8]
    );
    assert_eq!(Frame::focus(1, false).payload(), [0]);
    assert_eq!(Frame::focus(1, false).parse_payload(), Ok(Payload::Focus(false)));
    assert_eq!(Frame::close(1, None).payload(), b"");
    assert_eq!(Frame::close(1, None).parse_payload(), Ok(Payload::Close(None)));

    let reasons = [
        (CloseReason::Exited { code: 3 }, r#"{"reason":"exited","code":3}"#),
        (CloseReason::Lost, r#"{"reason":"lost"}"#),
        (CloseReason::Killed, r#"{"reason":"killed"}"#),
        (CloseReason::Superseded, r#"{"reason":"superseded"}"#),
    ];
    for (reason, json) in reasons {
        let frame = Frame::close(9, Some(&reason));
        assert_eq!(frame.payload(), json.as_bytes());
        assert_eq!(frame.parse_payload(), Ok(Payload::Close(Some(reason))));
    }
    let paint = PaintBegin {
        paint_seq: 2,
        cols: 80,
        rows: 24,
        history_lines: 0,
        recovery: true,
    };
    assert_eq!(
        Frame::paint_begin(3, &paint).payload(),
        br#"{"paint_seq":2,"cols":80,"rows":24,"history_lines":0,"recovery":true}"#
    );
    assert_eq!(
        Frame::paint_end(3, &PaintEnd { paint_seq: 2 }).payload(),
        br#"{"paint_seq":2}"#
    );
}

#[test]
fn malformed_payloads_rejected() {
    let bad = |kind, payload: &[u8]| {
        Frame::new(5, kind, payload.to_vec())
            .expect("frame")
            .parse_payload()
            .map(|p| format!("{p:?}"))
    };
    assert_eq!(
        bad(Kind::Focus, &[2]),
        Err(FrameError::BadPayload { kind: Kind::Focus })
    );
    assert_eq!(
        bad(Kind::Focus, &[]),
        Err(FrameError::BadLength {
            kind: Kind::Focus,
            len: 0
        })
    );
    assert_eq!(
        bad(Kind::Focus, &[1, 1]),
        Err(FrameError::BadLength {
            kind: Kind::Focus,
            len: 2
        })
    );
    assert_eq!(
        bad(Kind::Credit, &[1, 2, 3]),
        Err(FrameError::BadLength {
            kind: Kind::Credit,
            len: 3
        })
    );
    assert_eq!(
        bad(Kind::Credit, &[1, 2, 3, 4, 5]),
        Err(FrameError::BadLength {
            kind: Kind::Credit,
            len: 5
        })
    );
    assert_eq!(
        bad(Kind::Resize, &[0; 7]),
        Err(FrameError::BadLength {
            kind: Kind::Resize,
            len: 7
        })
    );
    assert_eq!(
        bad(Kind::SizeApplied, &[0; 9]),
        Err(FrameError::BadLength {
            kind: Kind::SizeApplied,
            len: 9
        })
    );
    assert_eq!(
        bad(Kind::Close, b"{"),
        Err(FrameError::BadPayload { kind: Kind::Close })
    );
    assert_eq!(
        bad(Kind::Close, br#"{}"#),
        Err(FrameError::BadPayload { kind: Kind::Close })
    );
    assert_eq!(
        bad(Kind::PaintBegin, br#"{"paint_seq":1}"#),
        Err(FrameError::BadPayload { kind: Kind::PaintBegin })
    );
    assert_eq!(
        bad(Kind::PaintEnd, b"[]"),
        Err(FrameError::BadPayload { kind: Kind::PaintEnd })
    );
}

/// 50 mixed frames as the daemon sends them: messages, paint, live data, markers and closes.
fn fixture_stream() -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut count = 0;
    for i in 0..50u32 {
        let stream = 1 + i % 3;
        let frame = match i % 6 {
            0 => {
                encode_msg(&mut out, &serde_json::json!({"id": i, "ok": {"n": i}})).expect("msg");
                count += 1;
                continue;
            }
            1 => Frame::paint_begin(
                stream,
                &PaintBegin {
                    paint_seq: u64::from(i),
                    cols: 80,
                    rows: 24,
                    history_lines: i,
                    recovery: i % 4 == 1,
                },
            ),
            2 => Frame::new(stream, Kind::Data, (0..i * 7).map(|b| b as u8).collect()).expect("frame"),
            3 => Frame::paint_end(
                stream,
                &PaintEnd {
                    paint_seq: u64::from(i),
                },
            ),
            4 => Frame::size_applied(
                stream,
                SizeMsg {
                    seq: i,
                    cols: 100 + i as u16,
                    rows: 30,
                },
            ),
            _ => Frame::close(stream, Some(&CloseReason::Exited { code: i as i32 })),
        };
        frame.encode_into(&mut out);
        count += 1;
    }
    (out, count)
}

#[test]
fn split_at_every_boundary() {
    let (bytes, count) = fixture_stream();
    let whole = decode_all(Origin::Daemon, &bytes);
    assert_eq!((count, whole.len()), (50, 50));

    // 1-byte chunks: a partial header or payload is "need more", never an error.
    let mut dec = Decoder::new(Origin::Daemon);
    let mut got = Vec::new();
    for byte in &bytes {
        dec.feed(std::slice::from_ref(byte));
        while let Some(frame) = dec.next_frame().expect("partial input is never an error") {
            got.push(frame);
        }
    }
    dec.finish().expect("complete");
    assert_eq!(got, whole);

    // Every 2-way split point.
    for split in 0..=bytes.len() {
        let mut dec = Decoder::new(Origin::Daemon);
        let mut got = Vec::new();
        for part in [&bytes[..split], &bytes[split..]] {
            dec.feed(part);
            while let Some(frame) = dec.next_frame().expect("valid") {
                got.push(frame);
            }
        }
        assert_eq!(got, whole, "split at {split}");
        assert_eq!(dec.buffered(), 0);
    }

    // The blocking reader handles short reads the same way.
    let mut reader = OneByte {
        bytes: &bytes,
        pos: 0,
        interrupted: false,
    };
    let mut got = Vec::new();
    while let Some(frame) = read_frame(&mut reader, Origin::Daemon).expect("read") {
        got.push(frame);
    }
    assert_eq!(got, whole);
}

/// Returns one byte per read and an `Interrupted` error before each.
struct OneByte<'a> {
    bytes: &'a [u8],
    pos: usize,
    interrupted: bool,
}

impl Read for OneByte<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.interrupted = !self.interrupted;
        if self.interrupted {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let Some(&byte) = self.bytes.get(self.pos) else {
            return Ok(0);
        };
        buf[0] = byte;
        self.pos += 1;
        Ok(1)
    }
}

#[test]
fn partial_frames_need_more_and_truncation_is_reported() {
    let frame = Frame::new(3, Kind::Data, b"hello".to_vec()).expect("frame").to_bytes();
    for cut in 1..frame.len() {
        let mut dec = Decoder::new(Origin::Client);
        dec.feed(&frame[..cut]);
        assert_eq!(dec.next_frame(), Ok(None), "cut at {cut}");
        assert_eq!(dec.buffered(), cut);
        assert_eq!(dec.finish(), Err(FrameError::Truncated { buffered: cut }));

        let err = read_frame(&mut Cursor::new(&frame[..cut]), Origin::Client).expect_err("truncated");
        assert!(
            matches!(err, ReadError::Frame(FrameError::Truncated { buffered }) if buffered == cut),
            "{err:?}"
        );
    }
    let mut dec = Decoder::new(Origin::Client);
    assert_eq!(dec.next_frame(), Ok(None));
    assert_eq!(dec.finish(), Ok(()));
    assert!(
        read_frame(&mut Cursor::new(&[] as &[u8]), Origin::Client)
            .expect("clean EOF")
            .is_none()
    );

    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::ConnectionReset.into())
        }
    }
    let err = read_frame(&mut Broken, Origin::Client).expect_err("io error");
    assert!(
        matches!(&err, ReadError::Io(e) if e.kind() == io::ErrorKind::ConnectionReset),
        "{err:?}"
    );
    let mut header_then_broken = Cursor::new(raw_header(3, 1, 5)).chain(Broken);
    let err = read_frame(&mut header_then_broken, Origin::Client).expect_err("io error in payload");
    assert!(
        matches!(&err, ReadError::Io(e) if e.kind() == io::ErrorKind::ConnectionReset),
        "{err:?}"
    );
}

#[test]
fn payload_cap_16mib() {
    assert_eq!(MAX_PAYLOAD, 16_777_216);
    let at_cap = raw_header(1, Kind::Data.as_u8(), 16_777_216);
    assert_eq!(
        Header::parse(&at_cap, Origin::Daemon).map(|h| h.payload_len()),
        Ok(16_777_216)
    );
    let over = raw_header(1, Kind::Data.as_u8(), 16_777_217);
    assert_eq!(
        Header::parse(&over, Origin::Daemon),
        Err(FrameError::TooLarge { len: 16_777_217 })
    );
    let max = raw_header(0, Kind::Msg.as_u8(), u32::MAX);
    assert_eq!(
        Header::parse(&max, Origin::Client),
        Err(FrameError::TooLarge { len: u32::MAX as usize })
    );

    // A frame at the cap decodes whole.
    let big = Frame::new(1, Kind::Data, vec![0xab; MAX_PAYLOAD]).expect("at cap");
    let bytes = big.to_bytes();
    let decoded = decode_all(Origin::Daemon, &bytes);
    assert_eq!(decoded[0].payload().len(), MAX_PAYLOAD);
    assert_eq!(
        read_frame(&mut Cursor::new(&bytes), Origin::Daemon)
            .expect("read")
            .map(|f| f.payload().len()),
        Some(MAX_PAYLOAD)
    );

    // Over the cap: an error after only the 9 header bytes, before the payload is read or buffered.
    let mut dec = Decoder::new(Origin::Daemon);
    dec.feed(&over);
    assert_eq!(dec.next_frame(), Err(FrameError::TooLarge { len: 16_777_217 }));
    assert_eq!(
        dec.next_frame(),
        Err(FrameError::TooLarge { len: 16_777_217 }),
        "the error is sticky"
    );
    assert_eq!(dec.buffered(), HEADER_LEN);
    let mut stream = over.to_vec();
    stream.extend_from_slice(&[0; 64]);
    let mut cursor = Cursor::new(stream);
    let err = read_frame(&mut cursor, Origin::Daemon).expect_err("too large");
    assert!(
        matches!(err, ReadError::Frame(FrameError::TooLarge { len: 16_777_217 })),
        "{err:?}"
    );
    assert_eq!(cursor.position(), HEADER_LEN as u64);

    // The sending side refuses too, writing nothing.
    assert_eq!(
        Frame::new(1, Kind::Data, vec![0; MAX_PAYLOAD + 1]),
        Err(FrameError::TooLarge { len: MAX_PAYLOAD + 1 })
    );
    let mut sink = Vec::new();
    let err = write_frame(&mut sink, 1, Kind::Data, &vec![0; MAX_PAYLOAD + 1]).expect_err("over cap");
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    assert!(sink.is_empty());
    write_frame(&mut sink, 1, Kind::Data, &vec![0; MAX_PAYLOAD]).expect("at cap");
    assert_eq!(sink.len(), HEADER_LEN + MAX_PAYLOAD);

    let mut out = b"prefix".to_vec();
    let err = encode_msg(&mut out, &"x".repeat(MAX_PAYLOAD - 1)).expect_err("quoted string is over the cap");
    assert_eq!(err, FrameError::TooLarge { len: MAX_PAYLOAD + 1 });
    assert_eq!(out, b"prefix");
    encode_msg(&mut out, &"x".repeat(MAX_PAYLOAD - 2)).expect("exactly at the cap");
    assert_eq!(out.len(), 6 + HEADER_LEN + MAX_PAYLOAD);
    assert_eq!(&out[6..6 + HEADER_LEN], raw_header(0, 0, 16_777_216));
}

#[test]
fn data_chunks_le_64k() {
    assert_eq!(DATA_CHUNK, 65_536);
    let lens = |n: usize| {
        let bytes: Vec<u8> = (0..n).map(|i| i as u8).collect();
        let mut out = Vec::new();
        encode_data(&mut out, 5, &bytes);
        let frames = decode_all(Origin::Daemon, &out);
        let joined: Vec<u8> = frames.iter().flat_map(|f| f.payload().iter().copied()).collect();
        assert_eq!(joined, bytes);
        assert!(frames.iter().all(|f| f.stream() == 5 && f.kind() == Kind::Data));
        frames.iter().map(|f| f.payload().len()).collect::<Vec<_>>()
    };
    assert_eq!(lens(0), Vec::<usize>::new());
    assert_eq!(lens(1), [1]);
    assert_eq!(lens(65_536), [65_536]);
    assert_eq!(lens(65_537), [65_536, 1]);
    assert_eq!(lens(3 * 65_536 + 7), [65_536, 65_536, 65_536, 7]);
}

#[test]
fn kind_stream_validity() {
    // Unknown kinds 10–255.
    for kind in 10..=255u8 {
        assert_eq!(Kind::from_u8(kind), None);
        for origin in [Origin::Client, Origin::Daemon] {
            assert_eq!(
                Header::parse(&raw_header(1, kind, 0), origin),
                Err(FrameError::UnknownKind(kind))
            );
        }
    }
    let len = |kind: Kind| kind.fixed_len().unwrap_or(2) as u32;
    for origin in [Origin::Client, Origin::Daemon] {
        // MSG only on stream 0.
        for stream in [1, 7, u32::MAX] {
            assert_eq!(
                Header::parse(&raw_header(stream, 0, 2), origin),
                Err(FrameError::WrongStream {
                    kind: Kind::Msg,
                    stream
                })
            );
        }
        assert_eq!(
            Header::parse(&raw_header(0, 0, 2), origin),
            Ok(Header {
                stream: 0,
                kind: Kind::Msg,
                len: 2
            })
        );
        // Every other kind never on stream 0.
        for kind in &Kind::ALL[1..] {
            assert_eq!(
                Header::parse(&raw_header(0, kind.as_u8(), len(*kind)), origin),
                Err(FrameError::WrongStream { kind: *kind, stream: 0 })
            );
        }
    }
    let client_only = [Kind::Credit, Kind::Resize, Kind::Focus, Kind::Wheel];
    let daemon_only = [Kind::PaintBegin, Kind::PaintEnd, Kind::SizeApplied];
    for kind in Kind::ALL {
        let stream = u32::from(kind != Kind::Msg) * 9;
        for origin in [Origin::Client, Origin::Daemon] {
            let forbidden = (origin == Origin::Daemon && client_only.contains(&kind))
                || (origin == Origin::Client && daemon_only.contains(&kind));
            let parsed = Header::parse(&raw_header(stream, kind.as_u8(), len(kind)), origin);
            if forbidden {
                assert_eq!(parsed, Err(FrameError::WrongDirection { kind, origin }));
                assert!(!kind.sent_by(origin));
            } else {
                assert_eq!(
                    parsed,
                    Ok(Header {
                        stream,
                        kind,
                        len: len(kind)
                    }),
                    "{kind:?} from {origin:?}"
                );
                assert!(kind.sent_by(origin));
            }
        }
    }
    // Fixed-size kinds with another length.
    for (kind, origin, fixed) in [
        (Kind::Credit, Origin::Client, 4),
        (Kind::Resize, Origin::Client, 8),
        (Kind::Focus, Origin::Client, 1),
        (Kind::SizeApplied, Origin::Daemon, 8),
    ] {
        assert_eq!(kind.fixed_len(), Some(fixed));
        for bad in [0, fixed - 1, fixed + 1] {
            assert_eq!(
                Header::parse(&raw_header(4, kind.as_u8(), bad as u32), origin),
                Err(FrameError::BadLength { kind, len: bad })
            );
        }
    }
    for kind in [Kind::Msg, Kind::Data, Kind::Close, Kind::PaintBegin, Kind::PaintEnd] {
        assert_eq!(kind.fixed_len(), None);
    }

    // The decoder stops at the first bad header even after good frames, and keeps failing.
    let mut bytes = Frame::credit(2, 10).to_bytes();
    bytes.extend_from_slice(&raw_header(2, 10, 0));
    let mut dec = Decoder::new(Origin::Client);
    dec.feed(&bytes);
    assert_eq!(dec.next_frame(), Ok(Some(Frame::credit(2, 10))));
    assert_eq!(dec.next_frame(), Err(FrameError::UnknownKind(10)));
    dec.feed(&Frame::credit(2, 10).to_bytes());
    assert_eq!(dec.next_frame(), Err(FrameError::UnknownKind(10)));
}

#[test]
fn errors_display() {
    let cases = [
        (FrameError::UnknownKind(10), "unknown frame kind 10"),
        (
            FrameError::TooLarge { len: 16_777_217 },
            "frame payload of 16777217 bytes exceeds 16777216",
        ),
        (
            FrameError::WrongStream {
                kind: Kind::Msg,
                stream: 3,
            },
            "Msg frame on stream 3",
        ),
        (
            FrameError::WrongDirection {
                kind: Kind::Credit,
                origin: Origin::Daemon,
            },
            "Credit frame sent by Daemon",
        ),
        (
            FrameError::BadLength {
                kind: Kind::Focus,
                len: 2,
            },
            "Focus frame with a 2-byte payload",
        ),
        (FrameError::BadPayload { kind: Kind::Close }, "malformed Close payload"),
        (
            FrameError::Truncated { buffered: 4 },
            "stream ended inside a frame (4 bytes buffered)",
        ),
    ];
    for (err, text) in cases {
        assert_eq!(err.to_string(), text);
        assert_eq!(ReadError::Frame(err).to_string(), text);
    }
    assert_eq!(
        ReadError::Io(io::ErrorKind::ConnectionReset.into()).to_string(),
        "connection reset"
    );
}

#[test]
fn size_constants_are_exact() {
    assert_eq!(MAX_INPUT, 1_048_576);
    assert_eq!(CREDIT_WINDOW, 1_048_576);
    assert_eq!(LIVE_BACKLOG_MAX, 4_194_304);
}

#[test]
fn into_payload_returns_the_payload() {
    let f = Frame::new(1, Kind::Data, vec![7, 8, 9]).unwrap();
    assert_eq!(f.into_payload(), vec![7, 8, 9]);
}
