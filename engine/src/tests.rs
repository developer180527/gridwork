use super::*;
use serde_json::{json, Value};

struct Book(*mut GWWorkbook);

impl Book {
    fn new() -> Book {
        let wb = unsafe { gw_workbook_new(ptr::null_mut()) };
        assert!(!wb.is_null());
        Book(wb)
    }

    /// Runs a command and returns the whole reply; panics with the engine's message on failure.
    fn reply(&self, command: Value) -> Value {
        let c = CString::new(command.to_string()).unwrap();
        let mut error: *mut c_char = ptr::null_mut();
        let out = unsafe { gw_command(self.0, c.as_ptr(), &mut error) };
        if out.is_null() {
            let message = unsafe { CStr::from_ptr(error).to_string_lossy().into_owned() };
            panic!("{command} failed: {message}");
        }
        let text = unsafe { CStr::from_ptr(out).to_string_lossy().into_owned() };
        unsafe { gw_string_free(out) };
        serde_json::from_str(&text).unwrap()
    }

    fn run(&self, command: Value) -> Value {
        self.reply(command)["result"].clone()
    }

    fn fails(&self, command: Value) -> bool {
        let c = CString::new(command.to_string()).unwrap();
        let mut error: *mut c_char = ptr::null_mut();
        let out = unsafe { gw_command(self.0, c.as_ptr(), &mut error) };
        unsafe { gw_string_free(error) };
        out.is_null()
    }

    fn set(&self, sheet: u32, row: i32, column: i32, text: &str) {
        self.run(json!({"op": "set_input", "sheet": sheet, "row": row, "column": column, "text": text}));
    }

    fn input(&self, sheet: u32, row: i32, column: i32) -> String {
        let s = unsafe { gw_get_input(self.0, sheet, row, column) };
        let out = unsafe { CStr::from_ptr(s).to_string_lossy().into_owned() };
        unsafe { gw_string_free(s) };
        out
    }

    fn number(&self, sheet: u32, row: i32, column: i32) -> f64 {
        let v = unsafe { gw_get_value(self.0, sheet, row, column) };
        unsafe { gw_string_free(v.text) };
        assert!(matches!(v.kind, GWValueKind::Number), "R{row}C{column} is not a number");
        v.number
    }

    fn text(&self, sheet: u32, row: i32, column: i32) -> String {
        let v = unsafe { gw_get_value(self.0, sheet, row, column) };
        let out = if v.text.is_null() { String::new() } else { unsafe { CStr::from_ptr(v.text).to_string_lossy().into_owned() } };
        unsafe { gw_string_free(v.text) };
        out
    }

    /// What a cell shows, formatted.
    fn shown(&self, sheet: u32, row: i32, column: i32) -> String {
        self.rendered(sheet, row, column).0["t"].as_str().unwrap_or_default().to_string()
    }

    /// The rendered cell at (row, column) and its style.
    fn rendered(&self, sheet: u32, row: i32, column: i32) -> (Value, Value) {
        let r = self.run(json!({"op": "render", "sheet": sheet, "r0": row, "c0": column, "r1": row, "c1": column}));
        let cell = r["cells"][0].clone();
        let style = r["styles"][cell["s"].as_u64().unwrap_or(0) as usize].clone();
        (cell, style)
    }
}

impl Drop for Book {
    fn drop(&mut self) {
        unsafe { gw_workbook_free(self.0) };
    }
}

fn area(sheet: u32, row: i32, column: i32, width: i32, height: i32) -> Value {
    json!({"sheet": sheet, "row": row, "column": column, "width": width, "height": height})
}

#[test]
fn formulas_evaluate_and_round_trip_xlsx() {
    let b = Book::new();
    b.run(json!({"op": "set_inputs", "sheet": 0, "cells": [[1, 1, "2"], [2, 1, "3"], [3, 1, "=SUM(A1:A2)*2"], [4, 1, "=1/0"], [5, 1, "hello"]]}));
    assert_eq!(b.number(0, 3, 1), 10.0);
    assert_eq!(b.text(0, 4, 1), "#DIV/0!");
    assert_eq!(b.input(0, 3, 1), "=SUM(A1:A2)*2");
    assert_eq!(b.run(json!({"op": "extent", "sheet": 0})), json!({"max_row": 5, "max_column": 1}));

    let path = std::env::temp_dir().join("gridwork_engine_test.xlsx");
    let p = CString::new(path.to_str().unwrap()).unwrap();
    assert!(unsafe { gw_workbook_save_xlsx(b.0, p.as_ptr(), ptr::null_mut()) });
    let loaded = unsafe { gw_workbook_load_xlsx(p.as_ptr(), ptr::null_mut()) };
    assert!(!loaded.is_null());
    let loaded = Book(loaded);
    assert_eq!(loaded.number(0, 3, 1), 10.0);
}

#[test]
fn undo_redo_and_reset_history() {
    let b = Book::new();
    b.set(0, 1, 1, "5");
    let reply = b.reply(json!({"op": "history"}));
    assert_eq!(reply["can_undo"], true);
    b.run(json!({"op": "undo"}));
    assert_eq!(b.input(0, 1, 1), "");
    let reply = b.reply(json!({"op": "redo"}));
    assert_eq!(b.input(0, 1, 1), "5");
    assert_eq!(reply["can_redo"], false);
    let reply = b.reply(json!({"op": "reset_history"}));
    assert_eq!(reply["can_undo"], false);
    assert_eq!(b.input(0, 1, 1), "5");
}

#[test]
fn copy_paste_and_text_paste() {
    let b = Book::new();
    b.set(0, 1, 1, "4");
    b.set(0, 1, 2, "=A1*2");
    let copied = b.run(json!({"op": "copy", "area": area(0, 1, 1, 2, 1)}));
    assert_eq!(copied["text"], "4\t8");
    b.run(json!({"op": "paste", "area": area(0, 3, 1, 1, 1), "clipboard": copied["clipboard"], "cut": false}));
    // The relative reference moves with the paste.
    assert_eq!(b.input(0, 3, 2), "=A3*2");
    assert_eq!(b.number(0, 3, 2), 8.0);

    let pasted = b.run(json!({"op": "paste_text", "area": area(0, 5, 1, 1, 1), "text": "x\ty\n1\t2"}));
    assert_eq!(pasted, json!([5, 1, 6, 2]));
    assert_eq!(b.text(0, 5, 2), "y");
    assert_eq!(b.number(0, 6, 2), 2.0);
}

#[test]
fn autofill_continues_a_series() {
    let b = Book::new();
    b.set(0, 1, 1, "1");
    b.set(0, 2, 1, "2");
    b.run(json!({"op": "autofill_rows", "area": area(0, 1, 1, 1, 2), "to_row": 5}));
    assert_eq!(b.number(0, 5, 1), 5.0);
    b.set(0, 1, 2, "=A1*10");
    b.run(json!({"op": "autofill_rows", "area": area(0, 1, 2, 1, 1), "to_row": 3}));
    assert_eq!(b.input(0, 3, 2), "=A3*10");
}

#[test]
fn rows_and_columns_insert_delete_move() {
    let b = Book::new();
    b.set(0, 1, 1, "1");
    b.set(0, 2, 1, "2");
    b.set(0, 3, 1, "=SUM(A1:A2)");
    b.run(json!({"op": "insert_rows", "sheet": 0, "row": 2, "count": 1}));
    assert_eq!(b.input(0, 4, 1), "=SUM(A1:A3)");
    b.run(json!({"op": "delete_rows", "sheet": 0, "row": 2, "count": 1}));
    assert_eq!(b.input(0, 3, 1), "=SUM(A1:A2)");
    b.run(json!({"op": "insert_columns", "sheet": 0, "column": 1, "count": 2}));
    assert_eq!(b.input(0, 3, 3), "=SUM(C1:C2)");
    b.run(json!({"op": "delete_columns", "sheet": 0, "column": 1, "count": 2}));
    b.run(json!({"op": "move_rows", "sheet": 0, "row": 1, "count": 1, "delta": 1}));
    assert_eq!(b.number(0, 1, 1), 2.0);
    assert_eq!(b.number(0, 2, 1), 1.0);
}

#[test]
fn sheets_layout_and_sizes() {
    let b = Book::new();
    assert_eq!(b.run(json!({"op": "new_sheet"})), json!(1));
    b.run(json!({"op": "rename_sheet", "sheet": 1, "name": "Forecast"}));
    b.set(1, 1, 1, "7");
    b.set(0, 1, 1, "=Forecast!A1*2");
    assert_eq!(b.number(0, 1, 1), 14.0);
    assert_eq!(b.run(json!({"op": "duplicate_sheet", "sheet": 1})), json!(2));
    b.run(json!({"op": "hide_sheet", "sheet": 2, "hidden": true}));
    b.run(json!({"op": "sheet_color", "sheet": 1, "color": "#3366FF"}));
    let sheets = b.run(json!({"op": "sheets"}));
    assert_eq!(sheets[1]["name"], "Forecast");
    assert_eq!(sheets[1]["color"], "#3366FF");
    assert_eq!(sheets[2]["state"], "hidden");
    b.run(json!({"op": "delete_sheet", "sheet": 2}));
    b.run(json!({"op": "move_sheet", "sheet": 1, "to": 0}));
    assert_eq!(b.run(json!({"op": "sheets"}))[0]["name"], "Forecast");

    b.run(json!({"op": "freeze", "sheet": 0, "rows": 1, "columns": 2}));
    b.run(json!({"op": "column_widths", "sheet": 0, "start": 2, "end": 3, "width": 180.0}));
    b.run(json!({"op": "row_heights", "sheet": 0, "start": 4, "end": 4, "height": 50.0}));
    b.run(json!({"op": "hide_rows", "sheet": 0, "start": 6, "end": 6, "hidden": true}));
    b.run(json!({"op": "merge", "area": area(0, 8, 1, 3, 1), "mode": "center"}));
    let layout = b.run(json!({"op": "layout", "sheet": 0}));
    assert_eq!(layout["frozen_rows"], 1);
    assert_eq!(layout["frozen_columns"], 2);
    let columns = layout["columns"].as_array().unwrap();
    assert!(columns.contains(&json!([2, 2, 180.0, false])) && columns.contains(&json!([3, 3, 180.0, false])), "{columns:?}");
    assert!(layout["rows"].as_array().unwrap().contains(&json!([4, 50.0, false])));
    assert!(layout["rows"].as_array().unwrap().iter().any(|r| r[0] == 6 && r[2] == true));
    assert_eq!(layout["merged"], json!([[8, 1, 3, 1]]));
}

#[test]
fn styles_render() {
    let b = Book::new();
    b.set(0, 1, 1, "1234.5");
    let a = area(0, 1, 1, 1, 1);
    b.run(json!({"op": "style", "area": a, "path": "font.b", "value": "true"}));
    b.run(json!({"op": "style", "area": a, "path": "fill.color", "value": "#FFEE00"}));
    b.run(json!({"op": "style", "area": a, "path": "num_fmt", "value": "$#,##0.00"}));
    b.run(json!({"op": "style", "area": a, "path": "alignment.horizontal", "value": "center"}));
    b.run(json!({"op": "border", "area": a, "border": {"item": {"style": "thin", "color": "#000000"}, "type": "All"}}));
    let (cell, style) = b.rendered(0, 1, 1);
    assert_eq!(cell["t"], "$1,234.50");
    assert_eq!(cell["k"], 1);
    assert_eq!(style["b"], true);
    assert_eq!(style["bg"], "#FFEE00");
    assert_eq!(style["h"], "center");
    assert_eq!(style["bt"]["s"], "thin");
    let info = b.run(json!({"op": "cell_style", "sheet": 0, "row": 1, "column": 1}));
    assert_eq!(info["bold"], true);
    assert_eq!(info["num_fmt"], "$#,##0.00");

    // Number formats can pick a color.
    b.set(0, 2, 1, "-3");
    b.run(json!({"op": "style", "area": area(0, 2, 1, 1, 1), "path": "num_fmt", "value": "0;[Red]-0"}));
    assert_eq!(b.rendered(0, 2, 1).0["tc"], "#FF0000");

    assert!(b.run(json!({"op": "named_styles"})).as_array().unwrap().len() > 3);
    let name = b.run(json!({"op": "named_styles"}))[1].as_str().unwrap().to_string();
    b.run(json!({"op": "apply_named_style", "area": area(0, 3, 1, 1, 1), "name": name}));
    let themes = b.run(json!({"op": "themes"}));
    let other = themes["themes"].as_array().unwrap().last().unwrap().as_str().unwrap().to_string();
    b.run(json!({"op": "set_theme", "name": other}));
    assert_eq!(b.run(json!({"op": "themes"}))["current"], other);
    b.run(json!({"op": "clear", "area": a, "what": "formatting"}));
    assert_eq!(b.rendered(0, 1, 1).1["b"], Value::Null);
}

