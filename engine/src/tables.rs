//! Tables and filters.
//!
//! IronCalc keeps neither filters nor editable tables, so their state lives here, as
//! JSON in the workbook's application state (see vendor/ironcalc_base/GRIDWORK.md).
//! That state is part of IronCalc's undo history, so undo puts a table's range or a
//! column's filter back together with the cells.
//!
//! Every command runs inside one history batch (see `commands::run_json`). Before it
//! runs, `effect_of` notes what it will do to rows, columns and cells; afterwards
//! `after` moves ranges (inserting rows inside a table grows it), grows tables that
//! were typed next to, renames table columns after their header cells, and records the
//! new state. IronCalc's own table list, which structured references (`Sales[Units]`)
//! resolve against, is rebuilt from the state.
//!
//! A filter hides the rows that don't match, as Excel does: hidden rows are IronCalc's.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use ironcalc_base::cell::CellValue;
use ironcalc_base::expressions::types::Area;
use ironcalc_base::types::{Color, Table as IcTable, TableColumn as IcColumn, TableStyleInfo};
use ironcalc_base::UserModel;

use crate::data;

const KEY: &str = "gw.data";
const LAST_ROW: i32 = 1_048_576;
const LAST_COLUMN: i32 = 16_384;
pub const DEFAULT_STYLE: &str = "TableStyleMedium2";

// MARK: - State

/// A block of cells, 1-based and inclusive.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rect {
    pub r1: i32,
    pub c1: i32,
    pub r2: i32,
    pub c2: i32,
}

impl Rect {
    pub fn of(area: &Area) -> Rect {
        Rect { r1: area.row, c1: area.column, r2: area.row + area.height - 1, c2: area.column + area.width - 1 }
    }

    pub fn contains(&self, row: i32, column: i32) -> bool {
        (self.r1..=self.r2).contains(&row) && (self.c1..=self.c2).contains(&column)
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        self.r1 <= o.r2 && o.r1 <= self.r2 && self.c1 <= o.c2 && o.c1 <= self.c2
    }

    pub fn a1(&self) -> String {
        format!("{}{}:{}{}", column_letters(self.c1), self.r1, column_letters(self.c2), self.r2)
    }

    pub fn parse(s: &str) -> Option<Rect> {
        let (a, b) = s.split_once(':').unwrap_or((s, s));
        let (c1, r1) = parse_cell(a)?;
        let (c2, r2) = parse_cell(b)?;
        Some(Rect { r1: r1.min(r2), c1: c1.min(c2), r2: r1.max(r2), c2: c1.max(c2) })
    }
}

pub fn column_letters(mut n: i32) -> String {
    let mut s = Vec::new();
    while n > 0 {
        s.push((b'A' + ((n - 1) % 26) as u8) as char);
        n = (n - 1) / 26;
    }
    s.iter().rev().collect()
}

fn parse_cell(s: &str) -> Option<(i32, i32)> {
    let s = s.trim().replace('$', "");
    let split = s.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = s.split_at(split);
    if letters.is_empty() || !letters.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let col = letters.chars().try_fold(0i32, |n, c| n.checked_mul(26).map(|n| n + (c.to_ascii_uppercase() as i32 - 64)))?;
    let row: i32 = digits.parse().ok()?;
    ((1..=LAST_COLUMN).contains(&col) && (1..=LAST_ROW).contains(&row)).then_some((col, row))
}

/// How one column is filtered.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Criteria {
    /// Rows whose cell shows one of these values (ignoring case); `blanks` keeps empty cells.
    Values {
        values: Vec<String>,
        #[serde(default)]
        blanks: bool,
    },
    /// One or two conditions, both (`and`) or either.
    Condition {
        first: Condition,
        #[serde(default)]
        second: Option<Condition>,
        #[serde(default)]
        and: bool,
    },
    /// A filter from a file that Gridwork can't apply (top 10, by color, by date
    /// period). Rows stay as the file hid them and the filter is saved back as it was.
    Kept { xml: String },
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Condition {
    /// equal, not_equal, greater, greater_or_equal, less, less_or_equal, begins,
    /// ends, contains, not_contains
    pub op: String,
    pub value: String,
}

