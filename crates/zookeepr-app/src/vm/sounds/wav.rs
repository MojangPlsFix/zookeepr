//! A WAV file as it is played: 16 bit samples at the wanted volume.

/// The longest a sound plays, seconds: a notice is no song.
const MAX_SECONDS: u32 = 10;
/// The largest file read: ten seconds of the finest format taken.
pub const MAX_BYTES: u64 = 16_777_216;

/// `copy.settings_sound_wrong`.
pub const NOT_WAV: &str = "this is not a WAV file that can be played";

#[derive(Clone, Copy)]
enum Samples {
    /// Whole numbers of this many bytes, one byte without a sign.
    Whole(usize),
    Float,
}

impl Samples {
    fn of(tag: u16, bits: u16) -> Option<Samples> {
        match (tag, bits) {
            (1, 8 | 16 | 24 | 32) => Some(Samples::Whole(usize::from(bits / 8))),
            (3, 32) => Some(Samples::Float),
            _ => None,
        }
    }

    fn bytes(self) -> usize {
        match self {
            Samples::Whole(bytes) => bytes,
            Samples::Float => 4,
        }
    }

    /// A sample from -1 to 1.
    fn read(self, bytes: &[u8]) -> f32 {
        match (self, bytes) {
            (Samples::Whole(_), &[a]) => (f32::from(a) - 128.0) / 128.0,
            // The top 16 bits are all that is played.
            (Samples::Whole(_), &[.., a, b]) => f32::from(i16::from_le_bytes([a, b])) / 32_768.0,
            (Samples::Float, &[a, b, c, d]) => {
                let sample = f32::from_le_bytes([a, b, c, d]);
                if sample.is_finite() { sample } else { 0.0 }
            }
            _ => 0.0,
        }
    }
}

struct Format {
    channels: u16,
    rate: u32,
    samples: Samples,
}

fn format(chunk: &[u8]) -> Option<Format> {
    let word = |at: usize| Some(u16::from_le_bytes(chunk.get(at..at + 2)?.try_into().ok()?));
    // The extensible form names the real one at the start of its last field.
    let tag = match word(0)? {
        0xfffe => word(24)?,
        tag => tag,
    };
    let format = Format {
        channels: word(2)?,
        rate: u32::from_le_bytes(chunk.get(4..8)?.try_into().ok()?),
        samples: Samples::of(tag, word(14)?)?,
    };
    (matches!(format.channels, 1 | 2) && (8_000..=192_000).contains(&format.rate)).then_some(format)
}