#[test]
fn conditional_formatting() {
    let b = Book::new();
    b.run(json!({"op": "set_inputs", "sheet": 0, "cells": [[1, 1, "-5"], [2, 1, "3"], [3, 1, "10"]]}));
    let red = json!({"type": "CellIs", "operator": "LessThan", "formula": "0", "formula2": null,
                     "format": {"font": {"color": "#C00000"}}, "stop_if_true": false});
    b.run(json!({"op": "cf_add", "sheet": 0, "range": "A1:A3", "rule": red}));
    assert_eq!(b.rendered(0, 1, 1).1["fc"], "#C00000");
    assert_eq!(b.rendered(0, 2, 1).1["fc"], Value::Null);

    let bar = json!({"type": "DataBar", "min": null, "max": null, "positive_color": "#638EC6",
                     "negative_color": "#FF0000", "is_gradient": false, "show_value": true});
    b.run(json!({"op": "cf_add", "sheet": 0, "range": "A1:A3", "rule": bar}));
    assert!(b.rendered(0, 3, 1).0["bar"]["v"].as_f64().unwrap() > 0.5);
    let rules = b.run(json!({"op": "cf_list", "sheet": 0}));
    assert_eq!(rules.as_array().unwrap().len(), 2);
    let cell_is = rules.as_array().unwrap().iter().find(|r| r["kind"] == "CellIs").expect("CellIs rule listed");
    b.run(json!({"op": "cf_delete", "sheet": 0, "index": cell_is["index"]}));
    assert_eq!(b.run(json!({"op": "cf_list", "sheet": 0})).as_array().unwrap().len(), 1);
}

#[test]
fn names_links_and_arrays() {
    let b = Book::new();
    b.run(json!({"op": "set_inputs", "sheet": 0, "cells": [[1, 1, "2"], [2, 1, "3"]]}));
    b.run(json!({"op": "name_new", "name": "Rate", "scope": null, "formula": "Sheet1!$A$1:$A$2"}));
    b.set(0, 1, 3, "=SUM(Rate)");
    assert_eq!(b.number(0, 1, 3), 5.0);
    assert_eq!(b.run(json!({"op": "names"}))[0]["name"], "Rate");
    b.run(json!({"op": "name_update", "name": "Rate", "scope": null, "new_name": "Rates", "new_scope": null, "formula": "Sheet1!$A$1"}));
    assert_eq!(b.input(0, 1, 3), "=SUM(Rates)");
    b.run(json!({"op": "name_delete", "name": "Rates", "scope": null}));

    let link = json!({"type": "External", "target": "https://ironcalc.com", "tooltip": null});
    b.run(json!({"op": "set_link", "sheet": 0, "row": 4, "column": 1, "link": link, "label": "IronCalc"}));
    assert_eq!(b.run(json!({"op": "link", "sheet": 0, "row": 4, "column": 1}))["target"], "https://ironcalc.com");
    assert_eq!(b.rendered(0, 4, 1).0["l"], true);
    b.run(json!({"op": "delete_link", "sheet": 0, "row": 4, "column": 1}));
    assert_eq!(b.run(json!({"op": "link", "sheet": 0, "row": 4, "column": 1})), Value::Null);

    b.run(json!({"op": "array_formula", "area": area(0, 1, 5, 1, 2), "formula": "=A1:A2*10"}));
    assert_eq!(b.number(0, 2, 5), 30.0);
}

#[test]
fn locale_timezone_and_settings() {
    let b = Book::new();
    let settings = b.run(json!({"op": "settings"}));
    assert_eq!(settings["locale"], "en");
    assert!(settings["locales"].as_array().unwrap().len() > 1);
    assert!(settings["timezones"].as_array().unwrap().iter().any(|t| t == "Europe/Berlin"));
    b.run(json!({"op": "set_timezone", "timezone": "Asia/Kolkata"}));
    let other = settings["locales"].as_array().unwrap().iter().find(|l| *l != "en").unwrap().clone();
    b.run(json!({"op": "set_locale", "locale": other}));
    let now = b.run(json!({"op": "settings"}));
    assert_eq!(now["timezone"], "Asia/Kolkata");
    assert_eq!(now["locale"], other);
    assert!(b.fails(json!({"op": "set_timezone", "timezone": "Mars/Olympus"})));
}

#[test]
fn every_listed_function_is_known_to_the_engine() {
    let b = Book::new();
    let names = b.run(json!({"op": "functions"}));
    let names: Vec<String> = names.as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
    assert!(names.len() >= 490, "only {} functions", names.len());
    assert!(names.contains(&"XLOOKUP".to_string()));
    let cells: Vec<Value> = names.iter().enumerate().map(|(i, n)| json!([i as i32 + 1, 1, format!("={n}()")])).collect();
    b.run(json!({"op": "set_inputs", "sheet": 0, "cells": cells}));
    for (i, n) in names.iter().enumerate() {
        assert_ne!(b.text(0, i as i32 + 1, 1), "#NAME?", "{n} is not a function the engine knows");
    }
    // A misspelled name is unknown, so the check above can fail.
    b.set(0, 1, 2, "=SUMM(1)");
    assert_eq!(b.text(0, 1, 2), "#NAME?");
}

#[test]
fn formula_completion() {
    let b = Book::new();
    let c = b.run(json!({"op": "complete", "sheet": 0, "row": 1, "column": 1, "formula": "=1+VLO", "cursor": 6}));
    assert_eq!(c["replace_from"], 3); // the "V" in "=1+VLO"
    assert!(c["expecting"].to_string().contains("VLO"), "{c}");
}

/// The rule shapes the app's presets send (Gridwork/Model/WorkbookModel.swift, RulePreset).
#[test]
fn app_rule_presets_are_accepted() {
    let b = Book::new();
    b.run(json!({"op": "set_inputs", "sheet": 0, "cells": [[1, 1, "1"], [2, 1, "5"], [3, 1, "9"], [4, 1, "apple"], [5, 1, "5"]]}));
    let highlight = json!({"font": {"color": "#9C0006"}, "fill": {"color": "#FFC7CE"}});
    let rules = vec![
        json!({"type": "CellIs", "operator": "GreaterThan", "formula": "4", "formula2": null, "format": highlight, "stop_if_true": false}),
        json!({"type": "CellIs", "operator": "Equal", "formula": "\"apple\"", "formula2": null, "format": highlight, "stop_if_true": false}),
        json!({"type": "Text", "operator": "Contains", "value": "pp", "format": highlight, "stop_if_true": false}),
        json!({"type": "AboveAverage", "format": highlight, "stop_if_true": false}),
        json!({"type": "Top10", "rank": 10, "percent": false, "format": highlight, "stop_if_true": false}),
        json!({"type": "DuplicateValues", "format": highlight, "stop_if_true": false}),
        json!({"type": "Blanks", "format": {"fill": {"color": "#FFF2CC"}}, "stop_if_true": false}),
        json!({"type": "ColorScale", "thresholds": [{"cfvo": "Min", "color": "#FFFFFF"}, {"cfvo": "Max", "color": "#63BE7B"}]}),
        json!({"type": "ColorScale", "thresholds": [{"cfvo": "Min", "color": "#F8696B"}, {"cfvo": {"Percentile": 50}, "color": "#FFEB84"}, {"cfvo": "Max", "color": "#63BE7B"}]}),
        json!({"type": "IconSet", "show_value": true, "thresholds": [
            {"icon": "ArrowDown", "cfvo": {"Percent": 0}, "color": "#F8696B", "is_strict": false},
            {"icon": "ArrowRight", "cfvo": {"Percent": 33}, "color": "#FFB628", "is_strict": false},
            {"icon": "ArrowUp", "cfvo": {"Percent": 67}, "color": "#63BE7B", "is_strict": false}]}),
    ];
    for rule in rules {
        let other = Book::new();
        other.run(json!({"op": "set_inputs", "sheet": 0, "cells": [[1, 1, "1"], [2, 1, "5"], [3, 1, "9"]]}));
        other.run(json!({"op": "cf_add", "sheet": 0, "range": "A1:A5", "rule": rule}));
    }
    // The icon set draws an arrow on the top value.
    b.run(json!({"op": "cf_add", "sheet": 0, "range": "A1:A3", "rule": {"type": "IconSet", "show_value": true, "thresholds": [
        {"icon": "ArrowDown", "cfvo": {"Percent": 0}, "color": "#F8696B", "is_strict": false},
        {"icon": "ArrowUp", "cfvo": {"Percent": 50}, "color": "#63BE7B", "is_strict": false}]}}));
    assert_eq!(b.rendered(0, 3, 1).0["icon"]["name"], "ArrowUp");
    // A color scale paints a fill.
    b.run(json!({"op": "cf_add", "sheet": 0, "range": "A1:A3", "rule": {"type": "ColorScale", "thresholds": [{"cfvo": "Min", "color": "#FFFFFF"}, {"cfvo": "Max", "color": "#63BE7B"}]}}));
    assert!(b.rendered(0, 3, 1).1["bg"].is_string());
}

#[test]
fn sort_orders_rows_moves_formulas_and_undoes_in_one_step() {
    let b = Book::new();
    // Name | Score | Double, with a header row and a total below a blank row.
    for (r, (name, score)) in [("Name", ""), ("carol", "7"), ("Alice", "9"), ("bob", ""), ("dave", "x"), ("erin", "3")].iter().enumerate() {
        let r = r as i32 + 1;
        b.set(0, r, 1, name);
        if !score.is_empty() {
            b.set(0, r, 2, score);
        }
        if r > 1 {
            b.set(0, r, 3, &format!("=B{r}*2"));
        }
    }
    b.set(0, 1, 3, "Double");
    b.set(0, 8, 2, "=SUM(B2:B6)");

    let region = b.run(json!({"op": "region", "sheet": 0, "row": 3, "column": 2}));
    assert_eq!(region["region"], area(0, 1, 1, 3, 6));
    assert_eq!(region["header"], json!(true));

    // Ascending by Score: numbers, then text, then blanks last.
    let sorted = b.run(json!({"op": "sort", "area": area(0, 1, 1, 3, 6), "keys": [{"column": 2}], "header": true}));
    assert_eq!(sorted, json!([2, 1, 6, 3]));
    let names: Vec<String> = (2..=6).map(|r| b.input(0, r, 1)).collect();
    assert_eq!(names, ["erin", "carol", "Alice", "dave", "bob"]);
    assert_eq!(b.input(0, 1, 1), "Name", "the header stays");
    // Each formula moved with its row and still points at its own row.
    for r in 2..=6 {
        assert_eq!(b.input(0, r, 3), format!("=B{r}*2"));
    }
    assert_eq!(b.number(0, 2, 3), 6.0);
    assert_eq!(b.number(0, 8, 2), 19.0, "formulas outside the range keep working");

    // Descending by Name, case-insensitive.
    b.run(json!({"op": "sort", "area": area(0, 1, 1, 3, 6), "keys": [{"column": 1, "ascending": false}], "header": true}));
    let names: Vec<String> = (2..=6).map(|r| b.input(0, r, 1)).collect();
    assert_eq!(names, ["erin", "dave", "carol", "bob", "Alice"]);

    // One undo per sort.
    b.run(json!({"op": "undo"}));
    let names: Vec<String> = (2..=6).map(|r| b.input(0, r, 1)).collect();
    assert_eq!(names, ["erin", "carol", "Alice", "dave", "bob"]);
    b.run(json!({"op": "undo"}));
    let names: Vec<String> = (2..=6).map(|r| b.input(0, r, 1)).collect();
    assert_eq!(names, ["carol", "Alice", "bob", "dave", "erin"]);
}

#[test]
fn sort_with_two_keys_and_refusals() {
    let b = Book::new();
    for (r, (team, pts)) in [("b", "1"), ("a", "5"), ("b", "9"), ("a", "2")].iter().enumerate() {
        b.set(0, r as i32 + 1, 1, team);
        b.set(0, r as i32 + 1, 2, pts);
    }
    b.run(json!({"op": "sort", "area": area(0, 1, 1, 2, 4), "keys": [{"column": 1}, {"column": 2, "ascending": false}]}));
    let rows: Vec<(String, String)> = (1..=4).map(|r| (b.input(0, r, 1), b.input(0, r, 2))).collect();
    assert_eq!(rows, [("a".into(), "5".into()), ("a".into(), "2".into()), ("b".into(), "9".into()), ("b".into(), "1".into())]);

    assert!(b.fails(json!({"op": "sort", "area": area(0, 1, 1, 2, 4), "keys": [{"column": 5}]})), "key outside the range");
    b.run(json!({"op": "merge", "area": area(0, 2, 3, 2, 1), "mode": "merge"}));
    assert!(b.fails(json!({"op": "sort", "area": area(0, 1, 1, 4, 4), "keys": [{"column": 1}]})), "merged cells");
}

fn budget_book() -> Book {
    let b = Book::new();
    let grid = [["Month", "Sales", "Costs"], ["Jan", "10", "4"], ["Feb", "12", "5"], ["Mar", "", "6"]];
    for (r, row) in grid.iter().enumerate() {
        for (c, v) in row.iter().enumerate() {
            if !v.is_empty() {
                b.set(0, r as i32 + 1, c as i32 + 1, v);
            }
        }
    }
    b
}

fn corner(col: i32, row: i32) -> Value {
    json!({"col": col, "row": row, "dx": 0, "dy": 0})
}

fn charts(b: &Book, sheet: u32) -> Value {
    b.run(json!({"op": "layout", "sheet": sheet}))["charts"].clone()
}

