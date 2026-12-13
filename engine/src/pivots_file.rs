//! Pivot tables in .xlsx files.
//!
//! Excel keeps a pivot table as two parts: a cache definition (where the data is and
//! the items of each field) linked from the workbook, and a table definition (which
//! fields go where) linked from its sheet. The cells it shows are ordinary cells.
//!
//! Reading takes the definitions Gridwork can redo. If any pivot table in a file uses
//! what it can't (grouped dates, calculated fields, "show values as", outside data), none
//! are read: the file's pivot parts are carried as they were and saving reports them
//! (files.rs). Writing replaces every pivot part with fresh ones from the state, in
//! tabular form. The cache is written without its records and marked to refresh when
//! opened, so Excel rebuilds it from the data.

use std::collections::BTreeMap;

use ironcalc_base::cell::CellValue;
use ironcalc_base::{Model, UserModel};

use crate::charts::reference;
use crate::charts_file::Tree;
use crate::pivots::{compute, read_source, Grid, Item, Line, Pivot, Summary, ValueField, DEFAULT_STYLE};
use crate::tables::{Rect, State};
use crate::tables_file::sheet_parts;
use crate::xmlparts::*;

const PIVOT_KIND: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotTable";
const CACHE_KIND: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotCacheDefinition";
const PIVOT_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotTable+xml";
const CACHE_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml";
const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// CT_Workbook child order, for placing <pivotCaches>.
const WORKBOOK_ORDER: &[&str] = &[
    "fileVersion", "fileSharing", "workbookPr", "workbookProtection", "bookViews", "sheets", "functionGroups",
    "externalReferences", "definedNames", "calcPr", "oleSize", "customWorkbookViews", "pivotCaches", "smartTagPr",
    "smartTagTypes", "webPublishing", "fileRecoveryPr", "webPublishObjects", "extLst",
];

// MARK: - Reading

#[derive(Debug, Clone)]
enum Shared {
    Text(String),
    Number(f64),
    Bool(bool),
    Missing,
    Other(String),
}

enum CacheSource {
    Range { sheet: String, rect: Rect },
    Name(String),
}

struct Cache {
    source: CacheSource,
    fields: Vec<(String, Vec<Shared>)>,
}

struct PivotField {
    axis: Option<String>,
    /// (item index into the cache's shared items, hidden)
    items: Vec<(usize, bool)>,
    default_subtotal: bool,
}

struct Definition {
    name: String,
    location: Rect,
    fields: Vec<PivotField>,
    rows: Vec<i64>,
    columns: Vec<i64>,
    pages: Vec<(usize, Option<usize>)>,
    data: Vec<(String, usize, Summary)>,
    row_grand: bool,
    col_grand: bool,
    style: String,
}

fn yes(v: Option<String>, default: bool) -> bool {
    v.map_or(default, |v| v == "1" || v == "true")
}

fn parse_cache(xml: &str) -> Option<Cache> {
    let t = Tree::new(xml)?;
    let root = 0;
    let source = t.kid(root, "cacheSource")?;
    if t.attr(source, "type").as_deref() != Some("worksheet") {
        return None;
    }
    let ws = t.kid(source, "worksheetSource")?;
    if t.attr_local(ws, "id").is_some() {
        return None; // data in another workbook
    }
    let source = match (t.attr(ws, "ref"), t.attr(ws, "sheet"), t.attr(ws, "name")) {
        (Some(r), Some(sheet), _) => CacheSource::Range { sheet, rect: Rect::parse(&r)? },
        (_, _, Some(name)) => CacheSource::Name(name),
        _ => return None,
    };
    let mut fields = Vec::new();
    for f in t.kids(t.kid(root, "cacheFields")?) {
        if t.name(f) != "cacheField" {
            continue;
        }
        if t.attr(f, "formula").is_some() || t.attr(f, "databaseField").as_deref() == Some("0") || t.kid(f, "fieldGroup").is_some() {
            return None;
        }
        let items = t
            .kid(f, "sharedItems")
            .map(|s| {
                t.kids(s)
                    .into_iter()
                    .map(|i| match t.name(i) {
                        "s" => Shared::Text(t.attr(i, "v").unwrap_or_default()),
                        "n" => Shared::Number(t.attr(i, "v").and_then(|v| v.parse().ok()).unwrap_or(0.0)),
                        "b" => Shared::Bool(yes(t.attr(i, "v"), false)),
                        "m" => Shared::Missing,
                        _ => Shared::Other(t.attr(i, "v").unwrap_or_default()),
                    })
                    .collect()
            })
            .unwrap_or_default();
        fields.push((t.attr(f, "name").unwrap_or_default(), items));
    }
    Some(Cache { source, fields })
}