/// A filter on a range: its first row holds the buttons.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Filter {
    pub range: Rect,
    /// By column offset from the range's first column.
    #[serde(default)]
    pub columns: BTreeMap<i32, Criteria>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Column {
    pub id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totals_function: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totals_label: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Table {
    pub id: u32,
    pub name: String,
    /// The sheet's id, which survives renames and moves.
    pub sheet: u32,
    /// Header row, data and totals row.
    pub range: Rect,
    pub header: bool,
    pub totals: bool,
    pub style: String,
    pub banded_rows: bool,
    pub banded_columns: bool,
    pub first_column: bool,
    pub last_column: bool,
    /// Filter buttons in the header row.
    pub buttons: bool,
    pub columns: Vec<Column>,
    #[serde(default)]
    pub filter: BTreeMap<i32, Criteria>,
    /// The part it was read from, for saving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
}

impl Table {
    /// The rows a filter looks at: between the header and totals rows.
    pub fn data_rows(&self) -> (i32, i32) {
        (self.range.r1 + self.header as i32, self.range.r2 - self.totals as i32)
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
pub struct State {
    /// At most one per sheet, by sheet id: a filter on a plain range.
    #[serde(default)]
    pub filters: BTreeMap<u32, Filter>,
    #[serde(default)]
    pub tables: Vec<Table>,
    #[serde(default)]
    pub next_id: u32,
    /// Data validation rules (validation.rs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub validations: Vec<crate::validation::Validation>,
    /// Charts (charts.rs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub charts: Vec<crate::charts::Chart>,
    /// Pivot tables (pivots.rs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pivots: Vec<crate::pivots::Pivot>,
}

impl State {
    pub fn load(model: &UserModel) -> State {
        model.app_state(KEY).and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
    }

    /// Records the state as an undoable change (no change, no record).
    fn store(&self, model: &mut UserModel) {
        let value = if self.is_empty() { None } else { serde_json::to_string(self).ok() };
        model.set_app_state(KEY, value);
    }

    /// Sets the state without recording it: when a file is read.
    pub fn put(&self, model: &mut UserModel) {
        let value = if self.is_empty() { None } else { serde_json::to_string(self).ok() };
        model.put_app_state(KEY, value);
        sync_ironcalc(model, self);
    }

    pub fn is_empty(&self) -> bool {
        self.filters.is_empty() && self.tables.is_empty() && self.validations.is_empty() && self.charts.is_empty() && self.pivots.is_empty()
    }

    /// Records the state now, for commands of other modules.
    pub(crate) fn store_now(&self, model: &mut UserModel) {
        self.store(model);
    }

    fn table_named(&self, name: &str) -> Option<usize> {
        self.tables.iter().position(|t| t.name.eq_ignore_ascii_case(name))
    }

    fn table_at(&self, sheet_id: u32, row: i32, column: i32) -> Option<usize> {
        self.tables.iter().position(|t| t.sheet == sheet_id && t.range.contains(row, column))
    }

    fn new_id(&mut self) -> u32 {
        self.next_id = self.next_id.max(self.tables.iter().map(|t| t.id).max().unwrap_or(0)) + 1;
        self.next_id
    }

    pub(crate) fn new_chart_id(&mut self) -> u32 {
        self.charts.iter().map(|c| c.id).max().unwrap_or(0) + 1
    }
}

pub(crate) fn sheet_id(model: &UserModel, sheet: u32) -> Result<u32, String> {
    Ok(model.get_model().workbook.worksheet(sheet)?.sheet_id)
}

pub(crate) fn sheet_index(model: &UserModel, sheet_id: u32) -> Option<u32> {
    model.get_model().workbook.worksheets.iter().position(|w| w.sheet_id == sheet_id).map(|i| i as u32)
}

/// Rebuilds IronCalc's tables, which structured references resolve against.
fn sync_ironcalc(model: &mut UserModel, state: &State) {
    let names: HashMap<u32, String> = model.get_model().workbook.worksheets.iter().map(|w| (w.sheet_id, w.name.clone())).collect();
    let mut tables = HashMap::new();
    for t in &state.tables {
        let Some(sheet_name) = names.get(&t.sheet) else { continue };
        let columns = t
            .columns
            .iter()
            .map(|c| IcColumn {
                id: c.id,
                name: c.name.clone(),
                totals_row_label: c.totals_label.clone(),
                totals_row_function: c.totals_function.clone(),
                ..Default::default()
            })
            .collect();
        tables.insert(
            t.name.clone(),
            IcTable {
                name: t.name.clone(),
                display_name: t.name.clone(),
                sheet_name: sheet_name.clone(),
                reference: t.range.a1(),
                totals_row_count: t.totals as u32,
                header_row_count: t.header as u32,
                header_row_dxf_id: None,
                data_dxf_id: None,
                totals_row_dxf_id: None,
                columns,
                style_info: TableStyleInfo {
                    name: Some(t.style.clone()),
                    show_first_column: t.first_column,
                    show_last_column: t.last_column,
                    show_row_stripes: t.banded_rows,
                    show_column_stripes: t.banded_columns,
                },
                has_filters: t.buttons,
            },
        );
    }
    model.set_tables(tables);
}

// MARK: - Following edits

/// What a command does to the sheet, as far as tables and filters care.
pub enum Effect {
    None,
    Rows { sheet: u32, at: i32, count: i32 },
    Columns { sheet: u32, at: i32, count: i32 },
    MoveRows { sheet: u32, at: i32, count: i32, delta: i32 },
    MoveColumns { sheet: u32, at: i32, count: i32, delta: i32 },
    /// Cells written, which may grow a table they touch.
    Write { sheet: u32, rect: Rect },
    /// Undo and redo restore the state themselves.
    History,
}

/// Call before the command runs, with the sheet ids as they are then.
pub fn effect(model: &UserModel, sheet: u32, make: impl FnOnce(u32) -> Effect) -> Effect {
    match sheet_id(model, sheet) {
        Ok(id) => make(id),
        Err(_) => Effect::None,
    }
}

/// Call after the command ran, with the state from before it.
pub fn after(model: &mut UserModel, before: State, effect: Effect, names_before: &[(u32, String)]) {
    if matches!(effect, Effect::History) {
        let now = State::load(model);
        sync_ironcalc(model, &now);
        // Undoing a filter shows rows again, which SUBTOTAL must see.
        if now != before {
            model.evaluate();
        }
        return;
    }
    let current = State::load(model);
    // Commands of this module store their own state; structural effects start from `before`.
    let mut state = if current != before { current } else { before };
    let names_now = crate::validation::names(model);
    crate::validation::follow(&mut state, &effect, names_before, &names_now);
    crate::charts::follow(&mut state, &effect, names_before, &names_now);
    crate::pivots::follow(&mut state, &effect, names_before, &names_now);
    match effect {
        Effect::Rows { sheet, at, count } => {
            // Deleting a table's header row removes the table; its cells stay.
            if count < 0 {
                state.tables.retain(|t| !(t.sheet == sheet && t.header && (at..at - count).contains(&t.range.r1)));
            }
            for t in state.tables.iter_mut().filter(|t| t.sheet == sheet) {
                t.range = shift_rows(t.range, at, count).unwrap_or(Rect { r2: -1, ..t.range });
            }
            state.tables.retain(|t| t.range.r2 >= t.range.r1);
            // A deleted totals row is no longer one.
            if count < 0 {
                for t in state.tables.iter_mut().filter(|t| t.sheet == sheet && t.totals && t.range.r2 <= t.range.r1 + t.header as i32) {
                    t.totals = false;
                }
            }
            if let Some(f) = state.filters.get_mut(&sheet) {
                match shift_rows(f.range, at, count) {
                    Some(r) if !(count < 0 && (at..at - count).contains(&f.range.r1)) => f.range = r,
                    _ => {
                        state.filters.remove(&sheet);
                    }
                }
            }
        }
        Effect::Columns { sheet, at, count } => {
            for t in state.tables.iter_mut().filter(|t| t.sheet == sheet) {
                let old = t.range;
                match shift_columns(old, at, count) {
                    Some(r) => {
                        shift_column_list(&mut t.columns, &mut t.filter, old, at, count, &mut 0);
                        t.range = r;
                    }
                    None => t.range.r2 = -1,
                }
            }
            state.tables.retain(|t| t.range.r2 >= t.range.r1);
            let mut ids = state.tables.iter().flat_map(|t| t.columns.iter().map(|c| c.id)).max().unwrap_or(0);
            for t in state.tables.iter_mut().filter(|t| t.sheet == sheet) {
                // New columns get ids beyond every table's.
                for c in t.columns.iter_mut().filter(|c| c.id == 0) {
                    ids += 1;
                    c.id = ids;
                }
            }
            if let Some(f) = state.filters.get_mut(&sheet) {
                let old = f.range;
                match shift_columns(old, at, count) {
                    Some(r) => {
                        let mut none = Vec::new();
                        shift_column_list(&mut none, &mut f.columns, old, at, count, &mut 0);
                        f.range = r;
                    }
                    None => {
                        state.filters.remove(&sheet);
                    }
                }
            }
        }
        Effect::MoveRows { sheet, at, count, delta } => {
            let map = |x: i32| moved(x, at, count, delta);
            for t in state.tables.iter_mut().filter(|t| t.sheet == sheet) {
                t.range = moved_rect(t.range, |r| Rect { r1: map(r.r1), r2: map(r.r2), ..r });
            }
            if let Some(f) = state.filters.get_mut(&sheet) {
                f.range = moved_rect(f.range, |r| Rect { r1: map(r.r1), r2: map(r.r2), ..r });
            }
        }
        Effect::MoveColumns { sheet, at, count, delta } => {
            let map = |x: i32| moved(x, at, count, delta);
            for t in state.tables.iter_mut().filter(|t| t.sheet == sheet) {
                t.range = moved_rect(t.range, |r| Rect { c1: map(r.c1), c2: map(r.c2), ..r });
            }
            if let Some(f) = state.filters.get_mut(&sheet) {
                f.range = moved_rect(f.range, |r| Rect { c1: map(r.c1), c2: map(r.c2), ..r });
            }
        }
        Effect::Write { sheet, rect } => grow_tables(model, &mut state, sheet, rect),
        Effect::None | Effect::History => {}
    }
    // Sheets that are gone take their tables and filters with them.
    let ids: Vec<u32> = model.get_model().workbook.worksheets.iter().map(|w| w.sheet_id).collect();
    state.tables.retain(|t| ids.contains(&t.sheet));
    state.filters.retain(|id, _| ids.contains(id));
    name_columns(model, &mut state);
    state.store(model);
    sync_ironcalc(model, &state);
}

/// A range after inserting (count > 0) or deleting (count < 0) rows at `at`. Inserting
/// inside the range grows it; at or above its first row moves it. Deleting shrinks it;
/// None when all of it is deleted.
pub(crate) fn shift_rows(r: Rect, at: i32, count: i32) -> Option<Rect> {
    let (r1, r2) = shift_span(r.r1, r.r2, at, count)?;
    Some(Rect { r1, r2, ..r })
}

pub(crate) fn shift_columns(r: Rect, at: i32, count: i32) -> Option<Rect> {
    let (c1, c2) = shift_span(r.c1, r.c2, at, count)?;
    Some(Rect { c1, c2, ..r })
}

fn shift_span(a: i32, b: i32, at: i32, count: i32) -> Option<(i32, i32)> {
    if count >= 0 {
        return Some(if at <= a {
            (a + count, b + count)
        } else if at <= b {
            (a, b + count)
        } else {
            (a, b)
        });
    }
    let (d1, d2) = (at, at - count - 1);
    let gone = |lo: i32, hi: i32| (hi.min(d2) - lo.max(d1) + 1).max(0);
    let kept = (b - a + 1) - gone(a, b);
    if kept <= 0 {
        return None;
    }
    // A first row that was deleted becomes the first row after the deleted ones.
    let new_a = if (d1..=d2).contains(&a) { d1 } else { a - gone(1, a - 1) };
    Some((new_a, new_a + kept - 1))
}

/// Moves a table's column list and filter offsets for inserted or deleted columns.
fn shift_column_list(columns: &mut Vec<Column>, filter: &mut BTreeMap<i32, Criteria>, old: Rect, at: i32, count: i32, _ids: &mut u32) {
    if count > 0 {
        if at > old.c1 && at <= old.c2 {
            let i = (at - old.c1) as usize;
            if !columns.is_empty() {
                for k in 0..count {
                    columns.insert(i + k as usize, Column { id: 0, name: String::new(), totals_function: None, totals_label: None });
                }
            }
            *filter = std::mem::take(filter).into_iter().map(|(o, c)| (if o >= i as i32 { o + count } else { o }, c)).collect();
        }
    } else {
        let (d1, d2) = (at, at - count - 1);
        let keep: Vec<i32> = (old.c1..=old.c2).filter(|c| !(d1..=d2).contains(c)).map(|c| c - old.c1).collect();
        if !columns.is_empty() {
            let mut i = 0;
            columns.retain(|_| {
                let k = keep.contains(&i);
                i += 1;
                k
            });
        }
        *filter = std::mem::take(filter)
            .into_iter()
            .filter_map(|(o, c)| keep.iter().position(|k| *k == o).map(|p| (p as i32, c)))
            .collect();
    }
}

/// Where row (or column) x goes when `count` from `at` move by `delta`.
fn moved(x: i32, at: i32, count: i32, delta: i32) -> i32 {
    let end = at + count - 1;
    if (at..=end).contains(&x) {
        x + delta
    } else if delta > 0 && (end + 1..=end + delta).contains(&x) {
        x - count
    } else if delta < 0 && (at + delta..at).contains(&x) {
        x + count
    } else {
        x
    }
}

/// A range after a move, if it stayed in one piece; otherwise where it was.
fn moved_rect(r: Rect, f: impl Fn(Rect) -> Rect) -> Rect {
    let n = f(r);
    if n.r2 - n.r1 == r.r2 - r.r1 && n.c2 - n.c1 == r.c2 - r.c1 {
        n
    } else {
        r
    }
}

/// Typing in the row under a table, or the column to its right, makes it part of the
/// table (as Excel's AutoCorrect does).
fn grow_tables(model: &UserModel, state: &mut State, sheet: u32, w: Rect) {
    let Some(index) = sheet_index(model, sheet) else { return };
    let filled = |r: i32, c: i32| model.get_formatted_cell_value(index, r, c).map(|t| !t.is_empty()).unwrap_or(false);
    let others: Vec<Rect> = state.tables.iter().filter(|t| t.sheet == sheet).map(|t| t.range).collect();
    let mut next_column_id = state.tables.iter().flat_map(|t| t.columns.iter().map(|c| c.id)).max().unwrap_or(0);
    for t in state.tables.iter_mut().filter(|t| t.sheet == sheet) {
        let r = t.range;
        // Rows below.
        if !t.totals && w.r1 <= r.r2 + 1 && w.r2 > r.r2 && w.c1 <= r.c2 && w.c2 >= r.c1 {
            let mut last = r.r2;
            for row in r.r2 + 1..=w.r2 {
                if (r.c1..=r.c2).any(|c| filled(row, c)) {
                    last = row;
                } else {
                    break;
                }
            }
            let grown = Rect { r2: last, ..r };
            if last > r.r2 && !others.iter().any(|o| *o != r && o.intersects(&grown)) {
                t.range = grown;
            }
        }
        let r = t.range;
        // Columns to the right, named in the header row.
        if t.header && w.c1 <= r.c2 + 1 && w.c2 > r.c2 && w.r1 <= r.r2 && w.r2 >= r.r1 {
            let mut last = r.c2;
            for col in r.c2 + 1..=w.c2 {
                if (r.r1..=r.r2).any(|row| filled(row, col)) {
                    last = col;
                } else {
                    break;
                }
            }
            let grown = Rect { c2: last, ..r };
            if last > r.c2 && !others.iter().any(|o| *o != r && o.intersects(&grown)) {
                for _ in r.c2 + 1..=last {
                    next_column_id += 1;
                    t.columns.push(Column { id: next_column_id, name: String::new(), totals_function: None, totals_label: None });
                }
                t.range = grown;
            }
        }
    }
}

/// Table column names follow their header cells; empty and repeated names are made
/// unique, as Excel does ("Column3", "Units2").
fn name_columns(model: &UserModel, state: &mut State) {
    let mut next_id = state.tables.iter().flat_map(|t| t.columns.iter().map(|c| c.id)).max().unwrap_or(0);
    for t in state.tables.iter_mut() {
        let Some(index) = sheet_index(model, t.sheet) else { continue };
        let width = (t.range.c2 - t.range.c1 + 1) as usize;
        while t.columns.len() < width {
            next_id += 1;
            t.columns.push(Column { id: next_id, name: String::new(), totals_function: None, totals_label: None });
        }
        t.columns.truncate(width);
        let mut used: Vec<String> = Vec::new();
        for (i, column) in t.columns.iter_mut().enumerate() {
            let mut name = if t.header {
                model.get_formatted_cell_value(index, t.range.r1, t.range.c1 + i as i32).unwrap_or_default().trim().to_string()
            } else {
                column.name.clone()
            };
            if name.is_empty() {
                name = format!("Column{}", i + 1);
            }
            let base = name.clone();
            let mut k = 2;
            while used.iter().any(|u| u.eq_ignore_ascii_case(&name)) {
                name = format!("{base}{k}");
                k += 1;
            }
            used.push(name.clone());
            column.name = name;
        }
    }
}

// MARK: - Filtering

/// A cell as a filter sees it.
struct Seen {
    text: String,
    number: Option<f64>,
}

fn seen(model: &UserModel, sheet: u32, row: i32, column: i32) -> Seen {
    let text = model.get_formatted_cell_value(sheet, row, column).unwrap_or_default();
    let number = match model.get_model().get_cell_value_by_index(sheet, row, column) {
        Ok(CellValue::Number(n)) => Some(n),
        _ => None,
    };
    Seen { text, number }
}

fn wildcard(pattern: &str, text: &str) -> bool {
    // * any run, ? one character, ~ escapes.
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    fn go(p: &[char], t: &[char]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some('*') => (0..=t.len()).any(|i| go(&p[1..], &t[i..])),
            Some('?') => !t.is_empty() && go(&p[1..], &t[1..]),
            Some('~') if p.len() > 1 => t.first() == Some(&p[1]) && go(&p[2..], &t[1..]),
            Some(c) => t.first() == Some(c) && go(&p[1..], &t[1..]),
        }
    }
    go(&p, &t)
}

fn condition_matches(c: &Condition, cell: &Seen) -> bool {
    let value = c.value.trim();
    let number = value.parse::<f64>().ok();
    let text = cell.text.to_lowercase();
    let v = value.to_lowercase();
    let compare = |ord: fn(std::cmp::Ordering) -> bool| match (cell.number, number) {
        (Some(a), Some(b)) => a.partial_cmp(&b).is_some_and(ord),
        (None, None) if !cell.text.is_empty() => ord(text.cmp(&v)),
        _ => false,
    };
    match c.op.as_str() {
        "equal" => match (cell.number, number) {
            (Some(a), Some(b)) => a == b || wildcard(value, &cell.text),
            _ => wildcard(value, &cell.text),
        },
        "not_equal" => !condition_matches(&Condition { op: "equal".into(), value: c.value.clone() }, cell),
        "greater" => compare(|o| o.is_gt()),
        "greater_or_equal" => compare(|o| o.is_ge()),
        "less" => compare(|o| o.is_lt()),
        "less_or_equal" => compare(|o| o.is_le()),
        "begins" => text.starts_with(&v),
        "ends" => text.ends_with(&v),
        "contains" => text.contains(&v),
        "not_contains" => !text.contains(&v),
        _ => true,
    }
}

/// Whether a cell passes a column's filter. None: Gridwork can't tell (a kept filter).
fn passes(criteria: &Criteria, cell: &Seen) -> Option<bool> {
    match criteria {
        Criteria::Values { values, blanks } => Some(if cell.text.trim().is_empty() {
            *blanks
        } else {
            values.iter().any(|v| v.trim().eq_ignore_ascii_case(cell.text.trim()))
        }),
        Criteria::Condition { first, second, and } => {
            let a = condition_matches(first, cell);
            Some(match second {
                Some(s) if *and => a && condition_matches(s, cell),
                Some(s) => a || condition_matches(s, cell),
                None => a,
            })
        }
        Criteria::Kept { .. } => None,
    }
}

/// Shows the rows that pass every column's filter and hides the rest.
fn apply(model: &mut UserModel, sheet: u32, rows: (i32, i32), c1: i32, columns: &BTreeMap<i32, Criteria>) -> Result<(), String> {
    if rows.1 < rows.0 {
        return Ok(());
    }
    let mut want: Vec<Option<bool>> = Vec::with_capacity((rows.1 - rows.0 + 1) as usize);
    for row in rows.0..=rows.1 {
        let mut show = Some(true);
        for (offset, criteria) in columns {
            match passes(criteria, &seen(model, sheet, row, c1 + offset)) {
                Some(false) => {
                    show = Some(false);
                    break;
                }
                None => show = None,
                Some(true) => {}
            }
        }
        want.push(show);
    }
    // Change runs of rows at once.
    let ws = model.get_model().workbook.worksheet(sheet)?;
    let mut runs: Vec<(i32, i32, bool)> = Vec::new();
    for (i, w) in want.iter().enumerate() {
        let row = rows.0 + i as i32;
        let Some(show) = w else { continue };
        if ws.is_row_hidden(row)? == !show {
            continue;
        }
        match runs.last_mut() {
            Some((_, end, hidden)) if *end + 1 == row && *hidden == !show => *end = row,
            _ => runs.push((row, row, !show)),
        }
    }
    let changed = !runs.is_empty();
    for (start, end, hidden) in runs {
        model.set_rows_hidden(sheet, start, end, hidden)?;
    }
    // SUBTOTAL leaves out filtered rows; hiding rows doesn't recalculate by itself.
    if changed {
        model.evaluate();
    }
    Ok(())
}

/// The filter (a table's or the sheet's) whose range holds the cell.
enum Target {
    Table(usize),
    Sheet(u32),
}

fn target(state: &State, sheet_id: u32, row: i32, column: i32) -> Option<Target> {
    if let Some(i) = state.table_at(sheet_id, row, column) {
        return Some(Target::Table(i));
    }
    state.filters.get(&sheet_id).filter(|f| f.range.contains(row, column)).map(|_| Target::Sheet(sheet_id))
}

/// Its data rows, first column, and filters.
fn parts<'s>(state: &'s mut State, t: &Target) -> ((i32, i32), Rect, &'s mut BTreeMap<i32, Criteria>) {
    match t {
        Target::Table(i) => {
            let table = &mut state.tables[*i];
            (table.data_rows(), table.range, &mut table.filter)
        }
        Target::Sheet(id) => {
            let f = state.filters.get_mut(id).expect("sheet filter");
            ((f.range.r1 + 1, f.range.r2), f.range, &mut f.columns)
        }
    }
}

/// A sheet filter's range reaches down to the end of its data, which may have grown
/// since the filter was set.
fn extend_sheet_filter(model: &UserModel, state: &mut State, sheet: u32, sheet_id: u32) {
    if let Some(f) = state.filters.get_mut(&sheet_id) {
        let region = data::current_region(model.get_model(), sheet, f.range.r1, f.range.c1);
        let bottom = region.row + region.height - 1;
        if bottom > f.range.r2 && region.column <= f.range.c1 && region.column + region.width - 1 >= f.range.c2 {
            f.range.r2 = bottom;
        }
    }
}

// MARK: - Commands

/// Turns filter buttons on or off: a table's, or the sheet's around the cell.
pub fn toggle_filter(model: &mut UserModel, sheet: u32, row: i32, column: i32) -> Result<Value, String> {
    let id = sheet_id(model, sheet)?;
    let mut state = State::load(model);
    if let Some(i) = state.table_at(id, row, column) {
        let t = &mut state.tables[i];
        if !t.header {
            return Err("Turn on the table's header row to filter it".into());
        }
        t.buttons = !t.buttons;
        if !t.buttons {
            let rows = t.data_rows();
            t.filter.clear();
            model.set_rows_hidden(sheet, rows.0, rows.1, false)?;
        }
        let on = t.buttons;
        state.store(model);
        return Ok(json!(on));
    }
    if let Some(f) = state.filters.remove(&id) {
        if !f.columns.is_empty() && f.range.r2 > f.range.r1 {
            model.set_rows_hidden(sheet, f.range.r1 + 1, f.range.r2, false)?;
        }
        state.store(model);
        return Ok(json!(false));
    }
    let area = data::current_region(model.get_model(), sheet, row, column);
    if area.height < 1 || model.get_formatted_cell_value(sheet, row, column)?.is_empty() && area.width == 1 && area.height == 1 {
        return Err("Select a cell in your data to filter it".into());
    }
    let range = Rect::of(&area);
    if state.tables.iter().any(|t| t.sheet == id && t.range.intersects(&range)) {
        return Err("Filters can't overlap a table".into());
    }
    state.filters.insert(id, Filter { range, columns: BTreeMap::new() });
    state.store(model);
    Ok(json!(true))
}

/// What the filter menu of a column shows: its values (in rows the other columns'
/// filters keep) and how it is filtered now.
pub fn filter_values(model: &UserModel, sheet: u32, row: i32, column: i32) -> Result<Value, String> {
    let id = sheet_id(model, sheet)?;
    let mut state = State::load(model);
    let Some(t) = target(&state, id, row, column) else { return Err("No filter here".into()) };
    let (rows, range, columns) = parts(&mut state, &t);
    let offset = column - range.c1;
    let current = columns.get(&offset).cloned();
    let others: Vec<(i32, Criteria)> = columns.iter().filter(|(o, _)| **o != offset).map(|(o, c)| (*o, c.clone())).collect();
    let mut values: BTreeMap<String, (String, Option<f64>, usize)> = BTreeMap::new();
    let (mut blanks, mut numbers, mut texts) = (0usize, 0usize, 0usize);
    for r in rows.0..=rows.1 {
        let kept = others.iter().all(|(o, c)| passes(c, &seen(model, sheet, r, range.c1 + o)) != Some(false));
        if !kept {
            continue;
        }
        let cell = seen(model, sheet, r, column);
        let text = cell.text.trim().to_string();
        if text.is_empty() {
            blanks += 1;
            continue;
        }
        if cell.number.is_some() {
            numbers += 1;
        } else {
            texts += 1;
        }
        let entry = values.entry(text.to_lowercase()).or_insert((text, cell.number, 0));
        entry.2 += 1;
    }
    let mut list: Vec<(String, Option<f64>, usize)> = values.into_values().collect();
    list.sort_by(|a, b| match (a.1, b.1) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        _ => a.0.to_lowercase().cmp(&b.0.to_lowercase()),
    });
    let header = if let Target::Table(i) = t { state.tables[i].columns.get(offset as usize).map(|c| c.name.clone()) } else { None };
    let name = header.unwrap_or_else(|| model.get_formatted_cell_value(sheet, range.r1, column).unwrap_or_default());
    Ok(json!({
        "name": name,
        "values": list.iter().map(|(t, _, n)| json!({"text": t, "count": n})).collect::<Vec<_>>(),
        "blanks": blanks,
        "numbers": numbers > texts,
        "criteria": current,
        "header_row": range.r1,
        "range": [rows.0, range.c1, rows.1, range.c2],
    }))
}