#[test]
fn charts_read_names_categories_and_values() {
    let b = budget_book();
    let id = b.run(json!({"op": "chart_create", "area": area(0, 1, 1, 3, 4), "kind": "column", "from": corner(4, 0), "to": corner(10, 15)}));
    let c = &charts(&b, 0)[0];
    assert_eq!(c["id"], id);
    assert_eq!(c["series"][0]["name_ref"], "Sheet1!$B$1");
    assert_eq!(c["series"][0]["categories"], "Sheet1!$A$2:$A$4");
    assert_eq!(c["series"][1]["values"], "Sheet1!$C$2:$C$4");
    assert_eq!(c["range"], "Sheet1!$A$1:$C$4");
    let v = b.run(json!({"op": "chart_values", "id": id}));
    assert_eq!(v["categories"], json!(["Jan", "Feb", "Mar"]));
    assert_eq!(v["series"][0]["name"], "Sales");
    assert_eq!(v["series"][0]["values"], json!([10.0, 12.0, null]));
    assert_eq!(v["series"][1]["values"], json!([4.0, 5.0, 6.0]));
    // Values are live.
    b.set(0, 4, 2, "=B3+1");
    assert_eq!(b.run(json!({"op": "chart_values", "id": id}))["series"][0]["values"][2], 13.0);

    // By rows: each month is a series, the header row gives categories.
    b.run(json!({"op": "chart_update", "id": id, "changes": {"by_columns": false}}));
    let v = b.run(json!({"op": "chart_values", "id": id}));
    assert_eq!(v["categories"], json!(["Sales", "Costs"]));
    assert_eq!(v["series"].as_array().unwrap().len(), 3);
    assert_eq!(v["series"][0]["name"], "Jan");

    // Bare numbers: numbered categories and series; one series is the title.
    let id2 = b.run(json!({"op": "chart_create", "area": area(0, 2, 3, 1, 3), "kind": "line", "from": corner(4, 20), "to": corner(9, 30)}));
    let v = b.run(json!({"op": "chart_values", "id": id2}));
    assert_eq!(v["categories"], json!(["1", "2", "3"]));
    assert_eq!(v["series"][0]["name"], "Series 1");
    assert_eq!(charts(&b, 0)[1]["title"], "Series 1");
}

#[test]
fn charts_follow_rows_columns_and_sheets() {
    let b = budget_book();
    let id = b.run(json!({"op": "chart_create", "area": area(0, 1, 1, 3, 4), "kind": "column", "from": corner(4, 2), "to": corner(10, 15)}));
    b.run(json!({"op": "insert_rows", "sheet": 0, "row": 1, "count": 2}));
    let c = &charts(&b, 0)[0];
    assert_eq!(c["series"][0]["values"], "Sheet1!$B$4:$B$6");
    assert_eq!((c["from"]["row"].clone(), c["to"]["row"].clone()), (json!(4), json!(17)));
    // A column inside the data grows it; the chart, right of it, moves.
    b.run(json!({"op": "insert_columns", "sheet": 0, "column": 2, "count": 1}));
    let c = &charts(&b, 0)[0];
    assert_eq!(c["series"][0]["categories"], "Sheet1!$A$4:$A$6");
    assert_eq!(c["series"][0]["values"], "Sheet1!$C$4:$C$6");
    assert_eq!(c["from"]["col"], 5);
    assert_eq!(b.run(json!({"op": "chart_values", "id": id}))["series"][1]["values"], json!([4.0, 5.0, 6.0]));
    // One undo step each.
    b.run(json!({"op": "undo"}));
    b.run(json!({"op": "undo"}));
    assert_eq!(charts(&b, 0)[0]["series"][0]["values"], "Sheet1!$B$2:$B$4");
    b.run(json!({"op": "rename_sheet", "sheet": 0, "name": "Q1 data"}));
    assert_eq!(charts(&b, 0)[0]["series"][0]["values"], "'Q1 data'!$B$2:$B$4");
    assert_eq!(b.run(json!({"op": "chart_values", "id": id}))["series"][0]["values"], json!([10.0, 12.0, null]));

    // Edits, moves, copies and deletes are undoable.
    b.run(json!({"op": "chart_update", "id": id, "changes": {"kind": "bar", "grouping": "stacked", "title": "Spend", "colors": ["#FF0000"]}}));
    let c = &charts(&b, 0)[0];
    assert_eq!((c["kind"].clone(), c["grouping"].clone(), c["title"].clone()), (json!("bar"), json!("stacked"), json!("Spend")));
    assert_eq!(c["series"][0]["color"], "#FF0000");
    b.run(json!({"op": "chart_place", "id": id, "from": corner(1, 20), "to": corner(5, 30)}));
    assert_eq!(charts(&b, 0)[0]["from"]["row"], 20);
    let copy = b.run(json!({"op": "chart_duplicate", "id": id}));
    assert_ne!(copy, id);
    assert_eq!(charts(&b, 0).as_array().unwrap().len(), 2);
    b.run(json!({"op": "chart_delete", "id": id}));
    assert_eq!(charts(&b, 0).as_array().unwrap().len(), 1);
    b.run(json!({"op": "undo"}));
    assert_eq!(charts(&b, 0).as_array().unwrap().len(), 2);

    // Charts go with their sheet.
    b.run(json!({"op": "new_sheet"}));
    b.run(json!({"op": "delete_sheet", "sheet": 0}));
    assert_eq!(charts(&b, 0), json!([]));
}

#[test]
fn chart_ranges_can_be_changed_and_refused() {
    let b = budget_book();
    let id = b.run(json!({"op": "chart_create", "area": area(0, 1, 1, 3, 4), "kind": "pie", "from": corner(4, 2), "to": corner(10, 15)}));
    b.run(json!({"op": "chart_update", "id": id, "changes": {"range": "A1:B4"}}));
    let c = &charts(&b, 0)[0];
    assert_eq!(c["series"].as_array().unwrap().len(), 1);
    assert_eq!(c["range"], "Sheet1!$A$1:$B$4");
    assert!(b.fails(json!({"op": "chart_update", "id": id, "changes": {"range": "nonsense"}})));
    assert!(b.fails(json!({"op": "chart_values", "id": 99})));
    // A scatter chart takes its first column as X values.
    b.set(0, 6, 1, "1.5");
    b.set(0, 7, 1, "2.5");
    b.set(0, 6, 2, "3");
    b.set(0, 7, 2, "4");
    let s = b.run(json!({"op": "chart_create", "area": area(0, 6, 1, 2, 2), "kind": "scatter", "from": corner(4, 2), "to": corner(10, 15)}));
    let v = b.run(json!({"op": "chart_values", "id": s}));
    assert_eq!(v["series"][0]["xs"], json!([1.5, 2.5]));
    assert_eq!(v["series"][0]["values"], json!([3.0, 4.0]));
}

fn scan(path: &std::path::Path) -> Value {
    let p = CString::new(path.to_str().unwrap()).unwrap();
    let mut error: *mut c_char = ptr::null_mut();
    let out = unsafe { gw_xlsx_scan(p.as_ptr(), &mut error) };
    assert!(!out.is_null(), "scan failed");
    let text = unsafe { CStr::from_ptr(out).to_string_lossy().into_owned() };
    unsafe { gw_string_free(out) };
    serde_json::from_str(&text).unwrap()
}

/// Copies an .xlsx, adding parts and patching sheet1.xml, as Excel would for richer workbooks.
fn with_extras(src: &std::path::Path, dst: &std::path::Path, extra_parts: &[&str], sheet_insert: &str) {
    use std::io::{Read, Write};
    let mut archive = zip::ZipArchive::new(std::fs::File::open(src).unwrap()).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create(dst).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "xl/worksheets/sheet1.xml" && !sheet_insert.is_empty() {
            let xml = String::from_utf8(data).unwrap().replace("</worksheet>", &format!("{sheet_insert}</worksheet>"));
            data = xml.into_bytes();
        }
        out.start_file(name, options).unwrap();
        out.write_all(&data).unwrap();
    }
    for part in extra_parts {
        out.start_file(*part, options).unwrap();
        out.write_all(b"<x/>").unwrap();
    }
    out.finish().unwrap();
}

#[test]
fn xlsx_scan_finds_what_saving_would_lose() {
    let b = Book::new();
    b.set(0, 1, 1, "plain");
    b.run(json!({"op": "freeze", "sheet": 0, "rows": 1, "columns": 0}));
    b.run(json!({"op": "merge", "area": area(0, 3, 1, 2, 1), "mode": "merge"}));
    let dir = std::env::temp_dir();
    let plain = dir.join("gridwork_scan_plain.xlsx");
    let p = CString::new(plain.to_str().unwrap()).unwrap();
    assert!(unsafe { gw_workbook_save_xlsx(b.0, p.as_ptr(), ptr::null_mut()) });
    assert_eq!(scan(&plain)["unsupported"], json!([]), "what IronCalc writes, it can save");

    let rich = dir.join("gridwork_scan_rich.xlsx");
    with_extras(&plain, &rich, &["xl/pivotTables/pivotTable1.xml", "xl/media/image1.png", "xl/vbaProject.bin", "xl/externalLinks/externalLink1.xml"],
                "<autoFilter ref=\"A1:B4\"/><dataValidations count=\"1\"/><scenarios/>");
    // Images, macros, filters and validation are carried over when saving.
    assert_eq!(scan(&rich)["unsupported"], json!(["Links to other workbooks", "Pivot tables", "Scenarios"]));

    let mut error: *mut c_char = ptr::null_mut();
    let bogus = dir.join("gridwork_scan_bogus.xlsx");
    std::fs::write(&bogus, b"not a zip").unwrap();
    let p = CString::new(bogus.to_str().unwrap()).unwrap();
    assert!(unsafe { gw_xlsx_scan(p.as_ptr(), &mut error) }.is_null());
    unsafe { gw_string_free(error) };
}

#[test]
fn export_delimited_quotes_and_formats() {
    let b = Book::new();
    b.set(0, 1, 1, "Name");
    b.set(0, 1, 2, "Note");
    b.set(0, 2, 1, "Smith, Jo");
    b.set(0, 2, 2, "said \"hi\"");
    b.set(0, 3, 1, "=2+3");
    b.set(0, 3, 3, "$1,250");
    let csv = b.run(json!({"op": "export_delimited", "sheet": 0, "delimiter": ","}));
    assert_eq!(csv, json!("Name,Note,\n\"Smith, Jo\",\"said \"\"hi\"\"\",\n5,,\"$1,250\"\n"));
    let tsv = b.run(json!({"op": "export_delimited", "sheet": 0, "delimiter": "\t", "line_end": "\r\n"}));
    assert!(tsv.as_str().unwrap().starts_with("Name\tNote\t\r\nSmith, Jo\t"));
    let empty = Book::new();
    assert_eq!(empty.run(json!({"op": "export_delimited", "sheet": 0, "delimiter": ","})), json!(""));
}

// MARK: Lossless saving

fn corpus(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus").join(name)
}

fn open_corpus(name: &str) -> Book {
    let p = CString::new(corpus(name).to_str().unwrap()).unwrap();
    let mut error: *mut c_char = ptr::null_mut();
    let wb = unsafe { gw_workbook_load_xlsx(p.as_ptr(), &mut error) };
    assert!(!wb.is_null(), "load failed: {}", unsafe { CStr::from_ptr(error).to_string_lossy() });
    Book(wb)
}

/// Saves and returns the package, after checking it is a sound one: every XML part
/// parses, every relationship target exists, every part has a content type, and no
/// marker rule leaked out.
fn save_parts(b: &Book, tag: &str) -> crate::xmlparts::Parts {
    use crate::xmlparts::*;
    let path = std::env::temp_dir().join(format!("gridwork_preserve_{tag}.xlsx"));
    let p = CString::new(path.to_str().unwrap()).unwrap();
    let mut error: *mut c_char = ptr::null_mut();
    assert!(unsafe { gw_workbook_save_xlsx(b.0, p.as_ptr(), &mut error) }, "save failed: {}", unsafe {
        CStr::from_ptr(error).to_string_lossy()
    });
    let parts = read_zip(&std::fs::read(&path).unwrap()).unwrap();
    let types = ContentTypes::parse(&text(&parts, "[Content_Types].xml").unwrap());
    for (name, bytes) in &parts {
        let s = String::from_utf8_lossy(bytes);
        if name.ends_with(".xml") || name.ends_with(".rels") {
            parse_doc(&s).unwrap_or_else(|e| panic!("{name} is not well-formed: {e}"));
            assert!(!s.contains("gw:") || name.ends_with(".rels"), "{name} has a marker");
        }
        if name.ends_with(".rels") {
            let owner = name.replace("_rels/", "").trim_end_matches(".rels").to_string();
            for r in parse_rels(&s).iter().filter(|r| !r.external) {
                let target = resolve(&owner, &r.target);
                assert!(parts.contains_key(&target), "{name}: {} → missing {target}", r.id);
            }
        } else if name != "[Content_Types].xml" {
            let ext = name.rsplit('.').next().unwrap();
            assert!(types.override_for(name).is_some() || types.has_default(ext), "{name} has no content type");
        }
    }
    // It must also load again.
    let again = unsafe { gw_workbook_load_xlsx(p.as_ptr(), ptr::null_mut()) };
    assert!(!again.is_null(), "saved file does not load");
    unsafe { gw_workbook_free(again) };
    parts
}

