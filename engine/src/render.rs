//! What the grid needs to draw: sheet geometry (`layout`) and the formatted,
//! styled contents of a block of cells (`render`).

use std::collections::HashMap;

use serde::Serialize;
use serde_json::{json, Value};

use ironcalc_base::cell::CellValue;
use ironcalc_base::formatter::format::format_number;
use ironcalc_base::locale::get_locale;
use ironcalc_base::types::{BorderItem, CellType, Style};
use ironcalc_base::{UserModel, COLUMN_WIDTH_FACTOR, ROW_HEIGHT_FACTOR};

/// IronCalc's default sizes, in its pixels.
const DEFAULT_ROW_HEIGHT: f64 = ROW_HEIGHT_FACTOR * 16.0;
const DEFAULT_COLUMN_WIDTH: f64 = COLUMN_WIDTH_FACTOR * 10.0;

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Serialize, PartialEq, Clone)]
struct RenderBorder {
    /// Line style, e.g. "thin", "medium", "double".
    s: String,
    c: String,
}

/// A cell style reduced to what the grid draws. Short keys keep render replies small.
#[derive(Serialize, PartialEq, Clone)]
struct RenderStyle {
    #[serde(skip_serializing_if = "is_false")]
    b: bool,
    #[serde(skip_serializing_if = "is_false")]
    i: bool,
    #[serde(skip_serializing_if = "is_false")]
    u: bool,
    #[serde(skip_serializing_if = "is_false")]
    x: bool,
    sz: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    fc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    h: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    v: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    w: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    bt: Option<RenderBorder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    br: Option<RenderBorder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bb: Option<RenderBorder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bl: Option<RenderBorder>,
}

impl RenderStyle {
    fn draws_on_empty_cell(&self) -> bool {
        self.bg.is_some() || self.bt.is_some() || self.br.is_some() || self.bb.is_some() || self.bl.is_some()
    }
}

#[derive(Serialize)]
struct RenderCell {
    r: i32,
    c: i32,
    #[serde(skip_serializing_if = "String::is_empty")]
    t: String,
    /// 0 empty, 1 number, 2 text, 3 boolean, 4 error.
    k: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    n: Option<f64>,
    /// Index into the reply's `styles`.
    s: usize,
    /// Text color chosen by the number format, e.g. "[Red]" for negatives.
    #[serde(skip_serializing_if = "Option::is_none")]
    tc: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    l: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    bar: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    icon: Option<Value>,
    /// False when a data bar or icon rule hides the value.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    hide: bool,
}

