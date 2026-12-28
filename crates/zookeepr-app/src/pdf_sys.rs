//! The process that draws the pages of one PDF ([`crate::pdf`]): this program once more ([`crate::apart`]). It is told the
//! file once and then asked for one page after the other, until its input ends.

use std::io::{self, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use hayro::RenderCache;

use crate::apart::{self, Apart, End};
use crate::pdf::{self, Drawn};
use crate::svg_sys::{FAILED, TOO_LONG};

/// What this program is started with to draw them.
pub const FLAG: &str = "--draw-pdf";
const OPEN_MAX: Duration = Duration::from_secs(20);
const PAGE_MAX: Duration = Duration::from_secs(10);
const DONE: u8 = b'+';
const REFUSED: u8 = b'-';
/// It keeps the glyphs of so many pages.
const CACHED: usize = 64;

/// A PDF that is open in its process.
pub struct Reader(Apart);

/// Why a page was not drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub why: String,
    /// The process ended over it: the others need a new one.
    pub gone: bool,
}

fn number(from: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    from.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

/// The answer that comes: true for what was asked, else the reason.
fn refused(from: &mut impl Read) -> io::Result<Option<String>> {
    let mut kind = [0];
    from.read_exact(&mut kind)?;
    if kind[0] == DONE {
        return Ok(None);
    }
    let length = number(from)?;
    let mut why = Vec::new();
    from.take(length.min(1 << 10).into()).read_to_end(&mut why)?;
    Ok(Some(String::from_utf8_lossy(&why).into_owned()))
}

fn refuse(to: &mut impl Write, why: &str) -> io::Result<()> {
    to.write_all(&[REFUSED])?;
    to.write_all(&(why.len() as u32).to_le_bytes())?;
    to.write_all(why.as_bytes())
}

impl Reader {
    /// Opens the PDF `data`: the size of every page in points. It takes its time, as [`Reader::draw`] does: on a background
    /// thread. `started` is told how to end it before that.
    pub fn open(data: &[u8], started: impl FnOnce(End)) -> Result<(Reader, Vec<(f32, f32)>), String> {
        let failed = |err: io::Error| {
            tracing::warn!("a PDF was not opened: {err}");
            FAILED.to_owned()
        };
        let mut apart = Apart::start(FLAG).map_err(failed)?;
        started(apart.end());
        let opened = apart.within(OPEN_MAX, |apart| {
            let mut pipe = apart.input.as_ref().ok_or(io::ErrorKind::BrokenPipe)?;
            pipe.write_all(&(data.len() as u64).to_le_bytes())?;
            pipe.write_all(data)?;
            let from = &mut apart.output;
            if let Some(why) = refused(from)? {
                return Ok(Err(why));
            }
            let mut sizes = vec![0; number(from)? as usize * 8];
            from.read_exact(&mut sizes)?;
            let side = |bytes: &[u8]| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            Ok(Ok(sizes
                .chunks(8)
                .map(|size| (side(&size[..4]), side(&size[4..])))
                .collect()))
        });
        let sizes: io::Result<Result<Vec<_>, String>> = opened.ok_or("it takes too long to open")?;
        let sizes = sizes.map_err(failed)??;
        Ok((Reader(apart), sizes))
    }

    pub fn end(&self) -> End {
        self.0.end()
    }

    /// Draws page `page`, counted from 0, `width` device pixels wide.
    pub fn draw(&mut self, page: u32, width: u32) -> Result<Drawn, Failure> {
        self.draw_within(page, width, PAGE_MAX)
    }

    /// [`Reader::draw`] with another end.
    pub fn draw_within(&mut self, page: u32, width: u32, time: Duration) -> Result<Drawn, Failure> {
        let gone = |why: &str| Failure {
            why: why.to_owned(),
            gone: true,
        };
        let drawn = self.0.within(time, |apart| {
            let mut to = apart.input.as_ref().ok_or(io::ErrorKind::BrokenPipe)?;
            to.write_all(&page.to_le_bytes())?;
            to.write_all(&width.to_le_bytes())?;
            let from = &mut apart.output;
            if let Some(why) = refused(from)? {
                return Ok(Err(Failure { why, gone: false }));
            }
            let (width, height) = (number(from)?, number(from)?);
            let mut pixels = vec![0; width as usize * height as usize * 4];
            from.read_exact(&mut pixels)?;
            Ok(Ok(Drawn { width, height, pixels }))
        });
        let drawn: io::Result<_> = drawn.ok_or_else(|| gone(TOO_LONG))?;
        drawn.map_err(|_| gone(FAILED))?
    }
}

/// The other side.
pub fn serve() -> ! {
    apart::serve(|| {
        let (mut from, mut to) = (io::stdin().lock(), io::BufWriter::new(io::stdout().lock()));
        let opening = apart::deadline(2 * OPEN_MAX);
        let mut length = [0; 8];
        from.read_exact(&mut length).ok()?;
        let mut data = Vec::new();
        from.by_ref()
            .take(u64::from_le_bytes(length))
            .read_to_end(&mut data)
            .ok()?;
        let opened = catch_unwind(|| {
            let pdf = pdf::read(data)?;
            let sizes = pdf::sizes(&pdf)?;
            Ok::<_, String>((pdf, sizes))
        });
        let (pdf, sizes) = match opened.unwrap_or_else(|_| Err(FAILED.to_owned())) {
            Ok(opened) => opened,
            Err(why) => return refuse(&mut to, &why).and_then(|()| to.flush()).ok(),
        };
        to.write_all(&[DONE]).ok()?;
        to.write_all(&(sizes.len() as u32).to_le_bytes()).ok()?;
        for (width, height) in sizes {
            to.write_all(&width.to_le_bytes()).ok()?;
            to.write_all(&height.to_le_bytes()).ok()?;
        }
        to.flush().ok()?;
        drop(opening);
        let (pages, settings) = (pdf.pages(), pdf::settings());
        let (mut cache, mut cached) = (RenderCache::new(), 0);
        // Until the app closes it, or is gone.
        while let (Ok(page), Ok(width)) = (number(&mut from), number(&mut from)) {
            let _end = apart::deadline(2 * PAGE_MAX);
            let page = pages.get(page as usize);
            let draw = || page.map(|page| pdf::draw(page, &cache, &settings, width));
            let drawn = catch_unwind(AssertUnwindSafe(draw));
            cached += 1;
            if drawn.is_err() || cached == CACHED {
                (cache, cached) = (RenderCache::new(), 0);
            }
            match drawn {
                Ok(Some(drawn)) => {
                    to.write_all(&[DONE]).ok()?;
                    to.write_all(&drawn.width.to_le_bytes()).ok()?;
                    to.write_all(&drawn.height.to_le_bytes()).ok()?;
                    to.write_all(&drawn.pixels).ok()?;
                }
                _ => refuse(&mut to, FAILED).ok()?,
            }
            to.flush().ok()?;
        }
        Some(())
    })
}