fn parse_definition(xml: &str) -> Option<Definition> {
    let t = Tree::new(xml)?;
    let root = 0;
    if t.kid(root, "calculatedFields").is_some() || t.kid(root, "calculatedItems").is_some() {
        return None;
    }
    let location = Rect::parse(&t.attr(t.kid(root, "location")?, "ref")?)?;
    let mut fields = Vec::new();
    if let Some(pf) = t.kid(root, "pivotFields") {
        for f in t.kids(pf) {
            let mut items = Vec::new();
            if let Some(list) = t.kid(f, "items") {
                for i in t.kids(list) {
                    match t.attr(i, "t").as_deref() {
                        None | Some("data") => {
                            let x = t.attr(i, "x").and_then(|x| x.parse().ok())?;
                            items.push((x, yes(t.attr(i, "h"), false)));
                        }
                        Some("default") => {}
                        // Custom subtotals and the like.
                        Some(_) => return None,
                    }
                }
            }
            fields.push(PivotField { axis: t.attr(f, "axis"), items, default_subtotal: yes(t.attr(f, "defaultSubtotal"), true) });
        }
    }
    let list = |name: &str| -> Vec<i64> {
        t.kid(root, name).map(|l| t.kids(l).into_iter().filter_map(|f| t.attr(f, "x")?.parse().ok()).collect()).unwrap_or_default()
    };
    let rows = list("rowFields");
    let columns = list("colFields");
    let mut pages = Vec::new();
    if let Some(pf) = t.kid(root, "pageFields") {
        for p in t.kids(pf) {
            let fld = t.attr(p, "fld")?.parse().ok()?;
            pages.push((fld, t.attr(p, "item").and_then(|i| i.parse().ok())));
        }
    }
    let mut data = Vec::new();
    if let Some(df) = t.kid(root, "dataFields") {
        for d in t.kids(df) {
            if t.attr(d, "showDataAs").is_some_and(|s| s != "normal") {
                return None;
            }
            let summary = Summary::from_xml(&t.attr(d, "subtotal").unwrap_or_else(|| "sum".into()))?;
            data.push((t.attr(d, "name").unwrap_or_default(), t.attr(d, "fld")?.parse().ok()?, summary));
        }
    }
    let style = t.kid(root, "pivotTableStyleInfo").and_then(|s| t.attr(s, "name")).unwrap_or_else(|| DEFAULT_STYLE.into());
    Some(Definition {
        name: t.attr(root, "name").unwrap_or_else(|| "PivotTable1".into()),
        location,
        fields,
        rows,
        columns,
        pages,
        data,
        row_grand: yes(t.attr(root, "rowGrandTotals"), true),
        col_grand: yes(t.attr(root, "colGrandTotals"), true),
        style,
    })
}

/// Each pivot table of a package: its sheet id, part, definition and cache.
fn pivot_parts(parts: &Parts) -> Vec<(u32, String, Option<Definition>, Option<Cache>)> {
    let mut out = Vec::new();
    let mut sheets: Vec<(u32, String)> = sheet_parts(parts).into_iter().collect();
    sheets.sort();
    for (id, part) in sheets {
        for rel in parse_rels(&text(parts, &rels_path(&part)).unwrap_or_default()) {
            if rel.short_kind() != "pivotTable" || rel.external {
                continue;
            }
            let path = resolve(&part, &rel.target);
            let def = text(parts, &path).and_then(|x| parse_definition(&x));
            let cache = parse_rels(&text(parts, &rels_path(&path)).unwrap_or_default())
                .into_iter()
                .find(|r| r.short_kind() == "pivotCacheDefinition" && !r.external)
                .and_then(|r| text(parts, &resolve(&path, &r.target)))
                .and_then(|x| parse_cache(&x));
            out.push((id, path, def, cache));
        }
    }
    out
}

