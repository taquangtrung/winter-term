//! Raster images decoded off the window's thread, each sampled down to about
//! the size it is shown: a photo many times its pane's size costs the window
//! neither a pause while it decodes nor a texture of its full size.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use image::{ImageReader, Limits, RgbaImage};
use winter_base::wake::wake_window;

// ========================================================================
// Constants
// ========================================================================

/// The widest and tallest raster image decoded at all. Images come from
/// whatever a program prints, so a few hundred bytes of PNG must not be let
/// claim gigabytes on its way to the screen.
const MAX_DECODE_DIM: u32 = 16384;

/// The most memory one raster decode may take.
const MAX_DECODE_ALLOC: u64 = 256 * 1024 * 1024;

/// The most times an image is halved: [`MAX_DECODE_DIM`] halved this often
/// is a pixel.
const MAX_HALVINGS: u32 = 14;

// ========================================================================
// Data Structures
// ========================================================================

/// What drawing something that may need decoding first comes to.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Decoding<T> {
    /// Drawn, or decoded and ready to draw.
    Done(T),
    /// It cannot be drawn.
    Failed,
    /// Still decoding; the window is woken when it is ready.
    Waiting,
}

/// An image decoded and sampled down.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Decoded {
    /// The image's own size, before it was sampled down.
    pub natural: (u32, u32),
    /// The pixels to upload.
    pub rgba: RgbaImage,
}

/// Decodes raster images on threads of their own, one at a time for each
/// texture, and holds what they decoded until it is taken.
pub(crate) struct RasterDecoder {
    /// The decode asked for each texture: running, or finished and not yet
    /// taken. A failed one stays, so it is not tried again every frame.
    jobs: HashMap<u64, Job>,
    /// What the threads finished.
    receiver: Receiver<Finished>,
    /// Cloned into each thread.
    sender: Sender<Finished>,
}

/// One decode asked for: of which bytes, halved how often, and how far along.
struct Job {
    bytes: Arc<[u8]>,
    halvings: u32,
    state: JobState,
}

/// How far a decode is.
enum JobState {
    /// Finished: what it decoded, `None` when the bytes are no image.
    Done(Option<Decoded>),
    Running,
}

/// What a thread hands back: the decode it was asked for and what came of it.
struct Finished {
    bytes: Arc<[u8]>,
    halvings: u32,
    id: u64,
    result: Option<Decoded>,
}

// ========================================================================
// Decoding
// ========================================================================

impl<T> Decoding<T> {
    /// What it came to, with what was done changed by `f`.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Decoding<U> {
        match self {
            Self::Done(done) => Decoding::Done(f(done)),
            Self::Failed => Decoding::Failed,
            Self::Waiting => Decoding::Waiting,
        }
    }
}

// ========================================================================
// RasterDecoder
// ========================================================================

impl Default for RasterDecoder {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Self {
            jobs: HashMap::new(),
            receiver,
            sender,
        }
    }
}

impl RasterDecoder {
    /// `bytes` decoded for texture `id`, halved `halvings` times and kept
    /// within `max_side` pixels a side: handed over once it is ready, and
    /// started on a thread of its own the first time it is asked for. While
    /// another decode for `id` runs, this one waits for it to finish.
    pub fn decode(
        &mut self,
        id: u64,
        bytes: &Arc<[u8]>,
        halvings: u32,
        max_side: u32,
    ) -> Decoding<Decoded> {
        self.collect();
        match self.jobs.get(&id) {
            Some(job) if matches!(job.state, JobState::Running) => return Decoding::Waiting,
            Some(job) if Arc::ptr_eq(&job.bytes, bytes) && job.halvings == halvings => {
                if matches!(job.state, JobState::Done(None)) {
                    return Decoding::Failed;
                }
                if let Some(Job {
                    state: JobState::Done(Some(decoded)),
                    ..
                }) = self.jobs.remove(&id)
                {
                    return Decoding::Done(decoded);
                }
            }
            _ => {}
        }
        self.start(id, bytes.clone(), halvings, max_side);
        Decoding::Waiting
    }

