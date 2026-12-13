//! Pivot tables.
//!
//! A pivot table summarizes a source range (or table) whose first row names its fields.
//! Its definition lives in the workbook state (tables.rs), so it is undoable and follows
//! edits; its result is written into ordinary cells, as Excel stores it, in tabular
//! form: one column per row field, a subtotal row after each outer group, a grand total
//! row at the bottom and a grand total column at the right.
//!
//! Like Excel, a pivot table is refreshed when it is changed or asked to: editing its
//! source does not rewrite it on its own. Files keep the definition as Excel's pivot
//! table and cache parts (pivots_file.rs).

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use ironcalc_base::cell::CellValue;
use ironcalc_base::expressions::types::Area;
use ironcalc_base::UserModel;

use crate::charts::reference;
use crate::tables::{column_letters, shift_columns, shift_rows, sheet_id, sheet_index, Effect, Rect, State};
use crate::validation::{follow_formula, name_of, refs, rename_in, sheet_names};

pub const DEFAULT_STYLE: &str = "PivotStyleLight16";
/// More output than this is refused: a pivot of a pivot of every row is not useful.
const MAX_CELLS: usize = 2_000_000;
const HEADER_FILL: &str = "#DDEBF7";

// MARK: - Definition

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Summary {
    #[default]
    Sum,
    Count,
    Average,
    Max,
    Min,
}

impl Summary {
    pub fn title(self) -> &'static str {
        match self {
            Summary::Sum => "Sum",
            Summary::Count => "Count",
            Summary::Average => "Average",
            Summary::Max => "Max",
            Summary::Min => "Min",
        }
    }

    pub fn xml(self) -> &'static str {
        match self {
            Summary::Sum => "sum",
            Summary::Count => "count",
            Summary::Average => "average",
            Summary::Max => "max",
            Summary::Min => "min",
        }
    }

    pub fn from_xml(s: &str) -> Option<Summary> {
        Some(match s {
            "sum" => Summary::Sum,
            "count" => Summary::Count,
            "average" => Summary::Average,
            "max" => Summary::Max,
            "min" => Summary::Min,
            _ => return None,
        })
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct ValueField {
    pub field: String,
    #[serde(default)]
    pub summary: Summary,
    /// The caption; empty means "Sum of Sales".
    #[serde(default)]
    pub name: String,
}

impl ValueField {
    pub fn caption(&self) -> String {
        if self.name.is_empty() {
            format!("{} of {}", self.summary.title(), self.field)
        } else {
            self.name.clone()
        }
    }
}

fn yes() -> bool {
    true
}

fn default_style() -> String {
    DEFAULT_STYLE.to_string()
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Pivot {
    pub id: u32,
    pub name: String,
    /// The sheet it is on, by id.
    pub sheet: u32,
    /// Its top-left cell (the first filter, or the table when there are none), 1-based.
    pub row: i32,
    pub column: i32,
    /// The data: a range with its sheet ("Data!$A$1:$E$90") or a table's name.
    pub source: String,
    #[serde(default)]
    pub rows: Vec<String>,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub values: Vec<ValueField>,
    /// Report filters, shown above the table.
    #[serde(default)]
    pub filters: Vec<String>,
    /// Items left out, by field name, as their labels.
    #[serde(default)]
    pub hidden: BTreeMap<String, Vec<String>>,
    /// The grand total row at the bottom.
    #[serde(default = "yes")]
    pub grand_row: bool,
    /// The grand total column at the right.
    #[serde(default = "yes")]
    pub grand_column: bool,
    #[serde(default = "yes")]
    pub subtotals: bool,
    #[serde(default = "default_style")]
    pub style: String,
    /// The cells it last wrote, to clear before writing again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Rect>,
    /// The part it was read from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
}

impl Pivot {
    fn uses(&self, field: &str) -> bool {
        self.rows.iter().chain(&self.columns).chain(&self.filters).any(|f| f == field) || self.values.iter().any(|v| v.field == field)
    }
}

// MARK: - Source data

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Number(f64),
    Bool(bool),
    Text(String),
    Blank,
}

impl Item {
    fn rank(&self) -> u8 {
        match self {
            Item::Number(_) => 0,
            Item::Text(_) => 1,
            Item::Bool(_) => 2,
            Item::Blank => 3,
        }
    }

    fn same(&self, o: &Item) -> bool {
        match (self, o) {
            (Item::Number(a), Item::Number(b)) => a == b,
            (Item::Bool(a), Item::Bool(b)) => a == b,
            (Item::Text(a), Item::Text(b)) => a.to_lowercase() == b.to_lowercase(),
            (Item::Blank, Item::Blank) => true,
            _ => false,
        }
    }

    fn order(&self, o: &Item) -> std::cmp::Ordering {
        match (self, o) {
            (Item::Number(a), Item::Number(b)) => a.total_cmp(b),
            (Item::Text(a), Item::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
            (Item::Bool(a), Item::Bool(b)) => a.cmp(b),
            _ => self.rank().cmp(&o.rank()),
        }
    }
}

/// One field of the source: its distinct items, sorted, with their labels.
pub struct Field {
    pub name: String,
    pub items: Vec<Item>,
    pub labels: Vec<String>,
    pub num_fmt: String,
}

/// A source cell as summaries see it.
#[derive(Clone, Copy)]
struct Datum {
    number: Option<f64>,
    filled: bool,
}

pub struct Source {
    pub sheet: u32,
    pub rect: Rect,
    pub fields: Vec<Field>,
    /// Per record, the item index of each field.
    records: Vec<Vec<usize>>,
    data: Vec<Vec<Datum>>,
}

impl Source {
    pub fn field(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.name.eq_ignore_ascii_case(name))
    }

    pub fn record_count(&self) -> usize {
        self.records.len()
    }
}

/// Where a source reference points: a sheet index and its cells.
pub fn source_rect(model: &UserModel, source: &str) -> Result<(u32, Rect), String> {
    let gone = || format!("The pivot table’s data ({source}) can’t be found.");
    let state = State::load(model);
    if let Some(t) = state.tables.iter().find(|t| t.name.eq_ignore_ascii_case(source.trim())) {
        let sheet = sheet_index(model, t.sheet).ok_or_else(gone)?;
        // A table's data without its totals row.
        let rect = Rect { r2: t.range.r2 - t.totals as i32, ..t.range };
        return Ok((sheet, rect));
    }
    let r = refs(source.trim()).into_iter().next().ok_or_else(gone)?;
    let name = r.sheet.clone().ok_or_else(gone)?;
    let name = name.trim_matches('\'').replace("''", "'");
    let id = sheet_names(model).into_iter().find(|(_, n)| n.eq_ignore_ascii_case(&name)).map(|(i, _)| i).ok_or_else(gone)?;
    let sheet = sheet_index(model, id).ok_or_else(gone)?;
    let b = r.b.unwrap_or(r.a);
    let mut rect = Rect { r1: r.a.row.min(b.row), c1: r.a.column.min(b.column), r2: r.a.row.max(b.row), c2: r.a.column.max(b.column) };
    // Whole columns: down to the last row in use.
    let last = model.get_model().workbook.worksheet(sheet)?.dimension().max_row;
    rect.r2 = rect.r2.min(last.max(rect.r1));
    Ok((sheet, rect))
}

fn datum(model: &UserModel, sheet: u32, row: i32, column: i32) -> (Item, String, Datum) {
    let value = model.get_model().get_cell_value_by_index(sheet, row, column);
    let label = model.get_formatted_cell_value(sheet, row, column).unwrap_or_default();
    match value {
        Ok(CellValue::Number(n)) => (Item::Number(n), label, Datum { number: Some(n), filled: true }),
        Ok(CellValue::Boolean(b)) => (Item::Bool(b), label, Datum { number: None, filled: true }),
        Ok(CellValue::String(s)) if !s.is_empty() => (Item::Text(s), label, Datum { number: None, filled: true }),
        _ => (Item::Blank, "(blank)".into(), Datum { number: None, filled: false }),
    }
}

/// Field names from a header row: blanks get a name, repeats a number.
pub fn field_names(headers: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, h) in headers.into_iter().enumerate() {
        let base = if h.trim().is_empty() { format!("Column{}", i + 1) } else { h.trim().to_string() };
        let mut name = base.clone();
        let mut n = 2;
        while out.iter().any(|o| o.eq_ignore_ascii_case(&name)) {
            name = format!("{base}{n}");
            n += 1;
        }
        out.push(name);
    }
    out
}

