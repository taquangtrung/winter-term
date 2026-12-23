//! The thread a PDF is opened and drawn on: the document is parsed there
//! once and shared with the editor, and each page asked for is drawn there, so
//! drawing never holds up the window.

use std::collections::HashSet;
use std::ops::ControlFlow;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::SystemTime;

use winter_base::wake::wake_window;
use winter_model::picture::Pixels;

use super::annotate::{Edit, Signature};
use super::document::page_text;
use super::file::{OpenError, Part, PdfFile};
use super::outline::{self, Entry};
use super::text::PageText;

// ========================================================================
// Data Structures
// ========================================================================

/// The thread drawing one document, and the two ways to talk to it.
pub struct Worker {
    /// Set when a reply worth drawing is sent, cleared as replies are taken:
    /// what tells the editor to look, so it need not look again and again.
    news: Arc<AtomicBool>,
    replies: mpsc::Receiver<Reply>,
    requests: mpsc::Sender<Request>,
}

/// What a worker opens, and how.
#[derive(Clone, Default)]
pub struct Source {
    /// The changes not saved yet, shown as saving would leave them.
    pub edits: Vec<Edit>,
    /// The pages whose text is known already, not read ahead.
    pub known_texts: HashSet<usize>,
    pub password: Option<String>,
    pub path: PathBuf,
}

/// The thread's side of the replies: each one worth drawing wakes the
/// window.
struct Teller {
    answer: mpsc::Sender<Reply>,
    news: Arc<AtomicBool>,
}

/// A page to draw, at a scale, for the layout numbered `generation`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    pub generation: u64,
    /// Whether to invert the drawn page's colors.
    pub invert: bool,
    pub page: usize,
    /// The part of the page to draw, or all of it.
    pub part: Option<Part>,
    /// Pixels a point.
    pub scale: f32,
    /// Whether it is drawn small, for the thumbnails, rather than as the
    /// page is shown.
    pub thumb: bool,
}

/// What the thread says back.
pub enum Reply {
    /// A page that could not be drawn, so it is not asked for again.
    Failed(usize),
    /// The document, or why it could not be read.
    Opened(Result<Opened, OpenError>),
    /// A page, drawn.
    Page(Drawn),
    /// A page's text, read while nothing was waiting to be drawn.
    Text(usize, PageText),
}

/// A document the thread opened: shared with the editor, which reads its text.
pub struct Opened {
    /// The bookmarks it lists its sections under.
    pub outline: Vec<Entry>,
    pub pdf: Arc<PdfFile>,
    /// The changes the file would not take, by their place in the source's.
    pub refused: Vec<usize>,
    /// Each page's size in points.
    pub sizes: Vec<(f32, f32)>,
}

/// A page the thread drew, and the request it answers.
pub struct Drawn {
    pub pixels: Arc<Pixels>,
    pub request: Request,
}

// ========================================================================
// Worker
// ========================================================================

impl Worker {
    /// Open the PDF `source` names on a thread of its own. The thread lives as
    /// long as the worker: dropping it ends the thread after the page it is
    /// drawing.
    pub fn open(source: Source) -> Self {
        let (requests, asked) = mpsc::channel();
        let (answer, replies) = mpsc::channel();
        let news = Arc::new(AtomicBool::new(false));
        let teller = Teller {
            answer,
            news: Arc::clone(&news),
        };
        let spawned = thread::Builder::new()
            .name("winter-pdf".to_string())
            .spawn(move || serve(&source, &asked, &teller));
        if spawned.is_err() {
            // No thread: say so through the channel the thread would have used.
            let (answer, failed) = mpsc::channel();
            let _ = answer.send(Reply::Opened(Err(OpenError::Unreadable(
                "no thread to read it on".to_string(),
            ))));
            news.store(true, Ordering::Release);
            return Self {
                news,
                replies: failed,
                requests,
            };
        }
        Self {
            news,
            replies,
            requests,
        }
    }

    /// Ask for a page.
    pub fn request(&self, request: Request) {
        let _ = self.requests.send(request);
    }

    /// Everything the thread has said since the last call.
    pub fn poll(&self) -> Vec<Reply> {
        // Cleared before the queue is read, so a reply sent while it is
        // being read leaves the flag set for the next look.
        self.news.store(false, Ordering::Release);
        self.replies.try_iter().collect()
    }

    /// Whether the thread has sent a reply worth drawing that is not taken
    /// yet: the document, a page, or a page that failed.
    pub fn has_news(&self) -> bool {
        self.news.load(Ordering::Acquire)
    }
}

// ========================================================================
// Teller
// ========================================================================

