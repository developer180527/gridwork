//! Tables and filters in .xlsx files: read into tables.rs's state when a file is
//! opened, written from it when the workbook is saved.
//!
//! A table read from a file is written back over its own XML, so what Gridwork doesn't
//! model (calculated column formulas, cell formats, extensions) stays; new tables get
//! new parts.

use std::collections::{BTreeMap, HashMap};

use ironcalc_base::Model;

use crate::preserve::SHEET_ORDER;
use crate::tables::{Column, Condition, Criteria, Filter, Rect, State, Table, DEFAULT_STYLE};
use crate::xmlparts::*;

const TABLE_KIND: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/table";
const TABLE_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml";
const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

// MARK: - Reading

/// Worksheet part of each sheet id, from the workbook and its relationships.
pub(crate) fn sheet_parts(parts: &Parts) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    let Some(pkg) = text(parts, "_rels/.rels") else { return out };
    let Some(wb) = parse_rels(&pkg).into_iter().find(|r| r.short_kind() == "officeDocument").map(|r| resolve("", &r.target)) else { return out };
    let (Some(xml), rels) = (text(parts, &wb), parse_rels(&text(parts, &rels_path(&wb)).unwrap_or_default())) else { return out };
    let Ok(elements) = all_elements(&xml) else { return out };
    for e in elements.iter().filter(|e| local(&e.name) == "sheet") {
        let tag = &xml[e.start..e.tag_end];
        let Some(id) = attr(tag, "sheetId").and_then(|v| v.parse().ok()) else { continue };
        let rid = attrs(tag).into_iter().find(|(k, _)| k.ends_with(":id")).map(|(_, v)| v);
        if let Some(rel) = rid.and_then(|rid| rels.iter().find(|r| r.id == rid).cloned()) {
            out.insert(id, resolve(&wb, &rel.target));
        }
    }
    out
}

/// The tables and sheet filters of a file.
pub fn read(parts: &Parts, model: &Model) -> State {
    let mut state = State::default();
    let paths = sheet_parts(parts);
    for ws in &model.workbook.worksheets {
        let Some(part) = paths.get(&ws.sheet_id) else { continue };
        let Some(xml) = text(parts, part) else { continue };
        let Ok(doc) = parse_doc(&xml) else { continue };
        // Its data validation rules.
        if let Some(dv) = doc.children.iter().find(|c| local(&c.name) == "dataValidations") {
            state.validations.extend(crate::validation::read_sheet(&xml[dv.start..dv.end], ws.sheet_id));
        }
        // The sheet's filter.
        if let Some(af) = doc.children.iter().find(|c| local(&c.name) == "autoFilter") {
            if let Some(filter) = read_filter(&xml[af.start..af.end]) {
                state.filters.insert(ws.sheet_id, filter);
            }
        }
        // Its tables.
        for rel in parse_rels(&text(parts, &rels_path(part)).unwrap_or_default()) {
            if rel.short_kind() != "table" || rel.external {
                continue;
            }
            let path = resolve(part, &rel.target);
            if let Some(table) = text(parts, &path).and_then(|t| read_table(&t, ws.sheet_id, &path)) {
                state.tables.push(table);
            }
        }
    }
    state.next_id = state.tables.iter().map(|t| t.id).max().unwrap_or(0);
    state.charts = crate::charts_file::read(parts, model);
    state.pivots = crate::pivots_file::read(parts, model);
    state
}

fn read_filter(xml: &str) -> Option<Filter> {
    let doc = parse_doc(xml).ok()?;
    let range = Rect::parse(&attr(&xml[..doc.root.tag_end], "ref")?)?;
    let mut columns = BTreeMap::new();
    for fc in doc.children.iter().filter(|c| local(&c.name) == "filterColumn") {
        let frag = &xml[fc.start..fc.end];
        let Some(id) = attr(&xml[fc.start..fc.tag_end], "colId").and_then(|v| v.parse::<i32>().ok()) else { continue };
        if let Some(c) = read_criteria(frag) {
            columns.insert(id, c);
        }
    }
    Some(Filter { range, columns })
}

