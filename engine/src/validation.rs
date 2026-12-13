//! Data validation: which values a cell accepts, the dropdown of a list, and the
//! messages shown when a cell is selected or given a value it doesn't accept.
//!
//! Rules live in tables.rs's state (application state, so they undo with the cells)
//! and follow inserted, deleted and moved rows and columns, references in their
//! formulas included. They are read from and written to the worksheet's
//! `<dataValidations>` (see `read_sheet` and `sheet_xml`).
//!
//! A value is checked as it would land in the cell: the input is set, the workbook
//! evaluated, the rule tested, and the change taken back (`UserModel::trial`). So
//! formulas, dates typed as text and custom rules that look at the cell itself all
//! behave as they do in Excel.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use ironcalc_base::cell::CellValue;
use ironcalc_base::expressions::types::Area;
use ironcalc_base::UserModel;

use crate::tables::{column_letters, Effect, Rect, State};
use crate::xmlparts::{attr, attrs, escape, parse_doc, unescape};

/// Most cells a rule may be checked against at once (Circle Invalid Data).
const MAX_CHECKED: usize = 20_000;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Any,
    List,
    Whole,
    Decimal,
    Date,
    Time,
    TextLength,
    Custom,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    #[default]
    Between,
    NotBetween,
    Equal,
    NotEqual,
    Greater,
    Less,
    GreaterOrEqual,
    LessOrEqual,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum AlertStyle {
    /// The value is refused.
    #[default]
    Stop,
    /// The user may keep it.
    Warning,
    /// Only a note.
    Information,
}

/// What a range of cells accepts. Formulas are in English, without "=", as files
/// store them; relative references count from the first range's top-left cell.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Validation {
    pub sheet: u32,
    pub ranges: Vec<Rect>,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub op: Op,
    #[serde(default)]
    pub formula1: String,
    #[serde(default)]
    pub formula2: String,
    #[serde(default = "yes")]
    pub allow_blank: bool,
    /// Lists show a dropdown button on the cell.
    #[serde(default = "yes")]
    pub dropdown: bool,
    #[serde(default)]
    pub show_prompt: bool,
    #[serde(default)]
    pub prompt_title: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default = "yes")]
    pub show_error: bool,
    #[serde(default)]
    pub error_style: AlertStyle,
    #[serde(default)]
    pub error_title: String,
    #[serde(default)]
    pub error: String,
    /// Attributes from a file that Gridwork doesn't edit (imeMode, …), written back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other: Vec<(String, String)>,
}

fn yes() -> bool {
    true
}

impl Validation {
    pub fn contains(&self, row: i32, column: i32) -> bool {
        self.ranges.iter().any(|r| r.contains(row, column))
    }

    /// The cell relative references count from.
    fn anchor(&self) -> (i32, i32) {
        self.ranges.first().map(|r| (r.r1, r.c1)).unwrap_or((1, 1))
    }

