//! Find and Replace.
//!
//! Finding looks at what cells show (values) or what they hold (formulas and typed
//! values), as Excel's "Look in" does. Replacing always edits what cells hold, so a
//! formula keeps working: replacing "Q1" with "Q2" in `=SUM(Q1!B2:B9)` points it at the
//! other sheet.
//!
//! `*` matches any run of characters, `?` any one character, and `~` makes the next
//! character literal, as in Excel.

use serde::Deserialize;
use serde_json::{json, Value};

use ironcalc_base::UserModel;

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum LookIn {
    #[default]
    Values,
    Formulas,
}

#[derive(Deserialize, Clone, Default)]
pub struct Options {
    pub query: String,
    #[serde(default)]
    pub match_case: bool,
    /// The whole cell must match, not part of it.
    #[serde(default)]
    pub whole_cell: bool,
    #[serde(default)]
    pub look_in: LookIn,
    /// Search every sheet, starting with `sheet`.
    #[serde(default)]
    pub all_sheets: bool,
    /// Down columns rather than across rows.
    #[serde(default)]
    pub by_columns: bool,
}

/// Only within these cells, 1-based and inclusive, when set.
#[derive(Deserialize, Clone, Copy)]
pub struct Within {
    pub r1: i32,
    pub c1: i32,
    pub r2: i32,
    pub c2: i32,
}

// MARK: - Patterns

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Char(char),
    One,
    Any,
}

struct Pattern {
    tokens: Vec<Token>,
    match_case: bool,
}

impl Pattern {
    fn new(query: &str, match_case: bool) -> Pattern {
        let mut tokens = Vec::new();
        let mut chars = query.chars();
        while let Some(c) = chars.next() {
            tokens.push(match c {
                '~' => match chars.next() {
                    Some(next) => Token::Char(next),
                    None => Token::Char('~'),
                },
                '*' => {
                    if tokens.last() == Some(&Token::Any) {
                        continue;
                    }
                    Token::Any
                }
                '?' => Token::One,
                c => Token::Char(c),
            });
        }
        Pattern { tokens, match_case }
    }

    fn same(&self, a: char, b: char) -> bool {
        a == b || (!self.match_case && a.to_lowercase().eq(b.to_lowercase()))
    }

    /// The end of the longest match of tokens[t..] starting at text[i..], if any.
    fn match_at(&self, text: &[char], i: usize, t: usize) -> Option<usize> {
        let Some(token) = self.tokens.get(t) else { return Some(i) };
        match token {
            Token::Char(c) => (i < text.len() && self.same(text[i], *c)).then(|| self.match_at(text, i + 1, t + 1)).flatten(),
            Token::One => (i < text.len()).then(|| self.match_at(text, i + 1, t + 1)).flatten(),
            // Greedy, as Excel is: "a*b" in "a1b2b" replaces all of it.
            Token::Any => (i..=text.len()).rev().find_map(|j| self.match_at(text, j, t + 1)),
        }
    }

    fn whole(&self, text: &[char]) -> bool {
        self.match_at(text, 0, 0) == Some(text.len())
    }

    /// Non-overlapping matches, left to right, as character ranges.
    fn all(&self, text: &[char]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut i = 0;
        while i <= text.len() {
            match self.match_at(text, i, 0) {
                // An empty match (a pattern of only "*") would loop; take a character.
                Some(end) if end > i => {
                    out.push((i, end));
                    i = end;
                }
                _ => i += 1,
            }
            if self.tokens.is_empty() {
                break;
            }
        }
        out
    }

    fn found_in(&self, text: &str, whole_cell: bool) -> bool {
        let chars: Vec<char> = text.chars().collect();
        if whole_cell {
            self.whole(&chars)
        } else {
            !self.all(&chars).is_empty()
        }
    }

    /// The text with matches replaced, and how many there were.
    fn replace(&self, text: &str, with: &str, whole_cell: bool) -> (String, usize) {
        let chars: Vec<char> = text.chars().collect();
        if whole_cell {
            return if self.whole(&chars) { (with.to_string(), 1) } else { (text.to_string(), 0) };
        }
        let found = self.all(&chars);
        let mut out = String::new();
        let mut at = 0;
        for (a, b) in &found {
            out.extend(&chars[at..*a]);
            out.push_str(with);
            at = *b;
        }
        out.extend(&chars[at..]);
        (out, found.len())
    }
}

// MARK: - Commands

fn sheet_order(model: &UserModel, first: u32, all: bool) -> Vec<u32> {
    let count = model.get_model().workbook.worksheets.len() as u32;
    if !all {
        return vec![first];
    }
    (0..count).map(|i| (first + i) % count).collect()
}

/// The text a cell is searched by.
fn searched_text(model: &UserModel, sheet: u32, row: i32, column: i32, look_in: LookIn) -> String {
    match look_in {
        LookIn::Values => model.get_formatted_cell_value(sheet, row, column).unwrap_or_default(),
        LookIn::Formulas => model.get_model().get_localized_cell_content(sheet, row, column).unwrap_or_default(),
    }
}

