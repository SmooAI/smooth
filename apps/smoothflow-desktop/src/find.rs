//! Find in a terminal: every place a text is at in the screen and its history.
//! libghostty-vt searches nothing itself, so this goes over the characters it
//! hands out.

use crate::ghostty::Rows;

/// The cells of one match in one row, `end` not included. A match that goes
/// over the edge has one for each row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// Counted from the oldest line kept.
    pub row: usize,
    pub start: usize,
    pub end: usize,
}

/// What the find bar shows. The newest match counts as the first one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Find {
    pub needle: String,
    /// Newest first.
    pub matches: Vec<Vec<Span>>,
    pub chosen: Option<usize>,
}

impl Find {
    /// "3 of 12", "12 found", "No matches".
    #[must_use]
    pub fn count(&self) -> String {
        if self.needle.is_empty() {
            return String::new();
        }
        match (self.chosen, self.matches.len()) {
            (_, 0) => "No matches".into(),
            (Some(i), n) => format!("{} of {n}", i + 1),
            (None, n) => format!("{n} found"),
        }
    }

    /// Go to an older match, or a newer one; around at the ends. Returns the row
    /// it is in.
    pub fn step(&mut self, is_older: bool) -> Option<usize> {
        let n = self.matches.len();
        if n == 0 {
            return None;
        }
        let i = match (self.chosen, is_older) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        };
        self.chosen = Some(i);
        self.row()
    }

    /// The row of the chosen match.
    #[must_use]
    pub fn row(&self) -> Option<usize> {
        Some(self.matches.get(self.chosen?)?.first()?.row)
    }

    /// Other matches for the same needle: the chosen one stays the chosen one if
    /// it is still there.
    pub fn found(&mut self, matches: Vec<Vec<Span>>) {
        let was = self.chosen.and_then(|i| self.matches.get(i).cloned());
        self.chosen = was.and_then(|m| matches.iter().position(|n| *n == m).or_else(|| (!matches.is_empty()).then_some(0)));
        self.matches = matches;
    }

    /// The marked cells of `row`: from, to, and whether it is the chosen match.
    #[must_use]
    pub fn marks(&self, row: usize) -> Vec<(usize, usize, bool)> {
        // Newest first: the rows go down as the index goes up.
        let from = self.matches.partition_point(|m| m.first().is_some_and(|s| s.row > row));
        self.matches[from..]
            .iter()
            .enumerate()
            .take_while(|(_, m)| m.last().is_some_and(|s| s.row >= row))
            .flat_map(|(i, m)| m.iter().map(move |s| (from + i, s)))
            .filter(|(_, s)| s.row == row)
            .map(|(i, s)| (s.start, s.end, self.chosen == Some(i)))
            .collect()
    }
}

