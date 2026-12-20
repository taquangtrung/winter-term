//! Opening what the terminal points at (`gx`, `M-.`), rooting Find File
//! there, and reading the pane's working directory back out (the palette's
//! "Clipboard: Copy Working Directory").
//!
//! Resolution mirrors what a mouse click would act on, so the keyboard and the
//! pointer can't disagree about what counts as a link: an OSC 8 hyperlink under
//! the cursor first (its target only exists in the escape sequence), then the
//! first plain URL whose span the cursor rests on, then a file reference
//! (`src/foo.rs:42:10`, `notes.txt`) resolved against the pane's OSC 7 cwd,
//! and finally a quoted string taken whole: the only way a path containing
//! spaces resolves at all.

use std::path::PathBuf;

use winter_base::paths::is_local_host;
use winter_emulator::Grid;

use winter_model::editor;
use winter_model::layout::TabId;
use winter_model::path::{clean_path, expand_home};
use winter_terminal::session::{Terminal, is_os_openable};

use super::App;
use super::vim::line_chars;
use crate::render::LinkRun;
use crate::window::editor::EditorKind;
use crate::window::terminal::notice::{Failure, TerminalNotice};

/// The URL pattern, deliberately narrower than a full URL grammar: it only has
/// to find what a terminal actually prints. Trailing sentence punctuation is
/// trimmed separately (see [`strip_trailing_url_punct`]).
const URL_REGEX: &str = r#"\b(?:https?|file)://[^\s<>"'`|(){}\[\]]+"#;

// ========================================================================
// Data Structures
// ========================================================================

/// The link under the pointer: what a click opens, and the cells it covers,
/// which the renderer lights.
#[derive(Debug, PartialEq)]
pub(in crate::window) struct HoveredLink {
    pub(in crate::window) runs: Vec<LinkRun>,
    pub(in crate::window) url: String,
}

/// What `gx` resolved to under the cursor, and how to open it: URLs go to the
/// system opener, files to the editor over the pane they were named in.
#[derive(Debug, Eq, PartialEq)]
pub(in crate::window) enum OpenTarget {
    File {
        /// The 1-based line a `path:line[:col]` suffix carried, when present.
        line: Option<usize>,
        path: PathBuf,
    },
    Url(String),
}

// ========================================================================
// Resolution
// ========================================================================

/// What `gx` should open for the cursor sitting at viewport `(row, col)`:
/// the cell's own OSC 8 hyperlink target, else the first URL / file reference
/// on the cursor's logical (possibly soft-wrapped) line whose span the cursor
/// rests on, counting a wrapping quote or bracket as part of the span, since
/// a word motion lands on exactly those. `None` when nothing under the cursor
/// resolves to something openable.
pub(in crate::window) fn resolve_open_target(
    grid: &Grid,
    row: usize,
    col: usize,
    cwd: Option<&str>,
) -> Option<OpenTarget> {
    if let Some(url) = grid.cell_link(row, col) {
        return link_target(url, cwd);
    }

    // The cursor's logical line: all rows of its soft-wrap span joined, with
    // the cursor's index translated into that joined line.
    let (first, last) = grid.wrapped_row_span(row);
    let mut line: Vec<char> = Vec::new();
    for r in first..=last {
        line.extend(line_chars(grid, r));
    }
    let idx = (first..row)
        .map(|r| line_chars(grid, r).len())
        .sum::<usize>()
        + col;

    for (start, len, url) in find_urls(&line) {
        if span_covers(&line, start, len, idx) {
            return link_target(&url, cwd);
        }
    }

    for (start, len) in token_spans(&line) {
        if !span_covers(&line, start, len, idx) {
            continue;
        }
        let token: String = line[start..start + len].iter().collect();
        if let Some(target) = resolve_file_token(&token, cwd) {
            return Some(target);
        }
    }

    // Last resort: a quoted string taken whole, so `"my notes.txt"` resolves
    // despite the space a whitespace-split token can't carry.
    if let Some((start, end)) = enclosed_quote_span(&line, idx) {
        let inner: String = line[start..end].iter().collect();
        if let Some(path) = resolve_existing_path(&inner, cwd) {
            return Some(OpenTarget::File { line: None, path });
        }
    }

    None
}

