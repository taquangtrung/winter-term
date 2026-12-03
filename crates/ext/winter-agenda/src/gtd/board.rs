//! The GTD view laid out as a board: a column for each state a task goes
//! through, left to right, each holding the cards of the tasks in it. A
//! card moves by taking its next column's keyword.

use super::model::{GtdKeyword, GtdTask};

// ========================================================================
// Constants
// ========================================================================

/// The columns, in the order a task goes through them: each one's title,
/// the keyword a card moved into it takes, and the action a click on its
/// title runs, putting the cursor in it.
pub const COLUMNS: [(&str, GtdKeyword, &str); 5] = [
    ("Someday", GtdKeyword::Someday, "column_someday"),
    ("To Do", GtdKeyword::Todo, "column_todo"),
    ("Next", GtdKeyword::Next, "column_next"),
    ("Waiting", GtdKeyword::Waiting, "column_waiting"),
    ("Done", GtdKeyword::Done, "column_done"),
];

// ========================================================================
// Data Structures
// ========================================================================

/// Where the cursor is on the board: its column, and the card it is on in
/// each column, kept as the cursor steps between them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BoardCursor {
    pub column: usize,
    pub rows: [usize; COLUMNS.len()],
}

// ========================================================================
// Functions
// ========================================================================

/// The column a task with `keyword` is in; a cancelled one is done.
pub fn column_of(keyword: GtdKeyword) -> usize {
    match keyword {
        GtdKeyword::Someday => 0,
        GtdKeyword::Todo => 1,
        GtdKeyword::Next => 2,
        GtdKeyword::Waiting => 3,
        GtdKeyword::Done | GtdKeyword::Cancelled => 4,
    }
}

/// `tasks` sorted into the columns, each keeping their order.
pub fn columns<'a>(tasks: &[&'a GtdTask]) -> [Vec<&'a GtdTask>; COLUMNS.len()] {
    let mut columns: [Vec<&GtdTask>; COLUMNS.len()] = Default::default();
    for task in tasks {
        columns[column_of(task.keyword)].push(task);
    }
    columns
}

/// The keyword a task with `keyword` takes moved `step` columns on, if the
/// board goes that far.
pub fn moved(keyword: GtdKeyword, step: isize) -> Option<GtdKeyword> {
    let column = column_of(keyword).checked_add_signed(step)?;
    COLUMNS.get(column).map(|(_, keyword, _)| *keyword)
}

// ========================================================================
// BoardCursor
// ========================================================================

impl BoardCursor {
    /// The card the cursor is on in its column.
    pub fn row(&self) -> usize {
        self.rows[self.column]
    }

    /// Steps `step` columns, stopping at the board's ends.
    pub fn step_column(&mut self, step: isize) {
        self.column = self
            .column
            .saturating_add_signed(step)
            .min(COLUMNS.len() - 1);
    }

    /// Steps `step` cards in its column of `count`, stopping at its ends.
    pub fn step_row(&mut self, step: isize, count: usize) {
        let row = &mut self.rows[self.column];
        *row = row.saturating_add_signed(step).min(count.saturating_sub(1));
    }

    /// Keeps each column's card among those it holds, `counts` of them.
    pub fn clamp(&mut self, counts: [usize; COLUMNS.len()]) {
        for (row, count) in self.rows.iter_mut().zip(counts) {
            *row = (*row).min(count.saturating_sub(1));
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_every_keyword_has_a_column_and_a_column_s_keyword_is_in_it() {
        for (at, (_, keyword, _)) in COLUMNS.iter().enumerate() {
            assert_eq!(column_of(*keyword), at);
        }
        assert_eq!(
            column_of(GtdKeyword::Cancelled),
            column_of(GtdKeyword::Done)
        );
    }

    #[test]
    fn test_a_card_moves_one_column_and_not_past_the_ends() {
        assert_eq!(moved(GtdKeyword::Todo, 1), Some(GtdKeyword::Next));
        assert_eq!(moved(GtdKeyword::Cancelled, -1), Some(GtdKeyword::Waiting));
        assert_eq!(moved(GtdKeyword::Someday, -1), None);
        assert_eq!(moved(GtdKeyword::Done, 1), None);
    }

    #[test]
    fn test_the_cursor_stops_at_the_board_s_edges_and_keeps_each_column_s_card() {
        let mut cursor = BoardCursor::default();
        cursor.step_column(-1);
        assert_eq!(cursor.column, 0);
        cursor.step_row(5, 3);
        assert_eq!(cursor.row(), 2, "stops at the column's last card");
        cursor.step_column(9);
        assert_eq!((cursor.column, cursor.row()), (COLUMNS.len() - 1, 0));
        cursor.step_column(-4);
        assert_eq!(cursor.row(), 2, "the first column's card is kept");
        cursor.clamp([1, 0, 0, 0, 0]);
        assert_eq!(cursor.row(), 0);
    }
}
