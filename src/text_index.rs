//! Character-offset text index, Winc line/column conversion, change application
//! and selection shifting.
//!
//! Winc positions are 1-based lines with columns counted in Unicode scalar values.
//! Ropey (used by Winc) splits lines at `\n` only; a trailing `\r` is treated as a
//! line-ending character and is not part of the line content.

/// Maximum number of selections accepted by Winc's `winc/setSelection`.
pub const MAX_CURSORS: usize = 10_000;
/// Winc's `winc/applyEdit` accepts at most 1000 changes per request.
pub const MAX_EDITS: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    CrLf,
    Cr,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
            LineEnding::Cr => "\r",
        }
    }

    /// Mirrors Winc's `LineEnding::detect_str` (first 1000 line breaks, majority wins,
    /// ties favour LF).
    pub fn detect(text: &str) -> Self {
        let bytes = text.as_bytes();
        let (mut lf, mut crlf, mut cr) = (0usize, 0usize, 0usize);
        let mut i = 0;
        while i < bytes.len() && lf + crlf + cr < 1000 {
            match bytes[i] {
                b'\r' => {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        crlf += 1;
                        i += 1;
                    } else {
                        cr += 1;
                    }
                }
                b'\n' => lf += 1,
                _ => {}
            }
            i += 1;
        }
        if crlf > lf && crlf >= cr {
            LineEnding::CrLf
        } else if cr > lf && cr > crlf {
            LineEnding::Cr
        } else {
            LineEnding::Lf
        }
    }
}

/// Mirrors `winc_editor::normalize_newlines`: converts every line break in `text`
/// to the document's line ending.
pub fn normalize_newlines(text: &str, ending: &str) -> String {
    if !text.contains('\r') && ending == "\n" {
        return text.to_owned();
    }
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    if ending == "\n" {
        unified
    } else {
        unified.replace('\n', ending)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// 1-based line number.
    pub line: usize,
    /// 1-based column counted in Unicode scalar values.
    pub column: usize,
}

impl Position {
    pub fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

/// Text stored as characters plus line starts and content lengths, matching the
/// positions Winc exposes to plugins.
pub struct CharText {
    chars: Vec<char>,
    line_starts: Vec<usize>,
    line_lens: Vec<usize>,
    ending: LineEnding,
}

impl CharText {
    pub fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        // Winc builds ropey with `cr_lines` (not `unicode_lines`), so the line
        // breaks are LF, CRLF and bare CR. The break belongs to the line it ends.
        let mut line_starts = vec![0usize];
        let mut line_lens = Vec::new();
        let mut line_start = 0usize;
        let mut index = 0usize;
        while index < chars.len() {
            let break_len = match chars[index] {
                '\r' if chars.get(index + 1) == Some(&'\n') => 2,
                '\r' | '\n' => 1,
                _ => 0,
            };
            if break_len == 0 {
                index += 1;
                continue;
            }
            line_lens.push(index - line_start);
            index += break_len;
            line_starts.push(index);
            line_start = index;
        }
        line_lens.push(chars.len() - line_start);
        Self {
            chars,
            line_starts,
            line_lens,
            ending: LineEnding::detect(text),
        }
    }

    pub fn chars(&self) -> &[char] {
        &self.chars
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn line_ending(&self) -> LineEnding {
        self.ending
    }

    /// Converts a 1-based Winc position to a character offset. Returns `None` for a
    /// position outside the text, mirroring Winc's `offset` validation.
    pub fn position_to_offset(&self, position: Position) -> Option<usize> {
        if position.line == 0 || position.column == 0 {
            return None;
        }
        let line = position.line - 1;
        let start = *self.line_starts.get(line)?;
        if position.column - 1 > self.line_lens[line] {
            return None;
        }
        Some(start + position.column - 1)
    }

    /// Converts a character offset to a 1-based position, clamping like Winc's
    /// `pos_to_line_col`. An offset inside the `\r\n` pair cannot be represented and
    /// maps to the position of the `\r`; callers that need exact round-trips should
    /// check with [`CharText::round_trips`].
    pub fn offset_to_position(&self, offset: usize) -> Position {
        let offset = offset.min(self.chars.len());
        let line = match self.line_starts.binary_search(&offset) {
            Ok(index) => index,
            Err(index) => index.saturating_sub(1),
        };
        let column = (offset - self.line_starts[line]).min(self.line_lens[line]);
        Position::new(line + 1, column + 1)
    }

    /// Whether `position_to_offset(offset_to_position(offset)) == offset`.
    pub fn round_trips(&self, offset: usize) -> bool {
        self.position_to_offset(self.offset_to_position(offset)) == Some(offset)
    }
}

/// A selection as character offsets. [`SelectionRange::start`] is always the smaller
/// end; `reversed` records that the caret is at `start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionRange {
    pub start: usize,
    pub end: usize,
    pub reversed: bool,
}

impl SelectionRange {
    pub fn new(start: usize, end: usize, reversed: bool) -> Self {
        debug_assert!(start <= end);
        Self {
            start: start.min(end),
            end: start.max(end),
            reversed,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    /// Returns `(anchor, head)` in character offsets.
    pub fn anchor_head(&self) -> (usize, usize) {
        if self.reversed {
            (self.end, self.start)
        } else {
            (self.start, self.end)
        }
    }
}

/// One replacement: characters `start..end` of the original text become `inserted`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub start: usize,
    pub end: usize,
    pub inserted: String,
}

impl Change {
    pub fn new(start: usize, end: usize, inserted: impl Into<String>) -> Self {
        Self {
            start,
            end,
            inserted: inserted.into(),
        }
    }
}

/// Why an edit batch could not be represented.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuilderError {
    /// More than 1000 changes were produced and no adjacent pair could be
    /// merged without changing existing line endings.
    TooManyEdits,
}

/// Collects changes in ascending, non-overlapping order. Inserted text is
/// normalized to the document's line ending immediately (Winc does the same
/// when applying an edit). When more than `limit` changes would be sent, two
/// adjacent changes are merged with the unchanged text between them, but only
/// when that gap contains no line ending that normalization would change;
/// otherwise unrelated line endings would be silently modified.
pub struct EditBuilder<'a> {
    chars: &'a [char],
    changes: Vec<Change>,
    limit: usize,
    ending: &'static str,
    failed: bool,
}

