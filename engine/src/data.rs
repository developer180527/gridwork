//! Working with blocks of data: finding the block around a cell, sorting a range,
//! and reading a range as chart series. IronCalc has no sort of its own.

use std::cmp::Ordering;

use serde::Deserialize;
use serde_json::{json, Map, Value};

use ironcalc_base::cell::CellValue;
use ironcalc_base::expressions::types::{Area, CellReferenceIndex};
use ironcalc_base::types::CellType;
use ironcalc_base::{ClipboardData, Model, UserModel};

use crate::LANGUAGE;

/// One level of a sort: a column of the sheet (1-based) and its direction.
#[derive(Deserialize, Clone)]
pub struct SortKey {
    pub column: i32,
    #[serde(default = "yes")]
    pub ascending: bool,
}

fn yes() -> bool {
    true
}

/// A cell's value as the sort sees it.
#[derive(Debug, Clone, PartialEq)]
enum Key {
    Number(f64),
    Text(String),
    Logical(bool),
    Error(String),
    Blank,
}

impl Key {
    /// Excel's ascending order: numbers, text, logicals, errors. Blanks are handled separately.
    fn rank(&self) -> u8 {
        match self {
            Key::Number(_) => 0,
            Key::Text(_) => 1,
            Key::Logical(_) => 2,
            Key::Error(_) => 3,
            Key::Blank => 4,
        }
    }