fn part(parts: &crate::xmlparts::Parts, name: &str) -> String {
    crate::xmlparts::text(parts, name).unwrap_or_else(|| panic!("missing {name}"))
}

#[test]
fn saving_keeps_what_ironcalc_does_not_model() {
    let b = open_corpus("features.xlsx");
    b.set(0, 2, 3, "125");
    let parts = save_parts(&b, "keep");
    let sheet = part(&parts, "xl/worksheets/sheet1.xml");
    for expected in [
        "<tabColor", "<dataValidations count=\"2\"", "sqref=\"E2:E11\"", "<formula1>Lists!$A$1:$A$3</formula1>",
        "sqref=\"C2:C11 G5\"", "<sheetProtection", "<pageMargins", "<pageSetup", "<headerFooter", "<drawing ",
        "<legacyDrawing ", "<tableParts", "<xm:sqref>F2:F11</xm:sqref>", "<xm:f>Lists!$A$1:$A$3</xm:f>",
        "xr:uid=\"{11111111-2222-3333-4444-555555555555}\"", "mc:Ignorable=\"x14ac xr\"",
        "outlineLevel=\"1\"", "<hyperlink ", "<mergeCell ref=\"A17:B17\"",
    ] {
        assert!(sheet.contains(expected), "sheet1 lost {expected}");
    }
    // IronCalc wrote the edit.
    assert!(sheet.contains("<v>125</v>"));
    // Parts carried over.
    for name in ["xl/tables/table1.xml", "xl/comments/comment1.xml", "xl/drawings/drawing1.xml", "xl/charts/chart1.xml", "docProps/custom.xml"] {
        assert!(parts.contains_key(name), "lost {name}");
    }
    assert!(part(&parts, "docProps/core.xml").contains("Corpus Author"));
    assert!(part(&parts, "xl/worksheets/sheet3.xml").contains("<autoFilter ref=\"A1:C20\""));
    assert!(part(&parts, "xl/tables/table1.xml").contains("ref=\"A1:D11\""));
    // Elements are in schema order.
    let order = ["<sheetPr", "<dimension", "<sheetViews", "<sheetFormatPr", "<cols", "<sheetData", "<sheetProtection", "<mergeCells", "<dataValidations", "<hyperlinks", "<pageMargins", "<pageSetup", "<headerFooter", "<drawing ", "<legacyDrawing ", "<tableParts", "<extLst"];
    let at: Vec<usize> = order.iter().map(|t| sheet.find(t).unwrap_or_else(|| panic!("no {t}"))).collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "out of order: {order:?} at {at:?}");
}

#[test]
fn carried_references_follow_edits() {
    let b = open_corpus("features.xlsx");
    // Two rows above the data, one column at the far left, and rename the list sheet.
    b.run(json!({"op": "insert_rows", "sheet": 0, "row": 1, "count": 2}));
    b.run(json!({"op": "insert_columns", "sheet": 0, "column": 1, "count": 1}));
    b.run(json!({"op": "rename_sheet", "sheet": 1, "name": "Choices"}));
    b.run(json!({"op": "insert_rows", "sheet": 1, "row": 1, "count": 1}));
    let parts = save_parts(&b, "follow");
    let sheet = part(&parts, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("sqref=\"F4:F13\""), "list validation did not move");
    assert!(sheet.contains("sqref=\"D4:D13 H7\""), "number validation did not move");
    assert!(sheet.contains("<formula1>Choices!$A$2:$A$4</formula1>"), "list source did not follow");
    assert!(sheet.contains("<xm:sqref>G4:G13</xm:sqref>"));
    assert!(sheet.contains("<xm:f>Choices!$A$2:$A$4</xm:f>"));
    assert!(sheet.contains("<row r=\"15\""), "outline rows did not move");
    assert!(sheet.contains("<col min=\"7\" max=\"8\""), "outline columns did not move: {}", &sheet[sheet.find("<cols").unwrap()..sheet.find("</cols>").unwrap()]);
    let table = part(&parts, "xl/tables/table1.xml");
    assert!(table.contains("ref=\"B3:E13\""), "table: {table}");
    let comments = part(&parts, "xl/comments/comment1.xml");
    assert!(comments.contains("ref=\"C5\"") && comments.contains("ref=\"E9\""), "comments: {comments}");
    let vml = part(&parts, "xl/drawings/commentsDrawing1.vml");
    assert!(vml.contains(":Row>4</") && vml.contains(":Column>2</"), "vml did not move");
    let chart = part(&parts, "xl/charts/chart1.xml");
    assert!(chart.contains("'Data'!$D$4:$D$13") || chart.contains("Data!$D$4:$D$13"), "chart series did not move");
    let workbook = part(&parts, "xl/workbook.xml");
    assert!(workbook.contains("Data!$B$3:$E$13"), "print area did not move: {workbook}");
    let drawing = part(&parts, "xl/drawings/drawing1.xml");
    assert!(drawing.contains("col>8</") && drawing.contains("row>3</"), "chart anchor did not move");
}

#[test]
fn deleting_cells_drops_what_belongs_to_them() {
    let b = open_corpus("features.xlsx");
    // Row 3 holds the comment on B3; column G holds the single-cell validation G5.
    b.run(json!({"op": "delete_rows", "sheet": 0, "row": 3, "count": 1}));
    b.run(json!({"op": "delete_columns", "sheet": 0, "column": 7, "count": 1}));
    let parts = save_parts(&b, "drop");
    let comments = part(&parts, "xl/comments/comment1.xml");
    assert_eq!(comments.matches("<comment ").count(), 1, "comments: {comments}");
    assert!(comments.contains("ref=\"D6\""));
    let vml = part(&parts, "xl/drawings/commentsDrawing1.vml");
    assert_eq!(vml.matches("ObjectType=\"Note\"").count(), 1);
    let sheet = part(&parts, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("sqref=\"C2:C10\""), "validation should shrink and lose G5");
    // The table loses a row from the middle.
    assert!(part(&parts, "xl/tables/table1.xml").contains("ref=\"A1:D10\""));
}

#[test]
fn undo_puts_carried_references_back() {
    let b = open_corpus("features.xlsx");
    b.run(json!({"op": "insert_rows", "sheet": 0, "row": 1, "count": 3}));
    b.run(json!({"op": "undo"}));
    let parts = save_parts(&b, "undo");
    assert!(part(&parts, "xl/worksheets/sheet1.xml").contains("sqref=\"E2:E11\""));
    assert!(part(&parts, "xl/tables/table1.xml").contains("ref=\"A1:D11\""));
}

#[test]
fn table_columns_follow_header_cells() {
    let b = open_corpus("features.xlsx");
    b.set(0, 1, 3, "Quantity");
    b.run(json!({"op": "insert_columns", "sheet": 0, "column": 3, "count": 1}));
    b.set(0, 1, 3, "Size");
    let parts = save_parts(&b, "columns");
    let table = part(&parts, "xl/tables/table1.xml");
    assert!(table.contains("ref=\"A1:E11\""), "{table}");
    assert!(table.contains("<tableColumns count=\"5\""), "{table}");
    assert!(table.contains("name=\"Size\"") && table.contains("name=\"Quantity\""), "{table}");
    assert!(!table.contains("name=\"Units\""));
}

#[test]
fn markers_stay_out_of_the_rule_list() {
    let b = open_corpus("features.xlsx");
    assert_eq!(b.run(json!({"op": "cf_list", "sheet": 0})), json!([]));
    assert!(unsafe { gw_workbook_save_problem(b.0) }.is_null());
}

#[test]
fn pasting_a1_elsewhere_does_not_confuse_tracking() {
    let b = open_corpus("features.xlsx");
    let copied = b.run(json!({"op": "copy", "area": area(0, 1, 1, 2, 2)}));
    b.run(json!({"op": "paste", "area": area(0, 30, 10, 2, 2), "clipboard": copied["clipboard"], "cut": false}));
    b.run(json!({"op": "insert_rows", "sheet": 0, "row": 1, "count": 1}));
    let parts = save_parts(&b, "paste");
    assert!(part(&parts, "xl/worksheets/sheet1.xml").contains("sqref=\"E3:E12\""));
    assert!(part(&parts, "xl/tables/table1.xml").contains("ref=\"A2:D12\""));
    assert_eq!(b.run(json!({"op": "cf_list", "sheet": 0})), json!([]));
}

// MARK: Filters and tables

/// Name | Region | Units, six rows.
fn sales() -> Book {
    let b = Book::new();
    let rows = [
        ["Name", "Region", "Units"], ["Ann", "North", "120"], ["Bo", "South", "80"], ["Cy", "North", "45"],
        ["Di", "East", "200"], ["Ed", "South", "150"], ["Flo", "North", ""],
    ];
    let cells: Vec<Value> = rows
        .iter()
        .enumerate()
        .flat_map(|(r, row)| row.iter().enumerate().map(move |(c, t)| json!([r as i32 + 1, c as i32 + 1, t])))
        .collect();
    b.run(json!({"op": "set_inputs", "sheet": 0, "cells": cells}));
    b.run(json!({"op": "reset_history"}));
    b
}

fn hidden_rows(b: &Book) -> Vec<i64> {
    let layout = b.run(json!({"op": "layout", "sheet": 0}));
    layout["rows"].as_array().unwrap().iter().filter(|r| r[2] == json!(true)).map(|r| r[0].as_i64().unwrap()).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
}

#[test]
fn filters_hide_rows_and_undo_in_one_step() {
    let b = sales();
    assert_eq!(b.run(json!({"op": "filter_toggle", "sheet": 0, "row": 3, "column": 2})), json!(true));
    let filters = &b.run(json!({"op": "layout", "sheet": 0}))["data"]["filters"];
    assert_eq!(filters[0]["row"], 1);
    assert_eq!((filters[0]["c1"].clone(), filters[0]["c2"].clone()), (json!(1), json!(3)));

    b.run(json!({"op": "filter_set", "sheet": 0, "row": 1, "column": 2, "criteria": {"kind": "values", "values": ["north"]}}));
    assert_eq!(hidden_rows(&b), vec![3, 5, 6]);
    assert_eq!(b.run(json!({"op": "layout", "sheet": 0}))["data"]["filters"][0]["active"], json!([2]));

    // A second column narrows it; its menu only lists what the first one kept.
    let menu = b.run(json!({"op": "filter_values", "sheet": 0, "row": 1, "column": 3}));
    assert_eq!(menu["values"].as_array().unwrap().len(), 2, "{menu}");
    assert_eq!(menu["blanks"], 1);
    assert_eq!(menu["numbers"], true);
    b.run(json!({"op": "filter_set", "sheet": 0, "row": 1, "column": 3,
                 "criteria": {"kind": "condition", "first": {"op": "greater", "value": "100"}}}));
    assert_eq!(hidden_rows(&b), vec![3, 4, 5, 6, 7]);

    // Undo takes back the whole second filter at once, then the first.
    b.run(json!({"op": "undo"}));
    assert_eq!(hidden_rows(&b), vec![3, 5, 6]);
    b.run(json!({"op": "undo"}));
    assert_eq!(hidden_rows(&b), Vec::<i64>::new());
    assert_eq!(b.run(json!({"op": "layout", "sheet": 0}))["data"]["filters"][0]["active"], json!([]));
    b.run(json!({"op": "redo"}));
    assert_eq!(hidden_rows(&b), vec![3, 5, 6]);

    // Turning the filter off shows everything.
    assert_eq!(b.run(json!({"op": "filter_toggle", "sheet": 0, "row": 2, "column": 1})), json!(false));
    assert_eq!(hidden_rows(&b), Vec::<i64>::new());
}

#[test]
fn filter_sort_and_text_conditions() {
    let b = sales();
    b.run(json!({"op": "filter_toggle", "sheet": 0, "row": 1, "column": 1}));
    b.run(json!({"op": "filter_sort", "sheet": 0, "row": 1, "column": 3, "ascending": false}));
    assert_eq!(b.input(0, 2, 1), "Di");
    assert_eq!(b.input(0, 7, 1), "Flo", "blanks sort last");
    b.run(json!({"op": "filter_set", "sheet": 0, "row": 1, "column": 1,
                 "criteria": {"kind": "condition", "first": {"op": "begins", "value": "d"},
                              "second": {"op": "equal", "value": "e*"}, "and": false}}));
    let visible: Vec<String> = (2..=7).filter(|r| !hidden_rows(&b).contains(&(*r as i64))).map(|r| b.input(0, r, 1)).collect();
    assert_eq!(visible, vec!["Di", "Ed"]);
}

