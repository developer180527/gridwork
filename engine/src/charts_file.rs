//! Charts in .xlsx files.
//!
//! Reading: each chart a sheet's drawing holds becomes a chart in the workbook's state,
//! when it is a kind Gridwork draws (column, bar, line, area, pie, doughnut, scatter;
//! one kind per chart). Others stay in the file untouched (preserve.rs carries them).
//!
//! Writing: a chart read from a file and not edited since is left as the file had it:
//! preserve.rs carries its drawing anchor and chart part, its references following the
//! user's edits. A chart that was edited, or deleted, is taken out of the carried drawing;
//! edited and new charts are then written as new chart parts in the sheet's drawing.

use std::collections::BTreeSet;

use ironcalc_base::{Model, UserModel};

use crate::charts::{self, Chart, Grouping, Kind, Legend, Marker, Series, EMU_PER_PIXEL};
use crate::tables::State;
use crate::tables_file::{insert_child, rel_prefix, sheet_parts};
use crate::xmlparts::*;

const CHART_KIND: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart";
const DRAWING_KIND: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing";
const CHART_TYPE: &str = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
const DRAWING_TYPE: &str = "application/vnd.openxmlformats-officedocument.drawing+xml";
const C_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const XDR_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// The colors series take when they have none of their own (the app draws the same).
pub const PALETTE: &[&str] = &["4E79A7", "F28E2B", "E15759", "76B7B2", "59A14F", "EDC948", "B07AA1", "FF9DA7", "9C755F", "BAB0AC"];

const ANCHORS: &[&str] = &["twoCellAnchor", "oneCellAnchor", "absoluteAnchor"];

// MARK: - A small element tree

pub(crate) struct Tree<'a> {
    pub(crate) xml: &'a str,
    pub(crate) els: Vec<Span>,
}

