//! A watch a page keeps only while it is shown (see [`Page::on_shown`]),
//! which remembers that it went unwatched: what changed out of sight is
//! read once the page is back, rather than missed until the next change.
//! Every page that watches holds its watch in one, so the catching up
//! cannot be forgotten: [`ShownWatch::show`] answers whether it is due.
//! Tested for every page by `pages_hold_their_watches_in_a_shown_watch`.
//!
//! [`Page::on_shown`]: super::Page::on_shown

use std::time::Instant;

use crate::background::Background;

// ========================================================================
// Data Structures
// ========================================================================

/// A watch of type `W`, kept while its page is shown.
#[derive(Debug)]
pub struct ShownWatch<W> {
    /// Whether the watch was let go since the page last read, so what it
    /// watches may have changed unseen.
    missed: bool,
    state: Watching<W>,
}

/// What a page coming back into sight owes: whether it may have missed a
/// change while it was out of sight.
#[must_use = "a page shown again reads what it may have missed"]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Freshness {
    /// Watched all along, or never read: nothing was missed.
    Fresh,
    /// Unwatched since the last read: read again now.
    Stale,
}

/// Where the watch is.
#[derive(Debug)]
enum Watching<W> {
    /// Nothing watched: out of sight, not yet asked for, or not to be had.
    Idle,
    /// Being set up on a thread of its own, as a repository's watch is.
    Starting(Background<Option<W>>),
    Ready(W),
}

// ========================================================================
// ShownWatch
// ========================================================================

impl<W> ShownWatch<W> {
    /// No watch yet, nothing missed: for a page that reads when first
    /// shown, or watches from the moment it reads.
    pub fn new() -> Self {
        Self {
            missed: false,
            state: Watching::Idle,
        }
    }

    /// No watch yet, and a read owed on the first show: for a page that read
    /// before it was shown, as a file opened out of sight, or one restored
    /// without reading at all.
    pub fn stale() -> Self {
        Self {
            missed: true,
            state: Watching::Idle,
        }
    }

    /// The page went out of sight: let the watch go, or the one being set
    /// up, remembering that anything may now change unseen.
    pub fn hide(&mut self) {
        let state = std::mem::replace(&mut self.state, Watching::Idle);
        self.missed |= !matches!(state, Watching::Idle);
    }

    /// The page came into sight: watch again with what `start` gives,
    /// where nothing is watched, and say whether a change may have been
    /// missed meanwhile, which is then the page's to read.
    pub fn show(&mut self, start: impl FnOnce() -> Option<W>) -> Freshness {
        if let Watching::Idle = self.state {
            self.set(start());
        }
        self.owed()
    }

    /// As [`Self::show`], for a watch set up on a thread of its own,
    /// taken over by [`Self::adopt`] once it answers.
    pub fn show_starting(
        &mut self,
        start: impl FnOnce() -> Option<Background<Option<W>>>,
    ) -> Freshness {
        if let Watching::Idle = self.state
            && let Some(starting) = start()
        {
            self.state = Watching::Starting(starting);
        }
        self.owed()
    }

    /// Watch with `watch` from now on, in place of any watch before: a new
    /// folder, say. Nothing is missed by it.
    pub fn set(&mut self, watch: Option<W>) {
        self.state = watch.map_or(Watching::Idle, Watching::Ready);
    }

    /// Set up a watch on its own thread, in place of any watch before, as
    /// once a repository's root is known.
    pub fn set_starting(&mut self, starting: Background<Option<W>>) {
        self.state = Watching::Starting(starting);
    }

    /// Stop watching for good, without counting it a miss: the page shows
    /// nothing that changes any more.
    pub fn stop(&mut self) {
        self.state = Watching::Idle;
    }

    /// The watch, once set up.
    pub fn get(&self) -> Option<&W> {
        match &self.state {
            Watching::Ready(watch) => Some(watch),
            Watching::Idle | Watching::Starting(_) => None,
        }
    }

    /// The watch, to read from, once set up.
    pub fn get_mut(&mut self) -> Option<&mut W> {
        match &mut self.state {
            Watching::Ready(watch) => Some(watch),
            Watching::Idle | Watching::Starting(_) => None,
        }
    }

    /// Whether anything is watched, or being set up to be.
    pub fn is_watching(&self) -> bool {
        !matches!(self.state, Watching::Idle)
    }

    /// Whether a watch is being set up on its own thread.
    pub fn is_starting(&self) -> bool {
        matches!(self.state, Watching::Starting(_))
    }

    /// What is owed on coming into sight, owed once.
    fn owed(&mut self) -> Freshness {
        match std::mem::take(&mut self.missed) {
            true => Freshness::Stale,
            false => Freshness::Fresh,
        }
    }
}