/// Sets (or with None, clears) a column's filter and filters the rows again.
pub fn set_filter(model: &mut UserModel, sheet: u32, row: i32, column: i32, criteria: Option<Criteria>) -> Result<Value, String> {
    let id = sheet_id(model, sheet)?;
    let mut state = State::load(model);
    extend_sheet_filter(model, &mut state, sheet, id);
    let Some(t) = target(&state, id, row, column) else { return Err("No filter here".into()) };
    let (rows, range, columns) = parts(&mut state, &t);
    let offset = column - range.c1;
    match criteria {
        Some(Criteria::Values { values, blanks }) if values.is_empty() && !blanks => return Err("Choose at least one value".into()),
        Some(c) => {
            columns.insert(offset, c);
        }
        None => {
            columns.remove(&offset);
        }
    }
    let columns = columns.clone();
    if let Target::Table(i) = t {
        state.tables[i].buttons = true;
    }
    state.store(model);
    apply(model, sheet, rows, range.c1, &columns)?;
    Ok(Value::Null)
}

/// Clears every column's filter of the range around the cell and shows all its rows.
pub fn clear_filters(model: &mut UserModel, sheet: u32, row: i32, column: i32) -> Result<Value, String> {
    let id = sheet_id(model, sheet)?;
    let mut state = State::load(model);
    let Some(t) = target(&state, id, row, column) else { return Ok(Value::Null) };
    let (rows, _, columns) = parts(&mut state, &t);
    columns.clear();
    state.store(model);
    if rows.1 >= rows.0 {
        model.set_rows_hidden(sheet, rows.0, rows.1, false)?;
    }
    Ok(Value::Null)
}