/// Whether Gridwork can take over every pivot table of a package (none counts).
pub fn understood(parts: &Parts) -> bool {
    let found = pivot_parts(parts);
    // A pivot part no sheet links to is something else's (a slicer's, say).
    let all = parts.keys().filter(|k| k.starts_with("xl/pivotTables/") && k.ends_with(".xml") && !k.contains("/_rels/")).count();
    found.len() == all && found.iter().all(|(_, _, d, c)| d.is_some() && c.is_some())
}

/// The label of a shared item, as the cells show it.
fn label(model: &Model, item: &Shared, sheet: Option<u32>, column: Option<i32>, rows: (i32, i32)) -> String {
    match item {
        Shared::Text(s) | Shared::Other(s) => s.clone(),
        Shared::Bool(b) => if *b { "TRUE".into() } else { "FALSE".into() },
        Shared::Missing => "(blank)".into(),
        Shared::Number(n) => {
            // The text of a cell holding it.
            if let (Some(sheet), Some(column)) = (sheet, column) {
                for row in rows.0..=rows.1 {
                    if matches!(model.get_cell_value_by_index(sheet, row, column), Ok(CellValue::Number(v)) if v == *n) {
                        if let Ok(t) = model.get_formatted_cell_value(sheet, row, column) {
                            return t;
                        }
                    }
                }
            }
            format!("{n}")
        }
    }
}

/// The pivot tables of a file, or none if any can't be taken over.
pub fn read(parts: &Parts, model: &Model) -> Vec<Pivot> {
    let found = pivot_parts(parts);
    if found.iter().any(|(_, _, d, c)| d.is_none() || c.is_none()) {
        return vec![];
    }
    let mut out = Vec::new();
    for (sheet_id, path, def, cache) in found {
        let (Some(def), Some(cache)) = (def, cache) else { continue };
        // Where the data is, for the source and for number labels.
        let (source, at) = match &cache.source {
            CacheSource::Range { sheet, rect } => {
                let index = model.workbook.worksheets.iter().position(|w| w.name.eq_ignore_ascii_case(sheet)).map(|i| i as u32);
                (reference(sheet, rect.r1, rect.c1, rect.r2, rect.c2), index.map(|i| (i, *rect)))
            }
            CacheSource::Name(name) => {
                let Some(t) = model.workbook.tables.get(name).or_else(|| model.workbook.tables.values().find(|t| t.name.eq_ignore_ascii_case(name))) else {
                    return vec![];
                };
                let index = model.workbook.worksheets.iter().position(|w| w.name == t.sheet_name).map(|i| i as u32);
                (t.name.clone(), index.zip(Rect::parse(&t.reference)))
            }
        };
        let name_of = |f: usize| cache.fields.get(f).map(|(n, _)| n.clone());
        let label_of = |f: usize, x: usize| -> Option<String> {
            let item = cache.fields.get(f)?.1.get(x)?;
            let (sheet, column, rows) = match at {
                Some((s, r)) => (Some(s), Some(r.c1 + f as i32), (r.r1 + 1, r.r2)),
                None => (None, None, (0, -1)),
            };
            Some(label(model, item, sheet, column, rows))
        };
        let axis = |list: &[i64]| -> Vec<String> { list.iter().filter(|&&x| x >= 0).filter_map(|&x| name_of(x as usize)).collect() };
        let mut hidden: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (f, pf) in def.fields.iter().enumerate() {
            let Some(name) = name_of(f) else { continue };
            let mut gone: Vec<String> = pf.items.iter().filter(|(_, h)| *h).filter_map(|(x, _)| label_of(f, *x)).collect();
            // A report filter showing one item hides the rest.
            if let Some((_, Some(item))) = def.pages.iter().find(|(fld, _)| *fld == f) {
                gone = pf.items.iter().enumerate().filter(|(i, _)| i != item).filter_map(|(_, (x, _))| label_of(f, *x)).collect();
            }
            if !gone.is_empty() {
                hidden.insert(name, gone);
            }
        }
        let values = def
            .data
            .iter()
            .filter_map(|(caption, fld, summary)| {
                let field = name_of(*fld)?;
                let v = ValueField { field, summary: *summary, name: String::new() };
                let name = if caption.is_empty() || *caption == v.caption() { String::new() } else { caption.clone() };
                Some(ValueField { name, ..v })
            })
            .collect();
        let filters: Vec<String> = def.pages.iter().filter_map(|(f, _)| name_of(*f)).collect();
        let page_rows = if filters.is_empty() { 0 } else { filters.len() as i32 + 1 };
        let row = (def.location.r1 - page_rows).max(1);
        let subtotals = def
            .rows
            .iter()
            .chain(&def.columns)
            .filter(|&&x| x >= 0)
            .all(|&x| def.fields.get(x as usize).is_none_or(|f| f.default_subtotal || f.axis.is_none()));
        let output = Rect { r1: row, c1: def.location.c1, r2: def.location.r2, c2: def.location.c2.max(def.location.c1 + (page_rows > 0) as i32) };
        out.push(Pivot {
            id: out.len() as u32 + 1,
            name: def.name,
            sheet: sheet_id,
            row,
            column: def.location.c1,
            source,
            rows: axis(&def.rows),
            columns: axis(&def.columns),
            values,
            filters,
            hidden,
            // rowGrandTotals is the total row at the bottom (as Excel and LibreOffice read it).
            grand_row: def.row_grand,
            grand_column: def.col_grand,
            subtotals,
            style: def.style,
            output: Some(output),
            part: Some(path),
        });
    }
    out
}