impl<W: Send + 'static> ShownWatch<W> {
    /// When to look at the watch next: what `look` says of one set up, at
    /// once for one whose thread has answered, never with none.
    pub fn next_look(
        &self,
        now: Instant,
        look: impl FnOnce(&W) -> Option<Instant>,
    ) -> Option<Instant> {
        match &self.state {
            Watching::Ready(watch) => look(watch),
            Watching::Starting(starting) => starting.is_done().then_some(now),
            Watching::Idle => None,
        }
    }

    /// Take over the watch its thread set up, once it has answered: `None`
    /// while there is no answer to take, else whether a watch was had.
    pub fn adopt(&mut self) -> Option<bool> {
        let Watching::Starting(starting) = &self.state else {
            return None;
        };
        if !starting.is_done() {
            return None;
        }
        let watch = starting.poll().flatten();
        let had = watch.is_some();
        self.set(watch);
        Some(had)
    }
}

impl<W> Default for ShownWatch<W> {
    fn default() -> Self {
        Self::new()
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use super::*;

    /// The watches a page holds while shown.
    const WATCHES: [&str; 3] = ["FileWatch", "DirWatch", "TreeWatch"];

    /// Where a raw watch is allowed, and why.
    const ALLOWED: [(&str, &str); 2] = [
        // Tells its extension the file changed on every fresh watch.
        ("window/extension_host.rs", "Option<Option<FileWatch>>"),
        // Hands out the watch it starts.
        ("winter-vcs/src/watch.rs", "Background<Option<TreeWatch>>"),
    ];

    /// Every `.rs` file under `dir`, build output aside.
    fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            match path.extension() {
                Some(ext) if ext == "rs" => found.push(path),
                _ if path.is_dir() && !path.ends_with("target") => sources(&path, found),
                _ => {}
            }
        }
    }

    #[test]
    fn test_pages_hold_their_watches_in_a_shown_watch() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        sources(&crates, &mut files);
        files.retain(|path| {
            !path.ends_with(file!().trim_start_matches("crates/base/winter-model/"))
        });
        assert!(files.len() > 100, "the workspace's sources are found");
        let raw: Vec<String> = files
            .iter()
            .flat_map(|path| {
                let text = std::fs::read_to_string(path).unwrap_or_default();
                let shown = path.display().to_string();
                text.lines()
                    .filter(|line| {
                        WATCHES.iter().any(|watch| {
                            line.contains(&format!("Option<{watch}>"))
                                || line.contains(&format!("Option<watch::{watch}>"))
                        })
                    })
                    .filter(|line| !line.trim_start().starts_with("//"))
                    .filter(|line| !line.contains("fn ") && !line.contains("->"))
                    .filter(|line| {
                        !ALLOWED
                            .iter()
                            .any(|(file, held)| shown.ends_with(file) && line.contains(held))
                    })
                    .map(|line| format!("{shown}: {}", line.trim()))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(
            raw.is_empty(),
            "a watch held in an Option is not let go out of sight and caught up \
             once shown; hold it in a ShownWatch:\n{}",
            raw.join("\n")
        );
    }

    #[test]
    fn test_a_watch_let_go_out_of_sight_is_owed_a_read_once_back() {
        let mut watch = ShownWatch::new();
        assert_eq!(watch.show(|| Some(1)), Freshness::Fresh, "never read");
        watch.hide();
        assert!(!watch.is_watching(), "nothing watched out of sight");
        assert_eq!(
            watch.show(|| Some(2)),
            Freshness::Stale,
            "a change may be missed"
        );
        assert_eq!(watch.get(), Some(&2), "watching again");
        assert_eq!(watch.show(|| Some(3)), Freshness::Fresh, "owed once");
        assert_eq!(watch.get(), Some(&2), "an existing watch is kept");
    }

    #[test]
    fn test_a_page_read_before_it_was_shown_looks_again_on_its_first_show() {
        let mut watch = ShownWatch::stale();
        assert_eq!(watch.show(|| Some(1)), Freshness::Stale);
        assert_eq!(watch.show(|| Some(1)), Freshness::Fresh);
    }

    #[test]
    fn test_hiding_with_nothing_watched_misses_nothing() {
        let mut watch: ShownWatch<u8> = ShownWatch::new();
        watch.hide();
        assert_eq!(watch.show(|| None), Freshness::Fresh);
        watch.set(Some(1));
        watch.stop();
        watch.hide();
        assert_eq!(watch.show(|| None), Freshness::Fresh, "stopped on purpose");
    }

    #[test]
    fn test_a_watch_let_go_while_being_set_up_is_owed_a_read_too() {
        let mut watch: ShownWatch<u8> = ShownWatch::new();
        watch.set_starting(Background::start("test", |_| Some(1)));
        watch.hide();
        let shown = watch.show_starting(|| Some(Background::start("test", |_| Some(2))));
        assert_eq!(shown, Freshness::Stale);
        let deadline = Instant::now() + Duration::from_secs(5);
        while watch.adopt().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(watch.get(), Some(&2), "taken over once set up");
    }
}