/// The chunks of the file: their names and what they hold. One cut short ends with the file.
fn chunks(wav: &[u8]) -> Option<impl Iterator<Item = (&[u8], &[u8])>> {
    if wav.get(..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut rest = &wav[12..];
    Some(std::iter::from_fn(move || {
        let (name, size) = (rest.get(..4)?, rest.get(4..8)?);
        let size = u32::from_le_bytes(size.try_into().ok()?) as usize;
        let body = &rest[8..];
        let chunk = &body[..size.min(body.len())];
        // Chunks begin at even places.
        rest = body.get(size.saturating_add(size % 2)..).unwrap_or_default();
        Some((name, chunk))
    }))
}

/// `wav` at `volume` percent, as a WAV of 16 bit samples; the ear takes half the percentage for about half as loud.
pub fn at_volume(wav: &[u8], volume: u8) -> Result<Vec<u8>, &'static str> {
    let find = |wanted: &[u8]| chunks(wav)?.find(|(name, _)| *name == wanted).map(|(_, chunk)| chunk);
    let format = find(b"fmt ").and_then(format).ok_or(NOT_WAV)?;
    let data = find(b"data").ok_or(NOT_WAV)?;
    let frame = format.samples.bytes() * usize::from(format.channels);
    let frames = (data.len() / frame).min((format.rate * MAX_SECONDS) as usize);
    if frames == 0 {
        return Err(NOT_WAV);
    }
    let gain = (f32::from(volume.min(100)) / 100.0).powi(2);
    let size = frames * usize::from(format.channels) * 2;
    let mut out = Vec::with_capacity(44 + size);
    let align = format.channels * 2;
    // Ten seconds of two channels at the highest rate fit.
    let size = size as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + size).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&format.channels.to_le_bytes());
    out.extend_from_slice(&format.rate.to_le_bytes());
    out.extend_from_slice(&(format.rate * u32::from(align)).to_le_bytes());
    out.extend_from_slice(&align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&size.to_le_bytes());
    for sample in data[..frames * frame].chunks_exact(format.samples.bytes()) {
        let sample = (format.samples.read(sample) * gain * 32_768.0).round();
        out.extend_from_slice(&(sample.clamp(-32_768.0, 32_767.0) as i16).to_le_bytes());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::sounds::SOUNDS;

    fn wav(tag: u16, channels: u16, rate: u32, bits: u16, extra: &[u8], data: &[u8]) -> Vec<u8> {
        let mut fmt = Vec::new();
        for word in [tag, channels] {
            fmt.extend(word.to_le_bytes());
        }
        fmt.extend(rate.to_le_bytes());
        fmt.extend([0; 6]);
        fmt.extend(bits.to_le_bytes());
        fmt.extend(extra);
        let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
        // A chunk of an odd size before the others.
        for (name, chunk) in [(b"LIST", &b"abc"[..]), (b"fmt ", &fmt), (b"data", data)] {
            out.extend(name);
            out.extend((chunk.len() as u32).to_le_bytes());
            out.extend(chunk);
            out.extend(vec![0; chunk.len() % 2]);
        }
        out
    }

    fn samples(wav: &[u8]) -> Vec<i16> {
        let data = wav[44..].as_chunks::<2>().0.iter();
        data.map(|s| i16::from_le_bytes([s[0], s[1]])).collect()
    }

    #[test]
    fn every_format_of_a_wav_becomes_the_same_samples() {
        let half = 16_384i16;
        let mut extensible = vec![22, 0, 16, 0, 0, 0, 0, 0];
        extensible.extend([1, 0]);
        extensible.extend([0; 14]);
        let two = |bytes: &[u8]| [bytes, bytes].concat();
        for (what, file) in [
            ("8", wav(1, 1, 44_100, 8, &[], &[192, 192])),
            ("16", wav(1, 1, 44_100, 16, &[], &two(&half.to_le_bytes()))),
            ("24", wav(1, 1, 44_100, 24, &[], &two(&[9, 0, 64]))),
            ("32", wav(1, 1, 44_100, 32, &[], &two(&[9, 9, 0, 64]))),
            ("float", wav(3, 1, 44_100, 32, &[], &two(&0.5f32.to_le_bytes()))),
            (
                "extensible",
                wav(0xfffe, 1, 44_100, 16, &extensible, &two(&half.to_le_bytes())),
            ),
        ] {
            let played = at_volume(&file, 100).expect(what);
            assert_eq!(samples(&played), [half, half], "{what}");
            // What comes out is a WAV itself.
            assert_eq!(at_volume(&played, 100).as_ref(), Ok(&played), "{what}");
            assert_eq!(
                u32::from_le_bytes(played[4..8].try_into().expect("size")) as usize,
                played.len() - 8
            );
        }
    }

    #[test]
    fn the_volume_is_heard_and_nothing_overflows() {
        let loud = wav(1, 2, 8_000, 16, &[], &[0, 128, 255, 127]);
        let at = |volume| samples(&at_volume(&loud, volume).expect("a sound"));
        assert_eq!(at(100), [-32_768, 32_767]);
        assert_eq!(at(200), at(100));
        assert_eq!(at(50), [-8_192, 8_192]);
        assert_eq!(at(0), [0, 0]);
        let head = at_volume(&loud, 100).expect("a sound");
        let word = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().expect("four bytes"));
        // The rate, bytes a second, bytes a frame with the bits of a sample, bytes of all of them.
        assert_eq!([24, 28, 32, 40].map(word), [8_000, 32_000, 16 << 16 | 4, 4]);
        let mad: Vec<u8> = [9.0f32, f32::NAN].iter().flat_map(|s| s.to_le_bytes()).collect();
        let mad = at_volume(&wav(3, 1, 8_000, 32, &[], &mad), 100).expect("a sound");
        assert_eq!(samples(&mad), [32_767, 0]);
    }

    #[test]
    fn a_long_one_is_cut_and_what_is_none_refused() {
        let long = wav(1, 1, 8_000, 8, &[], &vec![128; 8_000 * 11]);
        assert_eq!(samples(&at_volume(&long, 100).expect("a sound")).len(), 80_000);
        let good = wav(1, 1, 8_000, 16, &[], &[1, 2, 3, 4]);
        for cut in 0..good.len() - 2 {
            // A cut file never panics; without a sample it is refused.
            let _ = at_volume(&good[..cut], 100);
        }
        for bad in [
            b"ID3\x04 an mp3".to_vec(),
            wav(1, 1, 8_000, 16, &[], &[]),
            wav(1, 6, 8_000, 16, &[], &[0; 24]),
            wav(1, 0, 8_000, 16, &[], &[0; 24]),
            wav(1, 1, 7_999, 16, &[], &[0; 24]),
            wav(1, 1, 192_001, 16, &[], &[0; 24]),
            wav(2, 1, 8_000, 4, &[], &[0; 24]),
            wav(3, 1, 8_000, 16, &[], &[0; 24]),
        ] {
            assert_eq!(at_volume(&bad, 100), Err(NOT_WAV));
        }
    }

    #[test]
    fn ours_are_short_and_play() {
        for sound in &SOUNDS {
            let played = at_volume(sound.wav, 100).expect(sound.id);
            assert_eq!(played, sound.wav, "{}: they are kept as they are played", sound.id);
            assert!(
                (22_050 / 5..22_050 / 2).contains(&samples(&played).len()),
                "{}",
                sound.id
            );
        }
    }
}