    fn compare(&self, other: &Key) -> Ordering {
        match (self, other) {
            (Key::Number(a), Key::Number(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            (Key::Text(a), Key::Text(b)) => a.cmp(b),
            (Key::Logical(a), Key::Logical(b)) => a.cmp(b),
            (Key::Error(a), Key::Error(b)) => a.cmp(b),
            _ => self.rank().cmp(&other.rank()),
        }
    }
}

fn key_of(model: &Model, sheet: u32, row: i32, column: i32) -> Result<Key, String> {
    if model.is_empty_cell(sheet, row, column)? {
        return Ok(Key::Blank);
    }
    let value = model.get_cell_value_by_index(sheet, row, column)?;
    if model.get_cell_type(sheet, row, column)? == CellType::ErrorValue {
        return Ok(Key::Error(match value {
            CellValue::String(s) => s,
            _ => String::new(),
        }));
    }
    Ok(match value {
        CellValue::None => Key::Blank,
        CellValue::Number(n) => Key::Number(n),
        // Case-insensitive, like Excel's default.
        CellValue::String(s) if s.is_empty() => Key::Blank,
        CellValue::String(s) => Key::Text(s.to_lowercase()),
        CellValue::Boolean(b) => Key::Logical(b),
    })
}

fn has_content(model: &Model, sheet: u32, row: i32, column: i32) -> bool {
    !model.is_empty_cell(sheet, row, column).unwrap_or(true)
}

/// The block of data around a cell: grows while any cell along an edge, or just past
/// a corner, has content. Like Excel's "current region". A lone empty cell is itself.
pub fn current_region(model: &Model, sheet: u32, row: i32, column: i32) -> Area {
    let (mut r0, mut c0, mut r1, mut c1) = (row, column, row, column);
    loop {
        let mut grew = false;
        let rows = (r0 - 1).max(1)..=(r1 + 1);
        let cols = (c0 - 1).max(1)..=(c1 + 1);
        if r0 > 1 && cols.clone().any(|c| has_content(model, sheet, r0 - 1, c)) {
            r0 -= 1;
            grew = true;
        }
        if cols.clone().any(|c| has_content(model, sheet, r1 + 1, c)) {
            r1 += 1;
            grew = true;
        }
        if c0 > 1 && rows.clone().any(|r| has_content(model, sheet, r, c0 - 1)) {
            c0 -= 1;
            grew = true;
        }
        if rows.clone().any(|r| has_content(model, sheet, r, c1 + 1)) {
            c1 += 1;
            grew = true;
        }
        if !grew || r1 - r0 > 100_000 || c1 - c0 > 2_000 {
            break;
        }
    }
    Area { sheet, row: r0, column: c0, width: c1 - c0 + 1, height: r1 - r0 + 1 }
}

/// Guesses whether the first row of a range is a header: it is all text (or blank) while
/// some column below it holds numbers, or every one of its cells is bold.
pub fn guess_header(model: &UserModel, area: &Area) -> bool {
    let m = model.get_model();
    if area.height < 2 {
        return false;
    }
    let first: Vec<Key> = (0..area.width)
        .map(|i| key_of(m, area.sheet, area.row, area.column + i).unwrap_or(Key::Blank))
        .collect();
    if first.iter().all(|k| *k == Key::Blank) {
        return false;
    }
    let all_text = first.iter().all(|k| matches!(k, Key::Text(_) | Key::Blank));
    let numbers_below = (0..area.width).any(|i| {
        matches!(first[i as usize], Key::Text(_))
            && matches!(key_of(m, area.sheet, area.row + 1, area.column + i), Ok(Key::Number(_)))
    });
    let bold = (0..area.width).all(|i| {
        model
            .get_cell_style(area.sheet, area.row, area.column + i)
            .map(|s| s.font.b)
            .unwrap_or(false)
    });
    (all_text && numbers_below) || bold
}

/// Sorts the rows of `area` by `keys`, in one step that a single undo reverses.
/// Formulas move with their rows: relative references are adjusted as if each row had
/// been copied to its new place. Blanks always sort last. Returns the sorted area.
pub fn sort(model: &mut UserModel<'static>, area: Area, keys: &[SortKey], header: bool) -> Result<Value, String> {
    if keys.is_empty() {
        return Err("Choose a column to sort by".into());
    }
    for k in keys {
        if k.column < area.column || k.column >= area.column + area.width {
            return Err("The sort column is outside the range".into());
        }
    }
    let first = if header { area.row + 1 } else { area.row };
    let last = area.row + area.height - 1;
    if last <= first {
        return Ok(Value::Null);
    }
    let body = Area { sheet: area.sheet, row: first, column: area.column, width: area.width, height: last - first + 1 };
    let overlaps = model.get_merged_cells(area.sheet)?.iter().any(|m| {
        m.row <= last && m.row + m.height - 1 >= first && m.column < body.column + body.width && m.column + m.width - 1 >= body.column
    });
    if overlaps {
        return Err("Unmerge the cells in the range before sorting".into());
    }

    // The new order: a stable sort of the original rows.
    let mut rows: Vec<(i32, Vec<Key>)> = Vec::with_capacity(body.height as usize);
    {
        let m = model.get_model();
        for row in first..=last {
            let ks = keys.iter().map(|k| key_of(m, area.sheet, row, k.column)).collect::<Result<Vec<_>, _>>()?;
            rows.push((row, ks));
        }
    }
    rows.sort_by(|(_, a), (_, b)| {
        for (i, k) in keys.iter().enumerate() {
            let (x, y) = (&a[i], &b[i]);
            let order = match (x == &Key::Blank, y == &Key::Blank) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                _ if k.ascending => x.compare(y),
                _ => y.compare(x),
            };
            if order != Ordering::Equal {
                return order;
            }
        }
        Ordering::Equal
    });
    if rows.iter().enumerate().all(|(i, (r, _))| *r == first + i as i32) {
        return Ok(json!([body.row, body.column, last, body.column + body.width - 1]));
    }

    // Copy the body, then re-key each source row at its destination with formulas
    // already translated there, and paste it back over itself in one step.
    select(model, &body)?;
    let copied = serde_json::to_value(model.copy_to_clipboard()?).map_err(|e| e.to_string())?;
    let data = copied.get("data").and_then(Value::as_object).cloned().unwrap_or_default();
    // Formula translation needs a mutable Model; work on a copy of the workbook.
    let mut scratch = Model::from_bytes(&model.get_model().to_bytes(), LANGUAGE)?;
    let mut sorted = Map::new();
    for (i, (source_row, _)) in rows.iter().enumerate() {
        let target_row = first + i as i32;
        let Some(Value::Object(cells)) = data.get(&source_row.to_string()) else { continue };
        let mut out = Map::new();
        for (column, cell) in cells {
            let mut cell = cell.clone();
            let col: i32 = column.parse().map_err(|_| "bad clipboard column")?;
            if let Some(Value::String(text)) = cell.get("text") {
                if text.starts_with('=') && target_row != *source_row {
                    let source = CellReferenceIndex { sheet: area.sheet, row: *source_row, column: col };
                    let target = CellReferenceIndex { sheet: area.sheet, row: target_row, column: col };
                    let moved = scratch.extend_copied_value(text, &source, &target)?;
                    cell["text"] = Value::String(moved);
                }
            }
            out.insert(column.clone(), cell);
        }
        sorted.insert(target_row.to_string(), Value::Object(out));
    }
    let data: ClipboardData = serde_json::from_value(Value::Object(sorted)).map_err(|e| e.to_string())?;
    select(model, &body)?;
    model.paste_from_clipboard(area.sheet, (body.row, body.column, last, body.column + body.width - 1), &data, false)?;
    Ok(json!([body.row, body.column, last, body.column + body.width - 1]))
}

fn select(model: &mut UserModel, area: &Area) -> Result<(), String> {
    model.set_selected_sheet(area.sheet)?;
    model.set_selected_cell(area.row, area.column)?;
    model.set_selected_range(area.row, area.column, area.row + area.height - 1, area.column + area.width - 1)
}

/// A range read as chart series. With `by_columns`, each column is a series and each
/// row a category; otherwise the other way round. A header row (or column) of text
/// names the series, and a leading column (or row) of text or dates names the categories.
pub fn chart_data(model: &UserModel, area: &Area, by_columns: bool) -> Result<Value, String> {
    let m = model.get_model();
    let sheet = area.sheet;
    // Address the range as (series line, category line) no matter the orientation.
    let (lines, points) = if by_columns { (area.width, area.height) } else { (area.height, area.width) };
    let cell = |line: i32, point: i32| -> (i32, i32) {
        if by_columns {
            (area.row + point, area.column + line)
        } else {
            (area.row + line, area.column + point)
        }
    };
    let key = |line: i32, point: i32| {
        let (r, c) = cell(line, point);
        key_of(m, sheet, r, c).unwrap_or(Key::Blank)
    };
    let text = |line: i32, point: i32| {
        let (r, c) = cell(line, point);
        model.get_formatted_cell_value(sheet, r, c).unwrap_or_default()
    };

    // Names: the first point of each line, when that holds text and no numbers (the first
    // line may be the category line, whose first cell is the corner).
    let names_first = points > 1
        && (0..lines).any(|l| matches!(key(l, 0), Key::Text(_)))
        && (1..lines).all(|l| !matches!(key(l, 0), Key::Number(_)));
    // Categories: the first line, when it holds text or dates.
    let first_point = if names_first { 1 } else { 0 };
    let categories_first = lines > 1
        && (first_point..points).any(|p| matches!(key(0, p), Key::Text(_)) || is_date(model, sheet, cell(0, p)));
    let first_line = if categories_first { 1 } else { 0 };

    let categories: Vec<String> = (first_point..points)
        .map(|p| if categories_first { text(0, p) } else { format!("{}", p - first_point + 1) })
        .collect();
    let mut series = Vec::new();
    for l in first_line..lines {
        let name = if names_first { text(l, 0) } else { format!("Series {}", l - first_line + 1) };
        let values: Vec<Value> = (first_point..points)
            .map(|p| match key(l, p) {
                Key::Number(n) => json!(n),
                _ => Value::Null,
            })
            .collect();
        let (r, c) = cell(l, first_point);
        let format = model.get_cell_style(sheet, r, c).map(|s| s.num_fmt).unwrap_or_default();
        series.push(json!({"name": name, "values": values, "num_fmt": format}));
    }
    Ok(json!({"categories": categories, "series": series}))
}

fn is_date(model: &UserModel, sheet: u32, (row, column): (i32, i32)) -> bool {
    let fmt = model.get_cell_style(sheet, row, column).map(|s| s.num_fmt.to_lowercase()).unwrap_or_default();
    (fmt.contains('y') || fmt.contains('d')) && !fmt.contains('#') && fmt != "general"
}

/// `{"region": area, "header": guess}` for the block around a cell.
pub fn region_info(model: &UserModel, sheet: u32, row: i32, column: i32) -> Value {
    let area = current_region(model.get_model(), sheet, row, column);
    let header = guess_header(model, &area);
    json!({
        "region": {"sheet": area.sheet, "row": area.row, "column": area.column, "width": area.width, "height": area.height},
        "header": header,
    })
}

