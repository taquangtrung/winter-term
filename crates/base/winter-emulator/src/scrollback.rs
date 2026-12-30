//! The scrollback state machine: turns semantic terminal events into a block list.
//!
//! This type is independent of `vte` and the PTY so it can be driven directly in
//! tests. The [`crate::parser`] adapter translates byte-stream escapes into the
//! method calls below.

use std::collections::HashMap;
use std::sync::Arc;

use winter_proto::{BlockId, EmitBlock, OpenBlock, PatchBlock};

use crate::block::{CommandBlock, LiveBlock, Segment};

// ============================================================================
// Constants
// ============================================================================

/// Live blocks open at once per session. Far more than any display needs;
/// past it a further `open` is ignored until one is closed.
const MAX_OPEN_LIVE_BLOCKS: usize = 1024;

/// The most of a command line a block keeps, in bytes. A program can mark
/// the start of a command and never mark its end, and everything it prints
/// after would otherwise be taken as the command, past every budget.
const MAX_COMMAND_BYTES: usize = 4096;

/// The longest working directory taken from OSC 7, in bytes: a path the
/// system could open is never longer.
const MAX_CWD_BYTES: usize = 4096;

/// The most blocks a session starts. Each is small, but a program can mark
/// prompts in a loop; past this, output carries on in the last block, whose
/// size the retention budget bounds.
const MAX_BLOCKS: usize = 50_000;

/// Budget for the output bytes one session's block list retains. A terminal is
/// expected to stay open for days, so without a ceiling a pane that streams
/// output (a log tail, a chatty build) grows until the OOM killer intervenes:
/// the GPU grid caps its own scrollback rows (`winter_emulator::MAX_SCROLLBACK`),
/// but that cap never reached this block list.
///
/// Blocks past the budget are *elided* rather than removed: their output is
/// dropped but the block itself stays, because a block's index is a stable
/// identifier held by the app layer (folds, the blocks it draws),
/// and removing entries would silently renumber every one of them.
const MAX_RETAINED_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

/// How many appended bytes may accumulate before the retention budget is
/// re-measured. Measuring is a walk of every retained block, so it is amortized
/// over this much growth rather than run on every write.
const BUDGET_CHECK_INTERVAL_BYTES: usize = 1024 * 1024;

/// What a block still being written is trimmed back to once it alone
/// outgrows [`MAX_RETAINED_OUTPUT_BYTES`]: below the budget, so trimming runs
/// once every couple of megabytes rather than on every check.
const CURRENT_BLOCK_TRIM_TARGET: usize = MAX_RETAINED_OUTPUT_BYTES / 4 * 3;

// ============================================================================
// Data Structures
// ============================================================================

/// A session's output, modeled as an ordered list of command blocks.
#[derive(Clone, Debug)]
pub struct Scrollback {
    active_link: Option<String>,
    blocks: Vec<CommandBlock>,
    cwd: Option<Arc<str>>,
    /// The host the latest OSC 7 named beside [`Self::cwd`], if it named one.
    cwd_host: Option<String>,
    /// Bytes appended since the retention budget was last measured.
    bytes_since_budget_check: usize,
    /// Index of the oldest block still holding its output. Everything below
    /// it has been elided, so eviction resumes here instead of rescanning.
    eviction_cursor: usize,
    live_indices: HashMap<BlockId, LiveIndex>,
    phase: Phase,
    /// Whether any OSC 133 mark has been seen. Distinguishes a real
    /// "command running" (`Phase::Output` reached via a `C` mark) from the
    /// construction-time default of a shell that simply never emits marks,
    /// so callers can fall back to their own heuristics when integration is
    /// absent ([`Self::shell_integration_active`]).
    saw_marks: bool,
}

/// Tracks where a live block lives in the block list so `patch`/`close` can
/// find it without scanning.
#[derive(Clone, Copy, Debug)]
struct LiveIndex {
    block_index: usize,
    segment_index: usize,
}