/// A number's plain digits, so "4200" finds a cell showing "4,200" or "$4,200.00".
fn plain_number(model: &UserModel, sheet: u32, row: i32, column: i32) -> Option<String> {
    match model.get_model().get_cell_value_by_index(sheet, row, column).ok()? {
        ironcalc_base::cell::CellValue::Number(n) => Some(if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", n as i64) } else { format!("{n}") }),
        _ => None,
    }
}

/// Whether a cell matches: by what it shows (or, for numbers, their digits) or what it holds.
fn cell_matches(model: &UserModel, pattern: &Pattern, sheet: u32, row: i32, column: i32, options: &Options) -> bool {
    let text = searched_text(model, sheet, row, column, options.look_in);
    if text.is_empty() {
        return false;
    }
    if pattern.found_in(&text, options.whole_cell) {
        return true;
    }
    options.look_in == LookIn::Values
        && plain_number(model, sheet, row, column).is_some_and(|digits| digits != text && pattern.found_in(&digits, options.whole_cell))
}

/// The cells of a sheet in search order.
fn cells(model: &UserModel, sheet: u32, by_columns: bool, within: Option<Within>) -> Vec<(i32, i32)> {
    let Ok(ws) = model.get_model().workbook.worksheet(sheet) else { return vec![] };
    let mut out: Vec<(i32, i32)> = ws
        .sheet_data
        .cells()
        .map(|(r, c, _)| (r, c))
        .filter(|(r, c)| within.map_or(true, |w| (w.r1..=w.r2).contains(r) && (w.c1..=w.c2).contains(c)))
        .collect();
    if by_columns {
        out.sort_by_key(|(r, c)| (*c, *r));
    } else {
        out.sort();
    }
    out
}

/// Every matching cell: `{"matches": [[sheet, row, column], …], "truncated": bool}`.
pub fn find(model: &UserModel, sheet: u32, options: &Options, within: Option<Within>, limit: usize) -> Result<Value, String> {
    if options.query.is_empty() {
        return Ok(json!({ "matches": [], "truncated": false }));
    }
    let pattern = Pattern::new(&options.query, options.match_case);
    let mut matches = Vec::new();
    for s in sheet_order(model, sheet, options.all_sheets && within.is_none()) {
        if model.get_model().workbook.worksheet(s).map(|w| w.state != ironcalc_base::types::SheetState::Visible).unwrap_or(true) {
            continue;
        }
        for (row, column) in cells(model, s, options.by_columns, within) {
            if cell_matches(model, &pattern, s, row, column, options) {
                if matches.len() == limit {
                    return Ok(json!({ "matches": matches, "truncated": true }));
                }
                matches.push(json!([s, row, column]));
            }
        }
    }
    Ok(json!({ "matches": matches, "truncated": false }))
}

/// Replaces in what the given cells hold. Cells that no longer match are skipped.
/// Returns `{"cells": n, "replaced": m}`: cells changed and occurrences replaced.
pub fn replace(model: &mut UserModel, options: &Options, replacement: &str, targets: &[(u32, i32, i32)]) -> Result<Value, String> {
    if options.query.is_empty() {
        return Ok(json!({ "cells": 0, "replaced": 0 }));
    }
    let pattern = Pattern::new(&options.query, options.match_case);
    let mut changes: Vec<(u32, i32, i32, String)> = Vec::new();
    let mut replaced = 0;
    for &(sheet, row, column) in targets {
        // Finding by values may have matched what a formula shows; the replacement
        // still goes into what the cell holds, which must match too.
        let held = model.get_model().get_localized_cell_content(sheet, row, column).unwrap_or_default();
        if held.is_empty() {
            continue;
        }
        if options.look_in == LookIn::Values && !cell_matches(model, &pattern, sheet, row, column, options) {
            continue;
        }
        let (text, n) = pattern.replace(&held, replacement, options.whole_cell);
        if n > 0 && text != held {
            replaced += n;
            changes.push((sheet, row, column, text));
        }
    }
    model.pause_evaluation();
    let mut outcome = Ok(());
    for (sheet, row, column, text) in &changes {
        outcome = model.set_user_input(*sheet, *row, *column, text);
        if outcome.is_err() {
            break;
        }
    }
    model.resume_evaluation();
    model.evaluate();
    outcome?;
    Ok(json!({ "cells": changes.len(), "replaced": replaced }))
}

#[cfg(test)]
mod unit {
    use super::*;

    fn found(query: &str, text: &str, case: bool, whole: bool) -> bool {
        Pattern::new(query, case).found_in(text, whole)
    }

    #[test]
    fn plain_and_wildcard_matching() {
        assert!(found("app", "Pineapple", false, false));
        assert!(!found("APP", "Pineapple", true, false));
        assert!(!found("app", "Pineapple", false, true));
        assert!(found("pine*", "Pineapple", false, true));
        assert!(found("p?ne", "Pine", false, true));
        assert!(!found("p?ne", "Pane2", false, true));
        assert!(found("~*", "5*3", false, false));
        assert!(!found("~*", "53", false, false));
        assert!(found("100~?", "100?", false, true));
    }

    #[test]
    fn replacing_keeps_the_rest() {
        let p = Pattern::new("cat", false);
        assert_eq!(p.replace("Cat and cat, concat", "dog", false), ("dog and dog, condog".into(), 3));
        assert_eq!(p.replace("Cat", "dog", true), ("dog".into(), 1));
        assert_eq!(p.replace("Cats", "dog", true), ("Cats".into(), 0));
        let w = Pattern::new("a*b", false);
        assert_eq!(w.replace("xa1b2by", "_", false), ("x_y".into(), 1));
        let q = Pattern::new("ß", false);
        assert_eq!(q.replace("Straße", "ss", false).1, 1);
    }
}