impl<'a> Tree<'a> {
    pub(crate) fn new(xml: &'a str) -> Option<Tree<'a>> {
        Some(Tree { xml, els: all_elements(xml).ok()? })
    }

    pub(crate) fn name(&self, i: usize) -> &str {
        local(&self.els[i].name)
    }

    pub(crate) fn kids(&self, i: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let end = self.els[i].end;
        let mut j = i + 1;
        while j < self.els.len() && self.els[j].start < end {
            out.push(j);
            let inner = self.els[j].end;
            j += 1;
            while j < self.els.len() && self.els[j].start < inner {
                j += 1;
            }
        }
        out
    }

    pub(crate) fn kid(&self, i: usize, name: &str) -> Option<usize> {
        self.kids(i).into_iter().find(|&k| self.name(k) == name)
    }

    pub(crate) fn path(&self, i: usize, names: &[&str]) -> Option<usize> {
        names.iter().try_fold(i, |at, n| self.kid(at, n))
    }

    pub(crate) fn descendants(&self, i: usize, name: &str) -> Vec<usize> {
        let end = self.els[i].end;
        (i + 1..self.els.len()).take_while(|&j| self.els[j].start < end).filter(|&j| self.name(j) == name).collect()
    }

    pub(crate) fn attr(&self, i: usize, name: &str) -> Option<String> {
        attr(&self.xml[self.els[i].start..self.els[i].tag_end], name)
    }

    /// An attribute by local name, whatever its prefix ("r:id").
    pub(crate) fn attr_local(&self, i: usize, name: &str) -> Option<String> {
        attrs(&self.xml[self.els[i].start..self.els[i].tag_end]).into_iter().find(|(k, _)| local(k) == name).map(|(_, v)| v)
    }

    pub(crate) fn val(&self, i: usize) -> Option<String> {
        self.attr(i, "val")
    }

    pub(crate) fn text(&self, i: usize) -> String {
        let e = &self.els[i];
        if e.tag_end == e.end {
            return String::new();
        }
        let close = e.end - (e.name.len() + 3);
        unescape(self.xml.get(e.tag_end..close).unwrap_or_default())
    }

    pub(crate) fn on(&self, i: usize, name: &str) -> Option<bool> {
        let k = self.kid(i, name)?;
        Some(self.val(k).map_or(true, |v| v == "1" || v == "true"))
    }
}

// MARK: - Reading

/// The text of a title: its rich text runs, or its reference's cached value.
fn title_text(t: &Tree, title: usize) -> String {
    if let Some(cache) = t.path(title, &["tx", "strRef", "strCache"]) {
        return t.descendants(cache, "v").into_iter().map(|v| t.text(v)).collect::<Vec<_>>().join(" ");
    }
    let mut lines = Vec::new();
    for p in t.descendants(title, "p") {
        lines.push(t.descendants(p, "t").into_iter().map(|x| t.text(x)).collect::<String>());
    }
    lines.join(" ").trim().to_string()
}

/// A series' data: its formula, or its literal values as an array.
fn data_formula(t: &Tree, el: usize) -> String {
    for r in ["numRef", "strRef", "multiLvlStrRef"] {
        if let Some(f) = t.path(el, &[r, "f"]) {
            return t.text(f);
        }
    }
    for (lit, numbers) in [("numLit", true), ("strLit", false)] {
        if let Some(l) = t.kid(el, lit) {
            let mut pts: Vec<(usize, String)> = t
                .kids(l)
                .into_iter()
                .filter(|&p| t.name(p) == "pt")
                .map(|p| (t.attr(p, "idx").and_then(|v| v.parse().ok()).unwrap_or(0), t.kid(p, "v").map(|v| t.text(v)).unwrap_or_default()))
                .collect();
            pts.sort_by_key(|(i, _)| *i);
            let items: Vec<String> = pts.into_iter().map(|(_, v)| v).collect();
            return charts::literal_text(&items, numbers);
        }
    }
    String::new()
}

fn color_in(t: &Tree, sp: usize) -> Option<String> {
    let fill = t.kid(sp, "solidFill").or_else(|| t.path(sp, &["ln", "solidFill"]))?;
    let c = t.kid(fill, "srgbClr")?;
    Some(format!("#{}", t.val(c)?.to_uppercase()))
}

/// A chart part as Gridwork's chart, if it is one Gridwork draws. Id, sheet and corners
/// are filled in by the caller.
fn parse_chart(xml: &str) -> Option<Chart> {
    let t = Tree::new(xml)?;
    let root = t.els.iter().position(|e| local(&e.name) == "chartSpace")?;
    let chart = t.kid(root, "chart")?;
    let plot = t.kid(chart, "plotArea")?;
    let types: Vec<usize> = t.kids(plot).into_iter().filter(|&k| t.name(k).ends_with("Chart")).collect();
    let [ty] = types[..] else { return None };
    let kind = match t.name(ty) {
        "barChart" | "bar3DChart" => {
            if t.kid(ty, "barDir").and_then(|d| t.val(d)).as_deref() == Some("bar") {
                Kind::Bar
            } else {
                Kind::Column
            }
        }
        "lineChart" | "line3DChart" => Kind::Line,
        "areaChart" | "area3DChart" => Kind::Area,
        "pieChart" | "pie3DChart" => Kind::Pie,
        "doughnutChart" => Kind::Doughnut,
        "scatterChart" => Kind::Scatter,
        _ => return None,
    };
    let grouping = match t.kid(ty, "grouping").and_then(|g| t.val(g)).as_deref() {
        Some("stacked") => Grouping::Stacked,
        Some("percentStacked") => Grouping::Percent,
        _ => Grouping::Standard,
    };
    let mut series = Vec::new();
    let mut smooth = false;
    let mut labels = t.kid(ty, "dLbls").and_then(|d| t.on(d, "showVal")).unwrap_or(false);
    for ser in t.kids(ty).into_iter().filter(|&k| t.name(k) == "ser") {
        let values = t.kid(ser, "val").or_else(|| t.kid(ser, "yVal")).map(|v| data_formula(&t, v)).unwrap_or_default();
        if values.is_empty() {
            return None;
        }
        let categories = t.kid(ser, "cat").or_else(|| t.kid(ser, "xVal")).map(|v| data_formula(&t, v)).unwrap_or_default();
        let tx = t.kid(ser, "tx");
        let name_ref = tx.and_then(|x| t.path(x, &["strRef", "f"])).map(|f| t.text(f)).unwrap_or_default();
        let name = tx
            .and_then(|x| t.kid(x, "v").map(|v| t.text(v)).or_else(|| t.path(x, &["strRef", "strCache"]).map(|c| t.descendants(c, "v").into_iter().map(|v| t.text(v)).collect())))
            .unwrap_or_default();
        let color = if matches!(kind, Kind::Pie | Kind::Doughnut) { None } else { t.kid(ser, "spPr").and_then(|sp| color_in(&t, sp)) };
        smooth |= t.on(ser, "smooth").unwrap_or(false);
        labels |= t.kid(ser, "dLbls").and_then(|d| t.on(d, "showVal")).unwrap_or(false);
        series.push(Series { name_ref, name, categories, values, color });
    }
    if series.is_empty() {
        return None;
    }
    let title = match t.kid(chart, "title") {
        Some(title) => title_text(&t, title),
        // Excel titles a one-series chart with its name unless the title was deleted.
        None if series.len() == 1 && t.on(chart, "autoTitleDeleted") != Some(true) => series[0].name.clone(),
        None => String::new(),
    };
    let legend = match t.kid(chart, "legend") {
        None => Legend::None,
        Some(l) => match t.kid(l, "legendPos").and_then(|p| t.val(p)).as_deref() {
            Some("b") => Legend::Bottom,
            Some("t") => Legend::Top,
            Some("l") => Legend::Left,
            _ => Legend::Right,
        },
    };
    // Axis titles: the category axis is X; for scatter charts, the value axis at the bottom.
    let axes: Vec<usize> = t.kids(plot).into_iter().filter(|&k| matches!(t.name(k), "catAx" | "dateAx" | "valAx")).collect();
    let pos = |a: usize| t.kid(a, "axPos").and_then(|p| t.val(p)).unwrap_or_default();
    let x_axis = if kind == Kind::Scatter {
        axes.iter().copied().find(|&a| matches!(pos(a).as_str(), "b" | "t"))
    } else {
        axes.iter().copied().find(|&a| t.name(a) != "valAx")
    };
    let y_axis = axes.iter().copied().find(|&a| Some(a) != x_axis && t.name(a) == "valAx");
    let axis_title = |a: Option<usize>| a.and_then(|a| t.kid(a, "title")).map(|ti| title_text(&t, ti)).unwrap_or_default();
    let gridlines = y_axis.map(|a| t.kid(a, "majorGridlines").is_some()).unwrap_or(true);
    Some(Chart {
        id: 0,
        sheet: 0,
        kind,
        grouping,
        title,
        series,
        legend,
        x_title: axis_title(x_axis),
        y_title: axis_title(y_axis),
        labels,
        smooth,
        gridlines,
        from: Marker::default(),
        to: Marker::default(),
        range: String::new(),
        by_columns: true,
        part: None,
        edited: false,
    })
}

fn marker(t: &Tree, m: usize) -> Option<Marker> {
    let num = |name: &str| -> Option<i64> { t.kid(m, name).and_then(|k| t.text(k).trim().parse().ok()) };
    Some(Marker { col: num("col")? as i32, row: num("row")? as i32, dx: num("colOff").unwrap_or(0), dy: num("rowOff").unwrap_or(0) })
}

/// The corner `cx` × `cy` EMU right of and below `from`, in the sheet's cell sizes.
fn advance(model: &Model, sheet: u32, from: Marker, cx: i64, cy: i64) -> Marker {
    let width = |c: i32| (model.get_column_width(sheet, c + 1).unwrap_or(64.0) * EMU_PER_PIXEL as f64) as i64;
    let height = |r: i32| (model.get_row_height(sheet, r + 1).unwrap_or(20.0) * EMU_PER_PIXEL as f64) as i64;
    let (mut col, mut dx) = (from.col, from.dx + cx);
    while col < 16_383 && dx >= width(col).max(1) {
        dx -= width(col).max(1);
        col += 1;
    }
    let (mut row, mut dy) = (from.row, from.dy + cy);
    while row < 1_048_575 && dy >= height(row).max(1) {
        dy -= height(row).max(1);
        row += 1;
    }
    Marker { col, row, dx, dy }
}

/// The corners of a drawing anchor.
fn corners(t: &Tree, anchor: usize, model: &Model, sheet: u32) -> Option<(Marker, Marker)> {
    let ext = |e: usize| -> (i64, i64) {
        let n = |k: &str| t.attr(e, k).and_then(|v| v.parse().ok()).unwrap_or(0);
        (n("cx"), n("cy"))
    };
    match t.name(anchor) {
        "twoCellAnchor" => Some((marker(t, t.kid(anchor, "from")?)?, marker(t, t.kid(anchor, "to")?)?)),
        "oneCellAnchor" => {
            let from = marker(t, t.kid(anchor, "from")?)?;
            let (cx, cy) = ext(t.kid(anchor, "ext")?);
            Some((from, advance(model, sheet, from, cx, cy)))
        }
        "absoluteAnchor" => {
            let p = t.kid(anchor, "pos")?;
            let n = |k: &str| t.attr(p, k).and_then(|v| v.parse().ok()).unwrap_or(0i64);
            let from = advance(model, sheet, Marker::default(), n("x"), n("y"));
            let (cx, cy) = ext(t.kid(anchor, "ext")?);
            Some((from, advance(model, sheet, from, cx, cy)))
        }
        _ => None,
    }
}

/// Every chart a drawing anchors: (anchor element, chart relationship id).
fn chart_anchors(t: &Tree) -> Vec<(usize, String)> {
    let Some(root) = t.els.iter().position(|e| local(&e.name) == "wsDr") else { return vec![] };
    t.kids(root)
        .into_iter()
        .filter(|&a| ANCHORS.contains(&t.name(a)))
        .filter_map(|a| {
            let c = t.descendants(a, "chart").into_iter().next()?;
            Some((a, t.attr_local(c, "id")?))
        })
        .collect()
}

/// The charts of a file that Gridwork draws, with the chart parts they come from.
pub fn read(parts: &Parts, model: &Model) -> Vec<Chart> {
    let paths = sheet_parts(parts);
    let mut out = Vec::new();
    for (index, ws) in model.workbook.worksheets.iter().enumerate() {
        let Some(part) = paths.get(&ws.sheet_id) else { continue };
        for rel in parse_rels(&text(parts, &rels_path(part)).unwrap_or_default()) {
            if rel.short_kind() != "drawing" || rel.external {
                continue;
            }
            let drawing = resolve(part, &rel.target);
            let Some(xml) = text(parts, &drawing) else { continue };
            let Some(t) = Tree::new(&xml) else { continue };
            let drels = parse_rels(&text(parts, &rels_path(&drawing)).unwrap_or_default());
            for (anchor, rid) in chart_anchors(&t) {
                let Some(r) = drels.iter().find(|r| r.id == rid && !r.external) else { continue };
                let path = resolve(&drawing, &r.target);
                let Some(mut chart) = text(parts, &path).and_then(|x| parse_chart(&x)) else { continue };
                let Some((from, to)) = corners(&t, anchor, model, index as u32) else { continue };
                chart.id = out.len() as u32 + 1;
                chart.sheet = ws.sheet_id;
                chart.from = from;
                chart.to = to;
                chart.part = Some(path);
                out.push(chart);
            }
        }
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

/// Takes charts out of the carried drawings: those read from the file that were edited
/// or deleted since. Their parts go too.
fn drop_replaced(out: &mut Parts, types: &mut ContentTypes, sources: &BTreeSet<String>, kept: &BTreeSet<String>) -> Result<(), String> {
    let drawings: Vec<String> = out.keys().filter(|k| k.starts_with("xl/drawings/") && k.ends_with(".xml") && !k.contains("/_rels/")).cloned().collect();
    for drawing in drawings {
        let rels_name = rels_path(&drawing);
        let mut rels = parse_rels(&text(out, &rels_name).unwrap_or_default());
        let gone: Vec<Rel> = rels
            .iter()
            .filter(|r| r.short_kind() == "chart" && !r.external)
            .filter(|r| {
                let p = resolve(&drawing, &r.target);
                sources.contains(&p) && !kept.contains(&p)
            })
            .cloned()
            .collect();
        if gone.is_empty() {
            continue;
        }
        let xml = text(out, &drawing).unwrap_or_default();
        let t = Tree::new(&xml).ok_or("unreadable drawing")?;
        let mut cuts: Vec<(usize, usize)> =
            chart_anchors(&t).into_iter().filter(|(_, rid)| gone.iter().any(|g| &g.id == rid)).map(|(a, _)| (t.els[a].start, t.els[a].end)).collect();
        cuts.sort();
        let mut new = xml.clone();
        for (a, b) in cuts.into_iter().rev() {
            new.replace_range(a..b, "");
        }
        out.insert(drawing.clone(), new.into_bytes());
        for g in &gone {
            let chart = resolve(&drawing, &g.target);
            // The chart's own parts (its style and colors), unless something else uses them.
            for r in parse_rels(&text(out, &rels_path(&chart)).unwrap_or_default()) {
                if !r.external && r.short_kind() != "drawing" {
                    let p = resolve(&chart, &r.target);
                    out.remove(&p);
                    types.remove_override(&p);
                }
            }
            out.remove(&rels_path(&chart));
            out.remove(&chart);
            types.remove_override(&chart);
        }
        rels.retain(|r| !gone.iter().any(|g| g.id == r.id));
        out.insert(rels_name, write_rels(&rels).into_bytes());
    }
    Ok(())
}

/// Writes the charts into a saved package (after preserve.rs and tables_file.rs).
pub fn write(out: &mut Parts, model: &UserModel, state: &State, original: Option<&Parts>) -> Result<(), String> {
    let mut types = ContentTypes::parse(&text(out, "[Content_Types].xml").unwrap_or_default());
    let kept: BTreeSet<String> = state.charts.iter().filter(|c| !c.edited).filter_map(|c| c.part.clone()).collect();
    if let Some(original) = original {
        let sources: BTreeSet<String> = read(original, model.get_model()).into_iter().filter_map(|c| c.part).collect();
        if sources.iter().any(|s| !kept.contains(s)) {
            drop_replaced(out, &mut types, &sources, &kept)?;
        }
    }
    let m = model.get_model();
    for (index, ws) in m.workbook.worksheets.iter().enumerate() {
        let mine: Vec<&Chart> = state.charts.iter().filter(|c| c.sheet == ws.sheet_id && (c.edited || c.part.is_none())).collect();
        if mine.is_empty() {
            continue;
        }
        let sheet_part = format!("xl/worksheets/sheet{}.xml", index + 1);
        let Some(sheet_xml) = text(out, &sheet_part) else { continue };
        let sheet_rels_name = rels_path(&sheet_part);
        let mut sheet_rels = parse_rels(&text(out, &sheet_rels_name).unwrap_or_default());
        let drawing = match sheet_rels.iter().find(|r| r.short_kind() == "drawing" && !r.external) {
            Some(r) => resolve(&sheet_part, &r.target),
            None => {
                let path = fresh(out, "xl/drawings", "drawing");
                out.insert(
                    path.clone(),
                    format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<xdr:wsDr xmlns:xdr=\"{XDR_NS}\" xmlns:a=\"{A_NS}\"></xdr:wsDr>").into_bytes(),
                );
                types.set_override(&path, DRAWING_TYPE);
                let id = fresh_rel_id(&sheet_rels);
                sheet_rels.push(Rel { id: id.clone(), kind: DRAWING_KIND.into(), target: relative(&sheet_part, &path), external: false });
                let (prefix, with_ns) = rel_prefix(&sheet_xml)?;
                let xml = insert_child(&with_ns, "drawing", &format!("<drawing {prefix}:id=\"{id}\"/>"))?;
                out.insert(sheet_part.clone(), xml.into_bytes());
                out.insert(sheet_rels_name.clone(), write_rels(&sheet_rels).into_bytes());
                path
            }
        };
        let dxml = text(out, &drawing).ok_or("missing drawing")?;
        let doc = parse_doc(&dxml)?;
        let prefix = match doc.root.name.split_once(':') {
            Some((p, _)) => format!("{p}:"),
            None => String::new(),
        };
        let t = Tree::new(&dxml).ok_or("unreadable drawing")?;
        let mut shape_id = (0..t.els.len()).filter(|&i| t.name(i) == "cNvPr").filter_map(|i| t.attr(i, "id")?.parse::<u32>().ok()).max().unwrap_or(1);
        let drels_name = rels_path(&drawing);
        let mut drels = parse_rels(&text(out, &drels_name).unwrap_or_default());
        let mut anchors = String::new();
        for chart in mine {
            let path = fresh(out, "xl/charts", "chart");
            out.insert(path.clone(), chart_xml(model, chart).into_bytes());
            types.set_override(&path, CHART_TYPE);
            let id = fresh_rel_id(&drels);
            drels.push(Rel { id: id.clone(), kind: CHART_KIND.into(), target: relative(&drawing, &path), external: false });
            shape_id += 1;
            anchors.push_str(&anchor_xml(&prefix, chart, shape_id, &id));
        }
        let new = format!("{}{anchors}{}", &dxml[..doc.content_end], &dxml[doc.content_end..]);
        out.insert(drawing.clone(), new.into_bytes());
        out.insert(drels_name, write_rels(&drels).into_bytes());
    }
    out.insert("[Content_Types].xml".into(), types.write().into_bytes());
    Ok(())
}

fn anchor_xml(p: &str, chart: &Chart, shape_id: u32, rid: &str) -> String {
    let m = |tag: &str, k: &Marker| {
        format!("<{p}{tag}><{p}col>{}</{p}col><{p}colOff>{}</{p}colOff><{p}row>{}</{p}row><{p}rowOff>{}</{p}rowOff></{p}{tag}>", k.col, k.dx, k.row, k.dy)
    };
    let name = if chart.title.is_empty() { format!("Chart {}", shape_id - 1) } else { escape(&chart.title) };
    format!(
        "<{p}twoCellAnchor>{}{}<{p}graphicFrame macro=\"\" xmlns:a=\"{A_NS}\"><{p}nvGraphicFramePr><{p}cNvPr id=\"{shape_id}\" name=\"{name}\"/><{p}cNvGraphicFramePr/></{p}nvGraphicFramePr>\
<{p}xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></{p}xfrm><a:graphic><a:graphicData uri=\"{C_NS}\"><c:chart xmlns:c=\"{C_NS}\" xmlns:r=\"{R_NS}\" r:id=\"{rid}\"/></a:graphicData></a:graphic></{p}graphicFrame><{p}clientData/></{p}twoCellAnchor>",
        m("from", &chart.from),
        m("to", &chart.to),
    )
}

// MARK: - Chart XML

fn rich(text: &str, size: u32, bold: bool, vertical: bool) -> String {
    let rot = if vertical { " rot=\"-5400000\" vert=\"horz\"" } else { "" };
    let b = if bold { 1 } else { 0 };
    format!(
        "<c:tx><c:rich><a:bodyPr{rot}/><a:lstStyle/><a:p><a:pPr><a:defRPr sz=\"{size}\" b=\"{b}\"/></a:pPr><a:r><a:rPr lang=\"en-US\" sz=\"{size}\" b=\"{b}\"/><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/>",
        escape(text)
    )
}

fn line(color: &str, width: u32) -> String {
    format!("<a:ln w=\"{width}\"><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill></a:ln>")
}

/// A reference with its cached values: numbers, or text.
fn data_xml(model: &UserModel, chart: &Chart, formula: &str, numbers: bool) -> String {
    if formula.trim_start().starts_with('{') {
        let items = charts::cached(model, chart, formula);
        let tag = if numbers { "numLit" } else { "strLit" };
        let mut s = format!("<c:{tag}>");
        if numbers {
            s.push_str("<c:formatCode>General</c:formatCode>");
        }
        s.push_str(&format!("<c:ptCount val=\"{}\"/>", items.len()));
        for (i, (n, t)) in items.iter().enumerate() {
            let v = if numbers { n.map(|n| n.to_string()) } else { Some(t.clone()) };
            if let Some(v) = v {
                s.push_str(&format!("<c:pt idx=\"{i}\"><c:v>{}</c:v></c:pt>", escape(&v)));
            }
        }
        s.push_str(&format!("</c:{tag}>"));
        return s;
    }
    let items = charts::cached(model, chart, formula);
    if numbers {
        let fmt = charts::cached_format(model, chart, formula);
        let fmt = if fmt.is_empty() { "General".to_string() } else { fmt };
        let mut s = format!("<c:numRef><c:f>{}</c:f><c:numCache><c:formatCode>{}</c:formatCode><c:ptCount val=\"{}\"/>", escape(formula), escape(&fmt), items.len());
        for (i, (n, _)) in items.iter().enumerate() {
            if let Some(n) = n {
                s.push_str(&format!("<c:pt idx=\"{i}\"><c:v>{n}</c:v></c:pt>"));
            }
        }
        s.push_str("</c:numCache></c:numRef>");
        s
    } else {
        let mut s = format!("<c:strRef><c:f>{}</c:f><c:strCache><c:ptCount val=\"{}\"/>", escape(formula), items.len());
        for (i, (_, t)) in items.iter().enumerate() {
            if !t.is_empty() {
                s.push_str(&format!("<c:pt idx=\"{i}\"><c:v>{}</c:v></c:pt>", escape(t)));
            }
        }
        s.push_str("</c:strCache></c:strRef>");
        s
    }
}

fn labels_xml(chart: &Chart) -> String {
    if !chart.labels {
        return String::new();
    }
    "<c:dLbls><c:showLegendKey val=\"0\"/><c:showVal val=\"1\"/><c:showCatName val=\"0\"/><c:showSerName val=\"0\"/><c:showPercent val=\"0\"/><c:showBubbleSize val=\"0\"/></c:dLbls>".into()
}

fn series_xml(model: &UserModel, chart: &Chart, i: usize, s: &Series) -> String {
    let color = s.color.as_deref().map(|c| c.trim_start_matches('#').to_uppercase()).unwrap_or_else(|| PALETTE[i % PALETTE.len()].to_string());
    let mut x = format!("<c:ser><c:idx val=\"{i}\"/><c:order val=\"{i}\"/>");
    let name = charts::display_name(model, chart, s);
    if !s.name_ref.is_empty() {
        x.push_str(&format!(
            "<c:tx><c:strRef><c:f>{}</c:f><c:strCache><c:ptCount val=\"1\"/><c:pt idx=\"0\"><c:v>{}</c:v></c:pt></c:strCache></c:strRef></c:tx>",
            escape(&s.name_ref),
            escape(&name)
        ));
    } else if !name.is_empty() {
        x.push_str(&format!("<c:tx><c:v>{}</c:v></c:tx>", escape(&name)));
    }
    let points = charts::cached(model, chart, &s.values).len();
    match chart.kind {
        Kind::Column | Kind::Bar => {
            x.push_str(&format!("<c:spPr><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill></c:spPr><c:invertIfNegative val=\"0\"/>"));
        }
        Kind::Area => x.push_str(&format!("<c:spPr><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill></c:spPr>")),
        Kind::Line => x.push_str(&format!(
            "<c:spPr>{}</c:spPr><c:marker><c:symbol val=\"circle\"/><c:size val=\"5\"/><c:spPr><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill><a:ln><a:noFill/></a:ln></c:spPr></c:marker>",
            line(&color, 28575)
        )),
        Kind::Scatter => x.push_str(&format!(
            "<c:spPr><a:ln w=\"25400\"><a:noFill/></a:ln></c:spPr><c:marker><c:symbol val=\"circle\"/><c:size val=\"7\"/><c:spPr><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill><a:ln><a:noFill/></a:ln></c:spPr></c:marker>"
        )),
        Kind::Pie | Kind::Doughnut => {
            // One color per slice.
            x.push_str("<c:spPr><a:ln w=\"12700\"><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill></a:ln></c:spPr>");
            for k in 0..points {
                x.push_str(&format!(
                    "<c:dPt><c:idx val=\"{k}\"/><c:bubble3D val=\"0\"/><c:spPr><a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>{}</c:spPr></c:dPt>",
                    PALETTE[k % PALETTE.len()],
                    line("FFFFFF", 12700)
                ));
            }
        }
    }
    let (cat_tag, val_tag) = if chart.kind == Kind::Scatter { ("xVal", "yVal") } else { ("cat", "val") };
    if !s.categories.is_empty() {
        let cats = charts::cached(model, chart, &s.categories);
        let numbers = !cats.is_empty() && cats.iter().all(|(n, t)| n.is_some() || t.is_empty());
        x.push_str(&format!("<c:{cat_tag}>{}</c:{cat_tag}>", data_xml(model, chart, &s.categories, numbers)));
    }
    x.push_str(&format!("<c:{val_tag}>{}</c:{val_tag}>", data_xml(model, chart, &s.values, true)));
    if matches!(chart.kind, Kind::Line | Kind::Scatter) {
        x.push_str(&format!("<c:smooth val=\"{}\"/>", chart.smooth as u8));
    }
    x.push_str("</c:ser>");
    x
}

fn axis_title(text: &str, vertical: bool) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("<c:title>{}</c:title>", rich(text, 1000, false, vertical))
    }
}