fn read_criteria(column: &str) -> Option<Criteria> {
    let doc = parse_doc(column).ok()?;
    let kept = || Some(Criteria::Kept { xml: column[doc.root.tag_end..doc.content_end].to_string() });
    let child = doc.children.first()?;
    let frag = &column[child.start..child.end];
    let tag = &column[child.start..child.tag_end];
    match local(&child.name) {
        "filters" => {
            let inner = parse_doc(frag).ok()?;
            if inner.children.iter().any(|c| local(&c.name) != "filter") {
                return kept(); // date groups
            }
            let values = inner.children.iter().filter_map(|c| attr(&frag[c.start..c.tag_end], "val")).collect();
            let blanks = matches!(attr(tag, "blank").as_deref(), Some("1" | "true"));
            Some(Criteria::Values { values, blanks })
        }
        "customFilters" => {
            let inner = parse_doc(frag).ok()?;
            let conditions: Vec<Condition> = inner
                .children
                .iter()
                .map(|c| {
                    let t = &frag[c.start..c.tag_end];
                    let op = match attr(t, "operator").as_deref() {
                        None | Some("equal") => "equal",
                        Some("notEqual") => "not_equal",
                        Some("greaterThan") => "greater",
                        Some("greaterThanOrEqual") => "greater_or_equal",
                        Some("lessThan") => "less",
                        Some("lessThanOrEqual") => "less_or_equal",
                        Some(_) => "equal",
                    };
                    plain_condition(op, &attr(t, "val").unwrap_or_default())
                })
                .collect();
            let and = matches!(attr(tag, "and").as_deref(), Some("1" | "true"));
            let mut it = conditions.into_iter();
            let first = it.next()?;
            Some(Criteria::Condition { first, second: it.next(), and })
        }
        _ => kept(),
    }
}

/// "abc*" and the like back to begins / ends / contains, as the filter menu offers them.
fn plain_condition(op: &str, value: &str) -> Condition {
    let special = |s: &str| s.contains(['*', '?', '~']);
    let make = |op: &str, v: &str| Condition { op: op.into(), value: v.replace("~*", "*").replace("~?", "?").replace("~~", "~") };
    if op == "equal" || op == "not_equal" {
        let inner_plain = |v: &str| !special(&v.replace("~*", "").replace("~?", "").replace("~~", ""));
        if let Some(v) = value.strip_prefix('*').and_then(|v| v.strip_suffix('*')).filter(|v| !v.ends_with('~') && inner_plain(v)) {
            return make(if op == "equal" { "contains" } else { "not_contains" }, v);
        }
        if op == "equal" {
            if let Some(v) = value.strip_suffix('*').filter(|v| !v.ends_with('~') && inner_plain(v)) {
                return make("begins", v);
            }
            if let Some(v) = value.strip_prefix('*').filter(|v| inner_plain(v)) {
                return make("ends", v);
            }
        }
    }
    Condition { op: op.into(), value: value.into() }
}

fn read_table(xml: &str, sheet: u32, path: &str) -> Option<Table> {
    let doc = parse_doc(xml).ok()?;
    let root = &xml[doc.root.start..doc.root.tag_end];
    let range = Rect::parse(&attr(root, "ref")?)?;
    let name = attr(root, "displayName").or_else(|| attr(root, "name"))?;
    let header = attr(root, "headerRowCount").map(|v| v != "0").unwrap_or(true);
    let totals = attr(root, "totalsRowCount").map(|v| v != "0").unwrap_or(false);
    let mut columns = Vec::new();
    let mut style = (DEFAULT_STYLE.to_string(), false, false, true, false);
    let mut filter = BTreeMap::new();
    let mut buttons = false;
    for c in &doc.children {
        let frag = &xml[c.start..c.end];
        match local(&c.name) {
            "autoFilter" => {
                buttons = true;
                filter = read_filter(frag).map(|f| f.columns).unwrap_or_default();
            }
            "tableColumns" => {
                let d = parse_doc(frag).ok()?;
                for tc in &d.children {
                    let t = &frag[tc.start..tc.tag_end];
                    columns.push(Column {
                        id: attr(t, "id").and_then(|v| v.parse().ok()).unwrap_or(0),
                        name: attr(t, "name").unwrap_or_default(),
                        totals_function: attr(t, "totalsRowFunction"),
                        totals_label: attr(t, "totalsRowLabel"),
                    });
                }
            }
            "tableStyleInfo" => {
                let t = &xml[c.start..c.tag_end];
                let on = |k: &str| matches!(attr(t, k).as_deref(), Some("1" | "true"));
                style = (attr(t, "name").unwrap_or_else(|| DEFAULT_STYLE.into()), on("showFirstColumn"), on("showLastColumn"), on("showRowStripes"), on("showColumnStripes"));
            }
            _ => {}
        }
    }
    Some(Table {
        id: attr(root, "id").and_then(|v| v.parse().ok()).unwrap_or(0),
        name,
        sheet,
        range,
        header,
        totals,
        style: style.0,
        first_column: style.1,
        last_column: style.2,
        banded_rows: style.3,
        banded_columns: style.4,
        buttons: buttons && header,
        columns,
        filter,
        part: Some(path.to_string()),
    })
}