/// Filters again, e.g. after values changed.
pub fn reapply(model: &mut UserModel, sheet: u32, row: i32, column: i32) -> Result<Value, String> {
    let id = sheet_id(model, sheet)?;
    let mut state = State::load(model);
    extend_sheet_filter(model, &mut state, sheet, id);
    let Some(t) = target(&state, id, row, column) else { return Ok(Value::Null) };
    let (rows, range, columns) = parts(&mut state, &t);
    let columns = columns.clone();
    state.store(model);
    apply(model, sheet, rows, range.c1, &columns)?;
    Ok(Value::Null)
}

/// Sorts the rows of a filtered range or table by one column, then filters again.
pub fn sort_by(model: &mut UserModel<'static>, sheet: u32, row: i32, column: i32, ascending: bool) -> Result<Value, String> {
    let id = sheet_id(model, sheet)?;
    let mut state = State::load(model);
    extend_sheet_filter(model, &mut state, sheet, id);
    let Some(t) = target(&state, id, row, column) else { return Err("No filter here".into()) };
    let (rows, range, columns) = parts(&mut state, &t);
    let columns = columns.clone();
    state.store(model);
    if rows.1 > rows.0 {
        let area = Area { sheet, row: rows.0, column: range.c1, width: range.c2 - range.c1 + 1, height: rows.1 - rows.0 + 1 };
        data::sort(model, area, &[data::SortKey { column, ascending }], false)?;
    }
    apply(model, sheet, rows, range.c1, &columns)?;
    Ok(Value::Null)
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_alphabetic() || c == '_' || c == '\\');
    first_ok
        && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        && name.len() <= 255
        && parse_cell(name).is_none()
        && !["r", "c"].contains(&name.to_lowercase().as_str())
}