const AXIS_LINE: &str = "<c:spPr><a:ln w=\"9525\"><a:solidFill><a:srgbClr val=\"BFBFBF\"/></a:solidFill></a:ln></c:spPr>";
const NO_LINE: &str = "<c:spPr><a:ln><a:noFill/></a:ln></c:spPr>";

fn gridlines(chart: &Chart) -> String {
    if chart.gridlines {
        format!("<c:majorGridlines><c:spPr>{}</c:spPr></c:majorGridlines>", line("E5E5E5", 9525))
    } else {
        String::new()
    }
}

fn value_format(model: &UserModel, chart: &Chart) -> (String, bool) {
    if chart.grouping == Grouping::Percent {
        return ("0%".into(), false);
    }
    let fmt = chart.series.first().map(|s| charts::cached_format(model, chart, &s.values)).unwrap_or_default();
    (if fmt.is_empty() || fmt == "general" { "General".into() } else { fmt }, true)
}

fn axes_xml(model: &UserModel, chart: &Chart) -> String {
    let (fmt, linked) = value_format(model, chart);
    let num_fmt = format!("<c:numFmt formatCode=\"{}\" sourceLinked=\"{}\"/>", escape(&fmt), linked as u8);
    let ticks = "<c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/>";
    let scaling = "<c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/>";
    if chart.kind == Kind::Scatter {
        return format!(
            "<c:valAx><c:axId val=\"1001\"/>{scaling}<c:axPos val=\"b\"/>{}<c:numFmt formatCode=\"General\" sourceLinked=\"1\"/>{ticks}{AXIS_LINE}<c:crossAx val=\"1002\"/><c:crosses val=\"autoZero\"/><c:crossBetween val=\"midCat\"/></c:valAx>\
<c:valAx><c:axId val=\"1002\"/>{scaling}<c:axPos val=\"l\"/>{}{}{num_fmt}{ticks}{NO_LINE}<c:crossAx val=\"1001\"/><c:crosses val=\"autoZero\"/><c:crossBetween val=\"midCat\"/></c:valAx>",
            axis_title(&chart.x_title, false),
            gridlines(chart),
            axis_title(&chart.y_title, true),
        );
    }
    let horizontal = chart.kind == Kind::Bar;
    let (cat_pos, val_pos) = if horizontal { ("l", "b") } else { ("b", "l") };
    let between = if chart.kind == Kind::Area { "midCat" } else { "between" };
    format!(
        "<c:catAx><c:axId val=\"1001\"/>{scaling}<c:axPos val=\"{cat_pos}\"/>{}<c:numFmt formatCode=\"General\" sourceLinked=\"1\"/>{ticks}{AXIS_LINE}<c:crossAx val=\"1002\"/><c:crosses val=\"autoZero\"/><c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/><c:noMultiLvlLbl val=\"0\"/></c:catAx>\
<c:valAx><c:axId val=\"1002\"/>{scaling}<c:axPos val=\"{val_pos}\"/>{}{}{num_fmt}{ticks}{NO_LINE}<c:crossAx val=\"1001\"/><c:crosses val=\"autoZero\"/><c:crossBetween val=\"{between}\"/></c:valAx>",
        axis_title(&chart.x_title, horizontal),
        gridlines(chart),
        axis_title(&chart.y_title, !horizontal),
    )
}