    pub fn sqref(&self) -> String {
        self.ranges
            .iter()
            .map(|r| if r.r1 == r.r2 && r.c1 == r.c2 { format!("{}{}", column_letters(r.c1), r.r1) } else { r.a1() })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A rule as the app edits it: `source` is a list ("Yes, No" or "=$H$1:$H$4") or a
/// bound, typed as in a cell ("10", "=TODAY()", "2026-01-31").
#[derive(Deserialize, Default, Debug)]
pub struct Rule {
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub op: Op,
    #[serde(default)]
    pub value1: String,
    #[serde(default)]
    pub value2: String,
    #[serde(default = "yes")]
    pub allow_blank: bool,
    #[serde(default = "yes")]
    pub dropdown: bool,
    #[serde(default)]
    pub prompt_title: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub error_style: AlertStyle,
    #[serde(default)]
    pub error_title: String,
    #[serde(default)]
    pub error: String,
}

// MARK: - Commands

fn sheet_id(model: &UserModel, sheet: u32) -> Result<u32, String> {
    model.get_model().workbook.worksheets.get(sheet as usize).map(|w| w.sheet_id).ok_or_else(|| format!("No sheet {sheet}"))
}

fn rect_of(area: &Area) -> Rect {
    Rect::of(area)
}

/// The parts of `r` outside `cut`: up to four rectangles.
fn subtract(r: Rect, cut: Rect) -> Vec<Rect> {
    if !r.intersects(&cut) {
        return vec![r];
    }
    let mut out = Vec::new();
    if r.r1 < cut.r1 {
        out.push(Rect { r2: cut.r1 - 1, ..r });
    }
    if r.r2 > cut.r2 {
        out.push(Rect { r1: cut.r2 + 1, ..r });
    }
    let (m1, m2) = (r.r1.max(cut.r1), r.r2.min(cut.r2));
    if r.c1 < cut.c1 {
        out.push(Rect { r1: m1, r2: m2, c2: cut.c1 - 1, ..r });
    }
    if r.c2 > cut.c2 {
        out.push(Rect { r1: m1, r2: m2, c1: cut.c2 + 1, ..r });
    }
    out
}

/// Takes an area out of every rule on its sheet. Relative references in a rule whose
/// first cell moves are rebased, so they keep meaning the same cells.
fn remove_area(model: &UserModel, state: &mut State, id: u32, cut: Rect) {
    let names = sheet_names(model);
    let own = name_of(&names, id);
    for v in state.validations.iter_mut().filter(|v| v.sheet == id) {
        let before = v.anchor();
        v.ranges = v.ranges.iter().flat_map(|r| subtract(*r, cut)).collect();
        let after = v.anchor();
        if !v.ranges.is_empty() && before != after {
            let (dr, dc) = (after.0 - before.0, after.1 - before.1);
            v.formula1 = rebase(&v.formula1, &own, dr, dc);
            v.formula2 = rebase(&v.formula2, &own, dr, dc);
        }
    }
    state.validations.retain(|v| !v.ranges.is_empty());
}

/// A value typed in the rule editor, as a stored formula: "=X" → "X"; numbers and
/// dates as numbers; anything else as a text constant.
fn formula_of(model: &UserModel, kind: Kind, value: &str) -> String {
    let v = value.trim();
    if let Some(f) = v.strip_prefix('=') {
        return f.trim().to_string();
    }
    if v.is_empty() {
        return String::new();
    }
    if kind == Kind::List {
        // "Yes, No" → "Yes,No", quoted as Excel stores a literal list.
        let items: Vec<&str> = v.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
        return format!("\"{}\"", items.join(",").replace('"', "\"\""));
    }
    if kind == Kind::Custom {
        return v.to_string();
    }
    match model.parse_input_number(v) {
        Some(n) => format_number(n),
        None => format!("\"{}\"", v.replace('"', "\"\"")),
    }
}

fn format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// A stored formula as the rule editor shows it.
fn value_of(kind: Kind, formula: &str) -> String {
    if formula.is_empty() {
        return String::new();
    }
    if kind == Kind::List {
        if let Some(items) = literal_list(formula) {
            return items.join(", ");
        }
    }
    if formula.parse::<f64>().is_ok() || kind == Kind::Custom {
        return if kind == Kind::Custom { format!("={formula}") } else { formula.to_string() };
    }
    format!("={formula}")
}

/// `"a,b,c"` → ["a", "b", "c"]; None for anything that isn't a quoted constant.
fn literal_list(formula: &str) -> Option<Vec<String>> {
    let f = formula.trim();
    let inner = f.strip_prefix('"')?.strip_suffix('"')?;
    if inner.replace("\"\"", "").contains('"') {
        return None;
    }
    Some(inner.replace("\"\"", "\"").split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
}

/// Sets (or, with kind Any and no messages, clears) the rule of an area.
pub fn set(model: &mut UserModel, area: Area, rule: Rule) -> Result<Value, String> {
    let id = sheet_id(model, area.sheet)?;
    let cut = rect_of(&area);
    if rule.kind == Kind::List && rule.value1.trim().is_empty() {
        return Err("Enter the list's values, or a range such as =$H$1:$H$5".into());
    }
    if matches!(rule.kind, Kind::Whole | Kind::Decimal | Kind::Date | Kind::Time | Kind::TextLength) {
        if rule.value1.trim().is_empty() || (matches!(rule.op, Op::Between | Op::NotBetween) && rule.value2.trim().is_empty()) {
            return Err("Enter the values to compare with".into());
        }
    }
    if rule.kind == Kind::Custom && rule.value1.trim().is_empty() {
        return Err("Enter a formula that is TRUE for allowed values".into());
    }
    let mut state = State::load(model);
    remove_area(model, &mut state, id, cut);
    let messages = !rule.prompt.is_empty() || !rule.prompt_title.is_empty();
    if rule.kind != Kind::Any || messages {
        let two = matches!(rule.op, Op::Between | Op::NotBetween)
            && matches!(rule.kind, Kind::Whole | Kind::Decimal | Kind::Date | Kind::Time | Kind::TextLength);
        state.validations.push(Validation {
            sheet: id,
            ranges: vec![cut],
            kind: rule.kind,
            op: rule.op,
            formula1: formula_of(model, rule.kind, &rule.value1),
            formula2: if two { formula_of(model, rule.kind, &rule.value2) } else { String::new() },
            allow_blank: rule.allow_blank,
            dropdown: rule.dropdown,
            show_prompt: messages,
            prompt_title: rule.prompt_title,
            prompt: rule.prompt,
            show_error: true,
            error_style: rule.error_style,
            error_title: rule.error_title,
            error: rule.error,
            other: Vec::new(),
        });
    }
    state.store_now(model);
    Ok(Value::Null)
}

pub fn clear(model: &mut UserModel, area: Area) -> Result<Value, String> {
    let id = sheet_id(model, area.sheet)?;
    let mut state = State::load(model);
    remove_area(model, &mut state, id, rect_of(&area));
    state.store_now(model);
    Ok(Value::Null)
}

/// The rule of a cell, for the inspector, the dropdown and the input message:
/// null when it has none.
pub fn at(model: &mut UserModel, sheet: u32, row: i32, column: i32) -> Result<Value, String> {
    let id = sheet_id(model, sheet)?;
    let state = State::load(model);
    let Some(v) = state.validations.iter().find(|v| v.sheet == id && v.contains(row, column)).cloned() else {
        return Ok(Value::Null);
    };
    let range = v.ranges.iter().find(|r| r.contains(row, column)).copied().unwrap_or(v.ranges[0]);
    let list = if v.kind == Kind::List { Some(list_items(model, sheet, &v, row, column)) } else { None };
    Ok(json!({
        "kind": v.kind,
        "op": v.op,
        "value1": value_of(v.kind, &v.formula1),
        "value2": value_of(v.kind, &v.formula2),
        "allow_blank": v.allow_blank,
        "dropdown": v.dropdown,
        "prompt_title": if v.show_prompt { v.prompt_title.clone() } else { String::new() },
        "prompt": if v.show_prompt { v.prompt.clone() } else { String::new() },
        "error_style": v.error_style,
        "error_title": v.error_title,
        "error": v.error,
        "range": [range.r1, range.c1, range.r2, range.c2],
        "ranges": v.sqref(),
        "list": list,
    }))
}

/// Whether input would be accepted in a cell: {"ok": true}, or the alert to show.
pub fn check(model: &mut UserModel, sheet: u32, row: i32, column: i32, input: &str) -> Result<Value, String> {
    let id = sheet_id(model, sheet)?;
    let state = State::load(model);
    let Some(v) = state.validations.iter().find(|v| v.sheet == id && v.contains(row, column)).cloned() else {
        return Ok(json!({"ok": true}));
    };
    if v.kind == Kind::Any || !v.show_error {
        return Ok(json!({"ok": true}));
    }
    let input = input.to_string();
    let ok = model.trial(|m| {
        if m.set_user_input(sheet, row, column, &input).is_err() {
            return true;
        }
        m.evaluate();
        passes(m, sheet, &v, row, column) != Some(false)
    });
    if ok {
        return Ok(json!({"ok": true}));
    }
    let title = if v.error_title.is_empty() { "Gridwork".to_string() } else { v.error_title.clone() };
    let message = if v.error.is_empty() { describe(model, sheet, &v, row, column) } else { v.error.clone() };
    Ok(json!({"ok": false, "style": v.error_style, "title": title, "message": message}))
}

/// Cells on a sheet whose values their rule doesn't accept (at most `limit`).
pub fn invalid(model: &mut UserModel, sheet: u32, limit: usize) -> Result<Value, String> {
    let id = sheet_id(model, sheet)?;
    let state = State::load(model);
    let mut out = Vec::new();
    let mut checked = 0usize;
    'rules: for v in state.validations.iter().filter(|v| v.sheet == id && v.kind != Kind::Any) {
        for r in &v.ranges {
            // Only cells that hold something: a rule over a whole column is common.
            let cells: Vec<(i32, i32)> = model
                .get_model()
                .workbook
                .worksheet(sheet)
                .map(|ws| {
                    let mut c = Vec::new();
                    for row in ws.sheet_data.rows().into_iter().filter(|row| (r.r1..=r.r2).contains(row)) {
                        for (col, _) in ws.sheet_data.cells_in_row_between(row, r.c1, r.c2) {
                            c.push((row, col));
                        }
                    }
                    c
                })
                .unwrap_or_default();
            for (row, col) in cells {
                checked += 1;
                if checked > MAX_CHECKED || out.len() >= limit {
                    break 'rules;
                }
                if passes(model, sheet, v, row, col) == Some(false) {
                    out.push(json!([row, col]));
                }
            }
        }
    }
    Ok(Value::Array(out))
}

/// The rules on a sheet, for drawing: where lists put their dropdown buttons.
pub fn layout_info(model: &UserModel, sheet: u32) -> Value {
    let Ok(id) = sheet_id(model, sheet) else { return json!([]) };
    let state = State::load(model);
    let rules: Vec<Value> = state
        .validations
        .iter()
        .filter(|v| v.sheet == id)
        .map(|v| {
            json!({
                "list": v.kind == Kind::List && v.dropdown,
                "ranges": v.ranges.iter().map(|r| [r.r1, r.c1, r.r2, r.c2]).collect::<Vec<_>>(),
            })
        })
        .collect();
    Value::Array(rules)
}

// MARK: - Checking

/// A formula of a rule, evaluated for a cell (relative references shifted to it).
fn evaluate(model: &mut UserModel, sheet: u32, v: &Validation, formula: &str, row: i32, column: i32) -> Option<Vec<CellValue>> {
    if formula.is_empty() {
        return None;
    }
    let (ar, ac) = v.anchor();
    // The formula is written for the anchor; evaluating it at (row, column) with the
    // anchor's text would shift relative references twice, so rebase it first.
    let names = sheet_names(model);
    let own = name_of(&names, v.sheet);
    let shifted = rebase(formula, &own, row - ar, column - ac);
    model.evaluate_formula_at(sheet, row, column, &shifted)
}

fn number_of(model: &mut UserModel, sheet: u32, v: &Validation, formula: &str, row: i32, column: i32) -> Option<f64> {
    if let Ok(n) = formula.trim().parse::<f64>() {
        return Some(n);
    }
    match evaluate(model, sheet, v, formula, row, column)?.into_iter().next()? {
        CellValue::Number(n) => Some(n),
        CellValue::Boolean(b) => Some(b as i32 as f64),
        CellValue::String(s) => model.parse_input_number(&s),
        CellValue::None => Some(0.0),
    }
}

/// The values a list offers, as the cells show them.
fn list_items(model: &mut UserModel, sheet: u32, v: &Validation, row: i32, column: i32) -> Vec<String> {
    if let Some(items) = literal_list(&v.formula1) {
        return items;
    }
    let values = evaluate(model, sheet, v, &v.formula1, row, column).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for value in values {
        let text = match value {
            CellValue::None => continue,
            CellValue::String(s) => s,
            CellValue::Number(n) => format_number(n),
            CellValue::Boolean(b) => if b { "TRUE".into() } else { "FALSE".into() },
        };
        if !text.is_empty() && !out.iter().any(|o| o == &text) {
            out.push(text);
        }
    }
    out
}

fn compare(op: Op, x: f64, a: f64, b: Option<f64>) -> bool {
    let (lo, hi) = match b {
        Some(b) if b < a => (b, a),
        Some(b) => (a, b),
        None => (a, a),
    };
    match op {
        Op::Between => x >= lo && x <= hi,
        Op::NotBetween => x < lo || x > hi,
        Op::Equal => x == a,
        Op::NotEqual => x != a,
        Op::Greater => x > a,
        Op::Less => x < a,
        Op::GreaterOrEqual => x >= a,
        Op::LessOrEqual => x <= a,
    }
}

/// Whether a cell's current value is allowed; None when the rule can't be worked out
/// (a bound that is an error), which counts as allowed.
fn passes(model: &mut UserModel, sheet: u32, v: &Validation, row: i32, column: i32) -> Option<bool> {
    let value = model.get_model().get_cell_value_by_index(sheet, row, column).unwrap_or(CellValue::None);
    let text = model.get_formatted_cell_value(sheet, row, column).unwrap_or_default();
    let blank = matches!(value, CellValue::None) || matches!(&value, CellValue::String(s) if s.is_empty());
    if blank {
        // Clearing a cell is always allowed; "ignore blank" also lets references to
        // empty cells through.
        return Some(true);
    }
    let two = matches!(v.op, Op::Between | Op::NotBetween);
    match v.kind {
        Kind::Any => Some(true),
        Kind::List => {
            let items = list_items(model, sheet, v, row, column);
            let n = match &value {
                CellValue::Number(n) => Some(*n),
                _ => None,
            };
            Some(items.iter().any(|item| {
                item.eq_ignore_ascii_case(&text)
                    || item.to_lowercase() == text.to_lowercase()
                    || matches!((n, item.parse::<f64>()), (Some(a), Ok(b)) if a == b)
            }))
        }
        Kind::Whole | Kind::Decimal | Kind::Date | Kind::Time => {
            let CellValue::Number(x) = value else { return Some(false) };
            if v.kind == Kind::Whole && x.fract() != 0.0 {
                return Some(false);
            }
            let a = number_of(model, sheet, v, &v.formula1, row, column)?;
            let b = if two { Some(number_of(model, sheet, v, &v.formula2, row, column)?) } else { None };
            // Times are compared as fractions of a day; a date-time typed into a time
            // rule compares by its time.
            let x = if v.kind == Kind::Time && x >= 1.0 { x.fract() } else { x };
            Some(compare(v.op, x, a, b))
        }
        Kind::TextLength => {
            let a = number_of(model, sheet, v, &v.formula1, row, column)?;
            let b = if two { Some(number_of(model, sheet, v, &v.formula2, row, column)?) } else { None };
            Some(compare(v.op, text.chars().count() as f64, a, b))
        }
        Kind::Custom => match evaluate(model, sheet, v, &v.formula1, row, column)?.into_iter().next()? {
            CellValue::Boolean(b) => Some(b),
            CellValue::Number(n) => Some(n != 0.0),
            _ => Some(false),
        },
    }
}

/// The default alert text: what the cell accepts.
fn describe(model: &mut UserModel, sheet: u32, v: &Validation, row: i32, column: i32) -> String {
    let show = |model: &mut UserModel, f: &str| -> String {
        match number_of(model, sheet, v, f, row, column) {
            Some(n) if v.kind == Kind::Date => date_text(n),
            Some(n) if v.kind == Kind::Time => time_text(n),
            Some(n) => format_number(n),
            None => value_of(v.kind, f),
        }
    };
    let a = show(model, &v.formula1);
    let b = show(model, &v.formula2);
    let what = match v.kind {
        Kind::Whole => "a whole number",
        Kind::Decimal => "a number",
        Kind::Date => "a date",
        Kind::Time => "a time",
        Kind::TextLength => "text",
        Kind::List => {
            let items = list_items(model, sheet, v, row, column);
            let shown: Vec<String> = items.iter().take(8).cloned().collect();
            let more = if items.len() > 8 { ", …" } else { "" };
            return format!("Choose a value from the list: {}{more}.", shown.join(", "));
        }
        Kind::Custom => return "This value doesn’t match the rule set for this cell.".into(),
        Kind::Any => return String::new(),
    };
    let length = if v.kind == Kind::TextLength { " characters long" } else { "" };
    let condition = match v.op {
        Op::Between => format!("between {a} and {b}{length}"),
        Op::NotBetween => format!("not between {a} and {b}{length}"),
        Op::Equal => format!("equal to {a}{length}"),
        Op::NotEqual => format!("not equal to {a}{length}"),
        Op::Greater => format!("greater than {a}{length}"),
        Op::Less => format!("less than {a}{length}"),
        Op::GreaterOrEqual => format!("at least {a}{length}"),
        Op::LessOrEqual => format!("at most {a}{length}"),
    };
    format!("Enter {what} {condition}.")
}

/// A date serial as ISO text.
pub fn date_text(n: f64) -> String {
    // 1899-12-30 is serial 0 (Excel's 1900 leap-year bug included for serials > 60).
    let days = n.floor() as i64;
    let (y, m, d) = civil_from_days(days - 25_569);
    format!("{y:04}-{m:02}-{d:02}")
}

fn time_text(n: f64) -> String {
    let secs = (n.fract() * 86_400.0).round() as i64;
    format!("{}:{:02}", secs / 3600, (secs / 60) % 60)
}

/// Days since 1970-01-01 → (year, month, day).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// MARK: - References in formulas

pub(crate) fn sheet_names(model: &UserModel) -> Vec<(u32, String)> {
    model.get_model().workbook.worksheets.iter().map(|w| (w.sheet_id, w.name.clone())).collect()
}

pub(crate) fn name_of(names: &[(u32, String)], id: u32) -> String {
    names.iter().find(|(i, _)| *i == id).map(|(_, n)| n.clone()).unwrap_or_default()
}

/// One A1 reference found in a formula.
pub(crate) struct Ref {
    pub start: usize,
    pub end: usize,
    /// The sheet it names, if any.
    pub sheet: Option<String>,
    /// The text of the sheet prefix, "Sheet2!" or "'My sheet'!".
    pub prefix: String,
    pub a: Cell,
    pub b: Option<Cell>,
}

#[derive(Clone, Copy)]
pub(crate) struct Cell {
    pub row: i32,
    pub column: i32,
    pub abs_row: bool,
    pub abs_column: bool,
}

impl Cell {
    fn text(&self) -> String {
        format!(
            "{}{}{}{}",
            if self.abs_column { "$" } else { "" },
            column_letters(self.column),
            if self.abs_row { "$" } else { "" },
            self.row
        )
    }
}

/// Parses "$A$1" at the start of `s`, with its length.
fn cell_at(s: &[u8]) -> Option<(Cell, usize)> {
    let mut i = 0;
    let abs_column = s.first() == Some(&b'$');
    if abs_column {
        i += 1;
    }
    let c0 = i;
    while i < s.len() && s[i].is_ascii_alphabetic() && i - c0 < 3 {
        i += 1;
    }
    if i == c0 {
        return None;
    }
    let letters = std::str::from_utf8(&s[c0..i]).ok()?.to_ascii_uppercase();
    let abs_row = s.get(i) == Some(&b'$');
    if abs_row {
        i += 1;
    }
    let r0 = i;
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
    }
    if i == r0 {
        return None;
    }
    let row: i32 = std::str::from_utf8(&s[r0..i]).ok()?.parse().ok()?;
    let column = letters.bytes().fold(0i32, |n, b| n * 26 + (b - b'A' + 1) as i32);
    if row < 1 || row > 1_048_576 || column > 16_384 {
        return None;
    }
    Some((Cell { row, column, abs_row, abs_column }, i))
}

/// The A1 references of a formula (not inside strings, not function names).
pub(crate) fn refs(formula: &str) -> Vec<Ref> {
    let s = formula.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'.';
    while i < s.len() {
        let c = s[i];
        if c == b'"' {
            i += 1;
            while i < s.len() {
                if s[i] == b'"' {
                    if s.get(i + 1) == Some(&b'"') {
                        i += 2;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            i += 1;
            continue;
        }
        let start = i;
        // A sheet prefix: 'Quoted name'! or Name!
        let mut sheet = None;
        let mut j = i;
        if c == b'\'' {
            let mut k = i + 1;
            let mut name = String::new();
            while k < s.len() {
                if s[k] == b'\'' {
                    if s.get(k + 1) == Some(&b'\'') {
                        name.push('\'');
                        k += 2;
                        continue;
                    }
                    break;
                }
                name.push(s[k] as char);
                k += 1;
            }
            if s.get(k + 1) == Some(&b'!') {
                // Names are UTF-8; take them from the str.
                sheet = Some(formula[i + 1..k].replace("''", "'"));
                j = k + 2;
            } else {
                i = k + 1;
                continue;
            }
        } else if (i == 0 || !word(s[i - 1])) && (c.is_ascii_alphabetic() || c == b'_') {
            let mut k = i;
            while k < s.len() && (word(s[k]) || s[k] >= 0x80) {
                k += 1;
            }
            if s.get(k) == Some(&b'!') {
                sheet = Some(formula[i..k].to_string());
                j = k + 1;
            }
        }
        if !(sheet.is_some() || i == 0 || !word(s[i - 1]) && s[i - 1] != b'$') {
            i += 1;
            continue;
        }
        let Some((a, n)) = cell_at(&s[j..]) else {
            i = if sheet.is_some() { j } else { i + 1 };
            continue;
        };
        let mut end = j + n;
        let mut b = None;
        if s.get(end) == Some(&b':') {
            if let Some((cb, m)) = cell_at(&s[end + 1..]) {
                b = Some(cb);
                end += 1 + m;
            }
        }
        // Not a function name (LOG10() or a name continuing (A1B).
        if end < s.len() && (word(s[end]) || s[end] == b'(' || s[end] == b'!') {
            i = end;
            continue;
        }
        let prefix = formula[start..j].to_string();
        out.push(Ref { start, end, sheet, prefix, a, b });
        i = end;
    }
    out
}

/// Rewrites the references of a formula.
fn rewrite(formula: &str, f: impl Fn(&Ref) -> Option<String>) -> String {
    let mut out = String::new();
    let mut last = 0;
    for r in refs(formula) {
        if let Some(new) = f(&r) {
            out.push_str(&formula[last..r.start]);
            out.push_str(&new);
            last = r.end;
        }
    }
    out.push_str(&formula[last..]);
    out
}

fn ref_text(r: &Ref, a: Cell, b: Option<Cell>) -> String {
    match b {
        Some(b) => format!("{}{}:{}", r.prefix, a.text(), b.text()),
        None => format!("{}{}", r.prefix, a.text()),
    }
}

/// Moves the relative parts of a formula's references by (dr, dc), as when the same
/// rule is read from another cell. References that leave the sheet become #REF!.
fn rebase(formula: &str, _own: &str, dr: i32, dc: i32) -> String {
    if dr == 0 && dc == 0 {
        return formula.to_string();
    }
    rewrite(formula, |r| {
        let mv = |c: Cell| -> Option<Cell> {
            let row = if c.abs_row { c.row } else { c.row + dr };
            let column = if c.abs_column { c.column } else { c.column + dc };
            (row >= 1 && column >= 1 && row <= 1_048_576 && column <= 16_384).then_some(Cell { row, column, ..c })
        };
        Some(match (mv(r.a), r.b.map(mv)) {
            (Some(a), None) => ref_text(r, a, None),
            (Some(a), Some(Some(b))) => ref_text(r, a, Some(b)),
            _ => "#REF!".into(),
        })
    })
}

/// The references of a formula after rows or columns of `target` changed. `own` is the
/// sheet the rule is on (references without a sheet prefix are to it). Absolute parts
/// follow the cells they name; relative parts keep their offset from the rule's first
/// cell, which moved by `anchor` (rows, columns).
pub(crate) fn follow_formula(formula: &str, own: &str, target: &str, effect: &Effect, anchor: (i32, i32)) -> String {
    let (dr, dc) = anchor;
    rewrite(formula, |r| {
        let on_target = r.sheet.as_deref().unwrap_or(own).eq_ignore_ascii_case(target);
        let (a, b) = (r.a, r.b.unwrap_or(r.a));
        // Where an absolute span goes on the changed axis; None if it was deleted.
        let axis = |x: i32, y: i32, rows: bool| -> Option<(i32, i32)> {
            if !on_target {
                return Some((x, y));
            }
            match *effect {
                Effect::Rows { at, count, .. } if rows => span(x, y, at, count),
                Effect::Columns { at, count, .. } if !rows => span(x, y, at, count),
                Effect::MoveRows { at, count, delta, .. } if rows => Some((moved(x, at, count, delta), moved(y, at, count, delta))),
                Effect::MoveColumns { at, count, delta, .. } if !rows => Some((moved(x, at, count, delta), moved(y, at, count, delta))),
                _ => Some((x, y)),
            }
        };
        let rows = match (a.abs_row, b.abs_row) {
            (true, true) => axis(a.row, b.row, true),
            (true, false) => axis(a.row, a.row, true).map(|(x, _)| (x, b.row + dr)),
            (false, true) => axis(b.row, b.row, true).map(|(y, _)| (a.row + dr, y)),
            (false, false) => Some((a.row + dr, b.row + dr)),
        };
        let cols = match (a.abs_column, b.abs_column) {
            (true, true) => axis(a.column, b.column, false),
            (true, false) => axis(a.column, a.column, false).map(|(x, _)| (x, b.column + dc)),
            (false, true) => axis(b.column, b.column, false).map(|(y, _)| (a.column + dc, y)),
            (false, false) => Some((a.column + dc, b.column + dc)),
        };
        let ok = |n: i32, max: i32| n >= 1 && n <= max;
        match (rows, cols) {
            (Some((r1, r2)), Some((c1, c2))) if ok(r1, 1_048_576) && ok(r2, 1_048_576) && ok(c1, 16_384) && ok(c2, 16_384) => {
                let x = Cell { row: r1, column: c1, ..a };
                let y = Cell { row: r2, column: c2, ..b };
                let new = ref_text(r, x, r.b.map(|_| y));
                (new != formula[r.start..r.end]).then_some(new)
            }
            _ => Some("#REF!".into()),
        }
    })
}

/// A referenced span after inserting or deleting: like a range, an insert inside
/// grows it and a delete shrinks it; a single cell that is deleted is gone.
fn span(a: i32, b: i32, at: i32, count: i32) -> Option<(i32, i32)> {
    if count >= 0 {
        let m = |x: i32| if x >= at { x + count } else { x };
        return Some((m(a), m(b)));
    }
    let (d1, d2) = (at, at - count - 1);
    let gone = |lo: i32, hi: i32| (hi.min(d2) - lo.max(d1) + 1).max(0);
    let kept = (b - a + 1) - gone(a, b);
    if kept <= 0 {
        return None;
    }
    let new_a = if (d1..=d2).contains(&a) { d1 } else { a - gone(1, a - 1) };
    Some((new_a, new_a + kept - 1))
}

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

/// Renames a sheet in a formula's references.
pub(crate) fn rename_in(formula: &str, from: &str, to: &str) -> String {
    rewrite(formula, |r| {
        let s = r.sheet.as_deref()?;
        if !s.eq_ignore_ascii_case(from) {
            return None;
        }
        let plain = to.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') && !to.chars().next().is_some_and(|c| c.is_ascii_digit());
        let prefix = if plain { format!("{to}!") } else { format!("'{}'!", to.replace('\'', "''")) };
        let r2 = Ref { prefix, start: r.start, end: r.end, sheet: None, a: r.a, b: r.b };
        Some(ref_text(&r2, r.a, r.b))
    })
}

// MARK: - Following edits (called from tables::after)

/// Moves rules' ranges and formulas for a structural change. `names` are the sheet
/// names from before the command (a rename's old name is among them).
pub(crate) fn follow(state: &mut State, effect: &Effect, names: &[(u32, String)], now: &[(u32, String)]) {
    use crate::tables::{shift_columns, shift_rows};
    let target = match effect {
        Effect::Rows { sheet, .. } | Effect::Columns { sheet, .. } | Effect::MoveRows { sheet, .. } | Effect::MoveColumns { sheet, .. } => {
            Some(name_of(names, *sheet))
        }
        _ => None,
    };
    if let Some(target) = target {
        for v in state.validations.iter_mut() {
            let own = name_of(names, v.sheet);
            let before = v.anchor();
            if let Effect::Rows { sheet, at, count } | Effect::Columns { sheet, at, count } = *effect {
                if v.sheet == sheet {
                    let rows = matches!(effect, Effect::Rows { .. });
                    v.ranges = v
                        .ranges
                        .iter()
                        .filter_map(|r| if rows { shift_rows(*r, at, count) } else { shift_columns(*r, at, count) })
                        .collect();
                }
            }
            if let Effect::MoveRows { sheet, at, count, delta } | Effect::MoveColumns { sheet, at, count, delta } = *effect {
                if v.sheet == sheet {
                    let rows = matches!(effect, Effect::MoveRows { .. });
                    let m = |x: i32| moved(x, at, count, delta);
                    v.ranges = v
                        .ranges
                        .iter()
                        .map(|r| {
                            let n = if rows { Rect { r1: m(r.r1), r2: m(r.r2), ..*r } } else { Rect { c1: m(r.c1), c2: m(r.c2), ..*r } };
                            // A range torn apart by the move stays where it was.
                            if n.r2 - n.r1 == r.r2 - r.r1 && n.c2 - n.c1 == r.c2 - r.c1 { n } else { *r }
                        })
                        .collect();
                }
            }
            let after = v.anchor();
            let anchor = (after.0 - before.0, after.1 - before.1);
            v.formula1 = follow_formula(&v.formula1, &own, &target, effect, anchor);
            v.formula2 = follow_formula(&v.formula2, &own, &target, effect, anchor);
        }
        state.validations.retain(|v| !v.ranges.is_empty());
    }
    // Renamed sheets.
    for (id, old) in names {
        if let Some((_, new)) = now.iter().find(|(i, n)| i == id && n != old) {
            for v in state.validations.iter_mut() {
                v.formula1 = rename_in(&v.formula1, old, new);
                v.formula2 = rename_in(&v.formula2, old, new);
            }
        }
    }
    // Rules on deleted sheets go with them.
    state.validations.retain(|v| now.iter().any(|(i, _)| *i == v.sheet));
}

pub(crate) fn names(model: &UserModel) -> Vec<(u32, String)> {
    sheet_names(model)
}

// MARK: - Files

const KIND_NAMES: &[(Kind, &str)] = &[
    (Kind::Any, "none"),
    (Kind::List, "list"),
    (Kind::Whole, "whole"),
    (Kind::Decimal, "decimal"),
    (Kind::Date, "date"),
    (Kind::Time, "time"),
    (Kind::TextLength, "textLength"),
    (Kind::Custom, "custom"),
];

const OP_NAMES: &[(Op, &str)] = &[
    (Op::Between, "between"),
    (Op::NotBetween, "notBetween"),
    (Op::Equal, "equal"),
    (Op::NotEqual, "notEqual"),
    (Op::Greater, "greaterThan"),
    (Op::Less, "lessThan"),
    (Op::GreaterOrEqual, "greaterThanOrEqual"),
    (Op::LessOrEqual, "lessThanOrEqual"),
];

const STYLE_NAMES: &[(AlertStyle, &str)] =
    &[(AlertStyle::Stop, "stop"), (AlertStyle::Warning, "warning"), (AlertStyle::Information, "information")];

const HANDLED: &[&str] = &[
    "type", "operator", "allowBlank", "showDropDown", "showInputMessage", "showErrorMessage", "errorStyle", "errorTitle",
    "error", "promptTitle", "prompt", "sqref",
];

fn flag(tag: &str, name: &str) -> bool {
    matches!(attr(tag, name).as_deref(), Some("1" | "true"))
}

/// The rules in a worksheet's `<dataValidations>` element.
pub(crate) fn read_sheet(xml: &str, sheet: u32) -> Vec<Validation> {
    let Ok(doc) = parse_doc(xml) else { return Vec::new() };
    let mut out = Vec::new();
    for e in doc.children.iter().filter(|c| crate::xmlparts::local(&c.name) == "dataValidation") {
        let frag = &xml[e.start..e.end];
        let tag = &xml[e.start..e.tag_end];
        let ranges: Vec<Rect> = attr(tag, "sqref").unwrap_or_default().split_whitespace().filter_map(Rect::parse).collect();
        if ranges.is_empty() {
            continue;
        }
        let kind = attr(tag, "type").and_then(|t| KIND_NAMES.iter().find(|(_, n)| *n == t).map(|(k, _)| *k)).unwrap_or(Kind::Any);
        let op = attr(tag, "operator").and_then(|t| OP_NAMES.iter().find(|(_, n)| *n == t).map(|(k, _)| *k)).unwrap_or_default();
        let error_style =
            attr(tag, "errorStyle").and_then(|t| STYLE_NAMES.iter().find(|(_, n)| *n == t).map(|(k, _)| *k)).unwrap_or_default();
        let inner = |name: &str| -> String {
            parse_doc(frag)
                .ok()
                .and_then(|d| {
                    let c = d.children.iter().find(|c| crate::xmlparts::local(&c.name) == name)?;
                    let close = c.end - (c.name.len() + 3);
                    (c.end > c.tag_end && close >= c.tag_end).then(|| unescape(&frag[c.tag_end..close]))
                })
                .unwrap_or_default()
        };
        out.push(Validation {
            sheet,
            ranges,
            kind,
            op,
            formula1: inner("formula1"),
            formula2: inner("formula2"),
            allow_blank: flag(tag, "allowBlank"),
            // The file's flag is inverted: showDropDown="1" hides the button.
            dropdown: !flag(tag, "showDropDown"),
            show_prompt: flag(tag, "showInputMessage"),
            prompt_title: attr(tag, "promptTitle").unwrap_or_default(),
            prompt: attr(tag, "prompt").unwrap_or_default(),
            show_error: flag(tag, "showErrorMessage"),
            error_style,
            error_title: attr(tag, "errorTitle").unwrap_or_default(),
            error: attr(tag, "error").unwrap_or_default(),
            other: attrs(tag).into_iter().filter(|(k, _)| !HANDLED.contains(&k.as_str()) && !k.starts_with("xmlns")).collect(),
        });
    }
    out
}

/// A sheet's `<dataValidations>` element, or None without rules.
pub(crate) fn sheet_xml(rules: &[&Validation]) -> Option<String> {
    if rules.is_empty() {
        return None;
    }
    let mut body = String::new();
    for v in rules {
        let mut a = String::new();
        let mut put = |k: &str, val: &str| a.push_str(&format!(" {k}=\"{}\"", escape(val)));
        if v.kind != Kind::Any {
            put("type", KIND_NAMES.iter().find(|(k, _)| *k == v.kind).map(|(_, n)| *n).unwrap_or("none"));
        }
        if v.error_style != AlertStyle::Stop {
            put("errorStyle", STYLE_NAMES.iter().find(|(k, _)| *k == v.error_style).map(|(_, n)| *n).unwrap_or("stop"));
        }
        if v.op != Op::Between && !matches!(v.kind, Kind::Any | Kind::List | Kind::Custom) {
            put("operator", OP_NAMES.iter().find(|(k, _)| *k == v.op).map(|(_, n)| *n).unwrap_or("between"));
        }
        for (k, val) in &v.other {
            put(k, val);
        }
        if v.allow_blank {
            put("allowBlank", "1");
        }
        if !v.dropdown {
            put("showDropDown", "1");
        }
        if v.show_prompt {
            put("showInputMessage", "1");
        }
        if v.show_error {
            put("showErrorMessage", "1");
        }
        if !v.error_title.is_empty() {
            put("errorTitle", &v.error_title);
        }
        if !v.error.is_empty() {
            put("error", &v.error);
        }
        if !v.prompt_title.is_empty() {
            put("promptTitle", &v.prompt_title);
        }
        if !v.prompt.is_empty() {
            put("prompt", &v.prompt);
        }
        put("sqref", &v.sqref());
        let mut inner = String::new();
        if !v.formula1.is_empty() {
            inner.push_str(&format!("<formula1>{}</formula1>", escape(&v.formula1)));
        }
        if !v.formula2.is_empty() {
            inner.push_str(&format!("<formula2>{}</formula2>", escape(&v.formula2)));
        }
        if inner.is_empty() {
            body.push_str(&format!("<dataValidation{a}/>"));
        } else {
            body.push_str(&format!("<dataValidation{a}>{inner}</dataValidation>"));
        }
    }
    Some(format!("<dataValidations count=\"{}\">{body}</dataValidations>", rules.len()))
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn references_are_found_and_followed() {
        let f = "COUNTIF($A$2:$A$20,A2)=1+LOG10(B3)&\"C4\"+Lists!$B$1:$B$9+'My list'!C1";
        let found: Vec<String> = refs(f).iter().map(|r| f[r.start..r.end].to_string()).collect();
        assert_eq!(found, ["$A$2:$A$20", "A2", "B3", "Lists!$B$1:$B$9", "'My list'!C1"]);

        let rows = Effect::Rows { sheet: 1, at: 5, count: 2 };
        assert_eq!(follow_formula("$A$2:$A$20", "Data", "Data", &rows, (0, 0)), "$A$2:$A$22");
        assert_eq!(follow_formula("Lists!$A$2:$A$20", "Data", "Data", &rows, (0, 0)), "Lists!$A$2:$A$20");
        assert_eq!(follow_formula("Data!$B$7", "Lists", "Data", &rows, (0, 0)), "Data!$B$9");
        let gone = Effect::Rows { sheet: 1, at: 7, count: -1 };
        assert_eq!(follow_formula("$B$7+$B$8", "Data", "Data", &gone, (0, 0)), "#REF!+$B$7");
        // The rule's first cell moved down two rows: relative references move with it.
        assert_eq!(follow_formula("A2>$C$1", "Data", "Data", &Effect::Rows { sheet: 1, at: 1, count: 2 }, (2, 0)), "A4>$C$3");
        // Its first row was deleted: the rule now starts on the same row, A2 stays A2.
        assert_eq!(follow_formula("A2>0", "Data", "Data", &Effect::Rows { sheet: 1, at: 2, count: -1 }, (0, 0)), "A2>0");

        assert_eq!(rebase("A2>$B$1", "Data", 3, 1), "B5>$B$1");
        assert_eq!(rename_in("Lists!$A$1:$A$3", "Lists", "My lists"), "'My lists'!$A$1:$A$3");
    }

    #[test]
    fn rectangles_subtract() {
        let r = Rect { r1: 1, c1: 1, r2: 10, c2: 3 };
        let parts = subtract(r, Rect { r1: 4, c1: 2, r2: 5, c2: 2 });
        let cells: i32 = parts.iter().map(|p| (p.r2 - p.r1 + 1) * (p.c2 - p.c1 + 1)).sum();
        assert_eq!(cells, 30 - 2);
        assert!(parts.iter().all(|p| !p.intersects(&Rect { r1: 4, c1: 2, r2: 5, c2: 2 })));
    }

    #[test]
    fn dates_print() {
        assert_eq!(date_text(46_023.0), "2026-01-01");
    }
}