pub fn read_source(model: &UserModel, source: &str) -> Result<Source, String> {
    let (sheet, rect) = source_rect(model, source)?;
    if (rect.r2 - rect.r1) as i64 * (rect.c2 - rect.c1 + 1) as i64 > MAX_CELLS as i64 {
        return Err("The pivot table’s data is too large.".into());
    }
    let headers = (rect.c1..=rect.c2).map(|c| model.get_formatted_cell_value(sheet, rect.r1, c).unwrap_or_default()).collect();
    let names = field_names(headers);
    let width = names.len();
    // Raw rows, skipping ones with nothing in them.
    let mut raw: Vec<Vec<(Item, String, Datum)>> = Vec::new();
    for row in rect.r1 + 1..=rect.r2 {
        let cells: Vec<_> = (rect.c1..=rect.c2).map(|c| datum(model, sheet, row, c)).collect();
        if cells.iter().any(|c| c.2.filled) {
            raw.push(cells);
        }
    }
    let mut fields = Vec::with_capacity(width);
    let mut records = vec![vec![0usize; width]; raw.len()];
    for (f, name) in names.into_iter().enumerate() {
        let mut items: Vec<(Item, String)> = Vec::new();
        for row in &raw {
            let (item, label, _) = &row[f];
            if !items.iter().any(|(i, _)| i.same(item)) {
                items.push((item.clone(), label.clone()));
            }
        }
        items.sort_by(|a, b| a.0.order(&b.0));
        for (r, row) in raw.iter().enumerate() {
            records[r][f] = items.iter().position(|(i, _)| i.same(&row[f].0)).unwrap_or(0);
        }
        let column = rect.c1 + f as i32;
        let first_data = (rect.r1 + 1..=rect.r2)
            .find(|&r| matches!(model.get_model().get_cell_value_by_index(sheet, r, column), Ok(CellValue::Number(_))));
        let num_fmt = first_data
            .and_then(|r| model.get_cell_style(sheet, r, column).ok())
            .map(|s| s.num_fmt)
            .unwrap_or_else(|| "general".into());
        fields.push(Field { name, labels: items.iter().map(|(_, l)| l.clone()).collect(), items: items.into_iter().map(|(i, _)| i).collect(), num_fmt });
    }
    let data = raw.into_iter().map(|row| row.into_iter().map(|c| c.2).collect()).collect();
    Ok(Source { sheet, rect, fields, records, data })
}