// MARK: - Writing

fn fresh(out: &Parts, dir: &str, stem: &str) -> String {
    (1..).map(|n| format!("{dir}/{stem}{n}.xml")).find(|p| !out.contains_key(p)).unwrap()
}

fn fresh_rel_id(rels: &[Rel]) -> String {
    (rels.len() + 1..).map(|k| format!("rId{k}")).find(|id| !rels.iter().any(|r| &r.id == id)).unwrap()
}

/// Takes every pivot part, relationship and workbook entry out of a package.
fn drop_all(out: &mut Parts, types: &mut ContentTypes) -> Result<(), String> {
    let gone: Vec<String> = out.keys().filter(|k| k.starts_with("xl/pivotTables/") || k.starts_with("xl/pivotCache/")).cloned().collect();
    for k in gone {
        out.remove(&k);
        types.remove_override(&k);
    }
    let rels_parts: Vec<String> = out.keys().filter(|k| k.ends_with(".rels")).cloned().collect();
    for name in rels_parts {
        let rels = parse_rels(&text(out, &name).unwrap_or_default());
        if rels.iter().any(|r| matches!(r.short_kind(), "pivotTable" | "pivotCacheDefinition")) {
            let kept: Vec<Rel> = rels.into_iter().filter(|r| !matches!(r.short_kind(), "pivotTable" | "pivotCacheDefinition")).collect();
            out.insert(name, write_rels(&kept).into_bytes());
        }
    }
    if let Some(xml) = text(out, "xl/workbook.xml") {
        let doc = parse_doc(&xml)?;
        if let Some(c) = doc.children.iter().find(|c| local(&c.name) == "pivotCaches") {
            let mut new = xml.clone();
            new.replace_range(c.start..c.end, "");
            out.insert("xl/workbook.xml".into(), new.into_bytes());
        }
    }
    Ok(())
}

fn number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