/// Which region of a command the stream is currently writing into. Driven by
/// OSC 133 marks; absent those, the stream stays in [`Phase::Output`] and fills a
/// single rolling block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    /// Between the command-start and output-start marks: the command line itself.
    Input,
    /// Command output (and the default when shell integration is absent).
    Output,
    /// Between the prompt-start and command-start marks: the shell prompt.
    Prompt,
}

// ============================================================================
// Scrollback
// ============================================================================

impl Scrollback {
    /// A fresh scrollback holding one empty block, ready to capture output that
    /// precedes the first prompt.
    pub fn new() -> Self {
        Self {
            active_link: None,
            blocks: vec![CommandBlock::default()],
            bytes_since_budget_check: 0,
            cwd: None,
            cwd_host: None,
            eviction_cursor: 0,
            live_indices: HashMap::new(),
            phase: Phase::Output,
            saw_marks: false,
        }
    }

    /// The command blocks captured so far, oldest first.
    pub fn blocks(&self) -> &[CommandBlock] {
        &self.blocks
    }

    /// True when the shell is waiting for user input (OSC 133 prompt or command
    /// phase). False when a process is running or shell integration is absent.
    pub fn is_at_prompt(&self) -> bool {
        matches!(self.phase, Phase::Prompt | Phase::Input)
    }

    /// Whether the stream has carried any OSC 133 mark, i.e. whether
    /// [`Self::is_at_prompt`] is a real reading rather than the default
    /// `Output` phase a shell without integration never leaves. Callers
    /// without marks to rely on should fall back to their own prompt
    /// detection instead of trusting the phase.
    pub fn shell_integration_active(&self) -> bool {
        self.saw_marks
    }