/// Makes the block of data around `area` a table. Without a header row, one is added
/// above it ("Column1", …). Returns the table's name.
pub fn create_table(model: &mut UserModel, area: Area, header: bool, style: Option<String>) -> Result<Value, String> {
    let id = sheet_id(model, area.sheet)?;
    let mut state = State::load(model);
    let mut range = if area.width == 1 && area.height == 1 { Rect::of(&data::current_region(model.get_model(), area.sheet, area.row, area.column)) } else { Rect::of(&area) };
    if state.tables.iter().any(|t| t.sheet == id && t.range.intersects(&range)) {
        return Err("A table can't overlap another table".into());
    }
    if model.get_merged_cells(area.sheet)?.iter().any(|m| Rect { r1: m.row, c1: m.column, r2: m.row + m.height - 1, c2: m.column + m.width - 1 }.intersects(&range)) {
        return Err("Unmerge the cells before making a table".into());
    }
    // A sheet filter over the same data becomes the table's.
    let mut filter = BTreeMap::new();
    let mut buttons = true;
    if let Some(f) = state.filters.get(&id) {
        if f.range.intersects(&range) {
            if f.range == range && header {
                filter = f.columns.clone();
            } else if !f.columns.is_empty() {
                return Err("Clear the filter before making a table here".into());
            }
            buttons = true;
            state.filters.remove(&id);
        }
    }
    if !header {
        model.insert_rows(area.sheet, range.r1, 1)?;
        range.r2 += 1;
        let cells: Vec<(i32, i32, String)> = (range.c1..=range.c2).map(|c| (range.r1, c, format!("Column{}", c - range.c1 + 1))).collect();
        for (r, c, t) in cells {
            model.set_user_input(area.sheet, r, c, &t)?;
        }
        // The header row was inserted above the table's data; nothing else moved.
        for t in state.tables.iter_mut().filter(|t| t.sheet == id) {
            t.range = shift_rows(t.range, range.r1, 1).unwrap_or(t.range);
        }
    }
    if range.r2 == range.r1 {
        // Just a header: the table gets one empty row.
        range.r2 += 1;
    }
    let n = state.new_id();
    let mut k = n;
    let name = loop {
        let candidate = format!("Table{k}");
        let clashes = state.table_named(&candidate).is_some()
            || model.get_model().workbook.defined_names.iter().any(|d| d.name.eq_ignore_ascii_case(&candidate));
        if !clashes {
            break candidate;
        }
        k += 1;
    };
    state.tables.push(Table {
        id: n,
        name: name.clone(),
        sheet: id,
        range,
        header: true,
        totals: false,
        style: style.unwrap_or_else(|| DEFAULT_STYLE.to_string()),
        banded_rows: true,
        banded_columns: false,
        first_column: false,
        last_column: false,
        buttons,
        columns: Vec::new(),
        filter,
        part: None,
    });
    name_columns(model, &mut state);
    state.store(model);
    Ok(json!(name))
}