/// The link under viewport `(row, col)`: an OSC 8 hyperlink or a printed URL.
pub(in crate::window) fn find_link_at(grid: &Grid, row: usize, col: usize) -> Option<HoveredLink> {
    if let Some(url) = grid.cell_link(row, col) {
        let id = grid.visible_cell(row, col)?.style.link;
        return Some(HoveredLink {
            runs: link_id_runs(grid, id),
            url: url.to_string(),
        });
    }
    // The pointer can sit below the last row, in the slice of a row left
    // over at the pane's foot.
    if row >= grid.rows() {
        return None;
    }
    let (first, last) = grid.wrapped_row_span(row);
    let rows: Vec<Vec<char>> = (first..=last).map(|r| line_chars(grid, r)).collect();
    let line = rows.concat();
    let idx = rows[..row - first].iter().map(Vec::len).sum::<usize>() + col;
    let (start, len, url) = find_urls(&line)
        .into_iter()
        .find(|&(start, len, _)| span_covers(&line, start, len, idx))?;
    let mut runs = Vec::new();
    let mut offset = 0;
    for (r, chars) in (first..).zip(&rows) {
        let (lo, hi) = (start.max(offset), (start + len).min(offset + chars.len()));
        if lo < hi {
            runs.push(LinkRun {
                end: hi - offset,
                row: grid.to_absolute_row(r),
                start: lo - offset,
            });
        }
        offset += chars.len();
    }
    Some(HoveredLink { runs, url })
}

/// Every shown stretch of cells carrying the link `id`: an OSC 8 link may be
/// printed in pieces, and all of them light together.
fn link_id_runs(grid: &Grid, id: u16) -> Vec<LinkRun> {
    let mut runs = Vec::new();
    for row in 0..grid.rows() {
        let mut start = None;
        for col in 0..=grid.cols() {
            let linked = grid
                .visible_cell(row, col)
                .is_some_and(|cell| cell.style.link == id);
            match (linked, start) {
                (true, None) => start = Some(col),
                (false, Some(from)) => {
                    runs.push(LinkRun {
                        end: col,
                        row: grid.to_absolute_row(row),
                        start: from,
                    });
                    start = None;
                }
                _ => {}
            }
        }
    }
    runs
}

/// Trim the sentence punctuation that surrounds a printed URL far more often
/// than it belongs to one (`https://x.com/a,`: the comma is the sentence's).
fn strip_trailing_url_punct(url: &str) -> &str {
    url.trim_end_matches(['.', ',', ';', ':', '!', '?'])
}

/// What a hyperlink opens: a `file://` one, the local file it names, or
/// nothing when it names none (never the OS opener, which would fetch or
/// launch a remote one); any other, the URL itself.
fn link_target(url: &str, cwd: Option<&str>) -> Option<OpenTarget> {
    match url.starts_with("file://") {
        true => resolve_file_url(url, cwd),
        false => Some(OpenTarget::Url(url.to_string())),
    }
}

/// Parse a `file://` URL into an [`OpenTarget::File`] if it names this
/// machine (no host, `localhost`, or this machine's own name, as
/// `ls --hyperlink` writes it) and the path exists, extracting any
/// `#L<line>` fragment.
fn resolve_file_url(url: &str, cwd: Option<&str>) -> Option<OpenTarget> {
    let stripped = url.strip_prefix("file://")?;
    let (host, rest) = stripped.split_at(stripped.find('/').unwrap_or(stripped.len()));
    if !is_local_host(host) {
        return None;
    }
    let path_and_frag = rest;
    let (raw_path, frag) = match path_and_frag.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (path_and_frag, None),
    };
    let line = frag.and_then(|f| {
        let f = f.strip_prefix('L').unwrap_or(f);
        let num_str = f.split('-').next().unwrap_or(f);
        num_str.parse::<usize>().ok()
    });
    let decoded = percent_decode(raw_path);
    #[cfg(windows)]
    let decoded = if decoded.starts_with('/') && decoded.chars().nth(2) == Some(':') {
        decoded[1..].to_string()
    } else {
        decoded
    };
    let path = resolve_existing_path(&decoded, cwd)?;
    Some(OpenTarget::File { line, path })
}

fn percent_decode(s: &str) -> String {
    let mut bytes = Vec::new();
    let mut chars = s.as_bytes().iter();
    while let Some(&b) = chars.next() {
        if b == b'%' {
            let h1 = chars.next().copied();
            let h2 = chars.next().copied();
            if let (Some(h1), Some(h2)) = (h1, h2)
                && let Ok(byte) =
                    u8::from_str_radix(std::str::from_utf8(&[h1, h2]).unwrap_or(""), 16)
            {
                bytes.push(byte);
                continue;
            }
        }
        bytes.push(b);
    }
    String::from_utf8_lossy(&bytes).to_string()
}