// MARK: - Writing

fn filter_xml(range: Rect, columns: &BTreeMap<i32, Criteria>) -> String {
    let mut out = format!("<autoFilter ref=\"{}\"", range.a1());
    if columns.is_empty() {
        out.push_str("/>");
        return out;
    }
    out.push('>');
    for (id, c) in columns {
        let inner = match c {
            Criteria::Values { values, blanks } => {
                let items: String = values.iter().map(|v| format!("<filter val=\"{}\"/>", escape(v))).collect();
                format!("<filters{}>{items}</filters>", if *blanks { " blank=\"1\"" } else { "" })
            }
            Criteria::Condition { first, second, and } => {
                let items: String = std::iter::once(first).chain(second.iter()).map(condition_xml).collect();
                format!("<customFilters{}>{items}</customFilters>", if *and && second.is_some() { " and=\"1\"" } else { "" })
            }
            Criteria::Kept { xml } => xml.clone(),
        };
        out.push_str(&format!("<filterColumn colId=\"{id}\">{inner}</filterColumn>"));
    }
    out.push_str("</autoFilter>");
    out
}

fn condition_xml(c: &Condition) -> String {
    let wild = |v: &str| v.replace('~', "~~").replace('*', "~*").replace('?', "~?");
    let (op, val) = match c.op.as_str() {
        "not_equal" => (Some("notEqual"), c.value.clone()),
        "greater" => (Some("greaterThan"), c.value.clone()),
        "greater_or_equal" => (Some("greaterThanOrEqual"), c.value.clone()),
        "less" => (Some("lessThan"), c.value.clone()),
        "less_or_equal" => (Some("lessThanOrEqual"), c.value.clone()),
        "begins" => (None, format!("{}*", wild(&c.value))),
        "ends" => (None, format!("*{}", wild(&c.value))),
        "contains" => (None, format!("*{}*", wild(&c.value))),
        "not_contains" => (Some("notEqual"), format!("*{}*", wild(&c.value))),
        _ => (None, c.value.clone()),
    };
    match op {
        Some(op) => format!("<customFilter operator=\"{op}\" val=\"{}\"/>", escape(&val)),
        None => format!("<customFilter val=\"{}\"/>", escape(&val)),
    }
}

fn style_xml(t: &Table) -> String {
    format!(
        "<tableStyleInfo name=\"{}\" showFirstColumn=\"{}\" showLastColumn=\"{}\" showRowStripes=\"{}\" showColumnStripes=\"{}\"/>",
        escape(&t.style),
        t.first_column as u8,
        t.last_column as u8,
        t.banded_rows as u8,
        t.banded_columns as u8
    )
}

fn column_xml(c: &Column, original: Option<&str>) -> String {
    let mut tag = match original {
        Some(o) => o.to_string(),
        None => format!("<tableColumn id=\"{}\" name=\"\"/>", c.id),
    };
    let tag_end = tag.find('>').map(|i| i + 1).unwrap_or(tag.len());
    let mut open = tag[..tag_end].to_string();
    open = set_attr(&open, "name", &c.name);
    for (key, value) in [("totalsRowFunction", &c.totals_function), ("totalsRowLabel", &c.totals_label)] {
        open = match value {
            Some(v) => set_attr(&open, key, v),
            None => remove_attribute(&open, key),
        };
    }
    tag.replace_range(..tag_end, &open);
    tag
}