#[test]
fn tables_name_columns_grow_and_follow_edits() {
    let b = sales();
    let name = b.run(json!({"op": "table_create", "area": area(0, 2, 2, 1, 1)}));
    assert_eq!(name, json!("Table1"));
    let info = b.run(json!({"op": "table_at", "sheet": 0, "row": 4, "column": 3}));
    assert_eq!(info["range"], json!([1, 1, 7, 3]));
    assert_eq!(info["columns"], json!(["Name", "Region", "Units"]));

    // Structured references resolve against it.
    b.set(0, 10, 5, "=SUM(Table1[Units])");
    assert_eq!(b.number(0, 10, 5), 595.0);

    // Typing under it makes the row part of it.
    b.set(0, 8, 1, "Gus");
    assert_eq!(b.run(json!({"op": "table_at", "sheet": 0, "row": 8, "column": 1}))["range"], json!([1, 1, 8, 3]));
    // So does a new column, named by its header cell.
    b.set(0, 1, 4, "Price");
    let info = b.run(json!({"op": "table_at", "sheet": 0, "row": 1, "column": 4}));
    assert_eq!(info["range"], json!([1, 1, 8, 4]));
    assert_eq!(info["columns"][3], "Price");
    // Renaming a header renames the column; a repeated name gets a number.
    b.set(0, 1, 4, "Units");
    assert_eq!(b.run(json!({"op": "table_at", "sheet": 0, "row": 1, "column": 4}))["columns"][3], "Units2");

    // Rows inserted inside grow it; above, move it; undo puts it back.
    b.run(json!({"op": "insert_rows", "sheet": 0, "row": 3, "count": 2}));
    assert_eq!(b.run(json!({"op": "table_at", "sheet": 0, "row": 1, "column": 1}))["range"], json!([1, 1, 10, 4]));
    b.run(json!({"op": "insert_rows", "sheet": 0, "row": 1, "count": 1}));
    assert_eq!(b.run(json!({"op": "table_at", "sheet": 0, "row": 2, "column": 1}))["range"], json!([2, 1, 11, 4]));
    b.run(json!({"op": "undo"}));
    b.run(json!({"op": "undo"}));
    assert_eq!(b.run(json!({"op": "table_at", "sheet": 0, "row": 1, "column": 1}))["range"], json!([1, 1, 8, 4]));

    // Deleting its header row removes the table; undo brings it back.
    b.run(json!({"op": "delete_rows", "sheet": 0, "row": 1, "count": 1}));
    assert_eq!(b.run(json!({"op": "table_at", "sheet": 0, "row": 2, "column": 1})), json!(null));
    b.run(json!({"op": "undo"}));
    assert_eq!(b.run(json!({"op": "table_at", "sheet": 0, "row": 2, "column": 1}))["name"], "Table1");
}

#[test]
fn table_totals_styles_and_converting() {
    let b = sales();
    b.run(json!({"op": "table_create", "area": area(0, 1, 1, 3, 7)}));
    b.run(json!({"op": "table_update", "name": "Table1", "changes": {"totals": true, "name": "Sales"}}));
    let info = b.run(json!({"op": "table_at", "sheet": 0, "row": 1, "column": 1}));
    assert_eq!((info["name"].clone(), info["range"].clone(), info["totals"].clone()), (json!("Sales"), json!([1, 1, 8, 3]), json!(true)));
    assert_eq!(b.text(0, 8, 1), "Total");
    assert_eq!(b.number(0, 8, 3), 595.0);
    // Filtering keeps totals visible and counts only what's shown.
    b.run(json!({"op": "filter_set", "sheet": 0, "row": 1, "column": 2, "criteria": {"kind": "values", "values": ["South"]}}));
    assert_eq!(hidden_rows(&b), vec![2, 4, 5, 7]);
    assert_eq!(b.number(0, 8, 3), 230.0);
    b.run(json!({"op": "undo"}));
    assert_eq!(b.number(0, 8, 3), 595.0, "undo recalculates");
    b.run(json!({"op": "redo"}));
    assert_eq!(b.number(0, 8, 3), 230.0);

    // The header is drawn in the style's color, bold, white.
    let render = b.run(json!({"op": "render", "sheet": 0, "r0": 1, "c0": 1, "r1": 2, "c1": 1}));
    let header = &render["styles"][render["cells"][0]["s"].as_u64().unwrap() as usize];
    assert_eq!(header["b"], true);
    assert_eq!(header["fc"], "#FFFFFF");
    assert!(header["bg"].is_string());

    // Bad names are refused.
    assert!(b.fails(json!({"op": "table_update", "name": "Sales", "changes": {"name": "My Table"}})));
    assert!(b.fails(json!({"op": "table_update", "name": "Sales", "changes": {"name": "B2"}})));

    b.run(json!({"op": "table_convert", "name": "Sales"}));
    assert_eq!(b.run(json!({"op": "table_at", "sheet": 0, "row": 1, "column": 1})), json!(null));
    assert_eq!(hidden_rows(&b), Vec::<i64>::new());
    let style = b.run(json!({"op": "cell_style", "sheet": 0, "row": 1, "column": 1}));
    assert_eq!(style["bold"], true, "the look stays as formatting: {style}");
    assert_eq!(style["font_color"], "#FFFFFF");
}

#[test]
fn a_table_without_a_header_gets_one() {
    let b = Book::new();
    b.run(json!({"op": "set_inputs", "sheet": 0, "cells": [[3, 2, "1"], [4, 2, "2"], [3, 3, "a"], [4, 3, "b"]]}));
    b.run(json!({"op": "table_create", "area": area(0, 3, 2, 2, 2), "header": false}));
    assert_eq!(b.input(0, 3, 2), "Column1");
    assert_eq!(b.input(0, 4, 2), "1");
    assert_eq!(b.run(json!({"op": "table_at", "sheet": 0, "row": 3, "column": 2}))["range"], json!([3, 2, 5, 3]));
    // One undo removes it all.
    b.run(json!({"op": "undo"}));
    assert_eq!(b.input(0, 3, 2), "1");
    assert_eq!(b.run(json!({"op": "table_at", "sheet": 0, "row": 3, "column": 2})), json!(null));
}

fn save_and_reopen(b: &Book, tag: &str) -> (crate::xmlparts::Parts, Book) {
    let parts = save_parts(b, tag);
    let path = std::env::temp_dir().join(format!("gridwork_preserve_{tag}.xlsx"));
    let p = CString::new(path.to_str().unwrap()).unwrap();
    let again = unsafe { gw_workbook_load_xlsx(p.as_ptr(), ptr::null_mut()) };
    (parts, Book(again))
}

#[test]
fn tables_and_filters_are_saved_and_read_back() {
    // A new workbook: a table with a filter, and a sheet filter on another sheet.
    let b = sales();
    b.run(json!({"op": "table_create", "area": area(0, 1, 1, 3, 7), "style": "TableStyleLight9"}));
    b.run(json!({"op": "table_update", "name": "Table1", "changes": {"name": "Sales", "totals": true}}));
    b.run(json!({"op": "filter_set", "sheet": 0, "row": 1, "column": 3,
                 "criteria": {"kind": "condition", "first": {"op": "greater_or_equal", "value": "100"}}}));
    b.run(json!({"op": "new_sheet"}));
    b.run(json!({"op": "set_inputs", "sheet": 1, "cells": [[1, 1, "City"], [2, 1, "Oslo"], [3, 1, "Rome"], [4, 1, "Lima"]]}));
    b.run(json!({"op": "filter_toggle", "sheet": 1, "row": 1, "column": 1}));
    b.run(json!({"op": "filter_set", "sheet": 1, "row": 1, "column": 1, "criteria": {"kind": "values", "values": ["Rome", "Lima"]}}));
    let (parts, again) = save_and_reopen(&b, "tables_new");

    let table = part(&parts, "xl/tables/table1.xml");
    for expected in ["name=\"Sales\"", "ref=\"A1:C8\"", "totalsRowCount=\"1\"", "<autoFilter ref=\"A1:C7\">",
                     "<customFilter operator=\"greaterThanOrEqual\" val=\"100\"/>", "name=\"TableStyleLight9\"",
                     "totalsRowLabel=\"Total\"", "totalsRowFunction=\"sum\""] {
        assert!(table.contains(expected), "table lacks {expected}: {table}");
    }
    assert!(part(&parts, "xl/worksheets/sheet1.xml").contains("<tableParts count=\"1\">"));
    assert!(part(&parts, "[Content_Types].xml").contains("/xl/tables/table1.xml"));
    assert!(part(&parts, "xl/worksheets/sheet2.xml").contains("<autoFilter ref=\"A1:A4\"><filterColumn colId=\"0\"><filters><filter val=\"Rome\"/><filter val=\"Lima\"/></filters>"));

    // Read back: the same tables and filters, and the same hidden rows.
    let info = again.run(json!({"op": "table_at", "sheet": 0, "row": 2, "column": 2}));
    assert_eq!((info["name"].clone(), info["range"].clone(), info["totals"].clone(), info["style"].clone()),
               (json!("Sales"), json!([1, 1, 8, 3]), json!(true), json!("TableStyleLight9")));
    assert_eq!(hidden_rows(&again), hidden_rows(&b));
    let menu = again.run(json!({"op": "filter_values", "sheet": 1, "row": 1, "column": 1}));
    assert_eq!(menu["criteria"]["values"], json!(["Rome", "Lima"]));
    again.set(0, 20, 1, "=SUM(Sales[Units])");
    assert_eq!(again.number(0, 20, 1), 595.0);
}

#[test]
fn a_tables_own_markup_survives_editing_it() {
    // The corpus table, edited: a filter set, a column added, renamed.
    let b = open_corpus("features.xlsx");
    b.run(json!({"op": "filter_set", "sheet": 0, "row": 1, "column": 1, "criteria": {"kind": "values", "values": ["North"]}}));
    b.set(0, 1, 5, "Notes");
    b.run(json!({"op": "table_update", "name": "Sales", "changes": {"name": "Fruit"}}));
    let (parts, again) = save_and_reopen(&b, "tables_corpus");
    let table = part(&parts, "xl/tables/table1.xml");
    assert!(table.contains("displayName=\"Fruit\"") && table.contains("ref=\"A1:E11\""), "{table}");
    assert!(table.contains("<tableColumns count=\"5\">") && table.contains("name=\"Notes\""), "{table}");
    assert!(table.contains("<filter val=\"North\"/>"), "{table}");
    assert_eq!(table.matches("<tableParts").count(), 0);
    assert_eq!(part(&parts, "xl/worksheets/sheet1.xml").matches("<tablePart ").count(), 1);
    // The file's rows were hidden by the filter, and still are.
    assert_eq!(hidden_rows(&again), vec![4, 5, 6, 7, 8, 9, 11]);
    assert_eq!(again.run(json!({"op": "table_at", "sheet": 0, "row": 1, "column": 1}))["columns"][4], "Notes");
}

// MARK: - Data validation

fn check(b: &Book, row: i32, column: i32, input: &str) -> Value {
    b.run(json!({"op": "validation_check", "sheet": 0, "row": row, "column": column, "input": input}))
}

#[test]
fn list_validation_offers_values_and_refuses_others() {
    let b = sales();
    // A list from a range, and one typed in.
    b.run(json!({"op": "set_inputs", "sheet": 0, "cells": [[1, 8, "North"], [2, 8, "South"], [3, 8, "East"], [4, 8, "West"]]}));
    b.run(json!({"op": "validation_set", "area": area(0, 2, 2, 1, 6), "rule": {"kind": "list", "value1": "=$H$1:$H$4", "error_title": "Region"}}));
    b.run(json!({"op": "validation_set", "area": area(0, 2, 4, 1, 6), "rule": {"kind": "list", "value1": "Yes, No, \"Maybe\""}}));

    let at = b.run(json!({"op": "validation_at", "sheet": 0, "row": 3, "column": 2}));
    assert_eq!(at["list"], json!(["North", "South", "East", "West"]));
    assert_eq!(at["value1"], "=$H$1:$H$4");
    assert_eq!(b.run(json!({"op": "validation_at", "sheet": 0, "row": 3, "column": 4}))["list"], json!(["Yes", "No", "\"Maybe\""]));
    assert!(b.run(json!({"op": "validation_at", "sheet": 0, "row": 3, "column": 1})).is_null());

    assert_eq!(check(&b, 3, 2, "south")["ok"], true, "lists ignore case");
    let refused = check(&b, 3, 2, "Mars");
    assert_eq!(refused["ok"], false);
    assert_eq!(refused["title"], "Region");
    assert!(refused["message"].as_str().unwrap().contains("North, South, East, West"), "{refused}");
    assert_eq!(check(&b, 3, 2, "")["ok"], true, "clearing is allowed");
    assert_eq!(check(&b, 3, 2, "=H3")["ok"], true, "formulas are checked by their value");

    // Checking leaves nothing behind: the cell is as it was, and the last undo step
    // is still setting the second rule (below).
    assert_eq!(b.input(0, 3, 2), "South");

    // Setting a rule is one undo step.
    b.run(json!({"op": "undo"}));
    assert!(b.run(json!({"op": "validation_at", "sheet": 0, "row": 3, "column": 4})).is_null());
    assert!(!b.run(json!({"op": "validation_at", "sheet": 0, "row": 3, "column": 2})).is_null());
}