    /// The block list serialized as JSON: the `dump_session` harness prints
    /// it, and the fuzz tests compare two parses by it.
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.blocks).expect("command blocks are always serializable")
    }

    /// All plain text across every block's output, concatenated in stream order.
    /// Content blocks are skipped. Useful for search and smoke tests.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            for segment in &block.output {
                if let Segment::Text(text) = segment {
                    out.push_str(text);
                }
            }
        }
        out
    }

    pub(crate) fn print(&mut self, text: &str) {
        match self.phase {
            Phase::Input => {
                let command = &mut self.current_mut().command;
                let room = MAX_COMMAND_BYTES.saturating_sub(command.len());
                let mut take = text.len().min(room);
                while !text.is_char_boundary(take) {
                    take -= 1;
                }
                command.push_str(&text[..take]);
                self.note_growth(take);
                return;
            }
            Phase::Output => match self.active_link.clone() {
                Some(url) => {
                    self.current_mut().append_link(text, &url);
                    // A link's URL is held again on every line it spans.
                    self.note_growth(url.len());
                }
                None => self.current_mut().append_text(text),
            },
            Phase::Prompt => {}
        }
        self.note_growth(text.len());
    }

    pub(crate) fn line_break(&mut self) {
        if self.phase == Phase::Output {
            self.current_mut().append_text("\n");
            self.note_growth(1);
        }
    }

    pub(crate) fn prompt_start(&mut self) {
        if !self.current_mut().is_empty() && self.blocks.len() < MAX_BLOCKS {
            self.blocks.push(CommandBlock::default());
        }
        let cwd = self.cwd.clone();
        self.current_mut().cwd = cwd;
        self.active_link = None;
        self.saw_marks = true;
        self.phase = Phase::Prompt;
    }

    pub(crate) fn command_start(&mut self) {
        self.saw_marks = true;
        self.phase = Phase::Input;
    }

    pub(crate) fn output_start(&mut self) {
        self.saw_marks = true;
        self.phase = Phase::Output;
    }

    /// Set the newest block's command line to `command`. While a line is
    /// edited, the block takes in all the shell prints between the `B` and
    /// `C` marks, which a line editor redrawing the line (suggestions as you
    /// type, highlighting) fills with every redraw; a caller that can read
    /// the line off the screen once it is run gives the line itself.
    pub(crate) fn replace_command(&mut self, command: &str) {
        let mut take = command.len().min(MAX_COMMAND_BYTES);
        while !command.is_char_boundary(take) {
            take -= 1;
        }
        self.current_mut().command = command[..take].to_string();
    }

    pub(crate) fn command_end(&mut self, exit_code: Option<i32>) {
        self.saw_marks = true;
        self.current_mut().exit_code = exit_code;
        self.phase = Phase::Output;
    }

    pub(crate) fn set_cwd(&mut self, cwd: String) {
        if cwd.len() > MAX_CWD_BYTES {
            return;
        }
        let cwd: Arc<str> = cwd.into();
        if self.current_mut().cwd.is_none() {
            self.current_mut().cwd = Some(Arc::clone(&cwd));
        }
        self.cwd = Some(cwd);
    }

    /// The most recent working directory reported via OSC 7, if any.
    pub fn cwd(&self) -> Option<&str> {
        self.cwd.as_deref()
    }

    /// Note `host`, the machine the latest OSC 7 said its directory is on.
    pub(crate) fn set_cwd_host(&mut self, host: Option<String>) {
        self.cwd_host = host.filter(|host| host.len() <= MAX_CWD_BYTES);
    }

    /// The host the latest OSC 7 named with its directory: `None` when it
    /// named none, so the directory is taken to be this machine's.
    pub fn cwd_host(&self) -> Option<&str> {
        self.cwd_host.as_deref()
    }

    pub(crate) fn emit(&mut self, block: EmitBlock) {
        let bytes = block
            .bundle
            .mime
            .iter()
            .map(|(mime, value)| mime.len() + value.to_string().len())
            .sum();
        self.current_mut().output.push(Segment::Content(block));
        self.note_growth(bytes);
    }

    pub(crate) fn open(&mut self, open: OpenBlock) {
        let id = open.id;
        // Reject a duplicate open for an ID that's already open: installing a
        // second live segment would silently orphan the first, frozen in the
        // output and unreachable by any further patch/close for that ID once
        // `live_indices` starts pointing at the new one instead.
        if self.live_indices.contains_key(&id) {
            return;
        }
        // Every open block is tracked until closed; a program opening them
        // without end is refused past the cap rather than tracked forever.
        if self.live_indices.len() >= MAX_OPEN_LIVE_BLOCKS {
            return;
        }
        let live = LiveBlock::new(open);
        // Held twice, as opened and as patched since.
        let bytes = 2 * live.current_bytes;
        let block_index = self.blocks.len() - 1;
        let segment_index = self.current_mut().output.len();
        self.current_mut().output.push(Segment::Live(live));
        self.live_indices.insert(
            id,
            LiveIndex {
                block_index,
                segment_index,
            },
        );
        self.note_growth(bytes);
    }

    pub(crate) fn patch(&mut self, patch: PatchBlock) {
        if let Some(idx) = self.live_indices.get(&patch.id).copied()
            && let Some(Segment::Live(live)) = self
                .blocks
                .get_mut(idx.block_index)
                .and_then(|b| b.output.get_mut(idx.segment_index))
            && !live.closed
        {
            let grew = live.fold(&patch.patch);
            self.note_growth(grew);
        }
    }

    pub(crate) fn close(&mut self, id: BlockId) {
        if let Some(idx) = self.live_indices.remove(&id)
            && let Some(Segment::Live(live)) = self
                .blocks
                .get_mut(idx.block_index)
                .and_then(|b| b.output.get_mut(idx.segment_index))
        {
            live.closed = true;
        }
    }

    /// Open (`Some`) or close (`None`) the active OSC 8 hyperlink target.
    pub(crate) fn set_link(&mut self, url: Option<String>) {
        self.active_link = url;
    }

    fn current_mut(&mut self) -> &mut CommandBlock {
        self.blocks
            .last_mut()
            .expect("scrollback always retains at least one block")
    }

    /// Record `bytes` of growth and re-measure the retention budget once
    /// enough has accumulated to be worth the walk.
    fn note_growth(&mut self, bytes: usize) {
        self.bytes_since_budget_check += bytes;
        if self.bytes_since_budget_check >= BUDGET_CHECK_INTERVAL_BYTES {
            self.bytes_since_budget_check = 0;
            self.enforce_retention_budget();
        }
    }

    /// Elide the oldest blocks until retained output fits in
    /// [`MAX_RETAINED_OUTPUT_BYTES`].
    ///
    /// The block currently being written is never elided: the user is
    /// looking at it. When it alone outgrows the budget (one long-running
    /// command, or a remote shell that never marks its prompts, whose whole
    /// session is one block), its oldest text is trimmed instead, down to
    /// [`CURRENT_BLOCK_TRIM_TARGET`], keeping what it printed last.
    fn enforce_retention_budget(&mut self) {
        let mut retained: usize = self.blocks.iter().map(CommandBlock::retained_bytes).sum();
        if retained <= MAX_RETAINED_OUTPUT_BYTES {
            return;
        }
        let last = self.blocks.len() - 1;
        while retained > MAX_RETAINED_OUTPUT_BYTES && self.eviction_cursor < last {
            let index = self.eviction_cursor;
            self.eviction_cursor += 1;
            let block = &mut self.blocks[index];
            if block.elided {
                continue;
            }
            retained -= block.retained_bytes();
            block.elide();
            // A live block whose output just went away can no longer be
            // patched or closed; drop its index so later messages for that ID
            // are ignored rather than landing on a stale segment.
            self.live_indices.retain(|_, idx| idx.block_index != index);
        }
        if retained > MAX_RETAINED_OUTPUT_BYTES {
            let current = self.current_mut();
            let excess = current
                .retained_bytes()
                .saturating_sub(CURRENT_BLOCK_TRIM_TARGET);
            current.trim_front(excess);
            // A live block the trim dropped can no longer be patched or
            // closed; later messages for its id are ignored.
            let blocks = &self.blocks;
            self.live_indices.retain(|_, idx| {
                matches!(
                    blocks[idx.block_index].output.get(idx.segment_index),
                    Some(Segment::Live(_))
                )
            });
        }
    }
}