pub(crate) fn chart_xml(model: &UserModel, chart: &Chart) -> String {
    let series: String = chart.series.iter().enumerate().map(|(i, s)| series_xml(model, chart, i, s)).collect();
    let grouping = match (chart.grouping, chart.kind) {
        (Grouping::Stacked, _) => "stacked",
        (Grouping::Percent, _) => "percentStacked",
        (Grouping::Standard, Kind::Column | Kind::Bar) => "clustered",
        (Grouping::Standard, _) => "standard",
    };
    let ax_ids = "<c:axId val=\"1001\"/><c:axId val=\"1002\"/>";
    let labels = labels_xml(chart);
    let plot = match chart.kind {
        Kind::Column | Kind::Bar => {
            let dir = if chart.kind == Kind::Bar { "bar" } else { "col" };
            let overlap = if chart.grouping == Grouping::Standard { "<c:overlap val=\"-10\"/>" } else { "<c:overlap val=\"100\"/>" };
            format!("<c:barChart><c:barDir val=\"{dir}\"/><c:grouping val=\"{grouping}\"/><c:varyColors val=\"0\"/>{series}{labels}<c:gapWidth val=\"80\"/>{overlap}{ax_ids}</c:barChart>")
        }
        Kind::Line => format!("<c:lineChart><c:grouping val=\"{grouping}\"/><c:varyColors val=\"0\"/>{series}{labels}<c:marker val=\"1\"/>{ax_ids}</c:lineChart>"),
        Kind::Area => format!("<c:areaChart><c:grouping val=\"{grouping}\"/><c:varyColors val=\"0\"/>{series}{labels}{ax_ids}</c:areaChart>"),
        Kind::Pie => format!("<c:pieChart><c:varyColors val=\"1\"/>{series}{labels}<c:firstSliceAng val=\"0\"/></c:pieChart>"),
        Kind::Doughnut => {
            format!("<c:doughnutChart><c:varyColors val=\"1\"/>{series}{labels}<c:firstSliceAng val=\"0\"/><c:holeSize val=\"55\"/></c:doughnutChart>")
        }
        Kind::Scatter => format!("<c:scatterChart><c:scatterStyle val=\"lineMarker\"/><c:varyColors val=\"0\"/>{series}{labels}{ax_ids}</c:scatterChart>"),
    };
    let axes = if chart.kind.has_axes() { axes_xml(model, chart) } else { String::new() };
    let title = if chart.title.is_empty() {
        "<c:autoTitleDeleted val=\"1\"/>".to_string()
    } else {
        format!("<c:title>{}</c:title><c:autoTitleDeleted val=\"0\"/>", rich(&chart.title, 1400, false, false))
    };
    let legend = match chart.legend {
        Legend::None => String::new(),
        l => {
            let pos = match l {
                Legend::Bottom => "b",
                Legend::Top => "t",
                Legend::Left => "l",
                _ => "r",
            };
            format!("<c:legend><c:legendPos val=\"{pos}\"/><c:overlay val=\"0\"/></c:legend>")
        }
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<c:chartSpace xmlns:c=\"{C_NS}\" xmlns:a=\"{A_NS}\" xmlns:r=\"{R_NS}\"><c:date1904 val=\"0\"/><c:roundedCorners val=\"0\"/>\
<c:chart>{title}<c:plotArea><c:layout/>{plot}{axes}</c:plotArea>{legend}<c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart>\
<c:spPr><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill>{}</c:spPr></c:chartSpace>",
        line("D9D9D9", 9525)
    )
}

/// Charts read back from a chart part's XML, for tests.
#[cfg(test)]
pub(crate) fn parse_for_test(xml: &str) -> Option<Chart> {
    parse_chart(xml)
}