// MARK: - Computing

#[derive(Clone, Copy, Default)]
struct Acc {
    sum: f64,
    numbers: usize,
    filled: usize,
    min: f64,
    max: f64,
}

impl Acc {
    fn add(&mut self, d: Datum) {
        if d.filled {
            self.filled += 1;
        }
        if let Some(n) = d.number {
            if self.numbers == 0 {
                self.min = n;
                self.max = n;
            } else {
                self.min = self.min.min(n);
                self.max = self.max.max(n);
            }
            self.numbers += 1;
            self.sum += n;
        }
    }

    fn result(&self, summary: Summary) -> Option<f64> {
        match summary {
            Summary::Sum => Some(self.sum),
            Summary::Count => Some(self.filled as f64),
            Summary::Average => (self.numbers > 0).then(|| self.sum / self.numbers as f64),
            Summary::Max => Some(if self.numbers > 0 { self.max } else { 0.0 }),
            Summary::Min => Some(if self.numbers > 0 { self.min } else { 0.0 }),
        }
    }
}

/// A row (or column) of the result: a full set of items, a subtotal of the items
/// before it, or the grand total.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Leaf(Vec<usize>),
    Sub(Vec<usize>),
    Grand,
}

impl Line {
    pub fn keys(&self) -> &[usize] {
        match self {
            Line::Leaf(k) | Line::Sub(k) => k,
            Line::Grand => &[],
        }
    }
}

/// The lines for a set of fields: every combination present, with subtotals.
fn lines(tuples: &[Vec<usize>], depth: usize, subtotals: bool, grand: bool) -> Vec<Line> {
    if depth == 0 {
        return vec![Line::Leaf(vec![])];
    }
    let mut out = Vec::new();
    for (i, t) in tuples.iter().enumerate() {
        out.push(Line::Leaf(t.clone()));
        if subtotals {
            let next = tuples.get(i + 1);
            for level in (0..depth - 1).rev() {
                if next.is_none_or(|n| n[..=level] != t[..=level]) {
                    out.push(Line::Sub(t[..=level].to_vec()));
                }
            }
        }
    }
    if grand {
        out.push(Line::Grand);
    }
    out
}

/// A cell of the result, relative to the pivot's top-left.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Text(String),
    Number(f64),
    Item(Item, String),
}

pub struct Grid {
    pub cells: Vec<(i32, i32, Out)>,
    pub width: i32,
    pub height: i32,
    /// Rows above the table: filters and a gap.
    pub filter_rows: i32,
    /// Within the table.
    pub header_rows: i32,
    pub label_columns: i32,
    pub row_lines: Vec<Line>,
    /// (line, value index) per data column.
    pub col_lines: Vec<(Line, usize)>,
    /// Field indexes in use.
    pub row_fields: Vec<usize>,
    pub col_fields: Vec<usize>,
    pub value_fields: Vec<(usize, Summary, String)>,
    pub filter_fields: Vec<usize>,
    /// Formats of the data columns.
    pub formats: Vec<String>,
    /// Table rows (relative to the table) that are subtotals or the grand total.
    pub bold_rows: Vec<i32>,
}