/// Every URL in `line` as a `(start, len, url)` char-index span, trailing
/// punctuation trimmed from both the span and the returned URL.
fn find_urls(line: &[char]) -> Vec<(usize, usize, String)> {
    let text: String = line.iter().collect();
    let Ok(re) = regex::Regex::new(URL_REGEX) else {
        return vec![];
    };
    re.find_iter(&text)
        .filter_map(|m| {
            let url = strip_trailing_url_punct(m.as_str());
            if url.len() < m.as_str().len() {
                // The trimmed tail was punctuation of the sentence, not the
                // URL; only return a hit when something printable remains.
                if url.is_empty() {
                    return None;
                }
            }
            let start = text[..m.start()].chars().count();
            let len = url.chars().count();
            Some((start, len, url.to_string()))
        })
        .collect()
}

/// Whether the cursor at `idx` counts as resting on the span `[start,
/// start+len)`: inside it, or one character out on a wrapping quote or
/// bracket: a word motion lands on exactly those, and a click there is
/// surely meant for the span.
fn span_covers(line: &[char], start: usize, len: usize, idx: usize) -> bool {
    let end = start + len;
    if idx >= start && idx < end {
        return true;
    }
    let is_wrap = |c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>'
        )
    };
    (idx == start.saturating_sub(1) && idx < line.len() && is_wrap(line[idx]))
        || (idx == end && idx < line.len() && is_wrap(line[idx]))
}

/// Maximal whitespace-free runs of `line`, trimmed of the quotes, brackets,
/// and trailing sentence punctuation that wrap them in prose, as char-index
/// spans `(start, len)`.
fn token_spans(line: &[char]) -> Vec<(usize, usize)> {
    let is_space = |c: char| c.is_whitespace();
    let leading = |c: char| matches!(c, '"' | '\'' | '`' | '(' | '[' | '{' | '<');
    let trailing = |c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | ')' | ']' | '}' | '>' | '.' | ',' | ';' | ':' | '!' | '?'
        )
    };
    let mut spans = Vec::new();
    let mut i = 0;
    while i < line.len() {
        if is_space(line[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < line.len() && !is_space(line[i]) {
            i += 1;
        }
        let mut s = start;
        let mut e = i;
        while s < e && leading(line[s]) {
            s += 1;
        }
        while e > s && trailing(line[e - 1]) {
            e -= 1;
        }
        if e > s {
            spans.push((s, e - s));
        }
    }
    spans
}

/// Split a `path:line` or `path:line:col` suffix (ripgrep, gcc, cargo output)
/// off `token`, returning the path and its 1-based line. A token with no
/// numeric suffix is returned whole with `None`.
fn parse_file_ref(token: &str) -> (String, Option<usize>) {
    let Ok(re) = regex::Regex::new(r"^(.+?):(\d+)(?::\d+)?$") else {
        return (token.to_string(), None);
    };
    match re.captures(token) {
        Some(caps) => {
            let path = caps.get(1).expect("capture group 1").as_str();
            let line = caps
                .get(2)
                .expect("capture group 2")
                .as_str()
                .parse()
                .unwrap_or(1);
            (path.to_string(), Some(line))
        }
        None => (token.to_string(), None),
    }
}

/// Resolve `raw` to an existing path: `~` expanded, absolute as-is, else
/// joined onto `cwd`, with `.` and `..` resolved. `None` when the result
/// doesn't exist: a guess that resolves to nothing is not openable.
pub(in crate::window) fn resolve_existing_path(raw: &str, cwd: Option<&str>) -> Option<PathBuf> {
    let path = expand_home(raw);
    let resolved = match cwd {
        Some(cwd) if !path.is_absolute() => PathBuf::from(cwd).join(path),
        _ => path,
    };
    let resolved = clean_path(&resolved);
    resolved.exists().then_some(resolved)
}

/// The file reference `token` names, resolved against `cwd`: `path`,
/// `path:line`, or `path:line:col`. `None` when it names nothing on disk.
fn resolve_file_token(token: &str, cwd: Option<&str>) -> Option<OpenTarget> {
    let (path_str, line) = parse_file_ref(token);
    let path = resolve_existing_path(&path_str, cwd)?;
    Some(OpenTarget::File { line, path })
}

/// What the shell's own cursor at viewport `(row, col)` rests on, or sits
/// just past: typing leaves the cursor one cell after the word just typed,
/// so `vim src/main.rs█` still names `src/main.rs`.
fn resolve_target_near(
    grid: &Grid,
    row: usize,
    col: usize,
    cwd: Option<&str>,
) -> Option<OpenTarget> {
    resolve_open_target(grid, row, col, cwd).or_else(|| {
        let before = col.checked_sub(1)?;
        resolve_open_target(grid, row, before, cwd)
    })
}

/// Selected text read as one file reference, trimmed of the whitespace and
/// quotes a drag tends to catch along with it.
fn resolve_selected_target(text: &str, cwd: Option<&str>) -> Option<OpenTarget> {
    let token = text.trim().trim_matches(['"', '\'', '`']);
    if token.is_empty() || token.contains('\n') {
        return None;
    }
    resolve_file_token(token, cwd)
}

/// The rightmost file reference on the last non-blank viewport row at or
/// above `bottom`: the latest thing printed, when nothing points anywhere.
fn resolve_last_line_target(grid: &Grid, bottom: usize, cwd: Option<&str>) -> Option<OpenTarget> {
    let line = (0..=bottom)
        .rev()
        .map(|row| line_chars(grid, row))
        .find(|chars| chars.iter().any(|c| !c.is_whitespace()))?;
    token_spans(&line)
        .into_iter()
        .rev()
        .find_map(|(start, len)| {
            let token: String = line[start..start + len].iter().collect();
            resolve_file_token(&token, cwd)
        })
}

/// The innermost `[quote, quote)` span containing `idx`, as an inclusive
/// char-index pair `(inner_start, inner_end)`. `None` when the cursor isn't
/// between a pair of matching quotes on the line.
fn enclosed_quote_span(line: &[char], idx: usize) -> Option<(usize, usize)> {
    let quotes = ['"', '\'', '`'];
    let mut best: Option<(usize, usize)> = None;
    for &q in &quotes {
        let positions: Vec<usize> = line
            .iter()
            .enumerate()
            .filter(|&(_, &c)| c == q)
            .map(|(i, _)| i)
            .collect();
        for pair in positions.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if idx > a && idx < b {
                let inner = (a + 1, b);
                let narrower = |x: (usize, usize), y: (usize, usize)| (x.1 - x.0) < (y.1 - y.0);
                if best.is_none_or(|cur| narrower(inner, cur)) {
                    best = Some(inner);
                }
            }
        }
    }
    best
}