fn shared_items(src: &crate::pivots::Source, f: usize, listed: bool) -> String {
    let items = &src.fields[f].items;
    let numbers: Vec<f64> = items.iter().filter_map(|i| if let Item::Number(n) = i { Some(*n) } else { None }).collect();
    let texts = items.iter().any(|i| matches!(i, Item::Text(_) | Item::Bool(_)));
    let blank = items.iter().any(|i| matches!(i, Item::Blank));
    let mut a = String::new();
    if !texts && !numbers.is_empty() {
        a.push_str(" containsSemiMixedTypes=\"0\" containsString=\"0\"");
    }
    if !numbers.is_empty() {
        if texts || blank {
            a.push_str(" containsMixedTypes=\"1\"");
        }
        a.push_str(" containsNumber=\"1\"");
        if numbers.iter().all(|n| n.fract() == 0.0) {
            a.push_str(" containsInteger=\"1\"");
        }
        let min = numbers.iter().cloned().fold(f64::INFINITY, f64::min);
        let max = numbers.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        a.push_str(&format!(" minValue=\"{}\" maxValue=\"{}\"", number(min), number(max)));
    }
    if blank {
        a.push_str(" containsBlank=\"1\"");
    }
    if !listed {
        return format!("<sharedItems{a}/>");
    }
    let mut s = format!("<sharedItems{a} count=\"{}\">", items.len());
    for i in items {
        s.push_str(&match i {
            Item::Number(n) => format!("<n v=\"{}\"/>", number(*n)),
            Item::Text(t) => format!("<s v=\"{}\"/>", escape(t)),
            Item::Bool(b) => format!("<b v=\"{}\"/>", *b as u8),
            Item::Blank => "<m/>".into(),
        });
    }
    s.push_str("</sharedItems>");
    s
}

fn cache_xml(model: &UserModel, p: &Pivot, src: &crate::pivots::Source, g: &Grid) -> Result<String, String> {
    let is_table = State::load(model).tables.iter().any(|t| t.name.eq_ignore_ascii_case(p.source.trim()));
    let source = if is_table {
        format!("<worksheetSource name=\"{}\"/>", escape(p.source.trim()))
    } else {
        let sheet = model.get_model().workbook.worksheet(src.sheet)?.name.clone();
        format!("<worksheetSource ref=\"{}\" sheet=\"{}\"/>", src.rect.a1(), escape(&sheet))
    };
    let on_axis = |f: usize| g.row_fields.contains(&f) || g.col_fields.contains(&f) || g.filter_fields.contains(&f);
    let mut fields = String::new();
    for (f, field) in src.fields.iter().enumerate() {
        fields.push_str(&format!("<cacheField name=\"{}\" numFmtId=\"0\">{}</cacheField>", escape(&field.name), shared_items(src, f, on_axis(f))));
    }
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<pivotCacheDefinition xmlns=\"{MAIN_NS}\" xmlns:r=\"{R_NS}\" saveData=\"0\" refreshOnLoad=\"1\" createdVersion=\"6\" refreshedVersion=\"6\" minRefreshableVersion=\"3\" recordCount=\"{}\"><cacheSource type=\"worksheet\">{source}</cacheSource><cacheFields count=\"{}\">{fields}</cacheFields></pivotCacheDefinition>",
        src.record_count(),
        src.fields.len()
    ))
}

fn x(v: usize) -> String {
    if v == 0 {
        "<x/>".into()
    } else {
        format!("<x v=\"{v}\"/>")
    }
}

/// Row or column items: what each line of the result is, as Excel lists them.
fn items_xml(tag: &str, lines: &[(Line, Option<usize>)]) -> String {
    if lines.is_empty() {
        return format!("<{tag} count=\"1\"><i/></{tag}>");
    }
    let mut prev: Vec<usize> = Vec::new();
    let mut body = String::new();
    for (line, d) in lines {
        let i_attr = match d {
            Some(d) if *d > 0 => format!(" i=\"{d}\""),
            _ => String::new(),
        };
        let mut keys = line.keys().to_vec();
        match line {
            Line::Leaf(_) => {
                if let Some(d) = d {
                    keys.push(*d);
                }
                let r = prev.iter().zip(&keys).take_while(|(a, b)| a == b).count().min(keys.len().saturating_sub(1));
                let r_attr = if r > 0 { format!(" r=\"{r}\"") } else { String::new() };
                let xs: String = keys[r..].iter().map(|&k| x(k)).collect();
                body.push_str(&format!("<i{r_attr}{i_attr}>{xs}</i>"));
            }
            Line::Sub(k) => {
                let level = k.len() - 1;
                let r_attr = if level > 0 { format!(" r=\"{level}\"") } else { String::new() };
                body.push_str(&format!("<i t=\"default\"{r_attr}{i_attr}>{}</i>", x(k[level])));
            }
            Line::Grand => body.push_str(&format!("<i t=\"grand\"{i_attr}><x/></i>")),
        }
        prev = keys;
    }
    format!("<{tag} count=\"{}\">{body}</{tag}>", lines.len())
}