fn remove_attribute(tag: &str, key: &str) -> String {
    match attr_range(tag, key) {
        Some((vs, ve)) => {
            let start = tag[..vs].rfind(&format!(" {key}=")).unwrap_or(vs);
            format!("{}{}", &tag[..start], &tag[ve + 1..])
        }
        None => tag.to_string(),
    }
}

/// The table's XML: over its original, if it has one.
fn table_xml(t: &Table, original: Option<&str>) -> Result<String, String> {
    let filter_range = Rect { r2: t.range.r2 - t.totals as i32, ..t.range };
    let auto_filter = if t.buttons && t.header { filter_xml(filter_range, &t.filter) } else { String::new() };
    let Some(original) = original else {
        let columns: String = t.columns.iter().map(|c| column_xml(c, None)).collect();
        return Ok(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<table xmlns=\"{MAIN_NS}\" id=\"{}\" name=\"{n}\" displayName=\"{n}\" ref=\"{}\"{}{}>{auto_filter}<tableColumns count=\"{}\">{columns}</tableColumns>{}</table>",
            t.id,
            t.range.a1(),
            if t.header { "" } else { " headerRowCount=\"0\"" },
            if t.totals { " totalsRowCount=\"1\"" } else { "" },
            t.columns.len(),
            style_xml(t),
            n = escape(&t.name),
        ));
    };
    let doc = parse_doc(original)?;
    let mut root = original[doc.root.start..doc.root.tag_end].to_string();
    root = set_attr(&root, "ref", &t.range.a1());
    root = set_attr(&root, "name", &t.name);
    root = set_attr(&root, "displayName", &t.name);
    root = if t.totals { set_attr(&root, "totalsRowCount", "1") } else { remove_attribute(&root, "totalsRowCount") };
    root = remove_attribute(&root, "totalsRowShown");
    let mut body = String::new();
    let mut wrote_filter = false;
    let mut wrote_style = false;
    for c in &doc.children {
        let frag = &original[c.start..c.end];
        match local(&c.name) {
            "autoFilter" => {
                body.push_str(&auto_filter);
                wrote_filter = true;
            }
            // Its range would be out of date; it is only a record of the last sort.
            "sortState" => {}
            "tableColumns" => {
                if !wrote_filter {
                    body.push_str(&auto_filter);
                    wrote_filter = true;
                }
                let d = parse_doc(frag)?;
                let by_id: HashMap<u32, &str> = d
                    .children
                    .iter()
                    .filter_map(|tc| Some((attr(&frag[tc.start..tc.tag_end], "id")?.parse().ok()?, &frag[tc.start..tc.end])))
                    .collect();
                let items: String = t.columns.iter().map(|col| column_xml(col, by_id.get(&col.id).copied())).collect();
                body.push_str(&format!("<tableColumns count=\"{}\">{items}</tableColumns>", t.columns.len()));
            }
            "tableStyleInfo" => {
                body.push_str(&style_xml(t));
                wrote_style = true;
            }
            "extLst" if !wrote_style => {
                body.push_str(&style_xml(t));
                wrote_style = true;
                body.push_str(frag);
            }
            _ => body.push_str(frag),
        }
    }
    if !wrote_style {
        body.push_str(&style_xml(t));
    }
    Ok(format!("{}{root}{body}{}", &original[..doc.root.start], &original[doc.content_end..]))
}

/// Puts `fragment` among the worksheet's children in schema order.
pub(crate) fn insert_child(xml: &str, name: &str, fragment: &str) -> Result<String, String> {
    let rank = |n: &str| SHEET_ORDER.iter().position(|x| *x == n).unwrap_or(SHEET_ORDER.len());
    let doc = parse_doc(xml)?;
    let mine = rank(name);
    let at = doc.children.iter().find(|c| rank(local(&c.name)) > mine).map(|c| c.start).unwrap_or(doc.content_end);
    Ok(format!("{}{fragment}{}", &xml[..at], &xml[at..]))
}