#[derive(Deserialize, Default)]
pub struct TableChanges {
    pub name: Option<String>,
    pub style: Option<String>,
    pub banded_rows: Option<bool>,
    pub banded_columns: Option<bool>,
    pub first_column: Option<bool>,
    pub last_column: Option<bool>,
    pub buttons: Option<bool>,
    pub totals: Option<bool>,
}

pub fn update_table(model: &mut UserModel, name: &str, changes: TableChanges) -> Result<Value, String> {
    let mut state = State::load(model);
    let i = state.table_named(name).ok_or("No such table")?;
    let sheet = sheet_index(model, state.tables[i].sheet).ok_or("No such sheet")?;
    if let Some(new) = changes.name.as_ref().map(|s| s.trim().to_string()) {
        if !new.eq_ignore_ascii_case(name) || new != name {
            if !valid_name(&new) {
                return Err("A table name starts with a letter or underscore and has no spaces".into());
            }
            let taken = state.tables.iter().enumerate().any(|(j, t)| j != i && t.name.eq_ignore_ascii_case(&new))
                || model.get_model().workbook.defined_names.iter().any(|d| d.name.eq_ignore_ascii_case(&new));
            if taken {
                return Err(format!("There is already a table or name called {new}"));
            }
            state.tables[i].name = new;
        }
    }
    let t = &mut state.tables[i];
    if let Some(v) = changes.style {
        t.style = v;
    }
    if let Some(v) = changes.banded_rows {
        t.banded_rows = v;
    }
    if let Some(v) = changes.banded_columns {
        t.banded_columns = v;
    }
    if let Some(v) = changes.first_column {
        t.first_column = v;
    }
    if let Some(v) = changes.last_column {
        t.last_column = v;
    }
    if let Some(v) = changes.buttons {
        if !v && t.buttons {
            let rows = t.data_rows();
            t.filter.clear();
            if rows.1 >= rows.0 {
                model.set_rows_hidden(sheet, rows.0, rows.1, false)?;
            }
        }
        t.buttons = v;
    }
    let mut cells: Vec<(i32, i32, String)> = Vec::new();
    match changes.totals {
        Some(true) if !t.totals => {
            let below = t.range.r2 + 1;
            let empty = (t.range.c1..=t.range.c2).all(|c| model.get_formatted_cell_value(sheet, below, c).map(|s| s.is_empty()).unwrap_or(true));
            if !empty {
                model.insert_rows(sheet, below, 1)?;
                let id = t.sheet;
                for other in state.tables.iter_mut().filter(|o| o.sheet == id) {
                    other.range = shift_rows(other.range, below, 1).unwrap_or(other.range);
                }
            }
            let t = &mut state.tables[i];
            let (data_first, data_last) = t.data_rows();
            t.range.r2 += 1;
            t.totals = true;
            let last = t.columns.len() - 1;
            for (k, c) in t.columns.iter_mut().enumerate() {
                let col = t.range.c1 + k as i32;
                if k == 0 && last > 0 {
                    c.totals_label = Some("Total".into());
                    cells.push((t.range.r2, col, "Total".into()));
                } else if k == last {
                    c.totals_function = Some("sum".into());
                    let letters = column_letters(col);
                    cells.push((t.range.r2, col, format!("=SUBTOTAL(109,{letters}{data_first}:{letters}{data_last})")));
                }
            }
        }
        Some(false) if t.totals => {
            let row = t.range.r2;
            let area = Area { sheet, row, column: t.range.c1, width: t.range.c2 - t.range.c1 + 1, height: 1 };
            model.range_clear_contents(&area)?;
            t.range.r2 -= 1;
            t.totals = false;
            for c in t.columns.iter_mut() {
                c.totals_function = None;
                c.totals_label = None;
            }
        }
        _ => {}
    }
    for (r, c, text) in cells {
        model.set_user_input(sheet, r, c, &text)?;
    }
    state.store(model);
    Ok(Value::Null)
}