// ========================================================================
// App: open under cursor, copy cwd
// ========================================================================

impl App {
    /// What the focused terminal points at, for the commands that act on a
    /// path in its text (`gx`, `M-.`, Find File), tried in order:
    ///
    /// 1. The Normal/Visual cursor, when there is one: it is placed on
    ///    purpose, so nothing else is guessed at when it rests on nothing.
    /// 2. The mouse selection in this pane, read as one reference.
    /// 3. The shell's own cursor, on or just past a reference.
    /// 4. The rightmost reference on the last non-blank line above it.
    ///
    /// URLs count wherever a cursor rests; the last-line scan finds files and
    /// directories only. An editor tab points at nothing:
    /// the terminal text underneath is not what the user is looking at.
    pub(in crate::window) fn target_at_point(&self, focused: TabId) -> Option<OpenTarget> {
        if self.open_tabs.is_page(&focused) {
            return None;
        }
        let terminal = self.open_tabs.terminal(&focused)?;
        let cwd = terminal.cwd();
        let cwd = cwd.as_deref();
        let grid = terminal.grid();
        if let Some((row, col)) = self.nav_cursor(focused) {
            return resolve_open_target(grid, row, col, cwd);
        }
        let selected = self
            .term
            .selection
            .span
            .as_ref()
            .filter(|span| span.tab == focused)
            .and_then(|_| self.selected_text());
        if let Some(target) = selected.and_then(|text| resolve_selected_target(&text, cwd)) {
            return Some(target);
        }
        // The shell's cursor is only on screen when the view is not scrolled
        // back; scrolled back, the last line the user can see stands in.
        let bottom = match grid.scroll_offset() {
            0 => {
                let (row, col) = grid.cursor();
                if let Some(target) = resolve_target_near(grid, row, col, cwd) {
                    return Some(target);
                }
                row
            }
            _ => grid.rows().saturating_sub(1),
        };
        resolve_last_line_target(grid, bottom, cwd)
    }

    /// Where the file browser opens: the place the focused terminal points
    /// at (see [`Self::target_at_point`]), a directory or a file to start
    /// on, else the working directory (an editor's own, when the focused tab
    /// is an editor). A Dir tab answers with the directory it lists, never
    /// the row under its cursor.
    pub(in crate::window) fn browser_place_at_point(&self) -> PathBuf {
        let focused = self.input_tab();
        let listed = self
            .open_tabs
            .page(&focused)
            .filter(|slot| slot.kind == EditorKind::Dir)
            .and_then(|slot| slot.page.as_editor()?.snapshot());
        if let Some(listed) = listed {
            return listed.path;
        }
        match self.target_at_point(focused) {
            Some(OpenTarget::File { path, .. }) => path,
            Some(OpenTarget::Url(_)) | None => self.focused_start_dir(),
        }
    }