fn folded(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

/// Every place `needle` is at, newest first; big and small letters are the same.
/// `first` is the row `rows` starts at.
#[must_use]
pub fn search(rows: &Rows, first: usize, needle: &str) -> Vec<Vec<Span>> {
    let needle: Vec<char> = needle.chars().map(folded).collect();
    let Some(start) = needle.first().copied() else { return Vec::new() };
    let mut all = Vec::new();
    // One line as it was written, over all the rows it takes.
    let mut line: Vec<char> = Vec::new();
    let mut at: Vec<(usize, usize)> = Vec::new();
    for (i, cells) in rows.chars.chunks(rows.cols.max(1)).enumerate() {
        for (col, c) in cells.iter().enumerate() {
            if let Some(c) = c {
                line.push(folded(*c));
                at.push((i, col));
            }
        }
        if rows.wraps.get(i) == Some(&true) && i + 1 < rows.wraps.len() {
            continue;
        }
        let mut from = 0;
        while let Some(hit) = line[from..].iter().position(|c| *c == start) {
            let hit = from + hit;
            if line[hit..].starts_with(&needle) {
                all.push(spans(rows, first, &at[hit..hit + needle.len()]));
                from = hit + needle.len();
            } else {
                from = hit + 1;
            }
        }
        line.clear();
        at.clear();
    }
    all.reverse();
    all
}

fn spans(rows: &Rows, first: usize, cells: &[(usize, usize)]) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    for (row, col) in cells {
        // The second half of a wide character belongs to it.
        let is_wide = col + 1 < rows.cols && rows.chars.get(row * rows.cols + col + 1) == Some(&None);
        let end = col + if is_wide { 2 } else { 1 };
        match out.last_mut() {
            Some(s) if s.row == first + row => s.end = end,
            _ => out.push(Span {
                row: first + row,
                start: *col,
                end,
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(cols: usize, lines: &[(&str, bool)]) -> Rows {
        let mut r = Rows { cols, ..Rows::default() };
        for (text, wraps) in lines {
            let mut cells: Vec<Option<char>> = Vec::new();
            for c in text.chars() {
                cells.push(Some(c));
                if c == '漢' {
                    cells.push(None);
                }
            }
            cells.resize(cols, Some(' '));
            r.chars.extend(cells);
            r.wraps.push(*wraps);
        }
        r
    }

    const fn span(row: usize, start: usize, end: usize) -> Span {
        Span { row, start, end }
    }

    #[test]
    fn finds_all_of_them_newest_first() {
        let r = rows(10, &[("Error one", false), ("no", false), ("an error", false)]);
        assert_eq!(search(&r, 100, "eRROR"), vec![vec![span(102, 3, 8)], vec![span(100, 0, 5)]]);
        assert_eq!(search(&r, 0, "gone"), Vec::<Vec<Span>>::new());
        assert_eq!(search(&r, 0, ""), Vec::<Vec<Span>>::new());
        assert_eq!(search(&rows(6, &[("aaaaa", false)]), 0, "aa").len(), 2, "matches don't overlap");
        assert_eq!(search(&Rows::default(), 0, "a"), Vec::<Vec<Span>>::new());
    }

    #[test]
    fn a_line_that_wraps_is_one_line() {
        let r = rows(5, &[("12345", true), ("67", false), ("89", true)]);
        assert_eq!(search(&r, 0, "4567"), vec![vec![span(0, 3, 5), span(1, 0, 2)]]);
        assert_eq!(search(&r, 0, "7 8"), Vec::<Vec<Span>>::new(), "another line");
        assert_eq!(search(&r, 0, "89"), vec![vec![span(2, 0, 2)]], "the last row says it goes on");
    }

    #[test]
    fn wide_characters_count_two_cells() {
        let r = rows(8, &[("a漢b", false)]);
        assert_eq!(search(&r, 0, "漢"), vec![vec![span(0, 1, 3)]]);
        assert_eq!(search(&r, 0, "漢b"), vec![vec![span(0, 1, 4)]]);
        assert_eq!(search(&rows(4, &[("ÄÖ", false)]), 0, "äö").len(), 1);
    }

    #[test]
    fn steps_go_round_and_the_bar_counts() {
        let r = rows(10, &[("a", false), ("a", false), ("a", false)]);
        let mut f = Find {
            needle: "a".into(),
            ..Find::default()
        };
        assert_eq!(f.count(), "No matches");
        assert_eq!(f.step(true), None);
        f.found(search(&r, 0, "a"));
        assert_eq!(f.count(), "3 found");
        assert_eq!(f.step(true), Some(2), "the newest first");
        assert_eq!((f.step(true), f.count().as_str()), (Some(1), "2 of 3"));
        assert_eq!(f.marks(1), vec![(0, 1, true)]);
        assert_eq!(f.marks(0), vec![(0, 1, false)]);
        assert_eq!(f.marks(7), vec![]);
        // More output: the chosen one is still the same place.
        let more = rows(10, &[("a", false), ("a", false), ("a", false), ("a", false)]);
        f.found(search(&more, 0, "a"));
        assert_eq!((f.row(), f.count().as_str()), (Some(1), "3 of 4"));
        f.found(search(&rows(10, &[("a", false)]), 0, "a"));
        assert_eq!(f.count(), "1 of 1");
        assert_eq!(f.step(false), Some(0));
        f.needle.clear();
        assert_eq!(f.count(), "");
    }

    #[test]
    fn marks_of_a_match_over_the_edge_are_on_both_rows() {
        let r = rows(5, &[("12345", true), ("67", false)]);
        let mut f = Find {
            needle: "4567".into(),
            ..Find::default()
        };
        f.found(search(&r, 0, "4567"));
        f.step(true);
        assert_eq!(f.marks(0), vec![(3, 5, true)]);
        assert_eq!(f.marks(1), vec![(0, 2, true)]);
    }
}