pub fn compute(p: &Pivot, src: &Source) -> Grid {
    let find = |names: &[String]| -> Vec<usize> { names.iter().filter_map(|n| src.field(n)).collect() };
    let row_fields = find(&p.rows);
    let col_fields = find(&p.columns);
    let filter_fields = find(&p.filters);
    let value_fields: Vec<(usize, Summary, String)> =
        p.values.iter().filter_map(|v| Some((src.field(&v.field)?, v.summary, v.caption()))).collect();

    // Records left in by the hidden items.
    let hidden: Vec<(usize, &Vec<String>)> = p.hidden.iter().filter_map(|(f, items)| Some((src.field(f)?, items))).collect();
    let visible: Vec<usize> = (0..src.records.len())
        .filter(|&r| hidden.iter().all(|(f, items)| !items.iter().any(|h| h == &src.fields[*f].labels[src.records[r][*f]])))
        .collect();

    let tuple = |r: usize, fields: &[usize]| -> Vec<usize> { fields.iter().map(|&f| src.records[r][f]).collect() };
    let mut row_tuples: Vec<Vec<usize>> = visible.iter().map(|&r| tuple(r, &row_fields)).collect();
    row_tuples.sort();
    row_tuples.dedup();
    let mut col_tuples: Vec<Vec<usize>> = visible.iter().map(|&r| tuple(r, &col_fields)).collect();
    col_tuples.sort();
    col_tuples.dedup();

    let n = row_fields.len();
    let m = col_fields.len();
    let row_lines = lines(&row_tuples, n, p.subtotals, p.grand_row && n > 0);
    let col_base = lines(&col_tuples, m, p.subtotals, p.grand_column && m > 0);
    let per = if m > 0 { value_fields.len().max(1) } else { value_fields.len() };
    let col_lines: Vec<(Line, usize)> = col_base.iter().flat_map(|l| (0..per).map(move |d| (l.clone(), d))).collect();

    // Totals for every prefix of every record's row and column items.
    let mut acc: HashMap<(Vec<usize>, Vec<usize>), Vec<Acc>> = HashMap::new();
    if !value_fields.is_empty() {
        for &r in &visible {
            let rt = tuple(r, &row_fields);
            let ct = tuple(r, &col_fields);
            for i in 0..=n {
                for j in 0..=m {
                    let e = acc.entry((rt[..i].to_vec(), ct[..j].to_vec())).or_insert_with(|| vec![Acc::default(); value_fields.len()]);
                    for (k, (f, _, _)) in value_fields.iter().enumerate() {
                        e[k].add(src.data[r][*f]);
                    }
                }
            }
        }
    }

    let multi = value_fields.len() > 1;
    let m_eff = m + (multi as usize);
    let label_columns = if m_eff > 0 { n.max(1) } else { n } as i32;
    let header_rows = if m_eff > 0 { 1 + m_eff } else { 1 } as i32;
    let filter_rows = if filter_fields.is_empty() { 0 } else { filter_fields.len() as i32 + 1 };
    let mut cells: Vec<(i32, i32, Out)> = Vec::new();
    let item = |f: usize, i: usize| Out::Item(src.fields[f].items[i].clone(), src.fields[f].labels[i].clone());
    let label = |f: usize, i: usize| src.fields[f].labels[i].clone();
    let caption = |d: usize| value_fields.get(d).map(|v| v.2.clone()).unwrap_or_default();

    // Filters.
    for (i, &f) in filter_fields.iter().enumerate() {
        let name = &src.fields[f].name;
        let gone = p.hidden.get(name).map(|h| h.len()).unwrap_or(0);
        let shown: Vec<usize> = (0..src.fields[f].labels.len()).filter(|&k| !p.hidden.get(name).is_some_and(|h| h.contains(&src.fields[f].labels[k]))).collect();
        let text = if gone == 0 {
            Out::Text("(All)".into())
        } else if shown.len() == 1 {
            item(f, shown[0])
        } else {
            Out::Text("(Multiple Items)".into())
        };
        cells.push((i as i32, 0, Out::Text(name.clone())));
        cells.push((i as i32, 1, text));
    }
    let top = filter_rows;

    // Headers.
    let field_name = |f: usize| Out::Text(src.fields[f].name.clone());
    let names_row = top + header_rows - 1;
    for (i, &f) in row_fields.iter().enumerate() {
        cells.push((names_row, i as i32, field_name(f)));
    }
    if m_eff == 0 {
        for d in 0..value_fields.len() {
            cells.push((top, label_columns + d as i32, Out::Text(caption(d))));
        }
    } else {
        if value_fields.len() == 1 {
            cells.push((top, 0, Out::Text(caption(0))));
        }
        let corner = if m > 0 { src.fields[col_fields[0]].name.clone() } else { "Values".into() };
        cells.push((top, label_columns, Out::Text(corner)));
        let mut previous: Option<&Line> = None;
        for (k, (line, d)) in col_lines.iter().enumerate() {
            let x = label_columns + k as i32;
            match line {
                Line::Leaf(t) => {
                    for level in 0..m {
                        let starts = match previous {
                            Some(Line::Leaf(pt)) => pt[..=level] != t[..=level],
                            _ => true,
                        };
                        if starts && (*d == 0 || previous.is_none()) {
                            cells.push((top + 1 + level as i32, x, item(col_fields[level], t[level])));
                        }
                    }
                    if multi {
                        cells.push((top + 1 + m as i32, x, Out::Text(caption(*d))));
                    }
                    previous = Some(line);
                }
                Line::Sub(t) => {
                    let level = t.len() - 1;
                    let text = if multi {
                        format!("{} {}", label(col_fields[level], t[level]), caption(*d))
                    } else {
                        format!("{} Total", label(col_fields[level], t[level]))
                    };
                    cells.push((top + 1 + level as i32, x, Out::Text(text)));
                    previous = Some(line);
                }
                Line::Grand => {
                    let text = if multi { format!("Total {}", caption(*d)) } else { "Grand Total".into() };
                    cells.push((top + 1, x, Out::Text(text)));
                    previous = Some(line);
                }
            }
        }
    }

    // Rows.
    let mut bold_rows = Vec::new();
    let mut last_leaf: Option<&Vec<usize>> = None;
    for (i, line) in row_lines.iter().enumerate() {
        let y = top + header_rows + i as i32;
        match line {
            Line::Leaf(t) => {
                for level in 0..n {
                    if last_leaf.is_none_or(|pt| pt[..=level] != t[..=level]) {
                        cells.push((y, level as i32, item(row_fields[level], t[level])));
                    }
                }
                last_leaf = Some(t);
            }
            Line::Sub(t) => {
                let level = t.len() - 1;
                cells.push((y, level as i32, Out::Text(format!("{} Total", label(row_fields[level], t[level])))));
                bold_rows.push(y - top);
            }
            Line::Grand => {
                cells.push((y, 0, Out::Text("Grand Total".into())));
                bold_rows.push(y - top);
            }
        }
        if value_fields.is_empty() {
            continue;
        }
        for (k, (cline, d)) in col_lines.iter().enumerate() {
            let Some(e) = acc.get(&(line.keys().to_vec(), cline.keys().to_vec())) else { continue };
            let Some(a) = e.get(*d) else { continue };
            if let Some(v) = a.result(value_fields[*d].1) {
                cells.push((y, label_columns + k as i32, Out::Number(v)));
            }
        }
    }

    let formats = col_lines
        .iter()
        .map(|(_, d)| match value_fields.get(*d) {
            Some((_, Summary::Count, _)) | None => "general".to_string(),
            Some((f, _, _)) => src.fields[*f].num_fmt.clone(),
        })
        .collect();
    let width = (label_columns + col_lines.len() as i32).max(if filter_rows > 0 { 2 } else { 1 });
    let height = top + header_rows + row_lines.len() as i32;
    Grid {
        cells,
        width,
        height,
        filter_rows,
        header_rows,
        label_columns,
        row_lines,
        col_lines,
        row_fields,
        col_fields,
        value_fields,
        filter_fields,
        formats,
        bold_rows,
    }
}