impl Default for Scrollback {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use winter_proto::{BlockId, EmitBlock, MimeBundle, OpenBlock, PatchBlock, TrustTier};

    use super::*;
    use crate::block::LinkSpan;

    fn svg_block() -> EmitBlock {
        let mut bundle = MimeBundle::new();
        bundle.insert("image/svg+xml", Value::from("<svg/>"));
        EmitBlock::new(BlockId(1), TrustTier::Restricted, bundle)
    }

    #[test]
    fn test_text_without_marks_fills_one_rolling_block() {
        let mut sb = Scrollback::new();
        sb.print("hello");
        sb.line_break();
        assert_eq!(sb.blocks().len(), 1);
        assert_eq!(
            sb.blocks()[0].output,
            vec![Segment::Text("hello\n".to_string())]
        );
    }

    #[test]
    fn test_osc133_sequence_captures_command_and_exit() {
        let mut sb = Scrollback::new();
        sb.prompt_start();
        sb.print("user@host$ "); // prompt text is dropped
        sb.command_start();
        sb.print("ls");
        sb.output_start();
        sb.print("a\nb\n");
        sb.command_end(Some(0));

        let block = &sb.blocks()[0];
        assert_eq!(block.command, "ls");
        assert_eq!(block.output, vec![Segment::Text("a\nb\n".to_string())]);
        assert_eq!(block.exit_code, Some(0));
    }