fn table_xml(p: &Pivot, src: &crate::pivots::Source, g: &Grid, cache_id: usize) -> String {
    let top = p.row + g.filter_rows;
    let multi = g.value_fields.len() > 1;
    let m_eff = g.col_fields.len() + multi as usize;
    let empty = g.row_fields.is_empty() && g.col_fields.is_empty() && g.value_fields.is_empty();
    let location = if empty {
        format!("<location ref=\"{}\" firstHeaderRow=\"1\" firstDataRow=\"1\" firstDataCol=\"0\"/>", Rect { r1: top, c1: p.column, r2: top + 17, c2: p.column + 2 }.a1())
    } else {
        let width = g.label_columns + g.col_lines.len() as i32;
        let r = Rect { r1: top, c1: p.column, r2: p.row + g.height - 1, c2: p.column + width.max(1) - 1 };
        let first_data_row = if m_eff == 0 { 1 } else { 1 + m_eff };
        let pages = if g.filter_fields.is_empty() { String::new() } else { format!(" rowPageCount=\"{}\" colPageCount=\"1\"", g.filter_fields.len()) };
        format!("<location ref=\"{}\" firstHeaderRow=\"1\" firstDataRow=\"{first_data_row}\" firstDataCol=\"{}\"{pages}/>", r.a1(), g.label_columns)
    };
    let mut fields = String::new();
    for (f, field) in src.fields.iter().enumerate() {
        let axis = if g.row_fields.contains(&f) {
            Some("axisRow")
        } else if g.col_fields.contains(&f) {
            Some("axisCol")
        } else if g.filter_fields.contains(&f) {
            Some("axisPage")
        } else {
            None
        };
        let data = if g.value_fields.iter().any(|v| v.0 == f) { " dataField=\"1\"" } else { "" };
        let hidden = p.hidden.get(&field.name);
        let is_hidden = |k: usize| hidden.is_some_and(|h| h.contains(&field.labels[k]));
        match axis {
            Some(axis) => {
                let sub = if p.subtotals { "" } else { " defaultSubtotal=\"0\"" };
                let multiple = if axis == "axisPage" && hidden.is_some_and(|h| h.len() + 1 < field.labels.len()) { " multipleItemSelectionAllowed=\"1\"" } else { "" };
                let mut items: String = (0..field.items.len()).map(|k| if is_hidden(k) { format!("<item h=\"1\" x=\"{k}\"/>") } else { format!("<item x=\"{k}\"/>") }).collect();
                let mut count = field.items.len();
                if p.subtotals {
                    items.push_str("<item t=\"default\"/>");
                    count += 1;
                }
                fields.push_str(&format!(
                    "<pivotField axis=\"{axis}\"{data} compact=\"0\" outline=\"0\" showAll=\"0\"{sub}{multiple}><items count=\"{count}\">{items}</items></pivotField>"
                ));
            }
            None => fields.push_str(&format!("<pivotField{data} compact=\"0\" outline=\"0\" showAll=\"0\"/>")),
        }
    }
    let field_list = |tag: &str, list: &[usize], values: bool| -> String {
        let mut xs: Vec<String> = list.iter().map(|f| format!("<field x=\"{f}\"/>")).collect();
        if values {
            xs.push("<field x=\"-2\"/>".into());
        }
        if xs.is_empty() {
            String::new()
        } else {
            format!("<{tag} count=\"{}\">{}</{tag}>", xs.len(), xs.concat())
        }
    };
    let rows: Vec<(Line, Option<usize>)> = if g.row_fields.is_empty() { vec![] } else { g.row_lines.iter().map(|l| (l.clone(), None)).collect() };
    let cols: Vec<(Line, Option<usize>)> =
        if m_eff == 0 { vec![] } else { g.col_lines.iter().map(|(l, d)| (l.clone(), multi.then_some(*d))).collect() };
    let pages = if g.filter_fields.is_empty() {
        String::new()
    } else {
        let list: String = g
            .filter_fields
            .iter()
            .map(|&f| {
                let field = &src.fields[f];
                let shown: Vec<usize> = (0..field.labels.len()).filter(|&k| !p.hidden.get(&field.name).is_some_and(|h| h.contains(&field.labels[k]))).collect();
                let item = if shown.len() == 1 && field.labels.len() > 1 { format!(" item=\"{}\"", shown[0]) } else { String::new() };
                format!("<pageField fld=\"{f}\"{item} hier=\"-1\"/>")
            })
            .collect();
        format!("<pageFields count=\"{}\">{list}</pageFields>", g.filter_fields.len())
    };
    let data = if g.value_fields.is_empty() {
        String::new()
    } else {
        let list: String = g
            .value_fields
            .iter()
            .map(|(f, s, caption)| {
                let sub = if *s == Summary::Sum { String::new() } else { format!(" subtotal=\"{}\"", s.xml()) };
                format!("<dataField name=\"{}\" fld=\"{f}\"{sub} baseField=\"0\" baseItem=\"0\"/>", escape(caption))
            })
            .collect();
        format!("<dataFields count=\"{}\">{list}</dataFields>", g.value_fields.len())
    };
    let grand = format!("{}{}", if p.grand_row { "" } else { " rowGrandTotals=\"0\"" }, if p.grand_column { "" } else { " colGrandTotals=\"0\"" });
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<pivotTableDefinition xmlns=\"{MAIN_NS}\" name=\"{}\" cacheId=\"{cache_id}\" applyNumberFormats=\"0\" applyBorderFormats=\"0\" applyFontFormats=\"0\" applyPatternFormats=\"0\" applyAlignmentFormats=\"0\" applyWidthHeightFormats=\"1\" dataCaption=\"Values\" updatedVersion=\"6\" minRefreshableVersion=\"3\" useAutoFormatting=\"1\" itemPrintTitles=\"1\" createdVersion=\"6\" indent=\"0\" compact=\"0\" compactData=\"0\" outline=\"1\" outlineData=\"1\" multipleFieldFilters=\"0\"{grand}>{location}<pivotFields count=\"{}\">{fields}</pivotFields>{}{}{}{}{pages}{data}<pivotTableStyleInfo name=\"{}\" showRowHeaders=\"1\" showColHeaders=\"1\" showRowStripes=\"0\" showColStripes=\"0\" showLastColumn=\"1\"/></pivotTableDefinition>",
        escape(&p.name),
        src.fields.len(),
        field_list("rowFields", &g.row_fields, false),
        if g.row_fields.is_empty() { String::new() } else { items_xml("rowItems", &rows) },
        field_list("colFields", &g.col_fields, multi),
        items_xml("colItems", &cols),
        escape(&p.style),
    )
}