// MARK: - Writing the result

fn needs_quote(model: &UserModel, text: &str) -> bool {
    text.starts_with(['=', '\''])
        || model.parse_input_number(text).is_some()
        || text.eq_ignore_ascii_case("true")
        || text.eq_ignore_ascii_case("false")
}

fn input_for(model: &UserModel, out: &Out) -> String {
    let text = |t: &str| if needs_quote(model, t) { format!("'{t}") } else { t.to_string() };
    match out {
        Out::Number(n) => number_input(*n),
        Out::Text(t) => text(t),
        Out::Item(Item::Number(n), _) => number_input(*n),
        Out::Item(Item::Bool(b), _) => if *b { "TRUE".into() } else { "FALSE".into() },
        Out::Item(Item::Blank, l) | Out::Item(Item::Text(_), l) => text(l),
    }
}

fn number_input(n: f64) -> String {
    if n.is_finite() {
        format!("{n}")
    } else {
        String::new()
    }
}

fn area(sheet: u32, r: Rect) -> Area {
    Area { sheet, row: r.r1, column: r.c1, width: r.c2 - r.c1 + 1, height: r.r2 - r.r1 + 1 }
}

/// The cells a pivot of this size takes.
fn footprint(p: &Pivot, g: &Grid) -> Rect {
    Rect { r1: p.row, c1: p.column, r2: p.row + g.height - 1, c2: p.column + g.width - 1 }
}

/// Recomputes a pivot and writes it, clearing what it wrote before. Refuses to write
/// over other cells.
fn write(model: &mut UserModel, p: &mut Pivot) -> Result<(), String> {
    let sheet = sheet_index(model, p.sheet).ok_or("The pivot table’s sheet is gone.")?;
    let src = read_source(model, &p.source)?;
    // Fields that are no longer in the data drop out.
    let known = |f: &String| src.field(f).is_some();
    p.rows.retain(known);
    p.columns.retain(known);
    p.filters.retain(known);
    p.values.retain(|v| src.field(&v.field).is_some());
    p.hidden.retain(|f, _| src.field(f).is_some());
    let g = compute(p, &src);
    if g.width as i64 * g.height as i64 > MAX_CELLS as i64 {
        return Err("The pivot table would be too large.".into());
    }
    let new = footprint(p, &g);
    if new.r2 > 1_048_576 || new.c2 > 16_384 {
        return Err("The pivot table doesn’t fit on the sheet.".into());
    }
    // Pivot output overlapping the source would rewrite its own data.
    if sheet == src.sheet && new.intersects(&src.rect) {
        return Err("The pivot table would cover its own data.".into());
    }
    let state = State::load(model);
    if let Some(other) = state.pivots.iter().find(|o| o.id != p.id && o.sheet == p.sheet && o.output.is_some_and(|r| r.intersects(&new))) {
        return Err(format!("The pivot table would overlap {}.", other.name));
    }
    {
        let ws = model.get_model().workbook.worksheet(sheet)?;
        let last = ws.dimension();
        for row in new.r1..=new.r2.min(last.max_row) {
            for column in new.c1..=new.c2.min(last.max_column) {
                if p.output.is_some_and(|o| o.contains(row, column)) {
                    continue;
                }
                if !model.get_model().is_empty_cell(sheet, row, column).unwrap_or(true) {
                    return Err(format!(
                        "There’s data in {}{} where the pivot table would go. Move it or the pivot table first.",
                        column_letters(column),
                        row
                    ));
                }
            }
        }
    }
    if let Some(old) = p.output {
        model.range_clear_all(&area(sheet, old))?;
    }
    for (r, c, out) in &g.cells {
        let input = input_for(model, out);
        if !input.is_empty() {
            model.set_user_input(sheet, p.row + r, p.column + c, &input)?;
        }
    }
    style(model, sheet, p, &g)?;
    p.output = Some(new);
    Ok(())
}

