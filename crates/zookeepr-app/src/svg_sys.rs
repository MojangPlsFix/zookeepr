//! The process that draws an SVG ([`crate::svg`]) or a diagram: this program once more, which reads the text from its input and writes the
//! pixels to its output. It has an end in time and in memory, whatever stands in the text.

use std::io::{self, Read, Write};
use std::time::Duration;

use crate::apart::{self, Apart};
use crate::svg::{Art, Drawing, Fit, TEXT_MAX, draw};

/// What this program is started with to draw.
pub const FLAG: &str = "--draw-svg";
const TIME_MAX: Duration = Duration::from_secs(8);
/// What it says before the pixels: that it worked, its size, whether it needs a ground, and the pixels each way.
const HEAD: usize = 1 + 8 + 1 + 8;
const DRAWN: u8 = b'+';
const REFUSED: u8 = b'-';

pub(crate) const FAILED: &str = "it cannot be drawn";
pub(crate) const TOO_LONG: &str = "it takes too long to draw";

/// Draws `text` to `fit` in a process of its own, or says in a line why not. It takes its time: on a background thread.
pub fn drawn(art: Art, text: &str, fit: &Fit) -> Result<Drawing, String> {
    drawn_within(art, text, fit, TIME_MAX)
}

/// [`drawn`] with another end.
pub fn drawn_within(art: Art, text: &str, fit: &Fit, time: Duration) -> Result<Drawing, String> {
    if text.len() > TEXT_MAX {
        return Err("it is too large to be drawn".to_owned());
    }
    let failed = |err: io::Error| {
        tracing::warn!("it was not drawn: {err}");
        FAILED.to_owned()
    };
    let mut apart = Apart::start(FLAG).map_err(failed)?;
    let mut question = Vec::with_capacity(17 + text.len());
    question.push(u8::from(art == Art::Diagram));
    question.extend(fit.scale.to_le_bytes());
    question.extend(fit.least.to_le_bytes());
    question.extend(fit.width.to_le_bytes());
    question.extend(fit.height.to_le_bytes());
    question.extend(text.as_bytes());
    let answer = apart.within(time, |apart| {
        // It reads everything before it says a word. One that ended meanwhile says why it does not answer.
        if let Some(mut input) = apart.input.take() {
            let _ = input.write_all(&question);
        }
        let mut answer = Vec::new();
        let read = apart.output.by_ref().take(1 << 30).read_to_end(&mut answer);
        read.map(|_| answer)
    });
    let Some(answer) = answer else {
        return Err(TOO_LONG.to_owned());
    };
    answer.ok().and_then(read).unwrap_or_else(|| Err(FAILED.to_owned()))
}

/// The answer as it came; `None` for one that is cut short.
fn read(mut answer: Vec<u8>) -> Option<Result<Drawing, String>> {
    if *answer.first()? == REFUSED {
        return Some(Err(String::from_utf8_lossy(&answer[1..]).into_owned()));
    }
    let word = |at: usize| answer.get(at..at + 4)?.try_into().ok();
    let size = (f32::from_le_bytes(word(1)?), f32::from_le_bytes(word(5)?));
    let ground = *answer.get(9)? != 0;
    let (width, height) = (u32::from_le_bytes(word(10)?), u32::from_le_bytes(word(14)?));
    answer.drain(..HEAD);
    let whole = u64::from(width) * u64::from(height) * 4 == answer.len() as u64;
    let sound = size.0.is_finite() && size.1.is_finite() && size.0 > 0.0 && size.1 > 0.0 && width > 0;
    (whole && sound).then_some(Ok(Drawing {
        size,
        ground,
        width,
        height,
        pixels: answer,
    }))
}

/// The other side: draws what comes in and ends.
pub fn serve() -> ! {
    apart::serve(|| {
        let _end = apart::deadline(2 * TIME_MAX);
        let mut question = Vec::new();
        io::stdin().lock().read_to_end(&mut question).ok()?;
        let word = |at: usize| question.get(at..at + 4)?.try_into().ok();
        let art = match question.first()? {
            0 => Art::Svg,
            _ => Art::Diagram,
        };
        let fit = Fit {
            scale: f32::from_le_bytes(word(1)?),
            least: f32::from_le_bytes(word(5)?),
            width: u32::from_le_bytes(word(9)?),
            height: u32::from_le_bytes(word(13)?),
        };
        let drawing = draw(art, std::str::from_utf8(question.get(17..)?).ok()?, &fit);
        let mut out = io::stdout().lock();
        match drawing {
            Ok(drawing) => {
                let mut head = vec![DRAWN];
                head.extend(drawing.size.0.to_le_bytes());
                head.extend(drawing.size.1.to_le_bytes());
                head.push(u8::from(drawing.ground));
                head.extend(drawing.width.to_le_bytes());
                head.extend(drawing.height.to_le_bytes());
                out.write_all(&head).and_then(|()| out.write_all(&drawing.pixels))
            }
            Err(why) => out.write_all(&[REFUSED]).and_then(|()| out.write_all(why.as_bytes())),
        }
        .and_then(|()| out.flush())
        .ok()
    })
}