/// Gives the table a new range (it keeps its header row at the top).
pub fn resize_table(model: &mut UserModel, name: &str, area: Area) -> Result<Value, String> {
    let mut state = State::load(model);
    let i = state.table_named(name).ok_or("No such table")?;
    let range = Rect::of(&area);
    let t = &state.tables[i];
    if sheet_id(model, area.sheet)? != t.sheet || range.r1 != t.range.r1 {
        return Err("A table's header row stays where it is; choose a range that starts at it".into());
    }
    if range.r2 <= range.r1 {
        return Err("A table needs at least one row under its header".into());
    }
    if state.tables.iter().enumerate().any(|(j, o)| j != i && o.sheet == t.sheet && o.range.intersects(&range)) {
        return Err("A table can't overlap another table".into());
    }
    let old = t.range;
    let t = &mut state.tables[i];
    t.range = range;
    // Columns kept by position; filters on columns now outside go.
    t.filter.retain(|o, _| *o <= range.c2 - range.c1);
    let _ = old;
    name_columns(model, &mut state);
    state.store(model);
    Ok(Value::Null)
}

/// Turns the table back into plain cells, keeping its look as cell formatting.
pub fn convert_table(model: &mut UserModel, name: &str) -> Result<Value, String> {
    let mut state = State::load(model);
    let i = state.table_named(name).ok_or("No such table")?;
    let t = state.tables.remove(i);
    let sheet = sheet_index(model, t.sheet).ok_or("No such sheet")?;
    let rows = t.data_rows();
    if !t.filter.is_empty() && rows.1 >= rows.0 {
        model.set_rows_hidden(sheet, rows.0, rows.1, false)?;
    }
    state.store(model);
    // Bake the look in, one style change per distinct look and path.
    let mut by_value: BTreeMap<(String, String), Vec<(i32, i32)>> = BTreeMap::new();
    for r in t.range.r1..=t.range.r2 {
        for c in t.range.c1..=t.range.c2 {
            let look = look(model, &t, r, c);
            let own = model.get_cell_style(sheet, r, c)?;
            if let Some(bg) = look.bg.as_ref().map(|c| model.resolve_color(c)) {
                if model.resolve_color(&own.fill.color).is_empty() {
                    by_value.entry(("fill.color".into(), bg)).or_default().push((r, c));
                }
            }
            if let Some(fc) = look.fc.as_ref().map(|c| model.resolve_color(c)) {
                let current = model.resolve_color(&own.font.color);
                if current.is_empty() || current.eq_ignore_ascii_case("#000000") {
                    by_value.entry(("font.color".into(), fc)).or_default().push((r, c));
                }
            }
            if look.bold && !own.font.b {
                by_value.entry(("font.b".into(), "true".into())).or_default().push((r, c));
            }
        }
    }
    for ((path, value), cells) in by_value {
        for (r, c) in cells {
            let area = Area { sheet, row: r, column: c, width: 1, height: 1 };
            model.update_range_style(&area, &path, &value)?;
        }
    }
    Ok(Value::Null)
}

/// The table holding a cell, for the inspector.
pub fn table_at(model: &UserModel, sheet: u32, row: i32, column: i32) -> Result<Value, String> {
    let id = sheet_id(model, sheet)?;
    let state = State::load(model);
    Ok(match state.table_at(id, row, column) {
        Some(i) => serde_json::to_value(table_info(&state.tables[i])).map_err(|e| e.to_string())?,
        None => Value::Null,
    })
}

fn table_info(t: &Table) -> Value {
    json!({
        "name": t.name,
        "range": [t.range.r1, t.range.c1, t.range.r2, t.range.c2],
        "header": t.header,
        "totals": t.totals,
        "style": t.style,
        "banded_rows": t.banded_rows,
        "banded_columns": t.banded_columns,
        "first_column": t.first_column,
        "last_column": t.last_column,
        "buttons": t.buttons,
        "columns": t.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
    })
}

/// For `layout`: the sheet's tables and filter buttons.
pub fn layout_info(model: &UserModel, sheet: u32) -> Value {
    let Ok(id) = sheet_id(model, sheet) else { return json!({}) };
    let state = State::load(model);
    let mut buttons = Vec::new();
    let mut tables = Vec::new();
    for t in state.tables.iter().filter(|t| t.sheet == id) {
        tables.push(table_info(t));
        if t.buttons && t.header {
            let active: Vec<i32> = t.filter.keys().map(|o| t.range.c1 + o).collect();
            buttons.push(json!({"row": t.range.r1, "c1": t.range.c1, "c2": t.range.c2, "active": active, "rows": [t.data_rows().0, t.data_rows().1]}));
        }
    }
    if let Some(f) = state.filters.get(&id) {
        let active: Vec<i32> = f.columns.keys().map(|o| f.range.c1 + o).collect();
        buttons.push(json!({"row": f.range.r1, "c1": f.range.c1, "c2": f.range.c2, "active": active, "rows": [f.range.r1 + 1, f.range.r2]}));
    }
    json!({"tables": tables, "filters": buttons})
}

// MARK: - Looks