fn style(model: &mut UserModel, sheet: u32, p: &Pivot, g: &Grid) -> Result<(), String> {
    let top = p.row + g.filter_rows;
    let left = p.column;
    let right = p.column + g.width - 1;
    let rect = |r1: i32, c1: i32, r2: i32, c2: i32| Area { sheet, row: r1, column: c1, width: c2 - c1 + 1, height: r2 - r1 + 1 };
    // Filter names.
    if g.filter_rows > 0 {
        model.update_range_style(&rect(p.row, left, p.row + g.filter_rows - 2, left), "font.b", "true")?;
    }
    // Headers.
    let header = rect(top, left, top + g.header_rows - 1, right);
    model.update_range_style(&header, "font.b", "true")?;
    model.update_range_style(&header, "fill.fg_color", HEADER_FILL)?;
    // Subtotals and the grand total.
    for &r in &g.bold_rows {
        let row = rect(top + r, left, top + r, right);
        model.update_range_style(&row, "font.b", "true")?;
        if g.row_lines.last() == Some(&Line::Grand) && r == g.header_rows + g.row_lines.len() as i32 - 1 {
            model.update_range_style(&row, "fill.fg_color", HEADER_FILL)?;
        }
    }
    // The grand total column.
    if let Some(first) = g.col_lines.iter().position(|(l, _)| *l == Line::Grand) {
        let c = left + g.label_columns + first as i32;
        model.update_range_style(&rect(top + g.header_rows, c, top + g.height - g.filter_rows - 1, right), "font.b", "true")?;
    }
    // Number formats of the data columns.
    let data_top = top + g.header_rows;
    let data_bottom = p.row + g.height - 1;
    if data_bottom >= data_top {
        for (k, fmt) in g.formats.iter().enumerate() {
            if fmt != "general" {
                let c = left + g.label_columns + k as i32;
                model.update_range_style(&rect(data_top, c, data_bottom, c), "num_fmt", fmt)?;
            }
        }
    }
    Ok(())
}

// MARK: - Commands

fn index_of(state: &State, id: u32) -> Result<usize, String> {
    state.pivots.iter().position(|p| p.id == id).ok_or_else(|| "That pivot table is gone".to_string())
}

fn sheet_name(model: &UserModel, index: u32) -> Result<String, String> {
    Ok(model.get_model().workbook.worksheet(index)?.name.clone())
}

/// The source for a block of cells: the table it is in, or the block itself. A single
/// cell stands for the block of filled cells around it.
pub fn source_for(model: &UserModel, a: &Area) -> Result<String, String> {
    let id = sheet_id(model, a.sheet)?;
    let state = State::load(model);
    if let Some(t) = state.tables.iter().find(|t| t.sheet == id && t.range.contains(a.row, a.column)) {
        return Ok(t.name.clone());
    }
    let rect = if a.width == 1 && a.height == 1 {
        Rect::of(&crate::data::current_region(model.get_model(), a.sheet, a.row, a.column))
    } else {
        Rect { r1: a.row, c1: a.column, r2: a.row + a.height - 1, c2: a.column + a.width - 1 }
    };
    if rect.r2 <= rect.r1 {
        return Err("Pick a block of data with a row of names at the top.".into());
    }
    Ok(reference(&sheet_name(model, a.sheet)?, rect.r1, rect.c1, rect.r2, rect.c2))
}

fn fresh_name(state: &State) -> String {
    (1..).map(|n| format!("PivotTable{n}")).find(|n| !state.pivots.iter().any(|p| p.name.eq_ignore_ascii_case(n))).unwrap()
}