#[test]
fn number_date_length_and_custom_rules() {
    let b = sales();
    b.set(0, 1, 5, "100");
    // Units: whole numbers up to the cap in E1.
    b.run(json!({"op": "validation_set", "area": area(0, 2, 3, 1, 6),
        "rule": {"kind": "whole", "op": "between", "value1": "0", "value2": "=$E$1", "error_style": "warning"}}));
    assert_eq!(check(&b, 2, 3, "100")["ok"], true);
    let over = check(&b, 2, 3, "101");
    assert_eq!((over["ok"].clone(), over["style"].clone()), (json!(false), json!("warning")));
    assert_eq!(over["message"], "Enter a whole number between 0 and 100.");
    assert_eq!(check(&b, 2, 3, "2.5")["ok"], false);
    assert_eq!(check(&b, 2, 3, "abc")["ok"], false);
    assert_eq!(check(&b, 2, 3, "=50*2")["ok"], true);
    b.set(0, 1, 5, "200");
    assert_eq!(check(&b, 2, 3, "150")["ok"], true, "bounds are formulas");

    // Dates after New Year 2026, typed the usual ways.
    b.run(json!({"op": "validation_set", "area": area(0, 2, 6, 1, 6), "rule": {"kind": "date", "op": "greater_or_equal", "value1": "2026-01-01"}}));
    assert_eq!(check(&b, 2, 6, "2026-03-01")["ok"], true);
    let early = check(&b, 2, 6, "2025-12-31");
    assert_eq!(early["message"], "Enter a date at least 2026-01-01.");

    // Short names.
    b.run(json!({"op": "validation_set", "area": area(0, 2, 1, 1, 6), "rule": {"kind": "text_length", "op": "less_or_equal", "value1": "3"}}));
    assert_eq!(check(&b, 3, 1, "Bob")["ok"], true);
    assert_eq!(check(&b, 3, 1, "Bobby")["ok"], false);

    // No duplicate regions, a custom rule that looks at the cell itself.
    b.run(json!({"op": "validation_set", "area": area(0, 2, 2, 1, 6), "rule": {"kind": "custom", "value1": "=COUNTIF($B$2:$B$7,B2)=1"}}));
    assert_eq!(check(&b, 4, 2, "West")["ok"], true);
    assert_eq!(check(&b, 4, 2, "East")["ok"], false, "East is already in B5");

    // Circle Invalid Data: repeated regions, and units over a cap of 100 again.
    b.set(0, 1, 5, "100");
    let bad = b.run(json!({"op": "validation_invalid", "sheet": 0}));
    let mut bad: Vec<(i64, i64)> = bad.as_array().unwrap().iter().map(|c| (c[0].as_i64().unwrap(), c[1].as_i64().unwrap())).collect();
    bad.sort();
    assert_eq!(bad, [(2, 2), (2, 3), (3, 2), (4, 2), (5, 3), (6, 2), (6, 3), (7, 2)]);
}

#[test]
fn validation_follows_rows_columns_and_areas() {
    let b = sales();
    b.run(json!({"op": "validation_set", "area": area(0, 2, 2, 1, 6), "rule": {"kind": "custom", "value1": "=LEN(B2)>$C$1"}}));
    b.run(json!({"op": "insert_rows", "sheet": 0, "row": 1, "count": 2}));
    let at = b.run(json!({"op": "validation_at", "sheet": 0, "row": 4, "column": 2}));
    assert_eq!(at["ranges"], "B4:B9");
    assert_eq!(at["value1"], "=LEN(B4)>$C$3");
    b.run(json!({"op": "insert_columns", "sheet": 0, "column": 1, "count": 1}));
    let at = b.run(json!({"op": "validation_at", "sheet": 0, "row": 4, "column": 3}));
    assert_eq!((at["ranges"].clone(), at["value1"].clone()), (json!("C4:C9"), json!("=LEN(C4)>$D$3")));
    // Deleting the first row of the rule: it starts on the next one, still about itself.
    b.run(json!({"op": "delete_rows", "sheet": 0, "row": 4, "count": 1}));
    let at = b.run(json!({"op": "validation_at", "sheet": 0, "row": 4, "column": 3}));
    assert_eq!((at["ranges"].clone(), at["value1"].clone()), (json!("C4:C8"), json!("=LEN(C4)>$D$3")));
    // Clearing the top of it rebases the rest.
    b.run(json!({"op": "validation_clear", "area": area(0, 4, 3, 1, 2)}));
    let at = b.run(json!({"op": "validation_at", "sheet": 0, "row": 6, "column": 3}));
    assert_eq!((at["ranges"].clone(), at["value1"].clone()), (json!("C6:C8"), json!("=LEN(C6)>$D$3")));
    // Undo puts every step back.
    for _ in 0..4 {
        b.run(json!({"op": "undo"}));
    }
    let at = b.run(json!({"op": "validation_at", "sheet": 0, "row": 2, "column": 2}));
    assert_eq!((at["ranges"].clone(), at["value1"].clone()), (json!("B2:B7"), json!("=LEN(B2)>$C$1")));
}

#[test]
fn validation_is_saved_and_read_back() {
    let b = sales();
    b.run(json!({"op": "new_sheet"}));
    b.run(json!({"op": "set_inputs", "sheet": 1, "cells": [[1, 1, "North"], [2, 1, "South & co"]]}));
    b.run(json!({"op": "validation_set", "area": area(0, 2, 2, 1, 6), "rule": {
        "kind": "list", "value1": "=Sheet2!$A$1:$A$2", "dropdown": true,
        "prompt_title": "Region", "prompt": "Pick one", "error_style": "information", "error": "Not a region <here>"}}));
    b.run(json!({"op": "validation_set", "area": area(0, 2, 3, 1, 6), "rule": {"kind": "decimal", "op": "greater", "value1": "0.5", "allow_blank": false}}));
    let (parts, again) = save_and_reopen(&b, "validation");
    let sheet = part(&parts, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<dataValidations count=\"2\">"), "{sheet}");
    assert!(sheet.contains("<formula1>Sheet2!$A$1:$A$2</formula1>"), "{sheet}");
    assert!(sheet.contains("error=\"Not a region &lt;here&gt;\""), "{sheet}");
    assert!(!sheet.contains("showDropDown"), "a dropdown is shown unless the file says otherwise");
    let at = again.run(json!({"op": "validation_at", "sheet": 0, "row": 2, "column": 2}));
    assert_eq!(at["list"], json!(["North", "South & co"]));
    assert_eq!((at["prompt"].clone(), at["error_style"].clone()), (json!("Pick one"), json!("information")));
    let at = again.run(json!({"op": "validation_at", "sheet": 0, "row": 3, "column": 3}));
    assert_eq!((at["kind"].clone(), at["op"].clone(), at["value1"].clone(), at["allow_blank"].clone()),
        (json!("decimal"), json!("greater"), json!("0.5"), json!(false)));
}

#[test]
fn find_looks_in_values_or_formulas_across_sheets() {
    let b = Book::new();
    b.set(0, 1, 1, "Apple");
    b.set(0, 2, 1, "pineapple");
    b.set(0, 3, 1, "=UPPER(\"apple\")");
    b.set(0, 1, 2, "12");
    b.set(0, 2, 2, "=B1*2");
    b.run(json!({"op": "new_sheet"}));
    b.set(1, 5, 3, "Apple pie");
    let find = |extra: Value| {
        let mut c = json!({"op": "find", "sheet": 0, "query": "apple"});
        for (k, v) in extra.as_object().unwrap() {
            c[k] = v.clone();
        }
        b.run(c)["matches"].clone()
    };
    assert_eq!(find(json!({})), json!([[0, 1, 1], [0, 2, 1], [0, 3, 1]]));
    assert_eq!(find(json!({"match_case": true})), json!([[0, 2, 1]]));
    assert_eq!(find(json!({"whole_cell": true})), json!([[0, 1, 1], [0, 3, 1]]));
    assert_eq!(find(json!({"all_sheets": true})), json!([[0, 1, 1], [0, 2, 1], [0, 3, 1], [1, 5, 3]]));
    // From the second sheet, the search wraps around to the first.
    assert_eq!(b.run(json!({"op": "find", "sheet": 1, "query": "apple", "all_sheets": true}))["matches"][0], json!([1, 5, 3]));
    // Values show 24; formulas hold B1.
    assert_eq!(find(json!({"query": "24"})), json!([[0, 2, 2]]));
    assert_eq!(find(json!({"query": "B1", "look_in": "formulas"})), json!([[0, 2, 2]]));
    assert_eq!(find(json!({"query": "24", "look_in": "formulas"})), json!([]));
    // Numbers are found by their digits as well as how they show.
    b.set(0, 4, 2, "$4,200.50");
    assert_eq!(find(json!({"query": "4200.5"})), json!([[0, 4, 2]]));
    assert_eq!(find(json!({"query": "$4,200.50", "whole_cell": true})), json!([[0, 4, 2]]));
    assert_eq!(find(json!({"query": "*apple", "whole_cell": true, "within": {"r1": 2, "c1": 1, "r2": 3, "c2": 2}})), json!([[0, 2, 1], [0, 3, 1]]));
}

#[test]
fn replace_edits_what_cells_hold_in_one_step() {
    let b = Book::new();
    b.set(0, 1, 1, "Q1 sales");
    b.set(0, 2, 1, "q1 costs");
    b.set(0, 3, 1, "=\"Q1\"&\" total\"");
    b.set(0, 4, 1, "Q10");
    let before = b.reply(json!({"op": "history"}));
    let reply = b.run(json!({"op": "replace", "query": "Q1", "replacement": "Q2", "match_case": true,
                             "cells": [[0, 1, 1], [0, 2, 1], [0, 3, 1], [0, 4, 1]]}));
    assert_eq!(reply, json!({"cells": 3, "replaced": 3}));
    assert_eq!(b.text(0, 1, 1), "Q2 sales");
    assert_eq!(b.text(0, 2, 1), "q1 costs");
    assert_eq!(b.text(0, 3, 1), "Q2 total");
    assert_eq!(b.text(0, 4, 1), "Q20");
    b.run(json!({"op": "undo"}));
    assert_eq!(b.text(0, 1, 1), "Q1 sales");
    assert_eq!(b.text(0, 4, 1), "Q10");
    assert_eq!(b.reply(json!({"op": "history"}))["can_undo"], before["can_undo"]);
    // Whole cells only, ignoring case; numbers become numbers.
    b.set(0, 5, 1, "n/a");
    b.run(json!({"op": "replace", "query": "N/A", "replacement": "0", "whole_cell": true, "cells": [[0, 5, 1], [0, 1, 1]]}));
    assert_eq!(b.number(0, 5, 1), 0.0);
    assert_eq!(b.text(0, 1, 1), "Q1 sales");
    // A value found by what a formula shows is left alone if the formula doesn't hold it.
    b.set(0, 6, 1, "=UPPER(\"x\")");
    let r = b.run(json!({"op": "replace", "query": "X", "replacement": "y", "match_case": true, "cells": [[0, 6, 1]]}));
    assert_eq!(r["cells"], 0);
}

#[test]
fn charts_from_a_file_are_read_kept_and_replaced_when_edited() {
    let b = open_corpus("features.xlsx");
    let list = charts(&b, 0);
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    let c = &list[0];
    assert_eq!((c["kind"].clone(), c["title"].clone(), c["legend"].clone()), (json!("column"), json!("Units"), json!("right")));
    assert_eq!(c["series"][0]["values"], "'Data'!$C$2:$C$11");
    assert_eq!(c["series"][0]["name_ref"], "'Data'!C1");
    // A one-cell anchor becomes two corners.
    assert_eq!((c["from"]["col"].clone(), c["from"]["row"].clone()), (json!(7), json!(1)));
    assert!(c["to"]["col"].as_i64().unwrap() > 7 && c["to"]["row"].as_i64().unwrap() > 1, "{c}");
    let id = c["id"].clone();
    let v = b.run(json!({"op": "chart_values", "id": id}));
    assert_eq!(v["series"][0]["values"].as_array().unwrap().len(), 10);

    // Not edited: the file's chart is written back as it was.
    let parts = save_parts(&b, "chart_kept");
    let chart = part(&parts, "xl/charts/chart1.xml");
    assert!(chart.contains("<a:prstDash val=\"solid\" />"), "{chart}");
    assert_eq!(part(&parts, "xl/drawings/drawing1.xml").matches("<c:chart ").count(), 1);

    // Edited: replaced by Gridwork's own, once.
    b.run(json!({"op": "chart_update", "id": id, "changes": {"title": "Units sold", "kind": "line"}}));
    let (parts, again) = save_and_reopen(&b, "chart_edited");
    let drawing = part(&parts, "xl/drawings/drawing1.xml");
    assert_eq!(drawing.matches("<c:chart ").count(), 1, "{drawing}");
    let charts_in: Vec<&String> = parts.keys().filter(|k| k.starts_with("xl/charts/chart")).collect();
    assert_eq!(charts_in.len(), 1, "{charts_in:?}");
    let chart = part(&parts, charts_in[0]);
    assert!(chart.contains("<c:lineChart>") && chart.contains("Units sold") && !chart.contains("prstDash"), "{chart}");
    let c = &charts(&again, 0)[0];
    assert_eq!((c["kind"].clone(), c["title"].clone()), (json!("line"), json!("Units sold")));
    assert_eq!(c["series"][0]["values"], "'Data'!$C$2:$C$11");

    // Deleted: gone from the file.
    let id = c["id"].clone();
    again.run(json!({"op": "chart_delete", "id": id}));
    let (parts, third) = save_and_reopen(&again, "chart_deleted");
    assert!(!parts.keys().any(|k| k.starts_with("xl/charts/chart")), "{:?}", parts.keys().collect::<Vec<_>>());
    assert!(!part(&parts, "xl/drawings/drawing1.xml").contains("<c:chart"));
    assert_eq!(charts(&third, 0), json!([]));
}

