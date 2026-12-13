//! Charts: kept in the workbook's state (tables.rs), so they are saved, undone and
//! redone with everything else, and drawn by the app from `values`.
//!
//! A chart is placed like Excel's: from one cell corner to another (0-based cells, offsets
//! in EMU), and moves and grows with the rows and columns under it. Its series hold
//! formulas, as in the file (`Sheet1!$B$2:$B$9`), which follow row, column and sheet
//! changes like any formula.
//!
//! A chart read from a file keeps its own XML until it is edited (charts_file.rs).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use ironcalc_base::cell::CellValue;
use ironcalc_base::expressions::types::Area;
use ironcalc_base::UserModel;

use crate::tables::{column_letters, sheet_id, sheet_index, Effect, State};
use crate::validation::{follow_formula, name_of, refs, rename_in, sheet_names};

/// EMU in one of Excel's pixels (at 96 dpi).
pub const EMU_PER_PIXEL: i64 = 9525;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Column,
    Bar,
    Line,
    Area,
    Pie,
    Doughnut,
    Scatter,
}

impl Kind {
    pub fn has_axes(self) -> bool {
        !matches!(self, Kind::Pie | Kind::Doughnut)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Grouping {
    /// Side by side (bars), on their own (lines, areas).
    #[default]
    Standard,
    Stacked,
    Percent,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Legend {
    None,
    #[default]
    Right,
    Bottom,
    Top,
    Left,
}

/// A corner of the chart: a cell (0-based) and an offset into it, in EMU.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Marker {
    pub col: i32,
    pub row: i32,
    #[serde(default)]
    pub dx: i64,
    #[serde(default)]
    pub dy: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Series {
    /// A reference to the cell naming the series ("Sheet1!$B$1"), or empty.
    #[serde(default)]
    pub name_ref: String,
    /// The name when there is no reference.
    #[serde(default)]
    pub name: String,
    /// Categories (X values for scatter charts): a reference or a literal array.
    #[serde(default)]
    pub categories: String,
    pub values: String,
    /// "#RRGGBB", or none for the palette's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

fn yes() -> bool {
    true
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Chart {
    pub id: u32,
    /// The sheet's id.
    pub sheet: u32,
    pub kind: Kind,
    #[serde(default)]
    pub grouping: Grouping,
    /// Empty for none.
    #[serde(default)]
    pub title: String,
    pub series: Vec<Series>,
    #[serde(default)]
    pub legend: Legend,
    #[serde(default)]
    pub x_title: String,
    #[serde(default)]
    pub y_title: String,
    /// Values shown on the points.
    #[serde(default)]
    pub labels: bool,
    /// Smooth lines.
    #[serde(default)]
    pub smooth: bool,
    #[serde(default = "yes")]
    pub gridlines: bool,
    pub from: Marker,
    pub to: Marker,
    /// The block the series were made from ("Sheet1!$A$1:$C$9"), while they still match it.
    #[serde(default)]
    pub range: String,
    #[serde(default = "yes")]
    pub by_columns: bool,
    /// From a file: its chart part, written back unchanged while `edited` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub edited: bool,
}

/// Changes to a chart; what is missing stays.
#[derive(Deserialize, Default)]
pub struct Changes {
    pub kind: Option<Kind>,
    pub grouping: Option<Grouping>,
    pub title: Option<String>,
    pub legend: Option<Legend>,
    pub x_title: Option<String>,
    pub y_title: Option<String>,
    pub labels: Option<bool>,
    pub smooth: Option<bool>,
    pub gridlines: Option<bool>,
    /// New data: a range (on the chart's sheet unless it names one), read with `by_columns`.
    pub range: Option<String>,
    pub by_columns: Option<bool>,
    /// A color per series, by position; null for the palette's.
    pub colors: Option<Vec<Option<String>>>,
}

// MARK: - References

/// A sheet name as a reference prefix: `Sheet1!` or `'My sheet'!`.
pub(crate) fn sheet_prefix(name: &str) -> String {
    let plain = !name.is_empty()
        && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        && !name.chars().next().is_some_and(|c| c.is_ascii_digit());
    if plain {
        format!("{name}!")
    } else {
        format!("'{}'!", name.replace('\'', "''"))
    }
}

/// An absolute reference to cells of a sheet, 1-based.
pub(crate) fn reference(sheet_name: &str, r1: i32, c1: i32, r2: i32, c2: i32) -> String {
    let a = format!("${}${}", column_letters(c1), r1);
    if r1 == r2 && c1 == c2 {
        format!("{}{a}", sheet_prefix(sheet_name))
    } else {
        format!("{}{a}:${}${}", sheet_prefix(sheet_name), column_letters(c2), r2)
    }
}

/// One value of a series.
#[derive(Clone, Debug, PartialEq)]
enum Point {
    Number(f64),
    Text(String),
    Blank,
}

/// The cells a formula refers to, in order: (sheet index, row, column), 1-based.
fn cells_of(model: &UserModel, formula: &str, own: &str) -> Vec<(u32, i32, i32)> {
    let names = sheet_names(model);
    let mut out = Vec::new();
    for r in refs(formula) {
        let name = r.sheet.clone().unwrap_or_else(|| own.to_string());
        let name = name.trim_matches('\'').replace("''", "'");
        let Some(id) = names.iter().find(|(_, n)| n.eq_ignore_ascii_case(&name)).map(|(i, _)| *i) else { continue };
        let Some(index) = sheet_index(model, id) else { continue };
        let b = r.b.unwrap_or(r.a);
        let (r1, r2) = (r.a.row.min(b.row), r.a.row.max(b.row));
        let (c1, c2) = (r.a.column.min(b.column), r.a.column.max(b.column));
        // At most a whole column's worth.
        if (r2 - r1 + 1) as i64 * (c2 - c1 + 1) as i64 > 100_000 {
            continue;
        }
        for row in r1..=r2 {
            for column in c1..=c2 {
                out.push((index, row, column));
            }
        }
    }
    out
}

/// A literal array, `{1,2,3}` or `{"a","b"}`.
fn literal(formula: &str) -> Option<Vec<Point>> {
    let inner = formula.trim().strip_prefix('{')?.strip_suffix('}')?;
    let mut out = Vec::new();
    let mut chars = inner.chars().peekable();
    loop {
        while chars.peek() == Some(&' ') {
            chars.next();
        }
        if chars.peek() == Some(&'"') {
            chars.next();
            let mut s = String::new();
            while let Some(c) = chars.next() {
                if c == '"' {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        s.push('"');
                    } else {
                        break;
                    }
                } else {
                    s.push(c);
                }
            }
            out.push(Point::Text(s));
            while matches!(chars.peek(), Some(c) if *c != ',' && *c != ';') {
                chars.next();
            }
        } else {
            let mut s = String::new();
            while matches!(chars.peek(), Some(c) if *c != ',' && *c != ';') {
                s.push(chars.next().unwrap());
            }
            let s = s.trim();
            out.push(match s.parse::<f64>() {
                Ok(n) => Point::Number(n),
                Err(_) if s.is_empty() => Point::Blank,
                Err(_) => Point::Text(s.to_string()),
            });
        }
        if chars.next().is_none() {
            break;
        }
    }
    Some(out)
}

/// The values of a formula, with how they are shown.
fn points(model: &UserModel, formula: &str, own: &str) -> Vec<(Point, String)> {
    if let Some(items) = literal(formula) {
        return items
            .into_iter()
            .map(|p| {
                let text = match &p {
                    Point::Number(n) => format!("{n}"),
                    Point::Text(t) => t.clone(),
                    Point::Blank => String::new(),
                };
                (p, text)
            })
            .collect();
    }
    let m = model.get_model();
    cells_of(model, formula, own)
        .into_iter()
        .map(|(s, r, c)| {
            let text = model.get_formatted_cell_value(s, r, c).unwrap_or_default();
            let point = match m.get_cell_value_by_index(s, r, c) {
                Ok(CellValue::Number(n)) => Point::Number(n),
                Ok(CellValue::Boolean(b)) => Point::Number(if b { 1.0 } else { 0.0 }),
                Ok(CellValue::String(s)) if !s.is_empty() => Point::Text(s),
                _ => Point::Blank,
            };
            (point, text)
        })
        .collect()
}

fn number_format(model: &UserModel, formula: &str, own: &str) -> String {
    cells_of(model, formula, own)
        .first()
        .and_then(|(s, r, c)| model.get_cell_style(*s, *r, *c).ok())
        .map(|s| s.num_fmt)
        .unwrap_or_else(|| "general".into())
}

/// A formula's values as a file caches them: each number (if it is one) and how it shows.
pub(crate) fn cached(model: &UserModel, chart: &Chart, formula: &str) -> Vec<(Option<f64>, String)> {
    let own = sheet_index(model, chart.sheet).and_then(|i| sheet_name(model, i).ok()).unwrap_or_default();
    points(model, formula, &own)
        .into_iter()
        .map(|(p, t)| match p {
            Point::Number(n) => (Some(n), t),
            _ => (None, t),
        })
        .collect()
}

pub(crate) fn cached_format(model: &UserModel, chart: &Chart, formula: &str) -> String {
    let own = sheet_index(model, chart.sheet).and_then(|i| sheet_name(model, i).ok()).unwrap_or_default();
    number_format(model, formula, &own)
}

pub(crate) fn display_name(model: &UserModel, chart: &Chart, s: &Series) -> String {
    series_name(model, chart, s)
}

/// Values as a literal array, `{1,2}` or `{"a","b"}`.
pub(crate) fn literal_text(items: &[String], numbers: bool) -> String {
    let parts: Vec<String> = items.iter().map(|v| if numbers { v.clone() } else { format!("\"{}\"", v.replace('"', "\"\"")) }).collect();
    format!("{{{}}}", parts.join(","))
}

// MARK: - Making series from a block of cells

fn sheet_name(model: &UserModel, index: u32) -> Result<String, String> {
    Ok(model.get_model().workbook.worksheet(index)?.name.clone())
}

/// Series for a block of cells, as Excel makes them.
fn series_for(model: &UserModel, area: &Area, by_columns: bool, kind: Kind) -> Result<Vec<Series>, String> {
    let name = sheet_name(model, area.sheet)?;
    let (names_first, categories_first) = crate::data::chart_shape(model, area, by_columns);
    let (lines, points) = if by_columns { (area.width, area.height) } else { (area.height, area.width) };
    let cell = |line: i32, point: i32| -> (i32, i32) {
        if by_columns {
            (area.row + point, area.column + line)
        } else {
            (area.row + line, area.column + point)
        }
    };
    let line_ref = |line: i32, from: i32| -> String {
        let (r1, c1) = cell(line, from);
        let (r2, c2) = cell(line, points - 1);
        reference(&name, r1, c1, r2, c2)
    };
    let first_point = if names_first { 1 } else { 0 };
    if first_point >= points {
        return Err("Select more than one row of data to chart".into());
    }
    // A scatter chart's first line gives the X values, numbers or not.
    let x_first = categories_first || (kind == Kind::Scatter && lines > 1);
    let categories = if x_first { line_ref(0, first_point) } else { String::new() };
    let first_line = if x_first { 1 } else { 0 };
    let mut out = Vec::new();
    for l in first_line..lines {
        let name_ref = if names_first {
            let (r, c) = cell(l, 0);
            reference(&name, r, c, r, c)
        } else {
            String::new()
        };
        out.push(Series {
            name_ref,
            name: if names_first { String::new() } else { format!("Series {}", out.len() + 1) },
            categories: categories.clone(),
            values: line_ref(l, first_point),
            color: None,
        });
    }
    if out.is_empty() {
        return Err("Select the data to chart".into());
    }
    Ok(out)
}

/// Parses "B2:D9" or "Sheet2!$B$2:$D$9" into an area, on `default_sheet` unless named.
fn parse_range(model: &UserModel, text: &str, default_sheet: u32) -> Result<Area, String> {
    let bad = || format!("“{text}” is not a range like A1:D8");
    let r = refs(text.trim()).into_iter().next().ok_or_else(bad)?;
    let sheet = match &r.sheet {
        Some(name) => {
            let name = name.trim_matches('\'').replace("''", "'");
            let names = sheet_names(model);
            let id = names.iter().find(|(_, n)| n.eq_ignore_ascii_case(&name)).map(|(i, _)| *i).ok_or_else(bad)?;
            sheet_index(model, id).ok_or_else(bad)?
        }
        None => default_sheet,
    };
    let b = r.b.unwrap_or(r.a);
    let (r1, r2) = (r.a.row.min(b.row), r.a.row.max(b.row));
    let (c1, c2) = (r.a.column.min(b.column), r.a.column.max(b.column));
    Ok(Area { sheet, row: r1, column: c1, width: c2 - c1 + 1, height: r2 - r1 + 1 })
}

fn area_reference(model: &UserModel, area: &Area) -> Result<String, String> {
    let name = sheet_name(model, area.sheet)?;
    Ok(reference(&name, area.row, area.column, area.row + area.height - 1, area.column + area.width - 1))
}

// MARK: - Commands

fn chart_index(state: &State, id: u32) -> Result<usize, String> {
    state.charts.iter().position(|c| c.id == id).ok_or_else(|| "That chart is gone".to_string())
}

/// Makes a chart of a block of cells, placed between two corners. Returns its id.
pub fn create(model: &mut UserModel, area: &Area, kind: Kind, by_columns: Option<bool>, from: Marker, to: Marker) -> Result<Value, String> {
    // Wide data reads better as one series per row.
    let by_columns = by_columns.unwrap_or(!(area.width - 1 > 2 * (area.height - 1) + 1 && area.height > 1));
    let series = series_for(model, area, by_columns, kind)?;
    let mut state = State::load(model);
    let id = state.new_chart_id();
    let mut chart = Chart {
        id,
        sheet: sheet_id(model, area.sheet)?,
        kind,
        grouping: Grouping::Standard,
        title: String::new(),
        series,
        legend: if kind.has_axes() { Legend::Bottom } else { Legend::Right },
        x_title: String::new(),
        y_title: String::new(),
        labels: false,
        smooth: false,
        gridlines: true,
        from,
        to,
        range: area_reference(model, area)?,
        by_columns,
        part: None,
        edited: true,
    };
    // One series: its name is the title, as in Excel.
    if chart.series.len() == 1 {
        chart.title = series_name(model, &chart, &chart.series[0]);
        chart.legend = if kind.has_axes() { Legend::None } else { Legend::Right };
    }
    state.charts.push(chart);
    state.store_now(model);
    Ok(json!(id))
}

pub fn update(model: &mut UserModel, id: u32, changes: Changes) -> Result<Value, String> {
    let mut state = State::load(model);
    let i = chart_index(&state, id)?;
    let own_index = sheet_index(model, state.charts[i].sheet).ok_or("That chart's sheet is gone")?;
    let mut chart = state.charts[i].clone();
    if let Some(k) = changes.kind {
        // Pies have a legend for their slices; one-series axis charts don't need one.
        if !k.has_axes() && chart.kind.has_axes() && chart.legend == Legend::None {
            chart.legend = Legend::Right;
        }
        chart.kind = k;
    }
    if let Some(g) = changes.grouping {
        chart.grouping = g;
    }
    if let Some(t) = changes.title {
        chart.title = t;
    }
    if let Some(l) = changes.legend {
        chart.legend = l;
    }
    if let Some(t) = changes.x_title {
        chart.x_title = t;
    }
    if let Some(t) = changes.y_title {
        chart.y_title = t;
    }
    if let Some(b) = changes.labels {
        chart.labels = b;
    }
    if let Some(b) = changes.smooth {
        chart.smooth = b;
    }
    if let Some(b) = changes.gridlines {
        chart.gridlines = b;
    }
    let new_range = changes.range.clone().or_else(|| (changes.by_columns.is_some() && !chart.range.is_empty()).then(|| chart.range.clone()));
    if let Some(text) = new_range {
        let area = parse_range(model, &text, own_index)?;
        let by_columns = changes.by_columns.unwrap_or(chart.by_columns);
        let colors: Vec<Option<String>> = chart.series.iter().map(|s| s.color.clone()).collect();
        chart.series = series_for(model, &area, by_columns, chart.kind)?;
        for (s, c) in chart.series.iter_mut().zip(colors) {
            s.color = c;
        }
        chart.range = area_reference(model, &area)?;
        chart.by_columns = by_columns;
    } else if changes.kind == Some(Kind::Scatter) && !chart.range.is_empty() && state.charts[i].kind != Kind::Scatter {
        // A scatter chart reads its first line as X values.
        if let Ok(area) = parse_range(model, &chart.range, own_index) {
            if let Ok(series) = series_for(model, &area, chart.by_columns, Kind::Scatter) {
                chart.series = series;
            }
        }
    }
    if let Some(colors) = changes.colors {
        for (s, c) in chart.series.iter_mut().zip(colors) {
            s.color = c.filter(|c| !c.is_empty());
        }
    }
    chart.edited = true;
    state.charts[i] = chart;
    state.store_now(model);
    Ok(Value::Null)
}

pub fn place(model: &mut UserModel, id: u32, from: Marker, to: Marker) -> Result<Value, String> {
    let mut state = State::load(model);
    let i = chart_index(&state, id)?;
    let c = &mut state.charts[i];
    c.from = from;
    c.to = to;
    c.edited = true;
    state.store_now(model);
    Ok(Value::Null)
}

pub fn delete(model: &mut UserModel, id: u32) -> Result<Value, String> {
    let mut state = State::load(model);
    let i = chart_index(&state, id)?;
    state.charts.remove(i);
    state.store_now(model);
    Ok(Value::Null)
}

/// A copy of a chart, a little below and right of it. Returns its id.
pub fn duplicate(model: &mut UserModel, id: u32) -> Result<Value, String> {
    let mut state = State::load(model);
    let i = chart_index(&state, id)?;
    let mut copy = state.charts[i].clone();
    copy.id = state.new_chart_id();
    copy.part = None;
    copy.edited = true;
    let step = 20 * EMU_PER_PIXEL;
    for m in [&mut copy.from, &mut copy.to] {
        m.dx += step;
        m.dy += step;
    }
    state.charts.push(copy.clone());
    state.store_now(model);
    Ok(json!(copy.id))
}

fn series_name(model: &UserModel, chart: &Chart, s: &Series) -> String {
    if s.name_ref.is_empty() {
        return s.name.clone();
    }
    let own = sheet_index(model, chart.sheet).and_then(|i| sheet_name(model, i).ok()).unwrap_or_default();
    points(model, &s.name_ref, &own).into_iter().map(|(_, t)| t).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ")
}

/// What to draw: `{"categories": [...], "series": [{"name", "values", "xs", "num_fmt", "color"}]}`.
pub fn values(model: &UserModel, id: u32) -> Result<Value, String> {
    let state = State::load(model);
    let chart = state.charts.get(chart_index(&state, id)?).ok_or("That chart is gone")?;
    let own = sheet_index(model, chart.sheet).and_then(|i| sheet_name(model, i).ok()).unwrap_or_default();
    let mut categories: Vec<String> = Vec::new();
    let mut series = Vec::new();
    for (n, s) in chart.series.iter().enumerate() {
        let vals = points(model, &s.values, &own);
        let cats = if s.categories.is_empty() { vec![] } else { points(model, &s.categories, &own) };
        if categories.is_empty() && !cats.is_empty() {
            categories = cats.iter().map(|(_, t)| t.clone()).collect();
        }
        let num = |p: &Point| match p {
            Point::Number(n) => json!(n),
            _ => Value::Null,
        };
        let xs: Vec<Value> = if chart.kind == Kind::Scatter {
            if cats.is_empty() || cats.iter().all(|(p, _)| !matches!(p, Point::Number(_))) {
                (1..=vals.len()).map(|i| json!(i as f64)).collect()
            } else {
                cats.iter().map(|(p, _)| num(p)).collect()
            }
        } else {
            vec![]
        };
        let mut name = series_name(model, chart, s);
        if name.is_empty() {
            name = format!("Series {}", n + 1);
        }
        series.push(json!({
            "name": name,
            "values": vals.iter().map(|(p, _)| num(p)).collect::<Vec<_>>(),
            "xs": xs,
            "num_fmt": number_format(model, &s.values, &own),
            "color": s.color,
        }));
    }
    let longest = chart.series.iter().map(|s| points(model, &s.values, &own).len()).max().unwrap_or(0);
    if categories.len() < longest {
        categories.extend((categories.len() + 1..=longest).map(|i| i.to_string()));
    }
    Ok(json!({ "categories": categories, "series": series }))
}

/// The charts of a sheet, for the app's layout.
pub fn layout_info(model: &UserModel, sheet: u32) -> Value {
    let Ok(id) = sheet_id(model, sheet) else { return json!([]) };
    let state = State::load(model);
    let charts: Vec<&Chart> = state.charts.iter().filter(|c| c.sheet == id).collect();
    serde_json::to_value(charts).unwrap_or_else(|_| json!([]))
}

// MARK: - Following edits (called from tables::after)

/// A corner after rows (or columns) are inserted (count > 0) or deleted at `at` (1-based).
fn shift_marker(index: &mut i32, offset: &mut i64, at: i32, count: i32) {
    let at0 = at - 1;
    if count > 0 {
        if *index >= at0 {
            *index += count;
        }
    } else {
        let end0 = at0 - count - 1;
        if *index > end0 {
            *index += count;
        } else if *index >= at0 {
            // Its cell was deleted: the corner goes to where the deleted rows were.
            *index = at0;
            *offset = 0;
        }
    }
}

pub(crate) fn follow(state: &mut State, effect: &Effect, names: &[(u32, String)], now: &[(u32, String)]) {
    let target = match effect {
        Effect::Rows { sheet, .. } | Effect::Columns { sheet, .. } | Effect::MoveRows { sheet, .. } | Effect::MoveColumns { sheet, .. } => {
            Some((*sheet, name_of(names, *sheet)))
        }
        _ => None,
    };
    if let Some((target_id, target)) = target {
        for c in state.charts.iter_mut() {
            let own = name_of(names, c.sheet);
            if c.sheet == target_id {
                match *effect {
                    Effect::Rows { at, count, .. } => {
                        shift_marker(&mut c.from.row, &mut c.from.dy, at, count);
                        shift_marker(&mut c.to.row, &mut c.to.dy, at, count);
                        if (c.to.row, c.to.dy) <= (c.from.row, c.from.dy) {
                            c.to = Marker { row: c.from.row, dy: c.from.dy + 20 * EMU_PER_PIXEL, ..c.to };
                        }
                    }
                    Effect::Columns { at, count, .. } => {
                        shift_marker(&mut c.from.col, &mut c.from.dx, at, count);
                        shift_marker(&mut c.to.col, &mut c.to.dx, at, count);
                        if (c.to.col, c.to.dx) <= (c.from.col, c.from.dx) {
                            c.to = Marker { col: c.from.col, dx: c.from.dx + 40 * EMU_PER_PIXEL, ..c.to };
                        }
                    }
                    _ => {}
                }
            }
            for s in c.series.iter_mut() {
                for f in [&mut s.name_ref, &mut s.categories, &mut s.values] {
                    if !f.is_empty() && !f.starts_with('{') {
                        *f = follow_formula(f, &own, &target, effect, (0, 0));
                    }
                }
            }
            if !c.range.is_empty() {
                c.range = follow_formula(&c.range, &own, &target, effect, (0, 0));
                if c.range.contains("#REF!") {
                    c.range.clear();
                }
            }
        }
    }
    for (id, old) in names {
        if let Some((_, new)) = now.iter().find(|(i, n)| i == id && n != old) {
            for c in state.charts.iter_mut() {
                for s in c.series.iter_mut() {
                    for f in [&mut s.name_ref, &mut s.categories, &mut s.values] {
                        *f = rename_in(f, old, new);
                    }
                }
                c.range = rename_in(&c.range, old, new);
            }
        }
    }
    state.charts.retain(|c| now.iter().any(|(i, _)| *i == c.sheet));
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn literals_and_prefixes() {
        assert_eq!(literal("{1,2.5,\"a\"\"b\"}"), Some(vec![Point::Number(1.0), Point::Number(2.5), Point::Text("a\"b".into())]));
        assert_eq!(sheet_prefix("Sheet1"), "Sheet1!");
        assert_eq!(sheet_prefix("Q1 data"), "'Q1 data'!");
        assert_eq!(sheet_prefix("Bob's"), "'Bob''s'!");
        assert_eq!(reference("Data", 2, 2, 9, 2), "Data!$B$2:$B$9");
        assert_eq!(reference("Data", 1, 2, 1, 2), "Data!$B$1");
    }

    #[test]
    fn corners_follow_rows() {
        let (mut i, mut o) = (5, 100);
        shift_marker(&mut i, &mut o, 3, 2); // insert two rows above
        assert_eq!((i, o), (7, 100));
        shift_marker(&mut i, &mut o, 9, 1); // below: stays
        assert_eq!(i, 7);
        shift_marker(&mut i, &mut o, 7, -3); // delete rows 7..9 (0-based 6..8): its row goes
        assert_eq!((i, o), (6, 0));
        shift_marker(&mut i, &mut o, 1, -2);
        assert_eq!(i, 4);
    }
}