    /// Take in what the threads finished, and say whether any of it is
    /// still wanted, so the window draws again to show it.
    pub fn collect(&mut self) -> bool {
        let mut news = false;
        while let Ok(finished) = self.receiver.try_recv() {
            let Some(job) = self.jobs.get_mut(&finished.id) else {
                continue;
            };
            let asked = Arc::ptr_eq(&job.bytes, &finished.bytes)
                && job.halvings == finished.halvings
                && matches!(job.state, JobState::Running);
            if asked {
                job.state = JobState::Done(finished.result);
                news = true;
            }
        }
        news
    }

    /// Let go of what was asked for texture `id`: a decode still running is
    /// thrown away when it finishes.
    pub fn forget(&mut self, id: u64) {
        self.jobs.remove(&id);
    }

    /// Decode `bytes` for `id` on a thread of its own, waking the window
    /// when it is done.
    fn start(&mut self, id: u64, bytes: Arc<[u8]>, halvings: u32, max_side: u32) {
        let sender = self.sender.clone();
        let job = Job {
            bytes: bytes.clone(),
            halvings,
            state: JobState::Running,
        };
        self.jobs.insert(id, job);
        let spawned = thread::Builder::new()
            .name("winter-decode".into())
            .spawn(move || {
                let result = decode_reduced(&bytes, halvings, max_side);
                let finished = Finished {
                    bytes,
                    halvings,
                    id,
                    result,
                };
                if sender.send(finished).is_ok() {
                    wake_window();
                }
            });
        if spawned.is_err()
            && let Some(job) = self.jobs.get_mut(&id)
        {
            job.state = JobState::Done(None);
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The size encoded image `bytes` declares, read from its header alone, or
/// `None` for bytes that are no image.
pub(crate) fn raster_size(bytes: &[u8]) -> Option<(u32, u32)> {
    ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
        .filter(|&(width, height)| width > 0 && height > 0)
}

/// How many times an image `natural` big can be halved and still have at
/// least the pixels it is shown at, `shown`, along each side.
pub(crate) fn halvings(natural: (f32, f32), shown: (f32, f32)) -> u32 {
    let ratio = (natural.0 / shown.0).min(natural.1 / shown.1);
    match ratio.is_finite() && ratio >= 2.0 {
        true => (ratio.log2().floor() as u32).min(MAX_HALVINGS),
        false => 0,
    }
}

/// `encoded` decoded, halved `halvings` times, and kept within `max_side`
/// pixels a side, or `None` when it is no image or too large to take.
fn decode_reduced(encoded: &[u8], halvings: u32, max_side: u32) -> Option<Decoded> {
    let image = decode_limited(encoded)?;
    let natural = image.dimensions();
    let divisor = 1u32 << halvings.min(MAX_HALVINGS);
    let reduced = |side: u32| side.div_ceil(divisor).max(1);
    let image = match halvings {
        0 => image,
        _ => image::imageops::thumbnail(&image, reduced(natural.0), reduced(natural.1)),
    };
    // A texture past the GPU's limit is a validation error, and one image
    // must not be able to take every window down: it is drawn smaller.
    let rgba = fit_within(image, max_side);
    Some(Decoded { natural, rgba })
}

/// Decode `encoded` as a raster image within [`MAX_DECODE_DIM`] and
/// [`MAX_DECODE_ALLOC`], or `None` when it is no image or too large to take.
fn decode_limited(encoded: &[u8]) -> Option<RgbaImage> {
    let mut reader = ImageReader::new(Cursor::new(encoded))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODE_DIM);
    limits.max_image_height = Some(MAX_DECODE_DIM);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    Some(reader.decode().ok()?.into_rgba8())
}

/// `image` scaled down, keeping its shape, so neither side exceeds `max`
/// pixels; as it is when it already fits.
fn fit_within(image: RgbaImage, max: u32) -> RgbaImage {
    let (width, height) = image.dimensions();
    if width <= max && height <= max {
        return image;
    }
    let scale = f64::from(max) / f64::from(width.max(height));
    let fitted = |side: u32| ((f64::from(side) * scale).floor() as u32).clamp(1, max);
    image::imageops::thumbnail(&image, fitted(width), fitted(height))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// The longest a test waits for a decode thread.
    const DECODE_WAIT: Duration = Duration::from_secs(10);

    /// A `width` x `height` PNG.
    fn png(width: u32, height: u32) -> Arc<[u8]> {
        let mut bytes = Vec::new();
        RgbaImage::new(width, height)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("encode");
        bytes.into()
    }

    /// What `decoder` comes to for `id` once its thread has finished.
    fn decoded(
        decoder: &mut RasterDecoder,
        id: u64,
        bytes: &Arc<[u8]>,
        halvings: u32,
    ) -> Decoding<Decoded> {
        let start = Instant::now();
        loop {
            match decoder.decode(id, bytes, halvings, 8192) {
                Decoding::Waiting if start.elapsed() < DECODE_WAIT => thread::yield_now(),
                other => return other,
            }
        }
    }

    #[test]
    fn test_an_image_is_halved_while_it_keeps_the_pixels_it_is_shown_at() {
        assert_eq!(
            halvings((6000.0, 4000.0), (1200.0, 800.0)),
            2,
            "1500 x 1000"
        );
        assert_eq!(halvings((6000.0, 4000.0), (3000.0, 2000.0)), 1);
        assert_eq!(
            halvings((6000.0, 4000.0), (3001.0, 2000.0)),
            0,
            "never fewer"
        );
        assert_eq!(
            halvings((640.0, 480.0), (1920.0, 1080.0)),
            0,
            "never larger"
        );
        assert_eq!(halvings((0.0, 0.0), (100.0, 100.0)), 0, "size not known");
        assert_eq!(halvings((100.0, 100.0), (0.0, 0.0)), 0, "shown at nothing");
    }

    #[test]
    fn test_a_decode_is_waited_for_then_handed_over_halved_once() {
        let mut decoder = RasterDecoder::default();
        let bytes = png(40, 30);
        assert_eq!(decoder.decode(1, &bytes, 1, 8192), Decoding::Waiting);
        let Decoding::Done(done) = decoded(&mut decoder, 1, &bytes, 1) else {
            panic!("decoded");
        };
        assert_eq!(done.natural, (40, 30));
        assert_eq!(done.rgba.dimensions(), (20, 15));
        assert_eq!(
            decoder.decode(1, &bytes, 1, 8192),
            Decoding::Waiting,
            "handed over once: asked again, it is decoded again"
        );
    }

    #[test]
    fn test_bytes_that_are_no_image_fail_once_and_stay_failed() {
        let mut decoder = RasterDecoder::default();
        let junk: Arc<[u8]> = Arc::from(&b"not an image"[..]);
        assert_eq!(decoded(&mut decoder, 7, &junk, 0), Decoding::Failed);
        assert_eq!(
            decoder.decode(7, &junk, 0, 8192),
            Decoding::Failed,
            "not tried again"
        );
        decoder.forget(7);
        assert!(decoder.jobs.is_empty());
    }

    #[test]
    fn test_new_bytes_for_a_texture_are_decoded_anew() {
        let mut decoder = RasterDecoder::default();
        let first = png(8, 8);
        assert!(matches!(
            decoded(&mut decoder, 3, &first, 0),
            Decoding::Done(_)
        ));
        let second = png(16, 4);
        let Decoding::Done(done) = decoded(&mut decoder, 3, &second, 0) else {
            panic!("decoded");
        };
        assert_eq!(done.natural, (16, 4));
    }

    #[test]
    fn test_an_image_s_size_is_read_from_its_header() {
        assert_eq!(raster_size(&png(300, 200)), Some((300, 200)));
        assert_eq!(raster_size(b"not an image"), None);
    }

    #[test]
    fn test_an_image_past_the_texture_limit_is_drawn_smaller_not_refused() {
        let wide = RgbaImage::new(9000, 30);
        let fitted = fit_within(wide, 8192);
        assert_eq!(
            fitted.dimensions(),
            (8192, 27),
            "shape kept, within the limit"
        );
        let small = RgbaImage::new(10, 10);
        assert_eq!(fit_within(small, 8192).dimensions(), (10, 10));
    }

    #[test]
    fn test_a_decode_past_the_size_limit_is_refused() {
        assert!(decode_limited(&png(MAX_DECODE_DIM + 1, 1)).is_none());
        assert_eq!(
            decode_limited(&png(4, 4)).map(|i| i.dimensions()),
            Some((4, 4))
        );
    }
}