/// Makes an empty pivot table of `area`'s data: at `at` (sheet index, row, column), or
/// on a new sheet. Returns `{id, sheet}`.
pub fn create(model: &mut UserModel, area: &Area, at: Option<(u32, i32, i32)>) -> Result<Value, String> {
    let source = source_for(model, area)?;
    // Check it reads before anything changes.
    read_source(model, &source)?;
    let (sheet, row, column) = match at {
        Some(at) => at,
        None => {
            model.new_sheet()?;
            let index = model.get_selected_sheet();
            let names = sheet_names(model);
            let name = (1..)
                .map(|n| if n == 1 { "Pivot".to_string() } else { format!("Pivot {n}") })
                .find(|n| !names.iter().any(|(_, o)| o.eq_ignore_ascii_case(n)))
                .unwrap();
            model.rename_sheet(index, &name)?;
            (index, 3, 1)
        }
    };
    let mut state = State::load(model);
    let id = state.pivots.iter().map(|p| p.id).max().unwrap_or(0) + 1;
    let pivot = Pivot {
        id,
        name: fresh_name(&state),
        sheet: sheet_id(model, sheet)?,
        row,
        column,
        source,
        rows: vec![],
        columns: vec![],
        values: vec![],
        filters: vec![],
        hidden: BTreeMap::new(),
        grand_row: true,
        grand_column: true,
        subtotals: true,
        style: DEFAULT_STYLE.into(),
        output: None,
        part: None,
    };
    if let Some(o) = state.pivots.iter().find(|o| o.sheet == pivot.sheet && o.output.is_some_and(|r| r.contains(row, column))) {
        return Err(format!("That cell is part of {}.", o.name));
    }
    state.pivots.push(pivot);
    state.store_now(model);
    Ok(json!({ "id": id, "sheet": sheet }))
}

#[derive(Deserialize, Default, Debug)]
pub struct Changes {
    pub name: Option<String>,
    pub rows: Option<Vec<String>>,
    pub columns: Option<Vec<String>>,
    pub values: Option<Vec<ValueField>>,
    pub filters: Option<Vec<String>>,
    pub hidden: Option<BTreeMap<String, Vec<String>>>,
    pub grand_row: Option<bool>,
    pub grand_column: Option<bool>,
    pub subtotals: Option<bool>,
    pub source: Option<String>,
}

pub fn update(model: &mut UserModel, id: u32, changes: Changes) -> Result<Value, String> {
    let mut state = State::load(model);
    let i = index_of(&state, id)?;
    let mut p = state.pivots[i].clone();
    if let Some(name) = changes.name {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("A pivot table needs a name.".into());
        }
        if state.pivots.iter().any(|o| o.id != id && o.name.eq_ignore_ascii_case(&name)) {
            return Err(format!("There is already a pivot table named {name}."));
        }
        p.name = name;
    }
    if let Some(source) = changes.source {
        let sheet = sheet_index(model, p.sheet).unwrap_or(0);
        let text = source.trim();
        // A bare range is on the sheet the data was on.
        let source = if state.tables.iter().any(|t| t.name.eq_ignore_ascii_case(text)) || text.contains('!') {
            text.to_string()
        } else {
            let own = source_rect(model, &p.source).map(|(s, _)| s).unwrap_or(sheet);
            let r = Rect::parse(text).ok_or_else(|| format!("“{text}” is not a range like A1:D80"))?;
            reference(&sheet_name(model, own)?, r.r1, r.c1, r.r2, r.c2)
        };
        read_source(model, &source)?;
        p.source = source;
    }
    // A field is in one area at a time; later areas in this order win.
    if let Some(v) = changes.filters {
        p.filters = v;
    }
    if let Some(v) = changes.rows {
        p.rows = v;
    }
    if let Some(v) = changes.columns {
        p.columns = v;
    }
    if let Some(v) = changes.values {
        p.values = v;
    }
    if let Some(v) = changes.hidden {
        p.hidden = v.into_iter().filter(|(_, items)| !items.is_empty()).collect();
    }
    if let Some(v) = changes.grand_row {
        p.grand_row = v;
    }
    if let Some(v) = changes.grand_column {
        p.grand_column = v;
    }
    if let Some(v) = changes.subtotals {
        p.subtotals = v;
    }
    dedupe_areas(&mut p);
    write(model, &mut p)?;
    state.pivots[i] = p;
    state.store_now(model);
    Ok(Value::Null)
}

/// Keeps each field in a single area among rows, columns and filters.
fn dedupe_areas(p: &mut Pivot) {
    let mut seen: Vec<String> = Vec::new();
    for list in [&mut p.rows, &mut p.columns, &mut p.filters] {
        list.retain(|f| {
            let fresh = !seen.iter().any(|s| s.eq_ignore_ascii_case(f));
            if fresh {
                seen.push(f.clone());
            }
            fresh
        });
    }
    let unused: Vec<String> = p.hidden.keys().filter(|f| !p.uses(f)).cloned().collect();
    for f in unused {
        p.hidden.remove(&f);
    }
}

/// Recomputes one pivot table, or every one.
pub fn refresh(model: &mut UserModel, id: Option<u32>) -> Result<Value, String> {
    let mut state = State::load(model);
    let mut problems = Vec::new();
    for i in 0..state.pivots.len() {
        if id.is_some_and(|id| state.pivots[i].id != id) {
            continue;
        }
        let mut p = state.pivots[i].clone();
        match write(model, &mut p) {
            Ok(()) => state.pivots[i] = p,
            Err(e) if id.is_some() => return Err(e),
            Err(e) => problems.push(format!("{}: {e}", p.name)),
        }
    }
    state.store_now(model);
    Ok(json!({ "problems": problems }))
}

