//! The JSON command layer: one entry point for every workbook operation beyond
//! reading a single cell. A command is an object tagged by `"op"`, for example
//! `{"op": "insert_rows", "sheet": 0, "row": 3, "count": 1}`.
//!
//! Areas are `{"sheet", "row", "column", "width", "height"}`, 1-based.
//! Colors are "#RRGGBB" strings, or "" for none.

use serde::Deserialize;
use serde_json::{json, Value};

use ironcalc_base::cf_types::CfRuleInput;
use ironcalc_base::expressions::types::Area;
use ironcalc_base::language::get_language;
use ironcalc_base::themes::builtin_themes;
use ironcalc_base::types::{Color, Link, Style};
use ironcalc_base::{get_all_timezones, get_supported_locales, BorderArea, ClipboardData, UserModel};

use crate::data::{self, SortKey};
use crate::tables::{self, Effect, Rect};
use crate::{function_names, render, LANGUAGE};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Command {
    // History
    History,
    Undo,
    Redo,
    /// Forgets the undo history, e.g. after filling a new workbook with its starting content.
    ResetHistory,

    // Cells
    SetInput { sheet: u32, row: i32, column: i32, text: String },
    /// Many inputs with one recalculation at the end. Each cell is `[row, column, text]`.
    SetInputs { sheet: u32, cells: Vec<(i32, i32, String)> },
    ArrayFormula { area: Area, formula: String },
    /// `what` is "contents", "formatting" or "all".
    Clear { area: Area, what: String },
    Extent { sheet: u32 },

    // Clipboard
    /// Returns `{"clipboard": <opaque JSON for paste>, "text": <tab-separated values>}`.
    Copy { area: Area },
    Paste { area: Area, clipboard: String, cut: bool },
    /// Pastes tab-separated text, e.g. from another app.
    PasteText { area: Area, text: String },

    // Autofill: extend `area` down/up to `to_row`, or right/left to `to_column`.
    AutofillRows { area: Area, to_row: i32 },
    AutofillColumns { area: Area, to_column: i32 },

    // Rows and columns
    InsertRows { sheet: u32, row: i32, count: i32 },
    InsertColumns { sheet: u32, column: i32, count: i32 },
    DeleteRows { sheet: u32, row: i32, count: i32 },
    DeleteColumns { sheet: u32, column: i32, count: i32 },
    MoveRows { sheet: u32, row: i32, count: i32, delta: i32 },
    MoveColumns { sheet: u32, column: i32, count: i32, delta: i32 },
    /// Heights and widths are in IronCalc pixels.
    RowHeights { sheet: u32, start: i32, end: i32, height: f64 },
    ColumnWidths { sheet: u32, start: i32, end: i32, width: f64 },
    HideRows { sheet: u32, start: i32, end: i32, hidden: bool },
    HideColumns { sheet: u32, start: i32, end: i32, hidden: bool },
    Freeze { sheet: u32, rows: i32, columns: i32 },
    GridLines { sheet: u32, show: bool },
    /// `mode` is "merge", "center", "across" or "down".
    Merge { area: Area, mode: String },
    Unmerge { area: Area },

    // Sheets
    Sheets,
    NewSheet,
    DuplicateSheet { sheet: u32 },
    DeleteSheet { sheet: u32 },
    RenameSheet { sheet: u32, name: String },
    MoveSheet { sheet: u32, to: u32 },
    HideSheet { sheet: u32, hidden: bool },
    SheetColor { sheet: u32, color: String },

    // Formatting
    /// `path` is one of IronCalc's style paths: "font.b", "font.i", "font.u", "font.strike",
    /// "font.color", "font.size", "fill.color", "num_fmt", "alignment.horizontal",
    /// "alignment.vertical", "alignment.wrap_text".
    Style { area: Area, path: String, value: String },
    /// `border` is `{"item": {"style": "thin", "color": "#000000"}, "type": "All"}`.
    Border { area: Area, border: BorderArea },
    CellStyle { sheet: u32, row: i32, column: i32 },
    NamedStyles,
    ApplyNamedStyle { area: Area, name: String },
    Themes,
    SetTheme { name: String },
    CfList { sheet: u32 },
    /// `range` is an A1 range on the sheet, e.g. "B2:D10". `rule` is IronCalc's CfRuleInput.
    CfAdd { sheet: u32, range: String, rule: CfRuleInput },
    CfDelete { sheet: u32, index: u32 },

    // Defined names
    Names,
    NameNew { name: String, scope: Option<u32>, formula: String },
    NameUpdate { name: String, scope: Option<u32>, new_name: String, new_scope: Option<u32>, formula: String },
    NameDelete { name: String, scope: Option<u32> },

    // Hyperlinks
    Link { sheet: u32, row: i32, column: i32 },
    SetLink { sheet: u32, row: i32, column: i32, link: Link, label: Option<String> },
    DeleteLink { sheet: u32, row: i32, column: i32 },

    // Locale and time zone
    Settings,
    SetLocale { locale: String },
    SetTimezone { timezone: String },

    // Formulas
    Functions,
    /// `cursor` and the reply's `replace_from` count characters (not bytes) into `formula`.
    Complete { sheet: u32, row: i32, column: i32, formula: String, cursor: usize },

    // Data
    /// The block of data around a cell, and whether its first row looks like a header.
    Region { sheet: u32, row: i32, column: i32 },
    Sort { area: Area, keys: Vec<SortKey>, #[serde(default)] header: bool },
    /// A sheet as CSV or TSV text, cells as displayed.
    ExportDelimited { sheet: u32, delimiter: String, #[serde(default = "default_line_end")] line_end: String },

    // Filters and tables. A cell names the filter or table it is in.
    /// Turns filter buttons on or off: a table's, or a filter on the data around the cell.
    FilterToggle { sheet: u32, row: i32, column: i32 },
    /// A column's values and current filter, for its filter menu.
    FilterValues { sheet: u32, row: i32, column: i32 },
    /// Filters a column (`criteria` null clears it) and hides the rows that don't match.
    FilterSet { sheet: u32, row: i32, column: i32, criteria: Option<tables::Criteria> },
    FilterClear { sheet: u32, row: i32, column: i32 },
    FilterReapply { sheet: u32, row: i32, column: i32 },
    FilterSort { sheet: u32, row: i32, column: i32, ascending: bool },
    /// Makes a table of `area` (a single cell: the data around it). Returns its name.
    TableCreate { area: Area, #[serde(default = "default_true")] header: bool, style: Option<String> },
    TableUpdate { name: String, changes: tables::TableChanges },
    TableResize { name: String, area: Area },
    /// Back to plain cells, keeping the look as formatting.
    TableConvert { name: String },
    TableAt { sheet: u32, row: i32, column: i32 },

    // Data validation (validation.rs)
    /// Sets the rule of an area, replacing any there.
    ValidationSet { area: Area, rule: crate::validation::Rule },
    ValidationClear { area: Area },
    /// The rule of a cell, with a list's values; null without one.
    ValidationAt { sheet: u32, row: i32, column: i32 },
    /// Whether input would be accepted: {"ok": true} or the alert to show.
    ValidationCheck { sheet: u32, row: i32, column: i32, input: String },
    /// Cells whose values their rule doesn't accept.
    ValidationInvalid { sheet: u32, #[serde(default = "default_invalid_limit")] limit: usize },

    // Charts (charts.rs). Corners are `{"col", "row", "dx", "dy"}`: 0-based cells, EMU offsets.
    /// Charts a block of cells (by columns unless it is much wider than tall). Returns its id.
    ChartCreate { area: Area, kind: crate::charts::Kind, by_columns: Option<bool>, from: crate::charts::Marker, to: crate::charts::Marker },
    ChartUpdate { id: u32, changes: crate::charts::Changes },
    ChartPlace { id: u32, from: crate::charts::Marker, to: crate::charts::Marker },
    ChartDelete { id: u32 },
    ChartDuplicate { id: u32 },
    /// What to draw: categories, and each series' name, values and number format.
    ChartValues { id: u32 },

    // Pivot tables (pivots.rs).
    /// An empty pivot table of a block of data (a single cell: the data around it; in a
    /// table: the table), at `at` = [sheet, row, column] or on a new sheet. Returns `{id, sheet}`.
    PivotCreate { area: Area, #[serde(default)] at: Option<(u32, i32, i32)> },
    PivotUpdate { id: u32, changes: crate::pivots::Changes },
    /// Recomputes one pivot table, or all of them. Returns `{problems: [text]}`.
    PivotRefresh { #[serde(default)] id: Option<u32> },
    PivotDelete { id: u32 },
    /// `{pivot, fields: [{name, items, numeric}], problem, source}`.
    PivotInfo { id: u32 },

    // Find and replace (find.rs)
    /// Matching cells in search order, from `sheet` (and on through the others with
    /// `all_sheets`), or only within `within`.
    Find { sheet: u32, #[serde(flatten)] options: crate::find::Options, within: Option<crate::find::Within>, #[serde(default = "default_find_limit")] limit: usize },
    /// Replaces in the given cells, `[[sheet, row, column], …]`, as one undo step.
    Replace { #[serde(flatten)] options: crate::find::Options, replacement: String, cells: Vec<(u32, i32, i32)> },

    // Drawing
    Layout { sheet: u32 },
    Render { sheet: u32, r0: i32, c0: i32, r1: i32, c1: i32 },
}

fn default_line_end() -> String {
    "\n".into()
}

fn default_true() -> bool {
    true
}

/// The clipboard as `copy` returned it. IronCalc's own type keeps its fields private.
#[derive(Deserialize)]
struct ClipboardIn {
    data: ClipboardData,
    sheet: u32,
    range: (i32, i32, i32, i32),
}

fn default_find_limit() -> usize {
    10_000
}

fn default_invalid_limit() -> usize {
    500
}

pub fn run_json(model: &mut UserModel<'static>, json: &str) -> Result<String, String> {
    let command: Command = serde_json::from_str(json).map_err(|e| format!("bad command: {e}"))?;
    // One command, one undo step, with tables and filters following what it did.
    let effect = effect_of(model, &command);
    let before = tables::State::load(model);
    let names = crate::validation::names(model);
    model.begin_batch();
    let result = run(model, command);
    if result.is_ok() {
        tables::after(model, before, effect, &names);
    }
    model.end_batch();
    let result = result?;
    let reply = json!({ "result": result, "can_undo": model.can_undo(), "can_redo": model.can_redo() });
    serde_json::to_string(&reply).map_err(|e| e.to_string())
}

fn select(model: &mut UserModel, area: &Area) -> Result<(), String> {
    model.set_selected_sheet(area.sheet)?;
    model.set_selected_cell(area.row, area.column)?;
    model.set_selected_range(area.row, area.column, area.row + area.height - 1, area.column + area.width - 1)
}

/// The range the engine has selected, as `[row, column, last_row, last_column]`.
fn selection(model: &UserModel) -> Value {
    let view = model.get_selected_view();
    json!(view.range)
}

fn color_param(s: &str) -> Result<Color, String> {
    if s.is_empty() {
        Ok(Color::None)
    } else {
        Color::from_rgb(s)
    }
}

fn style_info(model: &UserModel, s: &Style) -> Value {
    let alignment = s.alignment.clone().unwrap_or_default();
    json!({
        "bold": s.font.b,
        "italic": s.font.i,
        "underline": s.font.u,
        "strike": s.font.strike,
        "size": s.font.sz,
        "font_color": model.resolve_color(&s.font.color),
        "fill": model.resolve_color(&s.fill.color),
        "num_fmt": s.num_fmt,
        "horizontal": alignment.horizontal,
        "vertical": alignment.vertical,
        "wrap": alignment.wrap_text,
    })
}

/// A short, human-readable name for a conditional formatting rule's kind.
fn rule_kind(rule: &Value) -> String {
    match rule {
        Value::Object(map) => {
            if let Some(Value::String(t)) = map.get("type") {
                return t.clone();
            }
            map.keys().next().cloned().unwrap_or_else(|| "Rule".into())
        }
        Value::String(s) => s.clone(),
        _ => "Rule".into(),
    }
}

/// What a command will do to rows, columns and cells, for tables and filters.
fn effect_of(model: &UserModel, command: &Command) -> Effect {
    use Command::*;
    let write = |sheet: u32, rect: Rect| tables::effect(model, sheet, |s| Effect::Write { sheet: s, rect });
    match command {
        Undo | Redo | ResetHistory => Effect::History,
        InsertRows { sheet, row, count } => tables::effect(model, *sheet, |s| Effect::Rows { sheet: s, at: *row, count: *count }),
        DeleteRows { sheet, row, count } => tables::effect(model, *sheet, |s| Effect::Rows { sheet: s, at: *row, count: -*count }),
        InsertColumns { sheet, column, count } => tables::effect(model, *sheet, |s| Effect::Columns { sheet: s, at: *column, count: *count }),
        DeleteColumns { sheet, column, count } => tables::effect(model, *sheet, |s| Effect::Columns { sheet: s, at: *column, count: -*count }),
        MoveRows { sheet, row, count, delta } => {
            tables::effect(model, *sheet, |s| Effect::MoveRows { sheet: s, at: *row, count: *count, delta: *delta })
        }
        MoveColumns { sheet, column, count, delta } => {
            tables::effect(model, *sheet, |s| Effect::MoveColumns { sheet: s, at: *column, count: *count, delta: *delta })
        }
        SetInput { sheet, row, column, .. } => write(*sheet, Rect { r1: *row, c1: *column, r2: *row, c2: *column }),
        SetInputs { sheet, cells } if !cells.is_empty() => {
            let r1 = cells.iter().map(|c| c.0).min().unwrap_or(1);
            let r2 = cells.iter().map(|c| c.0).max().unwrap_or(1);
            let c1 = cells.iter().map(|c| c.1).min().unwrap_or(1);
            let c2 = cells.iter().map(|c| c.1).max().unwrap_or(1);
            write(*sheet, Rect { r1, c1, r2, c2 })
        }
        Paste { area, clipboard, .. } => {
            // The pasted block's size comes from the clipboard.
            let size = serde_json::from_str::<Value>(clipboard).ok().and_then(|v| {
                let r = v.get("range")?.as_array()?.iter().filter_map(Value::as_i64).collect::<Vec<_>>();
                (r.len() == 4).then(|| ((r[2] - r[0] + 1) as i32, (r[3] - r[1] + 1) as i32))
            });
            let (h, w) = size.unwrap_or((area.height, area.width));
            write(area.sheet, Rect { r1: area.row, c1: area.column, r2: area.row + h.max(area.height) - 1, c2: area.column + w.max(area.width) - 1 })
        }
        PasteText { area, text } => {
            let lines: Vec<&str> = text.trim_end_matches(['\n', '\r']).lines().collect();
            let h = lines.len().max(1) as i32;
            let w = lines.iter().map(|l| l.split('\t').count()).max().unwrap_or(1) as i32;
            write(area.sheet, Rect { r1: area.row, c1: area.column, r2: area.row + h - 1, c2: area.column + w - 1 })
        }
        _ => Effect::None,
    }
}

pub fn run(model: &mut UserModel<'static>, command: Command) -> Result<Value, String> {
    use Command::*;
    Ok(match command {
        History => Value::Null,
        Undo => {
            model.undo()?;
            Value::Null
        }
        Redo => {
            model.redo()?;
            Value::Null
        }
        ResetHistory => {
            let state = tables::State::load(model);
            let bytes = model.to_bytes();
            *model = UserModel::from_bytes(&bytes, LANGUAGE)?;
            state.put(model);
            Value::Null
        }

        SetInput { sheet, row, column, text } => {
            model.set_user_input(sheet, row, column, &text)?;
            Value::Null
        }
        SetInputs { sheet, cells } => {
            model.pause_evaluation();
            let mut outcome = Ok(());
            for (row, column, text) in &cells {
                outcome = model.set_user_input(sheet, *row, *column, text);
                if outcome.is_err() {
                    break;
                }
            }
            model.resume_evaluation();
            model.evaluate();
            outcome?;
            Value::Null
        }
        ArrayFormula { area, formula } => {
            model.set_user_array_formula(area.sheet, area.row, area.column, area.width, area.height, &formula)?;
            Value::Null
        }
        Clear { area, what } => {
            match what.as_str() {
                "contents" => model.range_clear_contents(&area)?,
                "formatting" => model.range_clear_formatting(&area)?,
                "all" => model.range_clear_all(&area)?,
                other => return Err(format!("unknown clear kind '{other}'")),
            }
            Value::Null
        }
        Extent { sheet } => {
            let ws = model.get_model().workbook.worksheet(sheet)?;
            if ws.sheet_data.is_empty() {
                json!({"max_row": 0, "max_column": 0})
            } else {
                let d = ws.dimension();
                json!({"max_row": d.max_row, "max_column": d.max_column})
            }
        }

        Copy { area } => {
            select(model, &area)?;
            let clipboard = model.copy_to_clipboard()?;
            let value = serde_json::to_value(&clipboard).map_err(|e| e.to_string())?;
            let text = value.get("csv").and_then(Value::as_str).unwrap_or_default().to_string();
            json!({"clipboard": value.to_string(), "text": text})
        }
        Paste { area, clipboard, cut } => {
            let clipboard: ClipboardIn = serde_json::from_str(&clipboard).map_err(|e| format!("bad clipboard: {e}"))?;
            select(model, &area)?;
            model.paste_from_clipboard(clipboard.sheet, clipboard.range, &clipboard.data, cut)?;
            selection(model)
        }
        PasteText { area, text } => {
            select(model, &area)?;
            model.paste_csv_string(&area, &text)?;
            selection(model)
        }

        Region { sheet, row, column } => data::region_info(model, sheet, row, column),
        Sort { area, keys, header } => data::sort(model, area, &keys, header)?,
        ExportDelimited { sheet, delimiter, line_end } => {
            let d = delimiter.chars().next().ok_or("empty delimiter")?;
            Value::String(crate::files::export_delimited(model, sheet, d, &line_end)?)
        }

        AutofillRows { area, to_row } => {
            model.auto_fill_rows(&area, to_row)?;
            Value::Null
        }
        AutofillColumns { area, to_column } => {
            model.auto_fill_columns(&area, to_column)?;
            Value::Null
        }

        InsertRows { sheet, row, count } => {
            model.insert_rows(sheet, row, count)?;
            Value::Null
        }
        InsertColumns { sheet, column, count } => {
            model.insert_columns(sheet, column, count)?;
            Value::Null
        }
        DeleteRows { sheet, row, count } => {
            model.delete_rows(sheet, row, count)?;
            Value::Null
        }
        DeleteColumns { sheet, column, count } => {
            model.delete_columns(sheet, column, count)?;
            Value::Null
        }
        MoveRows { sheet, row, count, delta } => {
            model.move_rows_action(sheet, row, count, delta)?;
            Value::Null
        }
        MoveColumns { sheet, column, count, delta } => {
            model.move_columns_action(sheet, column, count, delta)?;
            Value::Null
        }
        RowHeights { sheet, start, end, height } => {
            model.set_rows_height(sheet, start, end, height)?;
            Value::Null
        }
        ColumnWidths { sheet, start, end, width } => {
            model.set_columns_width(sheet, start, end, width)?;
            Value::Null
        }
        HideRows { sheet, start, end, hidden } => {
            model.set_rows_hidden(sheet, start, end, hidden)?;
            Value::Null
        }
        HideColumns { sheet, start, end, hidden } => {
            model.set_columns_hidden(sheet, start, end, hidden)?;
            Value::Null
        }
        Freeze { sheet, rows, columns } => {
            model.set_frozen_rows_count(sheet, rows)?;
            model.set_frozen_columns_count(sheet, columns)?;
            Value::Null
        }
        GridLines { sheet, show } => {
            model.set_show_grid_lines(sheet, show)?;
            Value::Null
        }
        Merge { area, mode } => {
            match mode.as_str() {
                "merge" => model.merge_cells(&area)?,
                "center" => model.merge_cells_center(&area)?,
                "across" => model.merge_cells_across(&area)?,
                "down" => model.merge_cells_down(&area)?,
                other => return Err(format!("unknown merge mode '{other}'")),
            }
            Value::Null
        }
        Unmerge { area } => {
            model.unmerge_cells(&area)?;
            Value::Null
        }

        Sheets => {
            let sheets: Vec<Value> = model
                .get_worksheets_properties()
                .iter()
                .map(|p| json!({"name": p.name, "state": p.state, "id": p.sheet_id, "color": model.resolve_color(&p.color)}))
                .collect();
            json!(sheets)
        }
        NewSheet => {
            model.new_sheet()?;
            json!(model.get_selected_sheet())
        }
        DuplicateSheet { sheet } => {
            model.duplicate_sheet(sheet)?;
            json!(model.get_selected_sheet())
        }
        DeleteSheet { sheet } => {
            model.delete_sheet(sheet)?;
            Value::Null
        }
        RenameSheet { sheet, name } => {
            model.rename_sheet(sheet, &name)?;
            Value::Null
        }
        MoveSheet { sheet, to } => {
            model.move_sheet(sheet, to)?;
            Value::Null
        }
        HideSheet { sheet, hidden } => {
            if hidden {
                model.hide_sheet(sheet)?
            } else {
                model.unhide_sheet(sheet)?
            }
            Value::Null
        }
        SheetColor { sheet, color } => {
            model.set_sheet_color(sheet, &color_param(&color)?)?;
            Value::Null
        }

        Style { area, path, value } => {
            model.update_range_style(&area, &path, &value)?;
            Value::Null
        }
        Border { area, border } => {
            model.set_area_with_border(&area, &border)?;
            Value::Null
        }
        CellStyle { sheet, row, column } => {
            let style = model.get_cell_style(sheet, row, column)?;
            style_info(model, &style)
        }
        NamedStyles => {
            let mut names = model.get_named_style_list();
            for (name, _) in model.get_builtin_named_styles() {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            json!(names)
        }
        ApplyNamedStyle { area, name } => {
            select(model, &area)?;
            model.on_apply_named_style(&name)?;
            Value::Null
        }
        Themes => {
            let names: Vec<String> = builtin_themes().into_iter().map(|t| t.name).collect();
            json!({"themes": names, "current": model.get_theme().name})
        }
        SetTheme { name } => {
            let theme = builtin_themes().into_iter().find(|t| t.name == name).ok_or(format!("no theme named '{name}'"))?;
            model.set_theme(theme);
            Value::Null
        }
        CfList { sheet } => {
            let rules: Vec<Value> = model
                .get_conditional_formatting_list(sheet)?
                .into_iter()
                // Rules that track carried references for saving are not the user's.
                .filter(|view| !crate::preserve::is_marker(&view.cf_rule))
                .map(|view| {
                    let rule = serde_json::to_value(&view.cf_rule).unwrap_or(Value::Null);
                    json!({"index": view.index, "range": view.range, "priority": view.priority, "kind": rule_kind(&rule)})
                })
                .collect();
            json!(rules)
        }
        CfAdd { sheet, range, rule } => {
            model.add_conditional_formatting(sheet, &range, rule)?;
            Value::Null
        }
        CfDelete { sheet, index } => {
            model.delete_conditional_formatting(sheet, index)?;
            Value::Null
        }

        Names => {
            let names: Vec<Value> = model
                .get_defined_name_list()
                .into_iter()
                .map(|(name, scope, formula)| json!({"name": name, "scope": scope, "formula": formula}))
                .collect();
            json!(names)
        }
        NameNew { name, scope, formula } => {
            model.new_defined_name(&name, scope, &formula)?;
            Value::Null
        }
        NameUpdate { name, scope, new_name, new_scope, formula } => {
            model.update_defined_name(&name, scope, &new_name, new_scope, &formula)?;
            Value::Null
        }
        NameDelete { name, scope } => {
            model.delete_defined_name(&name, scope)?;
            Value::Null
        }

        Link { sheet, row, column } => serde_json::to_value(model.get_cell_link(sheet, row, column)?).map_err(|e| e.to_string())?,
        SetLink { sheet, row, column, link, label } => {
            model.set_cell_link(sheet, row, column, link, label.as_deref())?;
            Value::Null
        }
        DeleteLink { sheet, row, column } => {
            model.delete_cell_link(sheet, row, column)?;
            Value::Null
        }

        Settings => {
            let mut locales = get_supported_locales();
            locales.sort();
            json!({
                "locale": model.get_locale(),
                "timezone": model.get_timezone(),
                "language": model.get_language(),
                "locales": locales,
                "timezones": get_all_timezones(),
            })
        }
        SetLocale { locale } => {
            model.set_locale(&locale)?;
            Value::Null
        }
        SetTimezone { timezone } => {
            model.set_timezone(&timezone)?;
            Value::Null
        }

        Functions => {
            let language = get_language(&model.get_language())?;
            let mut names: Vec<&str> = function_names::all(&language.functions);
            names.sort_unstable();
            json!(names)
        }
        Complete { sheet, row, column, formula, cursor } => {
            let context = model.formula_completion(sheet, row, column, &formula, cursor)?;
            let mut value = serde_json::to_value(&context).map_err(|e| e.to_string())?;
            // IronCalc counts from after a leading "="; report offsets into the full text.
            let shift = usize::from(formula.starts_with('='));
            value["replace_from"] = json!(context.replace_from + shift);
            value
        }

        FilterToggle { sheet, row, column } => tables::toggle_filter(model, sheet, row, column)?,
        FilterValues { sheet, row, column } => tables::filter_values(model, sheet, row, column)?,
        FilterSet { sheet, row, column, criteria } => tables::set_filter(model, sheet, row, column, criteria)?,
        FilterClear { sheet, row, column } => tables::clear_filters(model, sheet, row, column)?,
        FilterReapply { sheet, row, column } => tables::reapply(model, sheet, row, column)?,
        FilterSort { sheet, row, column, ascending } => tables::sort_by(model, sheet, row, column, ascending)?,
        TableCreate { area, header, style } => tables::create_table(model, area, header, style)?,
        TableUpdate { name, changes } => tables::update_table(model, &name, changes)?,
        TableResize { name, area } => tables::resize_table(model, &name, area)?,
        TableConvert { name } => tables::convert_table(model, &name)?,
        TableAt { sheet, row, column } => tables::table_at(model, sheet, row, column)?,
        ValidationSet { area, rule } => crate::validation::set(model, area, rule)?,
        ValidationClear { area } => crate::validation::clear(model, area)?,
        ValidationAt { sheet, row, column } => crate::validation::at(model, sheet, row, column)?,
        ValidationCheck { sheet, row, column, input } => crate::validation::check(model, sheet, row, column, &input)?,
        ValidationInvalid { sheet, limit } => crate::validation::invalid(model, sheet, limit)?,

        ChartCreate { area, kind, by_columns, from, to } => crate::charts::create(model, &area, kind, by_columns, from, to)?,
        ChartUpdate { id, changes } => crate::charts::update(model, id, changes)?,
        ChartPlace { id, from, to } => crate::charts::place(model, id, from, to)?,
        ChartDelete { id } => crate::charts::delete(model, id)?,
        ChartDuplicate { id } => crate::charts::duplicate(model, id)?,
        ChartValues { id } => crate::charts::values(model, id)?,
        PivotCreate { area, at } => crate::pivots::create(model, &area, at)?,
        PivotUpdate { id, changes } => crate::pivots::update(model, id, changes)?,
        PivotRefresh { id } => crate::pivots::refresh(model, id)?,
        PivotDelete { id } => crate::pivots::delete(model, id)?,
        PivotInfo { id } => crate::pivots::info(model, id)?,

        Find { sheet, options, within, limit } => crate::find::find(model, sheet, &options, within, limit)?,
        Replace { options, replacement, cells } => crate::find::replace(model, &options, &replacement, &cells)?,

        Layout { sheet } => render::layout(model, sheet)?,
        Render { sheet, r0, c0, r1, c1 } => render::render(model, sheet, r0, c0, r1, c1)?,
    })
}