impl<'a> EditBuilder<'a> {
    pub fn new(chars: &'a [char], ending: LineEnding) -> Self {
        Self {
            chars,
            changes: Vec::new(),
            limit: MAX_EDITS,
            ending: ending.as_str(),
            failed: false,
        }
    }

    #[cfg(test)]
    pub fn with_limit(chars: &'a [char], ending: LineEnding, limit: usize) -> Self {
        Self {
            chars,
            changes: Vec::new(),
            limit: limit.max(1),
            ending: ending.as_str(),
            failed: false,
        }
    }

    pub fn push(&mut self, change: Change) {
        if self.failed {
            return;
        }
        let Change {
            start,
            end,
            inserted,
        } = change;
        if start > end || end > self.chars.len() {
            debug_assert!(false, "change outside the document");
            return;
        }
        let inserted = normalize_newlines(&inserted, self.ending);
        if start == end && inserted.is_empty() {
            return;
        }
        // Skip no-ops after normalization so Winc will not be asked to apply
        // edits whose result equals the original text.
        let same = end - start == inserted.chars().count()
            && self.chars[start..end].iter().copied().eq(inserted.chars());
        if same {
            return;
        }
        if let Some(last) = self.changes.last() {
            debug_assert!(last.end <= start, "changes must be pushed in order");
            if last.end > start {
                return;
            }
        }
        self.changes.push(Change {
            start,
            end,
            inserted,
        });
        while self.changes.len() > self.limit {
            if !self.merge_one() {
                self.failed = true;
                return;
            }
        }
    }

    /// Merges the rightmost adjacent pair whose untouched gap stays unchanged
    /// under newline normalization. Returns false when no pair is safe.
    fn merge_one(&mut self) -> bool {
        if self.changes.len() < 2 {
            return false;
        }
        for index in (0..self.changes.len() - 1).rev() {
            let (a_end, b_start) = (self.changes[index].end, self.changes[index + 1].start);
            let gap: String = self.chars[a_end..b_start].iter().collect();
            if normalize_newlines(&gap, self.ending) != gap {
                continue;
            }
            let a = self.changes.remove(index);
            let b = self.changes.remove(index);
            let mut inserted =
                String::with_capacity(a.inserted.len() + gap.len() * 4 + b.inserted.len());
            inserted.push_str(&a.inserted);
            inserted.push_str(&gap);
            inserted.push_str(&b.inserted);
            self.changes.insert(
                index,
                Change {
                    start: a.start,
                    end: b.end,
                    inserted,
                },
            );
            return true;
        }
        false
    }