#[test]
fn new_charts_are_saved_and_read_back() {
    let b = budget_book();
    b.run(json!({"op": "chart_create", "area": area(0, 1, 1, 3, 4), "kind": "bar", "from": corner(4, 1), "to": corner(10, 16)}));
    let pie = b.run(json!({"op": "chart_create", "area": area(0, 1, 1, 2, 4), "kind": "doughnut", "from": corner(4, 18), "to": corner(9, 30)}));
    b.run(json!({"op": "chart_update", "id": pie, "changes": {"labels": true, "legend": "bottom"}}));
    b.run(json!({"op": "new_sheet"}));
    b.run(json!({"op": "rename_sheet", "sheet": 1, "name": "Q2 & more"}));
    b.set(1, 1, 1, "3");
    b.set(1, 2, 1, "5");
    let id = b.run(json!({"op": "chart_create", "area": area(1, 1, 1, 1, 2), "kind": "area", "from": corner(2, 1), "to": corner(8, 12)}));
    b.run(json!({"op": "chart_update", "id": id, "changes": {"x_title": "Week", "y_title": "Units", "grouping": "stacked", "colors": ["#123456"]}}));

    let (parts, again) = save_and_reopen(&b, "chart_new");
    let sheet = part(&parts, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<drawing "), "{sheet}");
    let drawing = part(&parts, "xl/drawings/drawing1.xml");
    assert_eq!(drawing.matches("</xdr:twoCellAnchor>").count(), 2);
    let charts_in: Vec<&String> = parts.keys().filter(|k| k.starts_with("xl/charts/chart")).collect();
    assert_eq!(charts_in.len(), 3);
    let all: String = charts_in.iter().map(|k| part(&parts, k)).collect();
    assert!(all.contains("<c:barDir val=\"bar\"/>"));
    assert!(all.contains("<c:f>Sheet1!$B$2:$B$4</c:f><c:numCache><c:formatCode>"));
    assert!(all.contains("<c:f>'Q2 &amp; more'!$A$1:$A$2</c:f>"), "{all}");
    assert!(all.contains("<c:holeSize val=\"55\"/>") && all.contains("<c:showVal val=\"1\"/>"));
    assert!(all.contains("<a:srgbClr val=\"123456\"/>") && all.contains("<a:t>Week</a:t>"));

    let first = charts(&again, 0);
    assert_eq!(first.as_array().unwrap().len(), 2);
    assert_eq!(first[0]["kind"], "bar");
    assert_eq!(first[0]["from"], corner(4, 1));
    assert_eq!(first[0]["to"], corner(10, 16));
    assert_eq!(first[0]["series"][1]["values"], "Sheet1!$C$2:$C$4");
    assert_eq!((first[1]["kind"].clone(), first[1]["labels"].clone(), first[1]["legend"].clone()), (json!("doughnut"), json!(true), json!("bottom")));
    let second = &charts(&again, 1)[0];
    assert_eq!((second["kind"].clone(), second["grouping"].clone()), (json!("area"), json!("stacked")));
    assert_eq!((second["x_title"].clone(), second["y_title"].clone()), (json!("Week"), json!("Units")));
    assert_eq!(second["series"][0]["color"], "#123456");
    let v = again.run(json!({"op": "chart_values", "id": second["id"]}));
    assert_eq!(v["series"][0]["values"], json!([3.0, 5.0]));
}

// MARK: - Pivot tables

/// Region, Product, Units, Price on Sheet1!A1:D7.
fn sales_book() -> Book {
    let b = Book::new();
    let rows = [
        ["Region", "Product", "Units", "Price"],
        ["East", "Pens", "10", "$2.50"],
        ["West", "Pens", "5", "$2.50"],
        ["East", "Paper", "3", "$4.00"],
        ["East", "Pens", "2", "$2.50"],
        ["West", "Ink", "7", "$9.00"],
        ["North", "Paper", "", "$4.00"],
    ];
    for (r, row) in rows.iter().enumerate() {
        for (c, v) in row.iter().enumerate() {
            if !v.is_empty() {
                b.set(0, r as i32 + 1, c as i32 + 1, v);
            }
        }
    }
    b
}

fn grid(b: &Book, sheet: u32, rows: std::ops::RangeInclusive<i32>, columns: std::ops::RangeInclusive<i32>) -> Vec<Vec<String>> {
    rows.map(|r| columns.clone().map(|c| b.shown(sheet, r, c)).collect()).collect()
}

#[test]
fn pivot_tables_summarize_by_rows_and_columns() {
    let b = sales_book();
    let made = b.run(json!({"op": "pivot_create", "area": area(0, 2, 2, 1, 1)}));
    let (id, sheet) = (made["id"].as_u64().unwrap(), made["sheet"].as_u64().unwrap() as u32);
    assert_eq!(sheet, 1, "on a new sheet");
    let info = b.run(json!({"op": "pivot_info", "id": id}));
    assert_eq!(info["source"], "Sheet1!A1:D7");
    assert_eq!(info["fields"].as_array().unwrap().len(), 4);

    b.run(json!({"op": "pivot_update", "id": id, "changes": {"rows": ["Region"], "values": [{"field": "Units"}]}}));
    let g = grid(&b, sheet, 3..=7, 1..=2);
    assert_eq!(
        g,
        vec![
            vec!["Region", "Sum of Units"],
            vec!["East", "15"],
            vec!["North", "0"],
            vec!["West", "12"],
            vec!["Grand Total", "27"],
        ]
    );

    // Products across, two levels down, a count, and a hidden region.
    b.run(json!({"op": "pivot_update", "id": id, "changes": {
        "rows": ["Region"], "columns": ["Product"],
        "values": [{"field": "Units", "summary": "count"}],
        "hidden": {"Region": ["North"]}}}));
    let g = grid(&b, sheet, 3..=7, 1..=5);
    assert_eq!(g[0][0], "Count of Units");
    assert_eq!(g[0][1], "Product");
    assert_eq!(g[1], vec!["Region", "Ink", "Paper", "Pens", "Grand Total"]);
    assert_eq!(g[2], vec!["East", "", "1", "2", "3"]);
    assert_eq!(g[3], vec!["West", "1", "", "1", "2"]);
    assert_eq!(g[4], vec!["Grand Total", "1", "1", "3", "5"]);
    assert_eq!(b.shown(sheet, 8, 1), "", "the old, longer result is cleared");

    // Undo takes back the change, cells and all.
    b.run(json!({"op": "undo"}));
    assert_eq!(b.shown(sheet, 7, 1), "Grand Total");
    assert_eq!(b.shown(sheet, 4, 2), "15");
}

#[test]
fn pivot_subtotals_filters_and_refresh() {
    let b = sales_book();
    let made = b.run(json!({"op": "pivot_create", "area": area(0, 1, 1, 4, 7)}));
    let (id, sheet) = (made["id"].as_u64().unwrap(), made["sheet"].as_u64().unwrap() as u32);
    b.run(json!({"op": "pivot_update", "id": id, "changes": {
        "rows": ["Region", "Product"], "values": [{"field": "Units"}, {"field": "Price", "summary": "average"}],
        "filters": ["Product"]}}));
    // A field is in one area at a time: rows, then columns, then filters.
    let info = b.run(json!({"op": "pivot_info", "id": id}));
    assert_eq!(info["pivot"]["filters"], json!([]));
    assert_eq!(info["pivot"]["rows"], json!(["Region", "Product"]));

    // Two values: a "Values" row above their names, as Excel lays it out.
    assert_eq!(b.shown(sheet, 3, 3), "Values");
    let g = grid(&b, sheet, 4..=13, 1..=4);
    assert_eq!(g[0], vec!["Region", "Product", "Sum of Units", "Average of Price"]);
    assert_eq!(g[1], vec!["East", "Paper", "3", "$4.00"]);
    assert_eq!(g[2], vec!["", "Pens", "12", "$2.50"]);
    assert_eq!(g[3], vec!["East Total", "", "15", "$3.00"]);
    assert_eq!(g[g.len() - 1][0], "Grand Total");

    // A report filter above the table.
    b.run(json!({"op": "pivot_update", "id": id, "changes": {"rows": ["Region"], "filters": ["Product"], "values": [{"field": "Units"}], "hidden": {"Product": ["Ink", "Paper"]}}}));
    assert_eq!(grid(&b, sheet, 3..=3, 1..=2), vec![vec!["Product", "Pens"]]);
    assert_eq!(b.shown(sheet, 5, 1), "Region");
    assert_eq!(b.shown(sheet, 6, 2), "12");

    // Editing the data changes nothing until a refresh.
    b.set(0, 2, 3, "100");
    assert_eq!(b.shown(sheet, 6, 2), "12");
    b.run(json!({"op": "pivot_refresh"}));
    assert_eq!(b.shown(sheet, 6, 2), "102");

    // The source follows rows inserted above it.
    b.run(json!({"op": "insert_rows", "sheet": 0, "row": 1, "count": 2}));
    let info = b.run(json!({"op": "pivot_info", "id": id}));
    assert_eq!(info["source"], "Sheet1!A3:D9");
    b.run(json!({"op": "pivot_refresh", "id": id}));
    assert_eq!(b.shown(sheet, 6, 2), "102");

    // Data in the way is refused, and nothing changes.
    b.set(sheet, 4, 3, "keep me");
    assert!(b.fails(json!({"op": "pivot_update", "id": id, "changes": {"rows": ["Region", "Product"], "filters": []}})));
    assert_eq!(b.shown(sheet, 4, 3), "keep me");
    assert_eq!(b.shown(sheet, 3, 1), "Product");
    assert_eq!(b.shown(sheet, 6, 2), "102");

    b.run(json!({"op": "pivot_delete", "id": id}));
    assert_eq!(b.shown(sheet, 5, 1), "");
}

#[test]
fn pivot_tables_are_saved_as_excel_parts_and_read_back() {
    let b = sales_book();
    let made = b.run(json!({"op": "pivot_create", "area": area(0, 1, 1, 1, 1)}));
    let (id, sheet) = (made["id"].clone(), made["sheet"].as_u64().unwrap() as u32);
    b.run(json!({"op": "pivot_update", "id": id, "changes": {
        "rows": ["Region"], "columns": ["Product"], "filters": [],
        "values": [{"field": "Units"}, {"field": "Price", "summary": "max", "name": "Top price"}],
        "hidden": {"Region": ["North"]}, "grand_column": false}}));
    // A second one, with a report filter showing one item, on the data's sheet.
    let second = b.run(json!({"op": "pivot_create", "area": area(0, 1, 1, 1, 1), "at": [0, 1, 7]}));
    b.run(json!({"op": "pivot_update", "id": second["id"], "changes": {
        "rows": ["Product"], "filters": ["Region"], "values": [{"field": "Units", "summary": "count"}],
        "hidden": {"Region": ["North", "West"]}}}));
    assert_eq!(b.shown(0, 1, 8), "East");

    let (parts, again) = save_and_reopen(&b, "pivot_new");
    let wb = part(&parts, "xl/workbook.xml");
    assert!(wb.contains("<pivotCaches><pivotCache cacheId=\"1\" r:id="), "{wb}");
    let tables: Vec<&String> = parts.keys().filter(|k| k.starts_with("xl/pivotTables/pivotTable") && k.ends_with(".xml")).collect();
    assert_eq!(tables.len(), 2);
    let all: String = tables.iter().map(|k| part(&parts, k)).collect();
    assert!(all.contains("<dataField name=\"Top price\" fld=\"3\" subtotal=\"max\""), "{all}");
    assert!(all.contains("<item h=\"1\" x=\"1\"/>"), "North is hidden");
    assert!(all.contains("colGrandTotals=\"0\""), "no grand total column");
    assert!(all.contains("<pageField fld=\"0\" item=\"0\" hier=\"-1\"/>"), "{all}");
    let caches: String = parts.keys().filter(|k| k.starts_with("xl/pivotCache/")).map(|k| part(&parts, k)).collect();
    assert!(caches.contains("<worksheetSource ref=\"A1:D7\" sheet=\"Sheet1\"/>"), "{caches}");
    assert!(caches.contains("<s v=\"East\"/><s v=\"North\"/><s v=\"West\"/>"));
    assert!(caches.contains("refreshOnLoad=\"1\""));

    let read = |id: &Value| again.run(json!({"op": "pivot_info", "id": id}))["pivot"].clone();
    // Read sheet by sheet: the one on the data's sheet comes first.
    let p = read(&json!(2));
    assert_eq!(p["name"], "PivotTable1");
    assert_eq!(p["rows"], json!(["Region"]));
    assert_eq!(p["columns"], json!(["Product"]));
    assert_eq!(p["values"][1], json!({"field": "Price", "summary": "max", "name": "Top price"}));
    assert_eq!(p["hidden"], json!({"Region": ["North"]}));
    assert_eq!((p["grand_column"].clone(), p["grand_row"].clone()), (json!(false), json!(true)));
    let q = read(&json!(1));
    assert_eq!(q["filters"], json!(["Region"]));
    assert_eq!(q["hidden"], json!({"Region": ["North", "West"]}));
    assert_eq!((q["row"].clone(), q["column"].clone()), (json!(1), json!(7)));

    // Refreshing the read-back pivot gives the same cells.
    let before = grid(&again, sheet, 3..=8, 1..=7);
    again.run(json!({"op": "pivot_refresh"}));
    assert_eq!(grid(&again, sheet, 3..=8, 1..=7), before);

    // Saved again, its parts are replaced, not added to.
    let (parts, _) = save_and_reopen(&again, "pivot_again");
    assert_eq!(parts.keys().filter(|k| k.starts_with("xl/pivotTables/") && k.ends_with(".xml") && !k.contains("_rels")).count(), 2);
    assert_eq!(part(&parts, "xl/workbook.xml").matches("<pivotCache ").count(), 2);
}

#[test]
fn pivot_tables_written_by_another_program_are_taken_over() {
    // Saved by LibreOffice from Gridwork's own: one shared cache with its records.
    let path = corpus("pivots_libreoffice.xlsx");
    assert_eq!(scan(&path)["unsupported"], json!([]));
    let b = open_corpus("pivots_libreoffice.xlsx");
    let on = |sheet: u32| b.run(json!({"op": "layout", "sheet": sheet}))["pivots"].as_array().unwrap().len();
    assert_eq!((on(0), on(1)), (1, 1));
    let filtered = b.run(json!({"op": "pivot_info", "id": 1}))["pivot"].clone();
    assert_eq!(filtered["filters"], json!(["Region"]));
    assert_eq!(filtered["hidden"], json!({"Region": ["North", "West"]}));
    assert_eq!(filtered["values"][0]["summary"], "count");
    let mut before = grid(&b, 0, 1..=6, 7..=8);
    assert_eq!(before[5][0], "Total Result", "LibreOffice's words");
    before[5][0] = "Grand Total".into();
    b.run(json!({"op": "pivot_refresh", "id": 1}));
    assert_eq!(grid(&b, 0, 1..=6, 7..=8), before, "refreshing gives what the file showed");

    // Saved by Gridwork, the records part and the shared cache are replaced by its own.
    let (parts, _) = save_and_reopen(&b, "pivot_lo");
    assert!(!parts.keys().any(|k| k.contains("pivotCacheRecords")));
    assert_eq!(parts.keys().filter(|k| k.starts_with("xl/pivotCache/pivotCacheDefinition")).count(), 2);
}

/// Builds the workbook `tests/corpus/xls_source.xlsx` is made from; LibreOffice saves it as
/// `features.xls`. Run with `cargo test make_xls_source -- --ignored`.
#[test]
#[ignore]
fn make_xls_source() {
    let b = Book::new();
    b.run(json!({"op": "rename_sheet", "sheet": 0, "name": "Data"}));
    b.run(json!({"op": "new_sheet"}));
    b.run(json!({"op": "rename_sheet", "sheet": 1, "name": "My Sheet"}));
    b.run(json!({"op": "new_sheet"}));
    b.run(json!({"op": "rename_sheet", "sheet": 2, "name": "2024"}));
    b.run(json!({"op": "set_inputs", "sheet": 1, "cells": [[2, 2, "21"]]}));
    b.run(json!({"op": "set_inputs", "sheet": 2, "cells": [[1, 1, "1"], [2, 1, "2"], [3, 1, "3"]]}));
    let mut cells = vec![];
    for (c, h) in ["Item", "Qty", "Price", "Total", "Note"].iter().enumerate() {
        cells.push(json!([1, c + 1, h]));
    }
    let items = [("Pens", 4, 1.5), ("Paper", 2, 6.25), ("Ink", 7, 12.0), ("Clips", 1, 0.75), ("Tape", 3, 2.4), ("Glue", 5, 3.1)];
    for (i, (name, q, p)) in items.iter().enumerate() {
        let r = i + 2;
        cells.push(json!([r, 1, name]));
        cells.push(json!([r, 2, q.to_string()]));
        cells.push(json!([r, 3, p.to_string()]));
        cells.push(json!([r, 4, format!("=B{r}*C{r}")]));
    }
    cells.push(json!([2, 5, "He said \"hi\""]));
    let formulas = [
        "=SUM(D2:D7)", "=AVERAGE(B2:B7)", "=MAX(C:C)", "=IF(D9>100,\"big\",\"small\")", "=VLOOKUP(\"Ink\",A2:D7,4,FALSE)",
        "=INDEX(A2:A7,MATCH(MAX(D2:D7),D2:D7,0))", "=SUMPRODUCT(B2:B7,C2:C7)", "='My Sheet'!B2*2", "=SUM('2024'!A1:A3)",
        "=SUM({1,2,3})", "=IFERROR(1/0,\"none\")", "=-B2^2", "=B2%", "=A2&\" x\"&B2", "=COUNTIF(B2:B7,\">3\")", "=Rate*2",
        "=ROUND(PI(),3)", "=DATE(2024,2,29)", "=AND(B2>1,NOT(FALSE))", "=SUMIFS(D2:D7,B2:B7,\">2\")", "=$B$2+B$3+$B4",
    ];
    for (i, f) in formulas.iter().enumerate() {
        cells.push(json!([9 + i, 7, f]));
    }
    cells.push(json!([12, 1, "Merged title"]));
    cells.push(json!([13, 1, "2024-03-15"]));
    cells.push(json!([14, 1, "0.125"]));
    cells.push(json!([15, 1, "A long note that wraps inside its cell"]));
    cells.push(json!([16, 1, "TRUE"]));
    cells.push(json!([17, 1, "Hidden row"]));
    b.run(json!({"op": "set_inputs", "sheet": 0, "cells": cells}));
    b.run(json!({"op": "name_new", "name": "Rate", "scope": null, "formula": "Data!$B$2"}));
    let header = area(0, 1, 1, 5, 1);
    b.run(json!({"op": "style", "area": header, "path": "font.b", "value": "true"}));
    b.run(json!({"op": "style", "area": header, "path": "fill.color", "value": "#DDEBF7"}));
    b.run(json!({"op": "border", "area": header, "border": {"item": {"style": "medium", "color": "#1F4E79"}, "type": "Bottom"}}));
    b.run(json!({"op": "style", "area": area(0, 2, 3, 2, 6), "path": "num_fmt", "value": "$#,##0.00"}));
    b.run(json!({"op": "style", "area": area(0, 13, 1, 1, 1), "path": "num_fmt", "value": "yyyy-mm-dd"}));
    b.run(json!({"op": "style", "area": area(0, 14, 1, 1, 1), "path": "num_fmt", "value": "0.0%"}));
    b.run(json!({"op": "style", "area": area(0, 15, 1, 1, 1), "path": "alignment.wrap_text", "value": "true"}));
    b.run(json!({"op": "style", "area": area(0, 12, 1, 3, 1), "path": "alignment.horizontal", "value": "center"}));
    b.run(json!({"op": "style", "area": area(0, 5, 2, 1, 1), "path": "font.i", "value": "true"}));
    b.run(json!({"op": "style", "area": area(0, 5, 2, 1, 1), "path": "font.color", "value": "#C00000"}));
    b.run(json!({"op": "merge", "area": area(0, 12, 1, 3, 1), "mode": "merge"}));
    b.run(json!({"op": "freeze", "sheet": 0, "rows": 1, "columns": 1}));
    b.run(json!({"op": "column_widths", "sheet": 0, "start": 1, "end": 1, "width": 180.0}));
    b.run(json!({"op": "column_widths", "sheet": 0, "start": 5, "end": 5, "width": 140.0}));
    b.run(json!({"op": "row_heights", "sheet": 0, "start": 15, "end": 15, "height": 48.0}));
    b.run(json!({"op": "hide_rows", "sheet": 0, "start": 17, "end": 17, "hidden": true}));
    let link = json!({"type": "External", "target": "https://example.com/", "tooltip": null});
    b.run(json!({"op": "set_link", "sheet": 0, "row": 18, "column": 1, "link": link, "label": "Example"}));
    save_parts(&b, "xls_source");
    std::fs::copy(std::env::temp_dir().join("gridwork_preserve_xls_source.xlsx"), "tests/corpus/xls_source.xlsx").unwrap();
}

/// Opens an .xls (one Gridwork can't save over), as the app does.
fn open_xls(path: &std::path::Path) -> (Book, Vec<String>) {
    let p = CString::new(path.to_str().unwrap()).unwrap();
    let mut notes: *mut c_char = ptr::null_mut();
    let mut error: *mut c_char = ptr::null_mut();
    let wb = unsafe { gw_workbook_load_xls(p.as_ptr(), &mut notes, &mut error) };
    assert!(!wb.is_null(), "load failed: {}", unsafe { CStr::from_ptr(error).to_string_lossy() });
    let notes: Vec<String> = serde_json::from_str(&unsafe { CStr::from_ptr(notes).to_string_lossy() }).unwrap();
    (Book(wb), notes)
}

/// Prints what an .xls turns into: `XLS=path cargo test dump_xls -- --ignored --nocapture`.
#[test]
#[ignore]
fn dump_xls() {
    let path = std::path::PathBuf::from(std::env::var("XLS").unwrap());
    let converted = crate::xls::convert(&std::fs::read(&path).unwrap()).unwrap();
    std::fs::write(path.with_extension("converted.xlsx"), &converted.xlsx).unwrap();
    let (b, notes) = open_xls(&path);
    println!("left out: {notes:?}");
    let counts: Vec<String> = crate::xls::record_counts(&std::fs::read(&path).unwrap()).iter().map(|(t, n)| format!("{t:04X}×{n}")).collect();
    println!("records: {}", counts.join(" "));
    let sheets = b.run(json!({"op": "sheets"}));
    for (i, s) in sheets.as_array().unwrap().iter().enumerate() {
        let extent = b.run(json!({"op": "extent", "sheet": i}));
        println!("== {} {extent}", s["name"]);
        let (rows, cols) = (extent["max_row"].as_i64().unwrap_or(0).min(40) as i32, extent["max_column"].as_i64().unwrap_or(0).min(12) as i32);
        for r in 1..=rows {
            for c in 1..=cols {
                let input = b.input(i as u32, r, c);
                if !input.is_empty() {
                    println!("{}{r}: {input}  →  {}", crate::xls::test_column(c), b.shown(i as u32, r, c));
                }
            }
        }
    }
}

#[test]
fn xls_workbooks_are_read_with_formulas_formatting_and_layout() {
    // LibreOffice's .xls of xls_source.xlsx (see make_xls_source).
    let (b, left_out) = open_xls(&corpus("features.xls"));
    assert!(left_out.is_empty(), "{left_out:?}");
    let names: Vec<String> = b.run(json!({"op": "sheets"})).as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, ["Data", "My Sheet", "2024"]);

    // Formulas: shared and array ones, 3-D references, quoted sheets, names, constants.
    for (row, formula, shown) in [
        (9, "=SUM(D2:D7)", "125.95"),
        (11, "=MAX(C:C)", "12"),
        (14, "=INDEX(A2:A7,MATCH(MAX(D2:D7),D2:D7,0))", "Ink"),
        (16, "='My Sheet'!B2*2", "42"),
        (17, "=SUM('2024'!A1:A3)", "6"),
        (18, "=SUM({1,2,3})", "6"),
        (19, "=IFERROR(1/0,\"none\")", "none"),
        (22, "=A2&\" x\"&B2", "Pens x4"),
        (24, "=Rate*2", "8"),
        (28, "=SUMIFS(D2:D7,B2:B7,\">2\")", "112.7"),
        (29, "=$B$2+B$3+$B4", "13"),
    ] {
        assert_eq!(b.input(0, row, 7), formula, "G{row}");
        assert_eq!(b.shown(0, row, 7), shown, "G{row}");
    }
    assert_eq!(b.input(0, 7, 4), "=B7*C7", "a shared formula, made relative to its cell");
    assert_eq!(b.text(0, 2, 5), "He said \"hi\"");

    // Formatting
    let (cell, style) = b.rendered(0, 1, 1);
    assert_eq!((cell["t"].as_str(), &style["b"], &style["bg"]), (Some("Item"), &json!(true), &json!("#DDEBF7")));
    assert_eq!(style["bb"]["s"], "medium");
    assert_eq!(b.shown(0, 2, 3), "$1.50");
    assert_eq!(b.shown(0, 14, 1), "12.5%");
    assert_eq!(b.shown(0, 13, 1), "2024-03-15");
    let (_, red) = b.rendered(0, 5, 2);
    assert_eq!((&red["i"], &red["fc"]), (&json!(true), &json!("#C00000")));

    // Layout
    let layout = b.run(json!({"op": "layout", "sheet": 0}));
    // (LibreOffice leaves frozen panes out of .xls files it converts headless.)
    assert_eq!(layout["merged"], json!([[12, 1, 3, 1]]), "A12:C12");
    assert!(layout["rows"].as_array().unwrap().iter().any(|r| r[0] == 17 && r[2] == true), "row 17 is hidden");
    assert_eq!(b.run(json!({"op": "link", "sheet": 0, "row": 18, "column": 1}))["target"], "https://example.com/");

    // Saved, it is an ordinary .xlsx.
    let (_, again) = save_and_reopen(&b, "from_xls");
    assert_eq!(again.input(0, 16, 7), "='My Sheet'!B2*2");
    assert_eq!(again.shown(0, 2, 3), "$1.50");
}