fn non_empty(s: String) -> Option<String> {
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn enum_name<T: Serialize>(v: &T) -> Option<String> {
    match serde_json::to_value(v) {
        Ok(Value::String(s)) => Some(s),
        _ => None,
    }
}

fn border(model: &UserModel, item: &Option<BorderItem>) -> Option<RenderBorder> {
    item.as_ref().map(|b| RenderBorder {
        s: enum_name(&b.style).unwrap_or_else(|| "thin".into()),
        c: non_empty(model.resolve_color(&b.color)).unwrap_or_else(|| "#000000".into()),
    })
}

fn render_style(model: &UserModel, s: &Style) -> RenderStyle {
    let (h, v, w) = match &s.alignment {
        Some(a) => (
            enum_name(&a.horizontal).filter(|h| h != "general"),
            enum_name(&a.vertical).filter(|v| v != "bottom"),
            a.wrap_text,
        ),
        None => (None, None, false),
    };
    RenderStyle {
        b: s.font.b,
        i: s.font.i,
        u: s.font.u,
        x: s.font.strike,
        sz: s.font.sz,
        fc: non_empty(model.resolve_color(&s.font.color)),
        bg: non_empty(model.resolve_color(&s.fill.color)),
        h,
        v,
        w,
        bt: border(model, &s.border.top),
        br: border(model, &s.border.right),
        bb: border(model, &s.border.bottom),
        bl: border(model, &s.border.left),
    }
}

/// Number-format colors: [Black] [White] [Red] [Green] [Blue] [Yellow] [Magenta].
fn format_color(index: i32) -> Option<String> {
    let colors = ["#000000", "#FFFFFF", "#FF0000", "#00FF00", "#0000FF", "#FFFF00", "#FF00FF"];
    usize::try_from(index).ok().and_then(|i| colors.get(i)).map(|c| c.to_string())
}

/// A table's look, under the cell's own formatting.
fn under_table(model: &UserModel, style: &mut RenderStyle, look: &crate::tables::Look) {
    let color = |c: &Option<ironcalc_base::types::Color>| c.as_ref().and_then(|c| non_empty(model.resolve_color(c)));
    if style.bg.is_none() {
        style.bg = color(&look.bg);
    }
    let plain_text = style.fc.as_deref().map(|c| c.eq_ignore_ascii_case("#000000")).unwrap_or(true);
    if plain_text {
        if let Some(fc) = color(&look.fc) {
            style.fc = Some(fc);
        }
    }
    style.b |= look.bold;
    let line = |c: &Option<ironcalc_base::types::Color>| color(c).map(|c| RenderBorder { s: "thin".into(), c });
    if style.bt.is_none() {
        style.bt = line(&look.top);
    }
    if style.bb.is_none() {
        style.bb = line(&look.bottom);
    }
}

pub fn layout(model: &UserModel, sheet: u32) -> Result<Value, String> {
    let m = model.get_model();
    let ws = m.workbook.worksheet(sheet)?;
    let mut rows = Vec::new();
    for row in ws.rows.iter().filter(|r| r.custom_height || r.hidden) {
        let height = if row.custom_height { row.height * ROW_HEIGHT_FACTOR } else { DEFAULT_ROW_HEIGHT };
        rows.push(json!([row.r, height, row.hidden]));
    }
    let mut cols = Vec::new();
    for col in ws.cols.iter().filter(|c| c.custom_width || c.hidden) {
        let width = if col.custom_width { col.width * COLUMN_WIDTH_FACTOR } else { DEFAULT_COLUMN_WIDTH };
        cols.push(json!([col.min, col.max, width, col.hidden]));
    }
    let merged: Vec<Value> = ws.merged_cells.iter().map(|c| json!([c.row, c.column, c.width, c.height])).collect();
    let (max_row, max_column) = if ws.sheet_data.is_empty() {
        (0, 0)
    } else {
        let d = ws.dimension();
        (d.max_row, d.max_column)
    };
    Ok(json!({
        "frozen_rows": ws.frozen_rows,
        "frozen_columns": ws.frozen_columns,
        "grid_lines": ws.show_grid_lines,
        "default_row_height": DEFAULT_ROW_HEIGHT,
        "default_column_width": DEFAULT_COLUMN_WIDTH,
        "default_font_size": m.workbook.styles.fonts.first().map(|f| f.sz).unwrap_or(13),
        "rows": rows,
        "columns": cols,
        "merged": merged,
        "max_row": max_row,
        "max_column": max_column,
        "data": crate::tables::layout_info(model, sheet), "validations": crate::validation::layout_info(model, sheet),
        "charts": crate::charts::layout_info(model, sheet),
        "pivots": crate::pivots::layout_info(model, sheet),
    }))
}

pub fn render(model: &UserModel, sheet: u32, r0: i32, c0: i32, r1: i32, c1: i32) -> Result<Value, String> {
    let m = model.get_model();
    let ws = m.workbook.worksheet(sheet)?;
    let locale = get_locale(&model.get_locale())?;
    let mut styles: Vec<RenderStyle> = Vec::new();
    let mut style_index: HashMap<String, usize> = HashMap::new();
    let mut cells = Vec::new();
    let tables = crate::tables::tables_on(model, sheet);
    let visible = crate::tables::Rect { r1: r0.max(1), c1: c0.max(1), r2: r1, c2: c1 };
    let tables: Vec<_> = tables.into_iter().filter(|t| t.range.intersects(&visible)).collect();

    for r in r0.max(1)..=r1 {
        for c in c0.max(1)..=c1 {
            let has_cell = ws.cell(r, c).is_some();
            let link = ws.links.contains_key(&(r, c));
            let extended = model.get_extended_cell_style(sheet, r, c)?;
            let mut style = render_style(model, &extended.style);
            if let Some(t) = tables.iter().find(|t| t.range.contains(r, c)) {
                under_table(model, &mut style, &crate::tables::look(model, t, r, c));
            }
            let decorated = extended.data_bar.is_some() || extended.icon.is_some();
            if !has_cell && !link && !decorated && !style.draws_on_empty_cell() {
                continue;
            }

            let (k, n) = if has_cell {
                match m.get_cell_value_by_index(sheet, r, c)? {
                    CellValue::None => (0, None),
                    CellValue::Number(n) => (1, Some(n)),
                    CellValue::Boolean(_) => (3, None),
                    CellValue::String(_) => {
                        if matches!(m.get_cell_type(sheet, r, c)?, CellType::ErrorValue) {
                            (4, None)
                        } else {
                            (2, None)
                        }
                    }
                }
            } else {
                (0, None)
            };
            let t = if has_cell { model.get_formatted_cell_value(sheet, r, c)? } else { String::new() };
            let tc = n.and_then(|n| format_number(n, &extended.style.num_fmt, locale).color).and_then(format_color);

            let bar = extended.data_bar.as_ref().map(|d| {
                json!({
                    "v": d.value,
                    "axis": d.axis_position,
                    "pc": model.resolve_color(&d.positive_color),
                    "nc": model.resolve_color(&d.negative_color),
                    "g": d.is_gradient,
                })
            });
            let icon = extended.icon.as_ref().map(|i| json!({"name": enum_name(&i.icon), "c": model.resolve_color(&i.color)}));
            let hide = extended.data_bar.as_ref().map(|d| !d.show_value).unwrap_or(false)
                || extended.icon.as_ref().map(|i| !i.show_value).unwrap_or(false);

            let key = serde_json::to_string(&style).map_err(|e| e.to_string())?;
            let s = match style_index.get(&key) {
                Some(&i) => i,
                None => {
                    styles.push(style);
                    style_index.insert(key, styles.len() - 1);
                    styles.len() - 1
                }
            };
            cells.push(RenderCell { r, c, t, k, n, s, tc, l: link, bar, icon, hide });
        }
    }
    Ok(json!({"cells": cells, "styles": styles}))
}