/// How a table draws one of its cells, under the cell's own formatting.
#[derive(Default)]
pub struct Look {
    pub bg: Option<Color>,
    pub fc: Option<Color>,
    pub bold: bool,
    /// Line color above and below the cell.
    pub top: Option<Color>,
    pub bottom: Option<Color>,
}

const WHITE: i32 = 0;
const DARK: i32 = 1;

/// Excel's built-in table styles, close enough to recognize: Light 1–21, Medium 1–28,
/// Dark 1–11. Each family of seven runs through the theme's dark color and accents 1–6.
pub fn look(model: &UserModel, t: &Table, row: i32, column: i32) -> Look {
    let _ = model;
    let (family, n) = parse_style(&t.style);
    let slot = |k: i32| if k % 7 == 0 { DARK } else { 3 + k % 7 };
    let theme = |slot: i32, tint: f64| Some(Color::Theme(slot, tint));
    let is_header = t.header && row == t.range.r1;
    let is_totals = t.totals && row == t.range.r2;
    let (first, _) = t.data_rows();
    let band = if t.banded_rows && !is_header && !is_totals { (row - first) % 2 == 0 } else { false };
    let column_band = t.banded_columns && !is_header && !is_totals && (column - t.range.c1) % 2 == 0;
    let edge_column = (t.first_column && column == t.range.c1) || (t.last_column && column == t.range.c2);
    let k = (n - 1).max(0);
    let accent = slot(k);
    let mut look = Look { bold: is_header || is_totals || edge_column, ..Default::default() };
    let stripe = |tint: f64| if band || column_band { theme(accent, tint) } else { None };
    match (family, k / 7) {
        // Light 1–7: a rule under the header, light stripes.
        ("Light", 0) => {
            if is_header {
                look.bottom = theme(accent, 0.0);
            } else if is_totals {
                look.top = theme(accent, 0.0);
            } else {
                look.bg = stripe(if accent == DARK { 0.85 } else { 0.8 });
            }
            if accent != DARK && !is_header {
                look.fc = theme(accent, -0.25);
            }
        }
        // Light 8–14: a filled header, rules between rows.
        ("Light", 1) => {
            if is_header {
                look.bg = theme(accent, 0.0);
                look.fc = theme(WHITE, 0.0);
            } else {
                look.bottom = theme(accent, 0.0);
            }
        }
        // Light 15–21: stripes and lines all round.
        ("Light", _) => {
            look.bottom = theme(accent, 0.0);
            look.top = if is_header { theme(accent, 0.0) } else { None };
            if !is_header && !is_totals {
                look.bg = stripe(0.8);
            }
        }
        // Medium 1–7: filled header, light stripes (Medium 2 is Excel's default).
        ("Medium", 0) => {
            if is_header {
                look.bg = theme(accent, 0.0);
                look.fc = theme(WHITE, 0.0);
            } else if is_totals {
                look.top = theme(accent, 0.0);
                look.bg = theme(accent, 0.8);
            } else {
                look.bg = stripe(0.8);
                look.bottom = theme(accent, 0.4);
            }
        }
        // Medium 8–14: dark header, stronger stripes.
        ("Medium", 1) => {
            if is_header || is_totals {
                look.bg = theme(DARK, 0.0);
                look.fc = theme(WHITE, 0.0);
            } else {
                look.bg = if band || column_band { theme(accent, 0.6) } else { theme(accent, 0.8) };
            }
        }
        // Medium 15–21: dark-ruled.
        ("Medium", 2) => {
            if is_header {
                look.bg = theme(accent, -0.25);
                look.fc = theme(WHITE, 0.0);
            } else {
                look.bg = stripe(0.8);
                look.bottom = theme(accent, 0.4);
            }
        }
        // Medium 22–28: tinted all over.
        ("Medium", _) => {
            if is_header {
                look.bg = theme(accent, 0.6);
            } else {
                look.bg = if band || column_band { theme(accent, 0.6) } else { theme(accent, 0.8) };
            }
            look.bottom = theme(accent, 0.4);
        }
        // Dark 1–7: dark body, white text.
        ("Dark", 0) => {
            look.fc = theme(WHITE, 0.0);
            look.bg = if is_header || is_totals { theme(DARK, 0.0) } else if band || column_band { theme(accent, -0.25) } else { theme(accent, -0.5) };
            if accent == DARK {
                look.bg = if is_header || is_totals { theme(DARK, 0.0) } else if band || column_band { theme(DARK, 0.25) } else { theme(DARK, 0.35) };
            }
        }
        // Dark 8–11: light body, dark header.
        _ => {
            if is_header {
                look.bg = theme(DARK, 0.0);
                look.fc = theme(WHITE, 0.0);
            } else {
                look.bg = if band || column_band { theme(slot(2 * k % 7 + 1), 0.6) } else { theme(slot(2 * k % 7 + 1), 0.8) };
            }
        }
    }
    look
}

fn parse_style(style: &str) -> (&'static str, i32) {
    let rest = style.strip_prefix("TableStyle").unwrap_or("");
    for family in ["Light", "Medium", "Dark"] {
        if let Some(n) = rest.strip_prefix(family).and_then(|n| n.parse::<i32>().ok()) {
            return (family, n);
        }
    }
    ("Medium", 2)
}

/// The table on the sheet holding a cell, if any (for drawing).
pub fn tables_on(model: &UserModel, sheet: u32) -> Vec<Table> {
    let Ok(id) = sheet_id(model, sheet) else { return vec![] };
    State::load(model).tables.into_iter().filter(|t| t.sheet == id).collect()
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn spans_follow_inserts_and_deletes() {
        // Insert above, inside, just below.
        assert_eq!(shift_span(5, 10, 2, 3), Some((8, 13)));
        assert_eq!(shift_span(5, 10, 7, 3), Some((5, 13)));
        assert_eq!(shift_span(5, 10, 11, 3), Some((5, 10)));
        // Delete above, overlapping the start, inside, all.
        assert_eq!(shift_span(5, 10, 1, -2), Some((3, 8)));
        assert_eq!(shift_span(5, 10, 4, -3), Some((4, 7)));
        assert_eq!(shift_span(5, 10, 6, -2), Some((5, 8)));
        assert_eq!(shift_span(5, 10, 3, -20), None);
    }

    #[test]
    fn wildcards() {
        assert!(wildcard("ap*", "Apples"));
        assert!(wildcard("p?ars", "pears"));
        assert!(!wildcard("ap*", "pears"));
        assert!(wildcard("~*", "*"));
    }

    #[test]
    fn moves() {
        // Rows 3..4 down by 2: 3→5, 4→6, 5→3, 6→4.
        assert_eq!([3, 4, 5, 6, 7].map(|x| moved(x, 3, 2, 2)), [5, 6, 3, 4, 7]);
    }
}