    pub fn finish(self) -> Result<Vec<Change>, BuilderError> {
        if self.failed {
            Err(BuilderError::TooManyEdits)
        } else {
            Ok(self.changes)
        }
    }
}

/// Applies ascending, non-overlapping changes to `chars`.
pub fn apply_changes(chars: &[char], changes: &[Change]) -> String {
    let mut extra = 0usize;
    for change in changes {
        debug_assert!(change.start <= change.end && change.end <= chars.len());
        extra += change.inserted.len();
    }
    let mut out = String::with_capacity(chars.len() * 3 + extra);
    let mut cursor = 0usize;
    for change in changes {
        if change.start < cursor {
            continue;
        }
        out.extend(chars[cursor..change.start].iter());
        out.push_str(&change.inserted);
        cursor = change.end;
    }
    if cursor <= chars.len() {
        out.extend(chars[cursor..].iter());
    }
    out
}

/// Maps one position through changes given in **original** coordinates, mirroring
/// Winc's `shift_selection`:
/// - a position before a change is shifted by the accumulated delta of earlier changes;
/// - a non-empty selection edge sitting at a change start stays before the insertion;
/// - a position inside or at the start of a replaced range moves to the change start;
/// - a position at the end of a change (or after it) ends up after the inserted text.
pub fn map_position(position: usize, stays_at_start: bool, changes: &[Change]) -> usize {
    let mut delta: isize = 0;
    for change in changes {
        let removed = change.end - change.start;
        let inserted = change.inserted.chars().count();
        if position < change.start || (position == change.start && stays_at_start) {
            return (position as isize + delta) as usize;
        }
        if position < change.end {
            return (change.start as isize + delta) as usize;
        }
        if position == change.end {
            return (change.start as isize + delta) as usize + inserted;
        }
        delta += inserted as isize - removed as isize;
    }
    (position as isize + delta) as usize
}

