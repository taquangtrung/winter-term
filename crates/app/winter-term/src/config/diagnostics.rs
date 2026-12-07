//! Reporting problems found while reading the configuration.

// ========================================================================
// Diagnostics
// ========================================================================

/// One problem found in a config file: its 1-based `line` and a human `message`.
#[derive(Debug)]
pub(crate) struct ConfigProblem {
    pub(crate) line: usize,
    pub(crate) message: String,
}

/// The 1-based line number containing byte `offset` within `text`.
pub(crate) fn line_number(text: &str, offset: usize) -> usize {
    let end = offset.min(text.len());
    text.as_bytes()[..end]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}