/// Removes a pivot table and the cells it wrote.
pub fn delete(model: &mut UserModel, id: u32) -> Result<Value, String> {
    let mut state = State::load(model);
    let i = index_of(&state, id)?;
    let p = state.pivots.remove(i);
    if let (Some(out), Some(sheet)) = (p.output, sheet_index(model, p.sheet)) {
        model.range_clear_all(&area(sheet, out))?;
    }
    state.store_now(model);
    Ok(Value::Null)
}

/// A pivot table with its source's fields and their items, for the app.
pub fn info(model: &UserModel, id: u32) -> Result<Value, String> {
    let state = State::load(model);
    let p = &state.pivots[index_of(&state, id)?];
    let (fields, problem, source_label) = match read_source(model, &p.source) {
        Ok(src) => {
            let numeric = |f: &Field| f.items.iter().any(|i| matches!(i, Item::Number(_)));
            let fields: Vec<Value> = src
                .fields
                .iter()
                .map(|f| json!({ "name": f.name, "items": f.labels, "numeric": numeric(f) }))
                .collect();
            let label = match sheet_name(model, src.sheet) {
                Ok(name) if !state.tables.iter().any(|t| t.name.eq_ignore_ascii_case(p.source.trim())) => {
                    format!("{}{}", crate::charts::sheet_prefix(&name), src.rect.a1())
                }
                _ => p.source.clone(),
            };
            (fields, Value::Null, label)
        }
        Err(e) => (vec![], json!(e), p.source.clone()),
    };
    Ok(json!({ "pivot": p, "fields": fields, "problem": problem, "source": source_label }))
}

/// The pivot tables of a sheet, for the app's layout.
pub fn layout_info(model: &UserModel, sheet: u32) -> Value {
    let Ok(id) = sheet_id(model, sheet) else { return json!([]) };
    let state = State::load(model);
    let pivots: Vec<Value> = state
        .pivots
        .iter()
        .filter(|p| p.sheet == id)
        .map(|p| {
            let rect = p.output.unwrap_or(Rect { r1: p.row, c1: p.column, r2: p.row + 17, c2: p.column + 2 });
            json!({ "id": p.id, "name": p.name, "range": rect, "empty": p.output.is_none() })
        })
        .collect();
    json!(pivots)
}

// MARK: - Following edits (called from tables::after)

fn shift_cell(x: &mut i32, at: i32, count: i32) {
    if count > 0 {
        if *x >= at {
            *x += count;
        }
    } else if *x >= at - count {
        *x += count;
    } else if *x >= at {
        *x = at;
    }
}

pub(crate) fn follow(state: &mut State, effect: &Effect, names: &[(u32, String)], now: &[(u32, String)]) {
    let target = match effect {
        Effect::Rows { sheet, .. } | Effect::Columns { sheet, .. } | Effect::MoveRows { sheet, .. } | Effect::MoveColumns { sheet, .. } => {
            Some((*sheet, name_of(names, *sheet)))
        }
        _ => None,
    };
    let tables: Vec<String> = state.tables.iter().map(|t| t.name.to_lowercase()).collect();
    if let Some((target_id, target)) = target {
        for p in state.pivots.iter_mut() {
            if p.sheet == target_id {
                match *effect {
                    Effect::Rows { at, count, .. } => {
                        shift_cell(&mut p.row, at, count);
                        p.output = p.output.and_then(|r| shift_rows(r, at, count));
                    }
                    Effect::Columns { at, count, .. } => {
                        shift_cell(&mut p.column, at, count);
                        p.output = p.output.and_then(|r| shift_columns(r, at, count));
                    }
                    _ => {}
                }
            }
            if !tables.contains(&p.source.trim().to_lowercase()) {
                let own = name_of(names, p.sheet);
                let moved = follow_formula(&p.source, &own, &target, effect, (0, 0));
                if !moved.contains("#REF!") {
                    p.source = moved;
                }
            }
        }
    }
    for (id, old) in names {
        if let Some((_, new)) = now.iter().find(|(i, n)| i == id && n != old) {
            for p in state.pivots.iter_mut() {
                p.source = rename_in(&p.source, old, new);
            }
        }
    }
    state.pivots.retain(|p| now.iter().any(|(i, _)| *i == p.sheet));
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn names_are_made_unique() {
        assert_eq!(field_names(vec!["Region".into(), "".into(), "region".into(), "Sales".into()]), vec!["Region", "Column2", "region2", "Sales"]);
    }

    #[test]
    fn lines_have_subtotals_after_groups() {
        let t = vec![vec![0, 0], vec![0, 1], vec![1, 0]];
        let l = lines(&t, 2, true, true);
        assert_eq!(
            l,
            vec![
                Line::Leaf(vec![0, 0]),
                Line::Leaf(vec![0, 1]),
                Line::Sub(vec![0]),
                Line::Leaf(vec![1, 0]),
                Line::Sub(vec![1]),
                Line::Grand
            ]
        );
        assert_eq!(lines(&t, 2, false, false).len(), 3);
    }
}