    #[test]
    fn test_shell_integration_active_distinguishes_marks_from_the_default_phase() {
        // Without any mark the phase sits at its Output default, which must
        // not read as "a command is running": integration is simply absent.
        let mut sb = Scrollback::new();
        assert!(!sb.shell_integration_active());
        assert!(!sb.is_at_prompt());

        // The first mark flips integration on, and the phase becomes a real
        // reading: at the prompt while editing, running once the C mark lands,
        // back at the prompt when the next prompt draws.
        sb.prompt_start();
        assert!(sb.shell_integration_active());
        assert!(sb.is_at_prompt());
        sb.command_start();
        assert!(sb.is_at_prompt());
        sb.output_start();
        assert!(!sb.is_at_prompt());
        sb.command_end(Some(0));
        assert!(!sb.is_at_prompt());
        sb.prompt_start();
        assert!(sb.is_at_prompt());
    }

    #[test]
    fn test_second_prompt_opens_a_new_block() {
        let mut sb = Scrollback::new();
        sb.prompt_start();
        sb.command_start();
        sb.print("true");
        sb.output_start();
        sb.command_end(Some(0));
        sb.prompt_start();
        sb.command_start();
        sb.print("false");
        assert_eq!(sb.blocks().len(), 2);
        assert_eq!(sb.blocks()[1].command, "false");
    }

    #[test]
    fn test_emitted_block_appends_as_content_segment() {
        let mut sb = Scrollback::new();
        sb.print("before");
        sb.emit(svg_block());
        assert_eq!(
            sb.blocks()[0].output,
            vec![
                Segment::Text("before".to_string()),
                Segment::Content(svg_block())
            ]
        );
    }

    #[test]
    fn test_active_link_groups_consecutive_text() {
        let mut sb = Scrollback::new();
        sb.set_link(Some("https://example.com".to_string()));
        sb.print("click ");
        sb.print("here");
        sb.set_link(None);
        sb.print(" plain");

        assert_eq!(
            sb.blocks()[0].output,
            vec![
                Segment::Link(LinkSpan {
                    text: "click here".to_string(),
                    url: "https://example.com".to_string(),
                }),
                Segment::Text(" plain".to_string()),
            ]
        );
    }