impl Teller {
    /// Send `reply`, waking the window for one worth drawing: a page's text
    /// is read ahead for searches and wakes nothing. Whether the editor is
    /// still there to hear it.
    fn tell(&self, reply: Reply) -> bool {
        let wakes = !matches!(reply, Reply::Text(..));
        if self.answer.send(reply).is_err() {
            return false;
        }
        if wakes {
            self.news.store(true, Ordering::Release);
            wake_window();
        }
        true
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// The thread's whole life: open the document, then draw what is asked
/// until the worker is dropped.
fn serve(source: &Source, asked: &mpsc::Receiver<Request>, answer: &Teller) {
    // A file broken in a way the library trips over is said to be so: a
    // thread that ended without a word would leave the pane blank for good.
    let opened = panic::catch_unwind(|| open(source)).unwrap_or_else(|_| {
        let why = "it is damaged in a way that cannot be read";
        Err(OpenError::Unreadable(why.to_string()))
    });
    let pdf = opened.as_ref().ok().map(|opened| Arc::clone(&opened.pdf));
    if !answer.tell(Reply::Opened(opened)) {
        return;
    }
    let Some(pdf) = pdf else {
        return;
    };
    let mut unread = (0..pdf.pages().len())
        .filter(|page| !source.known_texts.contains(page))
        .peekable();
    loop {
        // Between drawings, each page's text is read in turn, so a search
        // or a motion seldom has to read one itself: drawing what is on
        // screen comes first, and the next request is looked for after
        // every page read.
        let first = match unread.peek().copied() {
            Some(page) => match asked.try_recv() {
                Ok(request) => request,
                Err(mpsc::TryRecvError::Empty) => {
                    unread.next();
                    let text = panic::catch_unwind(AssertUnwindSafe(|| page_text(&pdf, page)));
                    if !answer.tell(Reply::Text(page, text.unwrap_or_default())) {
                        return;
                    }
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => return,
            },
            None => match asked.recv() {
                Ok(request) => request,
                Err(_) => return,
            },
        };
        let batch = std::iter::once(first).chain(asked.try_iter()).collect();
        if draw_newest(&pdf, batch, answer).is_break() {
            return;
        }
    }
}

/// The file `source` names, with its changes.
fn open(source: &Source) -> Result<Opened, OpenError> {
    let bytes =
        std::fs::read(&source.path).map_err(|error| OpenError::Unreadable(error.to_string()))?;
    // Nobody reads who made a change that is only shown.
    let signature = Signature {
        author: None,
        now: SystemTime::now(),
    };
    let password = source.password.as_deref();
    let (pdf, refused) = PdfFile::open(bytes, password, &source.edits, signature)?;
    Ok(Opened {
        outline: outline::read(&pdf),
        sizes: pdf.pages().iter().map(|placed| placed.size).collect(),
        pdf: Arc::new(pdf),
        refused,
    })
}

/// Draw what `batch` asks for, the newest first, and only for the newest
/// layout: pages scrolled past while one was drawing, or asked for at a zoom
/// since left, are not worth drawing. Breaks once nobody is listening.
fn draw_newest(pdf: &PdfFile, mut batch: Vec<Request>, answer: &Teller) -> ControlFlow<()> {
    let newest = batch.iter().map(|request| request.generation).max();
    batch.retain(|request| Some(request.generation) == newest);
    let mut seen = HashSet::new();
    for request in batch.into_iter().rev() {
        if !seen.insert((request.page, request.thumb, request.part)) {
            continue;
        }
        // A page whose drawing goes wrong takes down nothing but itself.
        let drawn = panic::catch_unwind(AssertUnwindSafe(|| match request.part {
            Some(part) => pdf.draw_part(request.page, request.scale, part),
            None => pdf.draw(request.page, request.scale),
        }));
        let reply = match drawn {
            Ok(None) => continue,
            Ok(Some(Ok(bitmap))) => {
                // Drawn over white, so every pixel is opaque.
                let mut rgba = bitmap.data;
                if request.invert {
                    invert(&mut rgba);
                }
                Reply::Page(Drawn {
                    pixels: Arc::new(Pixels {
                        height: bitmap.height,
                        rgba,
                        width: bitmap.width,
                    }),
                    request,
                })
            }
            Ok(Some(Err(_))) | Err(_) => Reply::Failed(request.page),
        };
        if !answer.tell(reply) {
            return ControlFlow::Break(());
        }
    }
    ControlFlow::Continue(())
}

/// Invert the colors of opaque pixels `rgba`, leaving their alpha.
fn invert(rgba: &mut [u8]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        for channel in &mut pixel[..3] {
            *channel = u8::MAX - *channel;
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// A one-page PDF, 200 by 100 points, black on its left half. Written
    /// with no cross-reference table: a reader rebuilds one.
    const ONE_PAGE: &str = "%PDF-1.4
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >> endobj
4 0 obj << /Length 21 >> stream
0 0 100 100 re f
endstream endobj
trailer << /Root 1 0 R >>
%%EOF
";

    fn source_at(path: &std::path::Path) -> Source {
        Source {
            path: path.to_path_buf(),
            ..Source::default()
        }
    }

    fn wait_for(worker: &Worker, mut done: impl FnMut(Reply) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if worker.poll().into_iter().any(&mut done) {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("the worker never answered");
    }

    /// Wait until `worker` says it has news.
    fn wait_for_news(worker: &Worker) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !worker.has_news() {
            assert!(Instant::now() < deadline, "the worker never told");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn test_a_drawn_page_is_news_and_text_read_ahead_is_not() {
        let path = std::env::temp_dir().join(format!("winter-pdf-news-{}.pdf", std::process::id()));
        std::fs::write(&path, ONE_PAGE).expect("a scratch PDF");
        let worker = Worker::open(source_at(&path));
        wait_for_news(&worker);
        wait_for(&worker, |reply| matches!(reply, Reply::Opened(_)));
        // The page's text is read meanwhile; it must not wake the window,
        // which would draw a frame for each page of a long document.
        thread::sleep(Duration::from_millis(200));
        assert!(!worker.has_news(), "text read ahead is no news");
        worker.request(Request {
            generation: 1,
            invert: false,
            page: 0,
            part: None,
            scale: 1.0,
            thumb: false,
        });
        wait_for_news(&worker);
        wait_for(&worker, |reply| matches!(reply, Reply::Page(_)));
        assert!(!worker.has_news(), "taken");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_a_page_is_drawn_at_the_scale_asked_for() {
        let path = std::env::temp_dir().join(format!("winter-pdf-{}.pdf", std::process::id()));
        std::fs::write(&path, ONE_PAGE).expect("a scratch PDF");
        let worker = Worker::open(source_at(&path));
        wait_for(&worker, |reply| match reply {
            Reply::Opened(opened) => {
                let sizes = opened.map(|opened| opened.sizes);
                assert_eq!(sizes, Ok(vec![(200.0, 100.0)]));
                true
            }
            Reply::Failed(_) | Reply::Page(_) | Reply::Text(..) => false,
        });
        worker.request(Request {
            generation: 1,
            invert: false,
            page: 0,
            part: None,
            scale: 2.0,
            thumb: false,
        });
        wait_for(&worker, |reply| match reply {
            Reply::Page(drawn) => {
                let pixels = &drawn.pixels;
                assert_eq!((pixels.width, pixels.height), (400, 200));
                let at = |x: usize, y: usize| pixels.rgba[(y * 400 + x) * 4];
                assert_eq!(at(10, 100), 0, "the filled left half is black");
                assert_eq!(at(390, 100), 255, "the rest is the white page");
                true
            }
            Reply::Failed(_) | Reply::Opened(_) | Reply::Text(..) => false,
        });
        worker.request(Request {
            generation: 2,
            invert: true,
            page: 0,
            part: None,
            scale: 2.0,
            thumb: false,
        });
        wait_for(&worker, |reply| match reply {
            Reply::Page(drawn) => {
                let pixels = &drawn.pixels;
                let at = |x: usize, y: usize| pixels.rgba[(y * 400 + x) * 4..][..4].to_vec();
                assert_eq!(
                    at(10, 100),
                    [255, 255, 255, 255],
                    "inverted, black is white"
                );
                assert_eq!(
                    at(390, 100),
                    [0, 0, 0, 255],
                    "and the page black, still opaque"
                );
                true
            }
            Reply::Failed(_) | Reply::Opened(_) | Reply::Text(..) => false,
        });
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn test_each_page_s_text_is_read_while_nothing_is_drawing() {
        let path = std::env::temp_dir().join(format!("winter-pdftext-{}.pdf", std::process::id()));
        std::fs::write(&path, ONE_PAGE).expect("a scratch PDF");
        let worker = Worker::open(source_at(&path));
        // The page draws a box and no text, so what comes back is a page
        // with no lines: read, rather than never sent.
        wait_for(&worker, |reply| match reply {
            Reply::Text(page, text) => {
                assert_eq!(page, 0);
                assert!(text.lines.is_empty());
                true
            }
            Reply::Failed(_) | Reply::Opened(_) | Reply::Page(_) => false,
        });
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn test_a_file_that_is_no_pdf_says_why() {
        let path = std::env::temp_dir().join(format!("winter-nopdf-{}.pdf", std::process::id()));
        std::fs::write(&path, "plain text").expect("a scratch file");
        let worker = Worker::open(source_at(&path));
        wait_for(&worker, |reply| match reply {
            Reply::Opened(opened) => {
                assert!(opened.is_err());
                true
            }
            Reply::Failed(_) | Reply::Page(_) | Reply::Text(..) => false,
        });
        std::fs::remove_file(&path).ok();
    }
}