/// Maps a selection through changes in original coordinates, preserving direction.
pub fn shift_selection(selection: &SelectionRange, changes: &[Change]) -> SelectionRange {
    let (anchor, head) = selection.anchor_head();
    let anchor_is_from = anchor <= head && !selection.is_empty();
    let head_is_from = head < anchor;
    let next_anchor = map_position(anchor, anchor_is_from, changes);
    let next_head = map_position(head, head_is_from, changes);
    let reversed = next_head < next_anchor;
    SelectionRange {
        start: next_anchor.min(next_head),
        end: next_anchor.max(next_head),
        reversed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn positions(text: &str, line: usize, column: usize) -> usize {
        CharText::new(text)
            .position_to_offset(Position::new(line, column))
            .unwrap()
    }

    #[test]
    fn line_positions_lf_and_trailing_newline() {
        let index = CharText::new("ab\ncd\n");
        assert_eq!(index.line_ending(), LineEnding::Lf);
        assert_eq!(positions("ab\ncd\n", 1, 1), 0);
        assert_eq!(positions("ab\ncd\n", 1, 3), 2); // just before the newline
        assert_eq!(index.offset_to_position(2), Position::new(1, 3));
        assert_eq!(positions("ab\ncd\n", 2, 1), 3);
        assert_eq!(positions("ab\ncd\n", 2, 3), 5);
        assert_eq!(positions("ab\ncd\n", 3, 1), 6);
        assert_eq!(index.offset_to_position(6), Position::new(3, 1));
        assert_eq!(index.offset_to_position(index.len()), Position::new(3, 1));
        assert!(index.round_trips(6));
        assert_eq!(index.position_to_offset(Position::new(1, 4)), None);
        assert_eq!(index.position_to_offset(Position::new(4, 1)), None);
    }

    #[test]
    fn line_positions_crlf() {
        let text = "ab\r\ncd";
        let index = CharText::new(text);
        assert_eq!(index.line_ending(), LineEnding::CrLf);
        // Columns exclude CRLF.
        assert_eq!(index.offset_to_position(2), Position::new(1, 3)); // the CR
        assert_eq!(index.position_to_offset(Position::new(1, 3)), Some(2));
        // The LF inside CRLF is not addressable, as in Winc.
        assert!(!index.round_trips(3));
        assert_eq!(index.position_to_offset(Position::new(2, 1)), Some(4));
        assert_eq!(index.offset_to_position(index.len()), Position::new(2, 3));
        assert_eq!(index.position_to_offset(Position::new(2, 3)), Some(6));
    }

    #[test]
    fn bare_cr_is_a_line_break_like_winc_ropey() {
        // Winc builds ropey with cr_lines: breaks are LF, CRLF and bare CR.
        let index = CharText::new("a\rbc\n<x");
        // One CR and one LF tie, which Winc resolves to LF; the CR is still a break.
        assert_eq!(index.line_ending(), LineEnding::Lf);
        assert_eq!(index.position_to_offset(Position::new(1, 1)), Some(0));
        // Column 2 of line 1 addresses the CR (the line ending start).
        assert_eq!(index.position_to_offset(Position::new(1, 2)), Some(1));
        assert_eq!(index.offset_to_position(1), Position::new(1, 2));
        assert_eq!(index.position_to_offset(Position::new(2, 1)), Some(2));
        assert_eq!(index.position_to_offset(Position::new(2, 2)), Some(3));
        assert_eq!(index.position_to_offset(Position::new(2, 3)), Some(4));
        assert_eq!(index.position_to_offset(Position::new(3, 1)), Some(5));
        assert_eq!(index.offset_to_position(5), Position::new(3, 1));
        assert_eq!(index.offset_to_position(7), Position::new(3, 3));
        assert!(index.round_trips(5));
    }

    #[test]
    fn trailing_cr_is_a_break_and_eof_is_addressable() {
        let index = CharText::new("a\r");
        assert_eq!(index.line_ending(), LineEnding::Cr);
        assert_eq!(index.position_to_offset(Position::new(2, 1)), Some(2));
        assert_eq!(index.offset_to_position(2), Position::new(2, 1));
        assert!(index.round_trips(2));
        // CRLF pairs are one break, not two.
        let index = CharText::new("\r\n");
        assert_eq!(index.offset_to_position(2), Position::new(2, 1));
        assert_eq!(index.position_to_offset(Position::new(2, 1)), Some(2));
        assert_eq!(index.offset_to_position(1), Position::new(1, 1));
        assert!(!index.round_trips(1));
    }

    #[test]
    fn detects_winc_line_endings() {
        assert_eq!(LineEnding::detect("a\nb\n"), LineEnding::Lf);
        assert_eq!(LineEnding::detect("a\r\nb\r\n"), LineEnding::CrLf);
        assert_eq!(LineEnding::detect("a\rb\r"), LineEnding::Cr);
        // Tie favours LF, mirroring Winc.
        assert_eq!(LineEnding::detect("a\r\nb\n"), LineEnding::Lf);
        assert_eq!(LineEnding::detect("a\rb\r\n"), LineEnding::CrLf);
        assert_eq!(LineEnding::detect("plain"), LineEnding::Lf);
    }

    #[test]
    fn normalizes_newlines_like_winc() {
        assert_eq!(normalize_newlines("a\nb", "\n"), "a\nb");
        assert_eq!(normalize_newlines("a\r\nb\rc", "\n"), "a\nb\nc");
        assert_eq!(normalize_newlines("a\nb", "\r\n"), "a\r\nb");
        assert_eq!(normalize_newlines("a\nb", "\r"), "a\rb");
    }

    #[test]
    fn builder_skips_noops_and_coalesces_over_limit() {
        let chars: Vec<char> = "a<b<c<d<e".chars().collect();
        let mut builder = EditBuilder::with_limit(&chars, LineEnding::Lf, 2);
        for index in [1usize, 3, 5, 7] {
            builder.push(Change::new(index, index + 1, "&lt;"));
        }
        let changes = builder.finish().unwrap();
        assert!(changes.len() <= 2);
        assert_eq!(
            apply_changes(&chars, &changes),
            "a&lt;b&lt;c&lt;d&lt;e"
        );
    }

    #[test]
    fn builder_handles_existing_changes_and_noop() {
        let chars: Vec<char> = "abc".chars().collect();
        let mut builder = EditBuilder::new(&chars, LineEnding::Lf);
        builder.push(Change::new(1, 2, "b")); // no-op
        builder.push(Change::new(1, 2, "XYZ"));
        let changes = builder.finish().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(apply_changes(&chars, &changes), "aXYZc");
    }

    #[test]
    fn builder_normalizes_inserted_newlines_before_comparing() {
        let chars: Vec<char> = "a\nb".chars().collect();
        let mut builder = EditBuilder::new(&chars, LineEnding::CrLf);
        builder.push(Change::new(1, 2, "\n"));
        let changes = builder.finish().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].inserted, "\r\n");
        // A change that already equals the normalized original is a no-op.
        let chars: Vec<char> = "a\r\nb".chars().collect();
        let mut builder = EditBuilder::new(&chars, LineEnding::CrLf);
        builder.push(Change::new(1, 3, "\n"));
        assert!(builder.finish().unwrap().is_empty());
    }
    #[test]
    fn builder_refuses_unsafe_merges_across_mixed_line_endings() {
        // Document ending is CRLF but the gaps are bare LF; merging would rewrite
        // them to CRLF, so more than the limit cannot be represented safely.
        let chars: Vec<char> = "<\n<\n<".chars().collect();
        let mut builder = EditBuilder::with_limit(&chars, LineEnding::CrLf, 2);
        for index in [0usize, 2, 4] {
            builder.push(Change::new(index, index + 1, "&lt;"));
        }
        assert_eq!(builder.finish(), Err(BuilderError::TooManyEdits));

        // With matching LF endings the same gaps are untouched by normalization,
        // so merging is safe and produces the fully escaped text.
        let mut builder = EditBuilder::with_limit(&chars, LineEnding::Lf, 2);
        for index in [0usize, 2, 4] {
            builder.push(Change::new(index, index + 1, "&lt;"));
        }
        let changes = builder.finish().unwrap();
        assert!(changes.len() <= 2);
        assert_eq!(apply_changes(&chars, &changes), "&lt;\n&lt;\n&lt;");
    }
    #[test]
    fn selection_shifts_with_replacements() {
        let changes = vec![Change::new(6, 11, "there")];
        assert_eq!(
            shift_selection(&SelectionRange::new(6, 11, false), &changes),
            SelectionRange::new(6, 11, false)
        );
        assert_eq!(
            shift_selection(&SelectionRange::new(0, 5, false), &changes),
            SelectionRange::new(0, 5, false)
        );
        assert_eq!(
            shift_selection(&SelectionRange::new(0, 0, false), &changes),
            SelectionRange::new(0, 0, false)
        );
        // A caret inside the replaced range moves to its start.
        assert_eq!(
            shift_selection(&SelectionRange::new(8, 8, false), &changes),
            SelectionRange::new(6, 6, false)
        );
        // A caret after the change is shifted by the length delta.
        assert_eq!(
            shift_selection(&SelectionRange::new(11, 11, false), &changes),
            SelectionRange::new(11, 11, false)
        );
        assert_eq!(
            shift_selection(&SelectionRange::new(0, 11, false), &changes),
            SelectionRange::new(0, 11, false)
        );
    }

    #[test]
    fn selection_with_reversed_direction_and_insertion() {
        let changes = vec![Change::new(2, 2, "XX")];
        // Reversed selection ending at the insertion point: the caret (start) stays
        // before the inserted text, the anchor (end) moves after it.
        let selection = SelectionRange::new(2, 5, true);
        let shifted = shift_selection(&selection, &changes);
        assert_eq!(shifted, SelectionRange::new(2, 7, true));
        // A forward selection starting at the insertion point: anchor stays.
        let selection = SelectionRange::new(2, 5, false);
        let shifted = shift_selection(&selection, &changes);
        assert_eq!(shifted, SelectionRange::new(2, 7, false));
    }

    #[test]
    fn integer_offsets_map_before_and_after_insertions() {
        let changes = vec![Change::new(2, 2, "XX")];
        assert_eq!(map_position(2, true, &changes), 2);
        assert_eq!(map_position(2, false, &changes), 4);
        assert_eq!(map_position(1, false, &changes), 1);
        assert_eq!(map_position(3, false, &changes), 5);
    }
}