/// The prefix the worksheet uses for relationship ids, declaring it if needed.
pub(crate) fn rel_prefix(xml: &str) -> Result<(String, String), String> {
    let doc = parse_doc(xml)?;
    let root = &xml[doc.root.start..doc.root.tag_end];
    for (k, v) in attrs(root) {
        if v == REL_NS {
            if let Some(p) = k.strip_prefix("xmlns:") {
                return Ok((p.to_string(), xml.to_string()));
            }
        }
    }
    let new_root = set_attr(root, "xmlns:r", REL_NS);
    Ok(("r".into(), format!("{}{new_root}{}", &xml[..doc.root.start], &xml[doc.root.tag_end..])))
}

/// Writes the state's filters and tables into a saved package.
pub fn write(out: &mut Parts, model: &Model, state: &State, original: Option<&Parts>) -> Result<(), String> {
    if state.is_empty() {
        return Ok(());
    }
    let mut types = ContentTypes::parse(&text(out, "[Content_Types].xml").unwrap_or_default());
    let mut used_paths: Vec<String> = state.tables.iter().filter_map(|t| t.part.clone()).collect();
    let mut next_part = 1;
    for (index, ws) in model.workbook.worksheets.iter().enumerate() {
        let part = format!("xl/worksheets/sheet{}.xml", index + 1);
        let Some(mut xml) = text(out, &part) else { continue };
        if let Some(f) = state.filters.get(&ws.sheet_id) {
            xml = insert_child(&xml, "autoFilter", &filter_xml(f.range, &f.columns))?;
        }
        let rules: Vec<_> = state.validations.iter().filter(|v| v.sheet == ws.sheet_id).collect();
        if let Some(dv) = crate::validation::sheet_xml(&rules) {
            xml = insert_child(&xml, "dataValidations", &dv)?;
        }
        let tables: Vec<&Table> = state.tables.iter().filter(|t| t.sheet == ws.sheet_id).collect();
        if !tables.is_empty() {
            let mut rels = parse_rels(&text(out, &rels_path(&part)).unwrap_or_default());
            let (prefix, with_ns) = rel_prefix(&xml)?;
            xml = with_ns;
            let mut items = String::new();
            for t in tables {
                let path = match t.part.clone() {
                    Some(p) => p,
                    None => loop {
                        let candidate = format!("xl/tables/table{next_part}.xml");
                        next_part += 1;
                        if !used_paths.contains(&candidate) && !out.contains_key(&candidate) {
                            used_paths.push(candidate.clone());
                            break candidate;
                        }
                    },
                };
                let source = t.part.as_ref().and_then(|p| original.and_then(|o| text(o, p)));
                out.insert(path.clone(), table_xml(t, source.as_deref())?.into_bytes());
                types.set_override(&path, TABLE_TYPE);
                let mut k = rels.len() + 1;
                while rels.iter().any(|r| r.id == format!("rId{k}")) {
                    k += 1;
                }
                let id = format!("rId{k}");
                rels.push(Rel { id: id.clone(), kind: TABLE_KIND.into(), target: relative(&part, &path), external: false });
                items.push_str(&format!("<tablePart {prefix}:id=\"{id}\"/>"));
            }
            let count = items.matches("<tablePart ").count();
            xml = insert_child(&xml, "tableParts", &format!("<tableParts count=\"{count}\">{items}</tableParts>"))?;
            out.insert(rels_path(&part), write_rels(&rels).into_bytes());
        }
        out.insert(part, xml.into_bytes());
    }
    out.insert("[Content_Types].xml".into(), types.write().into_bytes());
    Ok(())
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn conditions_round_trip_through_wildcards() {
        for (op, v) in [("begins", "ab"), ("ends", "z"), ("contains", "a*b"), ("not_contains", "q"), ("greater", "5"), ("equal", "x?y")] {
            let c = Condition { op: op.into(), value: v.into() };
            let xml = format!("<filterColumn colId=\"0\"><customFilters>{}</customFilters></filterColumn>", condition_xml(&c));
            let Some(Criteria::Condition { first, .. }) = read_criteria(&xml) else { panic!("{xml}") };
            assert_eq!((first.op.as_str(), first.value.as_str()), (op, v), "{xml}");
        }
    }
}