    /// `gx` and `M-.`: open what the focused terminal points at (see
    /// [`Self::target_at_point`]). A URL goes to the system opener, a
    /// directory to the dir editor, and a file to the editor at the referenced
    /// line, each over this pane.
    pub(in crate::window) fn open_under_cursor(&mut self, focused: TabId) {
        match self.target_at_point(focused) {
            Some(target) => self.open_target(target),
            None => self.notify(TerminalNotice::NothingToOpen),
        }
    }

    /// Open the hyperlink `url`, from a context menu: a local `file://` link
    /// in Winter, a web or mail link in the system opener, anything else not
    /// at all.
    pub(in crate::window) fn open_link(&mut self, url: &str) {
        let focused = self.input_tab();
        let cwd = self.open_tabs.terminal(&focused).and_then(Terminal::cwd);
        match link_target(url, cwd.as_deref()) {
            Some(target) => self.open_target(target),
            None => self.notify(TerminalNotice::NotLocalFile(url.to_string())),
        }
    }

    /// Open a resolved target: a URL in the system opener, a directory in the
    /// dir editor, a file in the editor at its referenced line.
    fn open_target(&mut self, target: OpenTarget) {
        match target {
            OpenTarget::Url(url) if !is_os_openable(&url) => {
                self.notify(TerminalNotice::NotWebLink(url.to_string()));
            }
            OpenTarget::Url(url) => match winter_base::process::open_externally(&url) {
                Ok(()) => self.notify(TerminalNotice::OpenedUrl(url.to_string())),
                Err(e) => self.notify(TerminalNotice::UrlFailed(Failure {
                    error: e.to_string(),
                    what: url.to_string(),
                })),
            },
            // Over the pane rather than in a tab of its own: the reference was
            // printed by whatever is running here, and closing the file puts
            // the user back in front of it with their place kept.
            OpenTarget::File { path, .. } if path.is_dir() => self.open_dir_editor_at(path),
            OpenTarget::File { path, line } => {
                let target = match line {
                    Some(line) => editor::OpenTarget::at_line(path, line),
                    None => editor::OpenTarget::file(path),
                };
                self.open_path_editor(target);
            }
        }
    }

    /// Ctrl+click: open the file, directory, or URL printed under the pointer at
    /// `(x, y)`, returning whether an openable target was found.
    pub(in crate::window) fn open_file_at_pixel(&mut self, x: f32, y: f32) -> bool {
        let Some((tab_id, rect)) = self.pane_at_pixel(x, y) else {
            return false;
        };
        // An editor tab has no terminal text to point at.
        if self.open_tabs.is_page(&tab_id) {
            return false;
        }
        let Some(terminal) = self.open_tabs.terminal(&tab_id) else {
            return false;
        };
        let (row, col) = self.pixel_to_cell(x, y, rect);
        let cwd = terminal.cwd();
        match resolve_open_target(terminal.grid(), row, col, cwd.as_deref()) {
            Some(target) => {
                // The editor opens over the focused pane, which the click makes
                // the one it landed in.
                self.set_focus(tab_id);
                self.open_target(target);
                true
            }
            None => false,
        }
    }

    /// Run a command in a new tab with a real PTY, for work that needs a
    /// terminal: an editor, or a git command that prompts.
    pub(in crate::window) fn spawn_in_tab(&mut self, request: winter_model::editor::SpawnRequest) {
        let mut command = winter_pty::CommandBuilder::new(&request.program);
        for arg in &request.args {
            command.arg(arg);
        }
        command.cwd(&request.cwd);
        self.spawn_command_tab(command, &request.program);
    }

    /// Open `path` in a new tab running `$VISUAL` / `$EDITOR` (falling back
    /// to `vi`), positioned at `line` when the reference carried one. Winter
    /// owns the PTY, so the editor gets a real terminal: no detached spawn.
    pub(in crate::window) fn open_file_in_new_tab(&mut self, path: PathBuf, line: Option<usize>) {
        self.record_recent_file(&path);
        let editor = std::env::var("VISUAL")
            .or_else(|_| std::env::var("EDITOR"))
            .unwrap_or_else(|_| "vi".to_string());
        let mut command = winter_pty::CommandBuilder::new(&editor);
        if let Some(line) = line {
            command.arg(format!("+{line}"));
        }
        command.arg(&path);
        if let Some(dir) = path.parent() {
            command.cwd(dir);
        }
        self.spawn_command_tab(command, &editor);
    }