/// Puts `fragment` among the workbook's children in schema order.
fn insert_workbook_child(xml: &str, name: &str, fragment: &str) -> Result<String, String> {
    let rank = |n: &str| WORKBOOK_ORDER.iter().position(|x| *x == n).unwrap_or(WORKBOOK_ORDER.len());
    let doc = parse_doc(xml)?;
    let mine = rank(name);
    let at = doc.children.iter().find(|c| rank(local(&c.name)) > mine).map(|c| c.start).unwrap_or(doc.content_end);
    Ok(format!("{}{fragment}{}", &xml[..at], &xml[at..]))
}

/// Writes the pivot tables into a saved package (after preserve.rs and tables_file.rs).
pub fn write(out: &mut Parts, model: &UserModel, state: &State, original: Option<&Parts>) -> Result<(), String> {
    let mut types = ContentTypes::parse(&text(out, "[Content_Types].xml").unwrap_or_default());
    // Pivot tables read from the file are in the state; the parts they came from go.
    if original.is_some_and(|o| !pivot_parts(o).is_empty() && understood(o)) {
        drop_all(out, &mut types)?;
    }
    if state.pivots.is_empty() {
        out.insert("[Content_Types].xml".into(), types.write().into_bytes());
        return Ok(());
    }
    let wb_part = "xl/workbook.xml";
    let wb_rels_name = rels_path(wb_part);
    let mut wb_rels = parse_rels(&text(out, &wb_rels_name).unwrap_or_default());
    let mut caches = String::new();
    let m = model.get_model();
    for (n, p) in state.pivots.iter().enumerate() {
        let Some(index) = m.workbook.worksheets.iter().position(|w| w.sheet_id == p.sheet) else { continue };
        let Ok(src) = read_source(model, &p.source) else { continue };
        let g = compute(p, &src);
        let cache_id = n + 1;
        // The cache, linked from the workbook.
        let cache_path = fresh(out, "xl/pivotCache", "pivotCacheDefinition");
        out.insert(cache_path.clone(), cache_xml(model, p, &src, &g)?.into_bytes());
        types.set_override(&cache_path, CACHE_TYPE);
        let rid = fresh_rel_id(&wb_rels);
        wb_rels.push(Rel { id: rid.clone(), kind: CACHE_KIND.into(), target: relative(wb_part, &cache_path), external: false });
        caches.push_str(&format!("<pivotCache cacheId=\"{cache_id}\" r:id=\"{rid}\"/>"));
        // The table, linked from its sheet and to its cache.
        let table_path = fresh(out, "xl/pivotTables", "pivotTable");
        out.insert(table_path.clone(), table_xml(p, &src, &g, cache_id).into_bytes());
        types.set_override(&table_path, PIVOT_TYPE);
        let trels = vec![Rel { id: "rId1".into(), kind: CACHE_KIND.into(), target: relative(&table_path, &cache_path), external: false }];
        out.insert(rels_path(&table_path), write_rels(&trels).into_bytes());
        let sheet_part = format!("xl/worksheets/sheet{}.xml", index + 1);
        let sheet_rels_name = rels_path(&sheet_part);
        let mut sheet_rels = parse_rels(&text(out, &sheet_rels_name).unwrap_or_default());
        let id = fresh_rel_id(&sheet_rels);
        sheet_rels.push(Rel { id, kind: PIVOT_KIND.into(), target: relative(&sheet_part, &table_path), external: false });
        out.insert(sheet_rels_name, write_rels(&sheet_rels).into_bytes());
    }
    if !caches.is_empty() {
        out.insert(wb_rels_name, write_rels(&wb_rels).into_bytes());
        let xml = text(out, wb_part).ok_or("missing workbook")?;
        // The r: prefix for the cache links.
        let doc = parse_doc(&xml)?;
        let root = &xml[doc.root.start..doc.root.tag_end];
        let prefix = attrs(root).into_iter().find(|(k, v)| v == R_NS && k.starts_with("xmlns:")).map(|(k, _)| k[6..].to_string());
        let (xml, prefix) = match prefix {
            Some(p) => (xml.clone(), p),
            None => {
                let new_root = set_attr(root, "xmlns:r", R_NS);
                (format!("{}{new_root}{}", &xml[..doc.root.start], &xml[doc.root.tag_end..]), "r".to_string())
            }
        };
        let caches = caches.replace(" r:id=", &format!(" {prefix}:id="));
        let xml = insert_workbook_child(&xml, "pivotCaches", &format!("<pivotCaches>{caches}</pivotCaches>"))?;
        out.insert(wb_part.into(), xml.into_bytes());
    }
    out.insert("[Content_Types].xml".into(), types.write().into_bytes());
    Ok(())
}