    #[test]
    fn test_to_json_tags_text_and_content_segments() {
        let mut sb = Scrollback::new();
        sb.print("hi");
        sb.emit(svg_block());
        let json = sb.to_json();
        assert!(json.contains(r#""kind":"text""#), "{json}");
        assert!(json.contains(r#""kind":"content""#), "{json}");
    }

    #[test]
    fn test_cwd_is_inherited_by_next_block() {
        let mut sb = Scrollback::new();
        sb.set_cwd("/home/user".to_string());
        assert_eq!(sb.cwd(), Some("/home/user"));
        sb.prompt_start();
        assert_eq!(
            sb.blocks().last().unwrap().cwd.as_deref(),
            Some("/home/user")
        );
    }

    #[test]
    fn test_a_command_never_ended_keeps_only_its_head() {
        // `printf '\e]133;B'; yes`: everything after the mark was taken as
        // the command line, which no budget counted, until memory ran out.
        let mut sb = Scrollback::new();
        sb.prompt_start();
        sb.command_start();
        let line = "y\n".repeat(1024);
        for _ in 0..1024 {
            sb.print(&line);
        }
        assert!(sb.blocks().last().unwrap().command.len() <= MAX_COMMAND_BYTES);
    }

    #[test]
    fn test_prompts_marked_in_a_loop_stop_starting_blocks() {
        // Each block is small, but twenty bytes of marks made one, without
        // end, and each held its own copy of a long working directory.
        let mut sb = Scrollback::new();
        sb.set_cwd("/".repeat(MAX_CWD_BYTES));
        for _ in 0..MAX_BLOCKS + 10 {
            sb.prompt_start();
            sb.output_start();
            sb.print("x");
        }
        assert_eq!(sb.blocks().len(), MAX_BLOCKS);
        let first = sb.blocks()[0].cwd.as_ref().expect("a cwd");
        let last = sb.blocks().last().unwrap().cwd.as_ref().expect("a cwd");
        assert!(Arc::ptr_eq(first, last), "one directory, held once");
        sb.set_cwd("/".repeat(MAX_CWD_BYTES + 1));
        assert_eq!(
            sb.cwd().map(str::len),
            Some(MAX_CWD_BYTES),
            "an impossible path is not taken"
        );
    }

    #[test]
    fn test_open_creates_live_segment() {
        let mut sb = Scrollback::new();
        sb.open(OpenBlock::new(
            BlockId(10),
            "text/markdown".to_string(),
            serde_json::json!("initial"),
        ));
        assert_eq!(sb.blocks()[0].output.len(), 1);
        match &sb.blocks()[0].output[0] {
            Segment::Live(live) => {
                assert_eq!(live.id, BlockId(10));
                assert_eq!(live.revision, 0);
            }
            other => panic!("expected Live, got {other:?}"),
        }
    }

    #[test]
    fn test_patch_appends_to_live_block() {
        let mut sb = Scrollback::new();
        sb.open(OpenBlock::new(
            BlockId(20),
            "text/plain".to_string(),
            serde_json::json!("v0"),
        ));
        sb.patch(PatchBlock::new(
            BlockId(20),
            serde_json::json!([{"op": "replace", "path": "/0", "value": "v1"}]),
        ));
        match &sb.blocks()[0].output[0] {
            Segment::Live(live) => assert_eq!(live.revision, 1),
            other => panic!("expected Live, got {other:?}"),
        }
    }

    #[test]
    fn test_output_retention_is_capped_instead_of_unbounded() {
        // Regression: the GPU grid capped its own scrollback rows, but this
        // block list never had a ceiling, so a long-lived pane grew until the
        // process died. Stream well past the budget across many commands.
        let mut scrollback = Scrollback::new();
        let chunk = "x".repeat(64 * 1024);
        for _ in 0..400 {
            scrollback.prompt_start();
            scrollback.command_start();
            scrollback.print("stream");
            scrollback.output_start();
            scrollback.print(&chunk);
            scrollback.command_end(Some(0));
        }
        let retained: usize = scrollback
            .blocks()
            .iter()
            .map(CommandBlock::retained_bytes)
            .sum();
        assert!(
            retained <= MAX_RETAINED_OUTPUT_BYTES,
            "retained {retained} bytes, budget is {MAX_RETAINED_OUTPUT_BYTES}"
        );
    }

    #[test]
    fn test_eviction_keeps_block_indices_stable() {
        // Block indices are stable identifiers held by the app layer (folds,
        // the blocks it draws). Eviction must elide output in
        // place, never remove entries and renumber every one of them.
        let mut scrollback = Scrollback::new();
        let chunk = "y".repeat(64 * 1024);
        for _ in 0..400 {
            scrollback.prompt_start();
            scrollback.output_start();
            scrollback.print(&chunk);
        }
        let count_before = scrollback.blocks().len();
        scrollback.prompt_start();
        scrollback.output_start();
        scrollback.print(&chunk);
        assert_eq!(scrollback.blocks().len(), count_before + 1);
        assert!(
            scrollback.blocks()[0].elided,
            "the oldest block should have been elided"
        );
        assert!(
            scrollback.blocks()[0].output.is_empty(),
            "an elided block keeps no output"
        );
    }

    #[test]
    fn test_the_block_being_written_is_never_elided() {
        // Eliding the block the user is currently watching would discard the
        // output they are looking at; exceeding the budget is the better trade.
        let mut scrollback = Scrollback::new();
        scrollback.prompt_start();
        scrollback.output_start();
        let huge = "z".repeat(MAX_RETAINED_OUTPUT_BYTES + BUDGET_CHECK_INTERVAL_BYTES);
        scrollback.print(&huge);
        let last = scrollback.blocks().last().expect("a block exists");
        assert!(!last.elided);
        assert!(!last.output.is_empty());
    }

    #[test]
    fn test_a_live_block_keeps_taking_updates_past_ten_thousand() {
        // Each patch was stored, and past 10,000 the rest were dropped, so a
        // progress bar or log tail froze for good; showing it refolded every
        // stored patch from the start on each update.
        let mut sb = Scrollback::new();
        sb.open(OpenBlock::new(
            BlockId(21),
            "application/json".to_string(),
            serde_json::json!({"n": 0}),
        ));
        let updates = 10_050;
        for i in 1..=updates {
            sb.patch(PatchBlock::new(
                BlockId(21),
                serde_json::json!([{"op": "replace", "path": "/n", "value": i}]),
            ));
        }
        match &sb.blocks()[0].output[0] {
            Segment::Live(live) => {
                assert_eq!(live.current_spec(), serde_json::json!({"n": updates}));
                assert_eq!(live.revision, updates);
            }
            other => panic!("expected Live, got {other:?}"),
        }
    }

    #[test]
    fn test_reopening_an_unclosed_id_does_not_orphan_the_first_segment() {
        // Regression: `open` unconditionally pushed a new live segment and
        // repointed `live_indices` at it, so a duplicate open for an ID that
        // was never closed left the first segment stuck in the output,
        // permanently unreachable by any later patch/close for that ID, with
        // no error surfaced anywhere.
        let mut sb = Scrollback::new();
        sb.open(OpenBlock::new(
            BlockId(22),
            "text/plain".to_string(),
            serde_json::json!("first"),
        ));
        sb.open(OpenBlock::new(
            BlockId(22),
            "text/plain".to_string(),
            serde_json::json!("second"),
        ));
        assert_eq!(
            sb.blocks()[0].output.len(),
            1,
            "the duplicate open must not add a second segment"
        );
        match &sb.blocks()[0].output[0] {
            Segment::Live(live) => assert_eq!(live.initial.spec, serde_json::json!("first")),
            other => panic!("expected Live, got {other:?}"),
        }

        // The original open is still tracked and reachable.
        sb.patch(PatchBlock::new(
            BlockId(22),
            serde_json::json!([{"op": "replace", "path": "/0", "value": "v1"}]),
        ));
        match &sb.blocks()[0].output[0] {
            Segment::Live(live) => assert_eq!(live.revision, 1),
            other => panic!("expected Live, got {other:?}"),
        }
    }

    #[test]
    fn test_close_removes_live_index() {
        let mut sb = Scrollback::new();
        sb.open(OpenBlock::new(
            BlockId(30),
            "text/plain".to_string(),
            serde_json::json!(null),
        ));
        assert!(sb.live_indices.contains_key(&BlockId(30)));
        sb.close(BlockId(30));
        assert!(!sb.live_indices.contains_key(&BlockId(30)));
    }

    #[test]
    fn test_close_flags_the_segment_as_closed() {
        // The segment itself must record `closed`, not just fall out of
        // `live_indices`: the GUI reads this to render a closed block
        // differently, and it can only reach the segment, not the index.
        let mut sb = Scrollback::new();
        sb.open(OpenBlock::new(
            BlockId(31),
            "text/plain".to_string(),
            serde_json::json!(null),
        ));
        let Segment::Live(live) = &sb.blocks()[0].output[0] else {
            panic!("expected a live segment");
        };
        assert!(!live.closed);

        sb.close(BlockId(31));
        let Segment::Live(live) = &sb.blocks()[0].output[0] else {
            panic!("expected a live segment");
        };
        assert!(live.closed);
    }

    #[test]
    fn test_patch_for_unknown_id_is_ignored() {
        let mut sb = Scrollback::new();
        sb.patch(PatchBlock::new(
            BlockId(999),
            serde_json::json!([{"op": "add", "path": "/x", "value": 1}]),
        ));
        assert!(sb.blocks()[0].output.is_empty());
    }

    #[test]
    fn test_a_block_that_alone_outgrows_the_budget_keeps_its_latest_output() {
        // No prompt marks: the whole session is one block, which used to be
        // exempt from the budget and grew without end.
        let mut scrollback = Scrollback::new();
        let line = "y".repeat(1023) + "\n";
        for _ in 0..(3 * MAX_RETAINED_OUTPUT_BYTES / line.len()) {
            scrollback.print(&line);
        }
        scrollback.print("LAST");
        let retained: usize = scrollback.blocks().iter().map(|b| b.retained_bytes()).sum();
        assert!(retained <= MAX_RETAINED_OUTPUT_BYTES + BUDGET_CHECK_INTERVAL_BYTES);
        assert!(
            scrollback.plain_text().ends_with("LAST"),
            "the newest output stays"
        );
    }

    #[test]
    fn test_a_rolling_block_of_images_stays_under_budget() {
        // Regression: trimming the block being written freed only text, so a
        // session without prompt marks that kept emitting images (or opening
        // live blocks) held every one of them forever.
        const IMAGE_BYTES: usize = 64 * 1024;
        let mut sb = Scrollback::new();
        sb.open(OpenBlock::new(
            BlockId(1),
            "text/markdown".to_string(),
            serde_json::json!("first"),
        ));
        for _ in 0..(3 * MAX_RETAINED_OUTPUT_BYTES / IMAGE_BYTES) {
            let mut bundle = MimeBundle::new();
            bundle.insert("image/png", Value::from("A".repeat(IMAGE_BYTES)));
            sb.emit(EmitBlock::new(BlockId(2), TrustTier::Restricted, bundle));
        }
        let retained: usize = sb.blocks().iter().map(|b| b.retained_bytes()).sum();
        assert!(retained <= MAX_RETAINED_OUTPUT_BYTES + BUDGET_CHECK_INTERVAL_BYTES);
        assert!(
            matches!(sb.blocks()[0].output.last(), Some(Segment::Content(_))),
            "the newest image stays"
        );
        assert!(
            sb.live_indices.is_empty(),
            "the dropped live block no longer takes patches"
        );
    }

    #[test]
    fn test_live_blocks_opened_and_closed_stay_under_budget() {
        // Regression: opening counted for nothing, so a program opening and
        // closing them held every one.
        const SPEC_BYTES: usize = 64 * 1024;
        let mut sb = Scrollback::new();
        for _ in 0..(3 * MAX_RETAINED_OUTPUT_BYTES / SPEC_BYTES) {
            let spec = serde_json::json!("x".repeat(SPEC_BYTES));
            sb.open(OpenBlock::new(
                BlockId(1),
                "text/markdown".to_string(),
                spec,
            ));
            sb.close(BlockId(1));
        }
        let retained: usize = sb.blocks().iter().map(|b| b.retained_bytes()).sum();
        assert!(retained <= MAX_RETAINED_OUTPUT_BYTES + BUDGET_CHECK_INTERVAL_BYTES);
    }

    #[test]
    fn test_open_live_blocks_are_capped() {
        let mut sb = Scrollback::new();
        for id in 0..(MAX_OPEN_LIVE_BLOCKS as u64 + 10) {
            sb.open(OpenBlock::new(
                BlockId(id),
                "text/plain".to_string(),
                serde_json::json!(""),
            ));
        }
        assert_eq!(sb.live_indices.len(), MAX_OPEN_LIVE_BLOCKS);
        sb.close(BlockId(0));
        sb.open(OpenBlock::new(
            BlockId(u64::MAX),
            "text/plain".to_string(),
            serde_json::json!(""),
        ));
        assert!(sb.live_indices.contains_key(&BlockId(u64::MAX)));
    }
}