    /// Open a new tab running `command` under its own PTY, reporting by name
    /// when it cannot be started.
    pub(in crate::window) fn spawn_command_tab(
        &mut self,
        command: winter_pty::CommandBuilder,
        name: &str,
    ) {
        let id = self.alloc_tab_id();
        let (cols, rows) = self.renderer.as_ref().map(|r| r.grid_size()).unwrap_or((
            crate::window::DEFAULT_COLS as usize,
            crate::window::DEFAULT_ROWS as usize,
        ));
        let scrollback = self
            .config
            .scrollback_lines
            .unwrap_or(winter_emulator::MAX_SCROLLBACK);
        match Terminal::with_command(cols.max(1), rows.max(1), command, scrollback) {
            Ok(mut terminal) => {
                // A command run for the user (an editor, a git command that
                // prompts) that fails keeps its tab, so its last output, the
                // conflict or the "command not found", is not closed away.
                terminal.keep_on_failure();
                self.push_new_tab(id, terminal);
            }
            Err(e) => self.notify(TerminalNotice::StartFailed(Failure {
                error: e.to_string(),
                what: name.to_string(),
            })),
        }
    }

    /// Copy the focused pane's working directory or active file reference to
    /// the system clipboard, formatted with `~` abbreviation and confirming
    /// in the status bar.
    pub(in crate::window) fn copy_pane_cwd(&mut self, focused: TabId) {
        let reference = self
            .open_tabs
            .page(&focused)
            .and_then(|slot| {
                slot.page
                    .as_editor()
                    .and_then(|editor| editor.file_reference())
            })
            .or_else(|| {
                self.open_tabs
                    .terminal(&focused)
                    .and_then(|p| p.cwd())
                    .map(|c| winter_model::path::format_file_reference(&c))
            })
            .unwrap_or_else(|| {
                let start_dir = self.focused_start_dir();
                winter_model::path::abbreviate_home(&start_dir)
            });

        let copied = self.input.copy_to_system(&reference);
        if copied {
            let display = reference.replace('\n', ", ");
            self.notify(TerminalNotice::CopiedReference(display));
        } else {
            self.notify(TerminalNotice::ClipboardFailed);
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use winter_base::paths::local_hostname;

    /// A grid whose viewport holds `lines`, one per row from the top, written
    /// straight into the grid (no shell, no timing).
    fn grid_from_lines(lines: &[&str]) -> Grid {
        let cols = lines
            .iter()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(20)
            .max(20)
            + 5;
        let mut grid = Grid::new(cols, lines.len().max(4));
        for (row, line) in lines.iter().enumerate() {
            grid.move_to(row, 0);
            for ch in line.chars() {
                grid.print(ch);
            }
        }
        grid.move_to(0, 0);
        grid
    }

    /// A temporary directory that removes itself on drop, so file-existence
    /// tests never leak state between runs.
    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("winter-open-test-{tag}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }

        fn touch(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, "x").expect("temp file");
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_resolves_url_under_cursor() {
        let grid = grid_from_lines(&["see https://example.com/x for more"]);
        let idx = "see ".chars().count();
        assert_eq!(
            resolve_open_target(&grid, 0, idx + 2, None),
            Some(OpenTarget::Url("https://example.com/x".to_string()))
        );
    }

    #[test]
    fn test_url_resolution_trims_trailing_punct_and_covers_wrapping_quote() {
        // The comma is the sentence's, not the URL's; and the cursor resting
        // on the closing quote still counts as being on the link: a word
        // motion lands on exactly that quote.
        let grid = grid_from_lines(&["see \"https://example.com/a,\","]);
        let line = "see \"https://example.com/a,\",";
        let quote_pos = line.chars().position(|c| c == '"').expect("quote");
        assert_eq!(
            resolve_open_target(&grid, 0, quote_pos, None),
            Some(OpenTarget::Url("https://example.com/a".to_string()))
        );
    }

    #[test]
    fn test_resolves_file_reference_with_line_col_against_cwd() {
        // `src/foo.rs:42:10` resolves against the pane's cwd (the tmp root),
        // so the nested relative path and the `:line:col` suffix both count.
        let tmp = TempDir::new("fileref");
        let src = tmp.0.join("src");
        std::fs::create_dir_all(&src).expect("src dir");
        std::fs::write(src.join("foo.rs"), "x").expect("file");
        let grid = grid_from_lines(&["error at src/foo.rs:42:10 here"]);
        let idx = "error at ".chars().count();

        assert_eq!(
            resolve_open_target(&grid, 0, idx + 3, tmp.0.to_str()),
            Some(OpenTarget::File {
                line: Some(42),
                path: src.join("foo.rs"),
            })
        );
    }

    #[test]
    fn test_resolves_plain_relative_path_and_skips_nonexistent_tokens() {
        // `missing.txt` doesn't resolve so the cursor on it yields nothing;
        // `notes.txt` does. Both sit on the same line to prove the existence
        // check filters rather than the whole line being judged at once.
        let tmp = TempDir::new("plainpath");
        tmp.touch("notes.txt");
        let grid = grid_from_lines(&["read missing.txt or notes.txt now"]);

        let missing_idx = "read ".chars().count() + 2;
        assert_eq!(
            resolve_open_target(&grid, 0, missing_idx, tmp.0.to_str()),
            None,
            "a token that resolves to nothing is not openable"
        );

        let notes_idx = "read missing.txt or ".chars().count() + 3;
        assert_eq!(
            resolve_open_target(&grid, 0, notes_idx, tmp.0.to_str()),
            Some(OpenTarget::File {
                line: None,
                path: tmp.0.join("notes.txt"),
            })
        );
    }

    #[test]
    fn test_resolves_quoted_path_with_spaces() {
        // The space inside the quotes defeats whitespace-split tokens; the
        // quoted-string fallback is the only way this resolves.
        let tmp = TempDir::new("quoted");
        tmp.touch("my notes.txt");
        let grid = grid_from_lines(&["open \"my notes.txt\" please"]);
        let idx = "open \"".chars().count() + 2;

        assert_eq!(
            resolve_open_target(&grid, 0, idx, tmp.0.to_str()),
            Some(OpenTarget::File {
                line: None,
                path: tmp.0.join("my notes.txt"),
            })
        );
    }

    #[test]
    fn test_plain_word_resolves_to_nothing() {
        let grid = grid_from_lines(&["just some prose here"]);
        assert_eq!(resolve_open_target(&grid, 0, 6, None), None);
    }

    #[test]
    fn test_parse_file_ref_variants() {
        assert_eq!(
            parse_file_ref("foo.rs:42:10"),
            ("foo.rs".to_string(), Some(42))
        );
        assert_eq!(parse_file_ref("foo.rs:7"), ("foo.rs".to_string(), Some(7)));
        assert_eq!(parse_file_ref("foo.rs"), ("foo.rs".to_string(), None));
        // A version-ish token must not lose its colon as a line number.
        assert_eq!(parse_file_ref("v1.2.3"), ("v1.2.3".to_string(), None));
    }

    #[test]
    fn test_span_covers_inside_and_wrapping_delimiters_only() {
        let line: Vec<char> = "\"abc\"".chars().collect();
        assert!(span_covers(&line, 1, 3, 2), "inside the span");
        assert!(span_covers(&line, 1, 3, 1), "span start");
        // One past the end lands on the closing quote, which counts by design,
        // the plain-letter case below is the one that must not.
        let plain: Vec<char> = "zabcz".chars().collect();
        assert!(
            !span_covers(&plain, 1, 3, 4),
            "one past the end on a plain letter does not count"
        );
        let bracketed: Vec<char> = "[ab]".chars().collect();
        assert!(
            span_covers(&bracketed, 1, 2, 3),
            "resting on the wrapping bracket counts"
        );
        let prose: Vec<char> = "x abc y".chars().collect();
        assert!(
            !span_covers(&prose, 2, 3, 1),
            "a plain letter one out does not count"
        );
    }

    #[test]
    fn test_shell_cursor_just_past_a_typed_path_still_resolves() {
        // Typing leaves the cursor one cell after the word: on the blank cell
        // itself nothing is under it, so only the step back finds the file.
        let tmp = TempDir::new("near");
        let file = tmp.touch("main.rs");
        let grid = grid_from_lines(&["$ vim main.rs"]);
        let past = "$ vim main.rs".chars().count();

        assert_eq!(resolve_open_target(&grid, 0, past, tmp.0.to_str()), None);
        assert_eq!(
            resolve_target_near(&grid, 0, past, tmp.0.to_str()),
            Some(OpenTarget::File {
                line: None,
                path: file,
            })
        );
    }

    #[test]
    fn test_last_line_scan_takes_the_rightmost_existing_path_on_the_last_printed_row() {
        // The earlier row names a file too, but only the last non-blank row
        // counts; on it, the rightmost reference that exists wins, past
        // `gone.txt`, which resolves to nothing.
        let tmp = TempDir::new("lastline");
        tmp.touch("old.txt");
        tmp.touch("first.txt");
        let second = tmp.touch("second.txt");
        let grid = grid_from_lines(&["old.txt", "first.txt second.txt:7 gone.txt", ""]);

        assert_eq!(
            resolve_last_line_target(&grid, 2, tmp.0.to_str()),
            Some(OpenTarget::File {
                line: Some(7),
                path: second,
            })
        );
        assert_eq!(
            resolve_last_line_target(&grid, 0, tmp.0.to_str()),
            Some(OpenTarget::File {
                line: None,
                path: tmp.0.join("old.txt"),
            }),
            "rows below `bottom` are not scanned"
        );
    }

    #[test]
    fn test_selected_text_resolves_through_quotes_and_dot_dot() {
        // A drag tends to catch the surrounding quotes and whitespace; a
        // `..` in the reference is resolved, not kept in the path.
        let tmp = TempDir::new("selected");
        std::fs::create_dir_all(tmp.0.join("sub")).expect("sub dir");
        let file = tmp.touch("notes.txt");
        let cwd = tmp.0.join("sub");

        assert_eq!(
            resolve_selected_target(" '../notes.txt:3' ", cwd.to_str()),
            Some(OpenTarget::File {
                line: Some(3),
                path: file,
            })
        );
        assert_eq!(
            resolve_selected_target("notes.txt\nmore", tmp.0.to_str()),
            None,
            "a multi-line selection is not one reference"
        );
    }

    #[test]
    fn test_resolves_file_url_with_line_number() {
        let tmp = TempDir::new("fileurl");
        let file = tmp.touch("source.rs");
        let url = format!("file://{}#L42-L50", file.display());
        assert_eq!(
            resolve_file_url(&url, None),
            Some(OpenTarget::File {
                line: Some(42),
                path: file,
            })
        );
    }

    #[test]
    fn test_a_file_url_naming_another_machine_opens_nothing() {
        // Handed to the OS, `file://host/share/x` would mount a share or
        // launch what it names; the link's text can claim to be anything.
        assert_eq!(
            link_target("file://attacker.example/share/x.exe", None),
            None
        );
        assert!(!is_os_openable("file:///etc/passwd"));
        assert!(is_os_openable("https://example.com"));
        // A local one, as `ls --hyperlink` writes it with this machine's name.
        let tmp = TempDir::new("fileurl-host");
        let file = tmp.touch("notes.md");
        if let Some(host) = local_hostname() {
            let url = format!("file://{host}{}", file.display());
            assert_eq!(
                link_target(&url, None),
                Some(OpenTarget::File {
                    line: None,
                    path: file,
                })
            );
        }
    }

    #[test]
    fn test_find_link_at_identifies_plain_and_file_urls() {
        let grid = grid_from_lines(&[
            "visit https://example.com/page now",
            "open file:///tmp/test.rs#L10 here",
        ]);
        let url_at = |row, col| find_link_at(&grid, row, col).map(|link| link.url);
        assert_eq!(url_at(0, 10), Some("https://example.com/page".to_string()));
        assert_eq!(url_at(1, 10), Some("file:///tmp/test.rs#L10".to_string()));
        assert_eq!(url_at(0, 0), None);
    }

    #[test]
    fn test_a_printed_url_lights_exactly_its_own_cells() {
        // The hovered URL is underlined cell by cell, so its runs must
        // cover the URL and stop short of the sentence's trailing comma.
        let grid = grid_from_lines(&["see https://a.io/x, then"]);
        let link = find_link_at(&grid, 0, 8).expect("a link");
        let row = grid.to_absolute_row(0);
        assert_eq!(
            link.runs,
            vec![LinkRun {
                end: 18,
                row,
                start: 4
            }]
        );
    }

    #[test]
    fn test_a_wrapped_url_lights_on_both_rows() {
        let mut grid = Grid::new(12, 3);
        for ch in "go https://a.io/abcdef".chars() {
            grid.print(ch);
        }
        let link = find_link_at(&grid, 1, 2).expect("a link");
        assert_eq!(link.url, "https://a.io/abcdef");
        let (top, bottom) = (grid.to_absolute_row(0), grid.to_absolute_row(1));
        assert_eq!(
            link.runs,
            vec![
                LinkRun {
                    end: 12,
                    row: top,
                    start: 3
                },
                LinkRun {
                    end: 10,
                    row: bottom,
                    start: 0
                },
            ]
        );
    }

    #[test]
    fn test_an_osc8_link_lights_every_piece_of_it() {
        let mut grid = Grid::new(20, 2);
        grid.set_active_link(Some("https://a.io"));
        grid.print('a');
        grid.print('b');
        grid.set_active_link(None);
        grid.print(' ');
        grid.set_active_link(Some("https://a.io"));
        grid.print('c');
        grid.set_active_link(None);
        let link = find_link_at(&grid, 0, 0).expect("a link");
        assert_eq!(link.url, "https://a.io");
        let row = grid.to_absolute_row(0);
        assert_eq!(
            link.runs,
            vec![
                LinkRun {
                    end: 2,
                    row,
                    start: 0
                },
                LinkRun {
                    end: 4,
                    row,
                    start: 3
                }
            ]
        );
    }
}
