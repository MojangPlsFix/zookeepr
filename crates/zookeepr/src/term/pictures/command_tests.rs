use super::*;

fn keys(text: &str) -> Keys {
    Keys::read(text.as_bytes()).expect("a command").0
}

/// A PNG of `width` × `height` as far as its chunks go; its pixels are nobody's business here.
pub(in crate::term::pictures) fn png(width: u32, height: u32) -> Vec<u8> {
    let chunk = |kind: &[u8; 4], body: &[u8]| [&(body.len() as u32).to_be_bytes(), &kind[..], body, &[0; 4]].concat();
    let head = [&width.to_be_bytes()[..], &height.to_be_bytes(), &[8, 6, 0, 0, 0]].concat();
    [
        b"\x89PNG\r\n\x1a\n".to_vec(),
        chunk(b"IHDR", &head),
        chunk(b"tEXt", b"by nobody"),
        chunk(b"IDAT", &[7; 9]),
        chunk(b"IEND", b""),
    ]
    .concat()
}

#[test]
fn keys_read_as_the_protocol_has_them() {
    let (keys, data) = Keys::read(b"a=T,i=4294967295,z=-1073741825,m=1,H=-2;QUJD;x").expect("a command");
    assert_eq!((keys.letter(b'a', b't'), keys.get(b'i')), (b'T', u32::MAX));
    assert_eq!((keys.signed(b'z'), keys.signed(b'H')), (-1_073_741_825, -2));
    assert_eq!((keys.given(b'm'), keys.given(b'q'), keys.get(b'q')), (Some(1), None, 0));
    assert_eq!(keys.letter(b'd', b'a'), b'a', "the default");
    assert_eq!(data, b"QUJD;x");
    // A digit is a number, also alone; what is not known is passed over.
    let keys = self::keys("d=1,long=x,;");
    assert_eq!((keys.get(b'd'), keys.given(b'l')), (1, None));
    assert_eq!(Keys::read(b"").expect("the defaults").1, b"");
    for bad in ["a", "i=x1", "i=-1", "i=4294967296", "z=2147483648", "i=", "a=t,b"] {
        assert_eq!(Keys::read(bad.as_bytes()), None, "{bad}");
    }
    let long = "i=1,".repeat(256);
    assert!(Keys::read(long.as_bytes()).is_some() && Keys::read(format!("{long}i=1").as_bytes()).is_none());
}

#[test]
fn a_picture_is_as_large_as_it_says() {
    let read = |text: &str, len: usize| {
        let picture = Picture::read(&keys(text), vec![1; len]);
        picture.map(|p| (p.format, p.width, p.height, p.data.len()))
    };
    use PictureFormat::{Rgb, Rgba};
    assert_eq!(read("s=2,v=3", 24), Ok((Rgba, 2, 3, 24)), "the default format");
    assert_eq!(read("f=24,s=2,v=3", 30), Ok((Rgb, 2, 3, 18)), "what is too much is cut");
    for (text, len, refusal) in [
        ("s=2,v=3", 23, TOO_SHORT),
        ("s=2", 24, SIZE_NEEDED),
        ("v=3", 24, SIZE_NEEDED),
        ("s=10001,v=1", 40_004, TOO_LARGE),
        ("s=10000,v=4001", 4, TOO_LARGE),
        ("s=4294967295,v=4294967295", 4, TOO_LARGE),
        ("f=8,s=1,v=1", 4, FORMAT),
        ("o=x,s=1,v=1", 4, FORMAT),
        ("f=100,o=z", 4, FORMAT),
        ("s=1,v=1", PICTURE_MAX_BYTES + 1, TOO_LARGE),
    ] {
        assert_eq!(read(text, len), Err(refusal), "{text}");
    }
    assert!(read("s=1,v=1", PICTURE_MAX_BYTES).is_ok());
}

#[test]
fn compressed_data_are_kept_as_they_are() {
    let read = |data: &[u8]| Picture::read(&keys("f=24,o=z,s=2,v=3"), data.to_vec()).map(|p| (p.format, p.data));
    let stream = [0x78, 0x9c, 1, 2, 3];
    assert_eq!(read(&stream), Ok((PictureFormat::RgbZlib, stream.to_vec())));
    assert_eq!(read(&[0x78, 0x9d, 1]), Err(BAD_DATA), "a wrong sum");
    assert_eq!(read(&[0x79, 0x99, 1]), Err(BAD_DATA), "another method");
    assert_eq!(read(&[0x78, 0x9c]), Err(TOO_SHORT));
    let rgba = Picture::read(&keys("o=z,s=2,v=3"), stream.to_vec()).expect("a picture");
    assert_eq!(rgba.format, PictureFormat::RgbaZlib);
}

#[test]
fn a_png_has_its_size_from_its_head_and_is_whole() {
    let read = |data: &[u8]| Picture::read(&keys("f=100"), data.to_vec()).map(|p| (p.width, p.height));
    let good = png(640, 480);
    assert_eq!(read(&good), Ok((640, 480)));
    for end in [0, 7, 8, 12, 20, 33, 60, good.len() - 1] {
        assert!(read(&good[..end]).is_err(), "cut at {end}");
    }
    assert_eq!(read(&png(0, 1)), Err(SIZE_NEEDED));
    assert_eq!(read(&png(30_000, 30_000)), Err(TOO_LARGE), "a bomb");
    let mut wrong = good.clone();
    wrong[12] = b'X';
    assert_eq!(read(&wrong), Err(BAD_DATA), "no head");
    let twice = [&good[..33], &good[8..]].concat();
    assert_eq!(read(&twice), Err(BAD_DATA), "two heads");
    let empty = [&good[..33], &good[good.len() - 12..]].concat();
    assert_eq!(read(&empty), Err(BAD_DATA), "no pixels");
    let mut short = good[..16].to_vec();
    short[11] = 3;
    short.extend([0; 40]);
    assert_eq!(read(&short), Err(BAD_DATA), "a head without a size");
    let mut endless = good;
    endless[33..37].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(read(&endless), Err(TOO_SHORT));
}

#[test]
fn a_key_tells_pictures_apart() {
    let picture = |text: &str, data: &[u8]| Picture::read(&keys(text), data.to_vec()).expect("a picture").key();
    let base = picture("s=1,v=3", &[0; 12]);
    assert_eq!(base, picture("s=1,v=3", &[0; 12]));
    for other in [
        picture("s=3,v=1", &[0; 12]),
        picture("f=24,s=1,v=4", &[0; 12]),
        picture("f=24,s=2,v=2", &[0; 12]),
        picture("s=1,v=3", &[1; 12]),
    ] {
        assert_ne!(base, other);
    }
}
