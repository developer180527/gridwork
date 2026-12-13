//! File-level helpers: what an .xlsx holds that saving through IronCalc would drop,
//! and writing a sheet as delimited text.

use std::collections::BTreeSet;
use std::io::Read;

use serde_json::{json, Value};

use ironcalc_base::UserModel;

/// Parts of the package that saving cannot keep right. Everything else a workbook
/// holds is carried over from the original file when it is saved (see preserve.rs);
/// these either point at cells from places that are not moved with edits (slicers),
/// need data IronCalc rewrites (links to other workbooks), or are
/// sheets IronCalc does not keep.
const UNSUPPORTED_PARTS: &[(&str, &str)] = &[
    ("xl/externalLinks/", "Links to other workbooks"),
    ("xl/slicers/", "Slicers"),
    ("xl/slicerCaches/", "Slicers"),
    ("xl/timelines/", "Timelines"),
    ("xl/timelineCaches/", "Timelines"),
    ("xl/embeddings/", "Embedded objects"),
    ("xl/activeX/", "Controls"),
    ("xl/ctrlProps/", "Controls"),
    ("xl/connections.xml", "Data connections"),
    ("xl/queryTables/", "Data connections"),
    ("xl/chartsheets/", "Chart sheets"),
    ("xl/dialogsheets/", "Dialog sheets"),
    ("xl/macrosheets/", "Macro sheets"),
];

/// Worksheet markup saving cannot keep right.
const UNSUPPORTED_SHEET_TAGS: &[(&str, &str)] = &[("<scenarios", "Scenarios"), ("<oleObjects", "Embedded objects"), ("<controls", "Controls")];

const UNSUPPORTED_WORKBOOK_TAGS: &[(&str, &str)] = &[("<externalReferences", "Links to other workbooks")];

/// `{"unsupported": [names]}`: features in the file that saving would lose or break.
pub fn scan_xlsx(path: &str) -> Result<Value, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("not an xlsx file: {e}"))?;
    let mut found = BTreeSet::new();
    let mut pivots = false;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.to_string();
        pivots |= name.starts_with("xl/pivotTables/") || name.starts_with("xl/pivotCache/");
        for (prefix, feature) in UNSUPPORTED_PARTS {
            if name.starts_with(prefix) {
                found.insert(*feature);
            }
        }
        let tags = if name.starts_with("xl/worksheets/") && name.ends_with(".xml") {
            UNSUPPORTED_SHEET_TAGS
        } else if name == "xl/workbook.xml" {
            UNSUPPORTED_WORKBOOK_TAGS
        } else {
            continue;
        };
        let mut xml = String::new();
        entry.read_to_string(&mut xml).map_err(|e| e.to_string())?;
        for (tag, feature) in tags {
            if xml.contains(tag) {
                found.insert(*feature);
            }
        }
    }
    // Pivot tables are kept when Gridwork can redo every one of them.
    if pivots {
        let parts = crate::xmlparts::read_zip(&std::fs::read(path).map_err(|e| e.to_string())?)?;
        if !crate::pivots_file::understood(&parts) {
            found.insert("Pivot tables");
        }
    }
    Ok(json!({ "unsupported": found.into_iter().collect::<Vec<_>>() }))
}

/// One sheet as delimited text, cells as they are displayed (as Excel does). Fields with the
/// delimiter, quotes or line breaks are quoted. Rows end with `line_end`.
pub fn export_delimited(model: &UserModel, sheet: u32, delimiter: char, line_end: &str) -> Result<String, String> {
    let ws = model.get_model().workbook.worksheet(sheet)?;
    if ws.sheet_data.is_empty() {
        return Ok(String::new());
    }
    let d = ws.dimension();
    let mut out = String::new();
    for row in 1..=d.max_row {
        let mut fields = Vec::with_capacity(d.max_column as usize);
        for column in 1..=d.max_column {
            let text = model.get_formatted_cell_value(sheet, row, column)?;
            let needs_quotes = text.contains(delimiter) || text.contains('"') || text.contains('\n') || text.contains('\r');
            fields.push(if needs_quotes { format!("\"{}\"", text.replace('"', "\"\"")) } else { text });
        }
        out.push_str(&fields.join(&delimiter.to_string()));
        out.push_str(line_end);
    }
    Ok(out)
}
