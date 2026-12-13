//! Lossless .xlsx saving.
//!
//! IronCalc writes only what it models: cells, styles, merges, column widths, panes,
//! conditional formatting, hyperlinks, defined names. Everything else in a workbook
//! (tables, comments, images and charts, data validation, filters, protection, page
//! setup, outline groups, macros, custom properties, …) would be lost on save.
//!
//! So when a file is opened we keep its original package, and when it is saved we
//! start from IronCalc's output and carry every part and element IronCalc does not
//! own back into it, byte for byte.
//!
//! Carried markup often points at cells ("B2:D40"). Those references must follow the
//! user's edits: inserting a row above a validated range moves the range. Each such
//! reference is *tracked*: at load it gets a marker, a conditional-formatting rule on
//! its sheet that never matches, whose formula holds the reference:
//! `AND(FALSE,"gw:17",ISREF($B$2:$D$40))`. IronCalc moves CF formula references
//! through every row/column insert, delete and move, sheet rename, cut and paste,
//! and undo/redo, exactly as it does cell formulas. At save time the marker's formula
//! says where the reference is now. Markers are hidden from the app and never written.
//!
//! Where IronCalc turns one end of a deleted range into #REF!, the range keeps its
//! size from the surviving end; when both ends are gone the feature tied to those
//! cells is dropped (a comment, a validation rule) or left where it was (an image).

use std::collections::{BTreeSet, HashMap};
use std::io::Cursor;

use ironcalc_base::cf_types::{CfRule, ConditionalFormatting};
use ironcalc_base::Model;

use crate::xmlparts::*;

const LAST_ROW: i32 = 1_048_576;
const LAST_COLUMN: i32 = 16_384;
/// Identifies marker rules: `"gw:<id>"` inside the rule's formula.
const MARK: &str = "\"gw:";
/// The x14 conditional-formatting extension, which IronCalc writes itself.
const CF_EXT_URI: &str = "{78C0D931-6437-407d-A8EE-F0AAD7539E65}";

/// Template syntax: \u{1}kind\u{4}mode\u{4}id\u{4}extra\u{1} is a tracked value;
/// \u{2} … \u{3} is a unit dropped as a whole when a reference it depends on is gone.
const TOK: char = '\u{1}';
const UNIT_START: char = '\u{2}';
const UNIT_END: char = '\u{3}';
const SEP: char = '\u{4}';

// MARK: - A1 references

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct End {
    col: Option<i32>,
    row: Option<i32>,
    abs_col: bool,
    abs_row: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Area {
    a: End,
    b: Option<End>,
}

fn column_number(letters: &str) -> Option<i32> {
    let mut n: i32 = 0;
    for c in letters.chars() {
        if !c.is_ascii_alphabetic() {
            return None;
        }
        n = n.checked_mul(26)? + (c.to_ascii_uppercase() as i32 - 'A' as i32 + 1);
    }
    (1..=LAST_COLUMN).contains(&n).then_some(n)
}

fn column_letters(mut n: i32) -> String {
    let mut s = Vec::new();
    while n > 0 {
        let r = (n - 1) % 26;
        s.push((b'A' + r as u8) as char);
        n = (n - 1) / 26;
    }
    s.iter().rev().collect()
}

fn parse_end(s: &str) -> Option<End> {
    let b = s.trim().as_bytes();
    let mut i = 0;
    let d1 = b.first() == Some(&b'$');
    if d1 {
        i += 1;
    }
    let ls = i;
    while i < b.len() && b[i].is_ascii_alphabetic() {
        i += 1;
    }
    let letters = std::str::from_utf8(&b[ls..i]).ok()?;
    let d2 = b.get(i) == Some(&b'$');
    if d2 {
        i += 1;
    }
    let ds = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i != b.len() {
        return None;
    }
    let digits = std::str::from_utf8(&b[ds..i]).ok()?;
    match (letters.is_empty(), digits.is_empty()) {
        (true, true) => None,
        (true, false) => {
            let row: i32 = digits.parse().ok()?;
            (1..=LAST_ROW).contains(&row).then_some(End { col: None, row: Some(row), abs_col: false, abs_row: d1 || d2 })
        }
        (false, true) => {
            if d2 {
                return None;
            }
            Some(End { col: Some(column_number(letters)?), row: None, abs_col: d1, abs_row: false })
        }
        (false, false) => {
            let row: i32 = digits.parse().ok()?;
            if !(1..=LAST_ROW).contains(&row) {
                return None;
            }
            Some(End { col: Some(column_number(letters)?), row: Some(row), abs_col: d1, abs_row: d2 })
        }
    }
}

fn parse_area(s: &str) -> Option<Area> {
    match s.split_once(':') {
        None => {
            let a = parse_end(s)?;
            (a.col.is_some() && a.row.is_some()).then_some(Area { a, b: None })
        }
        Some((x, y)) => {
            let a = parse_end(x)?;
            let b = parse_end(y)?;
            (a.col.is_some() == b.col.is_some() && a.row.is_some() == b.row.is_some()).then_some(Area { a, b: Some(b) })
        }
    }
}

fn fmt_end(e: &End) -> String {
    let mut s = String::new();
    if let Some(c) = e.col {
        if e.abs_col {
            s.push('$');
        }
        s.push_str(&column_letters(c));
    }
    if let Some(r) = e.row {
        if e.abs_row {
            s.push('$');
        }
        s.push_str(&r.to_string());
    }
    s
}

fn fmt_area(a: &Area) -> String {
    match &a.b {
        Some(b) => format!("{}:{}", fmt_end(&a.a), fmt_end(b)),
        None => fmt_end(&a.a),
    }
}

fn absolute(a: &Area) -> Area {
    let abs = |e: End| End { abs_col: e.col.is_some(), abs_row: e.row.is_some(), ..e };
    Area { a: abs(a.a), b: a.b.map(abs) }
}

/// Takes the numbers from `now` and the $ style from `like`.
fn styled(now: &Area, like: &Area) -> Area {
    let st = |n: End, l: End| End { abs_col: l.abs_col, abs_row: l.abs_row, ..n };
    Area { a: st(now.a, like.a), b: match (now.b, like.b) { (Some(n), Some(l)) => Some(st(n, l)), (n, _) => n } }
}

/// Splits "Sheet 1!$A$1" / "'My Sheet'!A1" into the sheet name and the area text.
fn split_sheet(s: &str) -> (Option<String>, &str) {
    match s.rfind('!') {
        None => (None, s),
        Some(i) => {
            let name = &s[..i];
            let name = match name.strip_prefix('\'').and_then(|n| n.strip_suffix('\'')) {
                Some(q) => q.replace("''", "'"),
                None => name.to_string(),
            };
            (Some(name), &s[i + 1..])
        }
    }
}

fn quote_sheet(name: &str) -> String {
    let plain = !name.is_empty()
        && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        && !name.chars().next().is_some_and(|c| c.is_ascii_digit());
    if plain {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// Where a tracked area is now, from the marker's displaced formula text.
fn resolve_area(orig: &Area, now: &str) -> Option<Area> {
    let parts: Vec<&str> = now.split(':').collect();
    let end = |s: &str| if s.contains("#REF!") { None } else { parse_end(s) };
    match (orig.b, parts.as_slice()) {
        (None, [a]) => end(a).map(|a| Area { a, b: None }),
        (Some(ob), [a, b]) => {
            let (na, nb) = (end(a), end(b));
            let shift = |e: End, from: End, to: End, sign: i32| End {
                col: e.col.map(|c| (c + sign * (to.col.unwrap_or(0) - from.col.unwrap_or(0))).clamp(1, LAST_COLUMN)),
                row: e.row.map(|r| (r + sign * (to.row.unwrap_or(0) - from.row.unwrap_or(0))).clamp(1, LAST_ROW)),
                ..e
            };
            match (na, nb) {
                (Some(a), Some(b)) => Some(Area { a, b: Some(b) }),
                // One end was deleted: keep the size from the end that survived.
                (Some(a), None) => Some(Area { a, b: Some(shift(a, orig.a, ob, 1)) }),
                (None, Some(b)) => Some(Area { a: shift(b, orig.a, ob, -1), b: Some(b) }),
                (None, None) => None,
            }
        }
        _ => None,
    }
}

// MARK: - Tracking

#[derive(Clone, Debug)]
struct Tracker {
    sheet_id: u32,
    area: Area,
}

#[derive(Default)]
struct Registry {
    trackers: Vec<Tracker>,
    index: HashMap<(u32, Area), usize>,
}

impl Registry {
    fn track(&mut self, sheet_id: u32, area: &Area) -> usize {
        let area = absolute(area);
        *self.index.entry((sheet_id, area)).or_insert_with(|| {
            self.trackers.push(Tracker { sheet_id, area });
            self.trackers.len() - 1
        })
    }
}

/// What templating needs to know about the part being read.
struct Ctx<'a> {
    sheet_id: u32,
    sheet_ids: &'a HashMap<String, u32>,
    /// Relationship ids renamed when the part's relationships were carried.
    rel_ids: &'a HashMap<String, String>,
}

impl Ctx<'_> {
    fn sheet_named(&self, name: &str) -> Option<u32> {
        self.sheet_ids.get(&name.to_lowercase()).copied()
    }
}

fn token(kind: char, mode: char, id: usize, extra: &str) -> String {
    format!("{TOK}{kind}{SEP}{mode}{SEP}{id}{SEP}{extra}{TOK}")
}

/// A token for a reference such as "Sheet2!$A$1:$A$5", or None if it isn't one.
fn ref_token(ctx: &Ctx, reg: &mut Registry, text: &str, mode: char) -> Option<String> {
    if text.contains(['[', '(', ',', '"', ' ']) {
        return None;
    }
    let (sheet, area_text) = split_sheet(text);
    let sheet_id = match &sheet {
        Some(name) => ctx.sheet_named(name)?,
        None => ctx.sheet_id,
    };
    let area = parse_area(area_text)?;
    let id = reg.track(sheet_id, &area);
    Some(token('R', mode, id, text))
}

/// A token for a space-separated list of areas (an sqref).
fn sqref_token(ctx: &Ctx, reg: &mut Registry, text: &str) -> Option<String> {
    let mut items = Vec::new();
    for part in text.split_whitespace() {
        let area = parse_area(part)?;
        items.push(format!("{}={}", reg.track(ctx.sheet_id, &area), part));
    }
    (!items.is_empty()).then(|| token('Q', 'e', 0, &items.join(";")))
}

/// Elements dropped as a whole when the cells they belong to are deleted.
const UNITS: &[&str] = &["dataValidation", "protectedRange", "ignoredError", "comment", "threadedComment", "sparkline"];

/// Turns a fragment of carried XML into a template: cell references become tokens,
/// dxf ids get re-based, relationship ids are renamed.
fn template_xml(xml: &str, ctx: &Ctx, reg: &mut Registry) -> Result<String, String> {
    let elements = all_elements(xml)?;
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for e in &elements {
        let tag = &xml[e.start..e.tag_end];
        let name = local(&e.name);
        for (key, value) in attrs(tag) {
            let Some((vs, ve)) = attr_range(tag, &key) else { continue };
            let (vs, ve) = (e.start + vs, e.start + ve);
            let replacement = match key.as_str() {
                "ref" => match name {
                    "comment" | "threadedComment" => ref_token(ctx, reg, &value, 'd'),
                    "autoFilter" | "sortState" | "sortCondition" | "table" | "dataRef" => ref_token(ctx, reg, &value, 'k'),
                    _ => None,
                },
                "sqref" => sqref_token(ctx, reg, &value),
                k if k == "dxfId" || k.ends_with("DxfId") => value.parse::<u32>().ok().map(|n| token('X', 'k', 0, &n.to_string())),
                k if k.ends_with(":id") => ctx.rel_ids.get(&value).cloned(),
                _ => None,
            };
            if let Some(r) = replacement {
                edits.push((vs, ve, r));
            }
        }
        // Text content: formulas and sqref lists in extensions, chart series.
        let is_text_ref = matches!(name, "f" | "formula1" | "formula2" | "sqref") && e.end > e.tag_end;
        if is_text_ref {
            let close = e.end - (e.name.len() + 3);
            let inner = &xml[e.tag_end..close];
            if !inner.contains('<') {
                let text = unescape(inner.trim());
                let r = if name == "sqref" { sqref_token(ctx, reg, &text) } else { ref_token(ctx, reg, &text, 'k') };
                if let Some(r) = r {
                    edits.push((e.tag_end, close, r));
                }
            }
        }
        if UNITS.contains(&name) {
            edits.push((e.start, e.start, UNIT_START.to_string()));
            edits.push((e.end, e.end, UNIT_END.to_string()));
        }
    }
    Ok(apply_edits(xml, edits))
}

fn apply_edits(xml: &str, mut edits: Vec<(usize, usize, String)>) -> String {
    // At one position: a unit that ends there closes before the next one opens.
    edits.sort_by_key(|(s, _, t)| (*s, if t.starts_with(UNIT_END) { 0 } else if t.starts_with(UNIT_START) { 1 } else { 2 }));
    let mut out = String::with_capacity(xml.len() + edits.len() * 16);
    let mut at = 0;
    for (s, e, t) in edits {
        if s < at {
            continue;
        }
        out.push_str(&xml[at..s]);
        out.push_str(&t);
        at = e;
    }
    out.push_str(&xml[at..]);
    out
}

/// Drawing anchors: the from/to cells of images, shapes and charts.
fn template_drawing(xml: &str, ctx: &Ctx, reg: &mut Registry) -> Result<String, String> {
    let elements = all_elements(xml)?;
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let text_of = |e: &Span| -> Option<(usize, usize, i32)> {
        let close = e.end.checked_sub(e.name.len() + 3)?;
        let v = xml.get(e.tag_end..close)?.trim().parse().ok()?;
        Some((e.tag_end, close, v))
    };
    for (i, anchor) in elements.iter().enumerate() {
        let kind = local(&anchor.name);
        if kind != "twoCellAnchor" && kind != "oneCellAnchor" {
            continue;
        }
        // The from/to markers and their col/row children inside this anchor.
        let inside: Vec<&Span> = elements[i + 1..].iter().take_while(|e| e.start < anchor.end).collect();
        let marker = |which: &str| -> Option<((usize, usize, i32), (usize, usize, i32))> {
            let m = inside.iter().find(|e| local(&e.name) == which)?;
            let kids: Vec<&&Span> = inside.iter().filter(|e| e.start > m.start && e.end <= m.end).collect();
            let col = text_of(kids.iter().find(|e| local(&e.name) == "col")?)?;
            let row = text_of(kids.iter().find(|e| local(&e.name) == "row")?)?;
            Some((col, row))
        };
        let Some((fc, fr)) = marker("from") else { continue };
        let to = if kind == "twoCellAnchor" { marker("to") } else { None };
        let cell = |c: i32, r: i32| End { col: Some(c + 1), row: Some(r + 1), abs_col: true, abs_row: true };
        let area = Area { a: cell(fc.2, fr.2), b: to.map(|(tc, tr)| cell(tc.2, tr.2)) };
        let id = reg.track(ctx.sheet_id, &area);
        edits.push((fc.0, fc.1, token('A', 'k', id, &format!("c1={}", fc.2))));
        edits.push((fr.0, fr.1, token('A', 'k', id, &format!("r1={}", fr.2))));
        if let Some((tc, tr)) = to {
            edits.push((tc.0, tc.1, token('A', 'k', id, &format!("c2={}", tc.2))));
            edits.push((tr.0, tr.1, token('A', 'k', id, &format!("r2={}", tr.2))));
        }
    }
    Ok(apply_edits(xml, edits))
}

/// Legacy VML for comment boxes. VML is not always well-formed XML, so this works
/// on the text: each note shape follows its comment's cell. Prefixes vary by writer
/// (Excel: v: and x:; others: ns1:, …), so they are read from the declarations.
fn template_vml(vml: &str, ctx: &Ctx, reg: &mut Registry) -> String {
    let prefix_of = |uri: &str, fallback: &str| -> String {
        let needle = format!("=\"{uri}\"");
        vml.find(&needle)
            .and_then(|at| {
                let before = &vml[..at];
                let start = before.rfind("xmlns:")? + "xmlns:".len();
                Some(before[start..].to_string())
            })
            .unwrap_or_else(|| fallback.to_string())
    };
    let v = prefix_of("urn:schemas-microsoft-com:vml", "v");
    let x = prefix_of("urn:schemas-microsoft-com:office:excel", "x");
    let (open, close) = (format!("<{v}:shape "), format!("</{v}:shape>"));
    let mut out = String::with_capacity(vml.len());
    let mut rest = vml;
    while let Some(start) = rest.find(&open) {
        let Some(len) = rest[start..].find(&close) else { break };
        let end = start + len + close.len();
        out.push_str(&rest[..start]);
        let shape = &rest[start..end];
        out.push_str(&template_note_shape(shape, &x, ctx, reg).unwrap_or_else(|| shape.to_string()));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn template_note_shape(shape: &str, x: &str, ctx: &Ctx, reg: &mut Registry) -> Option<String> {
    if !shape.contains("ObjectType=\"Note\"") {
        return None;
    }
    let inner = |tag: &str| -> Option<(usize, usize)> {
        let open = format!("<{x}:{tag}>");
        let s = shape.find(&open)? + open.len();
        let e = s + shape[s..].find(&format!("</{x}:{tag}>"))?;
        Some((s, e))
    };
    let (rs, re) = inner("Row")?;
    let (cs, ce) = inner("Column")?;
    let row: i32 = shape[rs..re].trim().parse().ok()?;
    let col: i32 = shape[cs..ce].trim().parse().ok()?;
    let area = Area { a: End { col: Some(col + 1), row: Some(row + 1), abs_col: true, abs_row: true }, b: None };
    let id = reg.track(ctx.sheet_id, &area);
    let mut edits = vec![
        (0, 0, UNIT_START.to_string()),
        (rs, re, token('N', 'd', id, &format!("r={row}"))),
        (cs, ce, token('N', 'd', id, &format!("c={col}"))),
        (shape.len(), shape.len(), UNIT_END.to_string()),
    ];
    if let Some((s, e)) = inner("Anchor") {
        edits.push((s, e, token('V', 'd', id, &format!("{row},{col},{}", shape[s..e].trim()))));
    }
    Some(apply_edits(shape, edits))
}

// MARK: - Rendering

/// Where every tracked reference is now.
struct Resolver {
    areas: Vec<Option<Area>>,
    trackers: Vec<Tracker>,
    names: HashMap<u32, String>,
    dxf_offset: u32,
}

enum Piece {
    Text(String),
    /// The reference is gone and the unit around it goes too.
    Drop,
    /// An sqref with nothing left.
    Empty,
}

impl Resolver {
    fn new(model: &Model, trackers: &[Tracker], dxf_offset: u32) -> Resolver {
        let mut now: HashMap<usize, String> = HashMap::new();
        let mut names = HashMap::new();
        for ws in &model.workbook.worksheets {
            names.insert(ws.sheet_id, ws.name.clone());
            for cf in &ws.conditional_formatting {
                let Some((id, reference)) = marker_parts(&cf.cf_rule) else { continue };
                if trackers.get(id).is_some_and(|t| t.sheet_id == ws.sheet_id) {
                    // Copying A1 elsewhere clones its rules, markers too; the marker
                    // itself is the one still on A1.
                    if cf.range == "A1" {
                        now.insert(id, reference);
                    } else {
                        now.entry(id).or_insert(reference);
                    }
                }
            }
        }
        let areas = trackers
            .iter()
            .enumerate()
            .map(|(i, t)| now.get(&i).and_then(|r| resolve_area(&t.area, r)))
            .collect();
        Resolver { areas, trackers: trackers.to_vec(), names, dxf_offset }
    }

    /// The reference as originally written (sheet prefix and $ style), pointing where it is now.
    fn reference(&self, id: usize, original: &str) -> Option<String> {
        let now = self.areas.get(id).copied().flatten()?;
        let (sheet, area_text) = split_sheet(original);
        let like = parse_area(area_text)?;
        let text = fmt_area(&styled(&now, &like));
        Some(match sheet {
            Some(_) => format!("{}!{text}", quote_sheet(self.names.get(&self.trackers[id].sheet_id)?)),
            None => text,
        })
    }

    fn piece(&self, body: &str) -> Piece {
        let f: Vec<&str> = body.split(SEP).collect();
        let [kind, mode, id, extra] = f.as_slice() else { return Piece::Text(String::new()) };
        let id: usize = id.parse().unwrap_or(usize::MAX);
        let gone = |original: &str| if *mode == "d" { Piece::Drop } else { Piece::Text(original.to_string()) };
        match *kind {
            "R" => match self.reference(id, extra) {
                Some(t) => Piece::Text(escape(&t)),
                None => gone(&escape(extra)),
            },
            "Q" => {
                let kept: Vec<String> = extra
                    .split(';')
                    .filter_map(|item| {
                        let (i, text) = item.split_once('=')?;
                        self.reference(i.parse().ok()?, text)
                    })
                    .collect();
                if kept.is_empty() { Piece::Empty } else { Piece::Text(kept.join(" ")) }
            }
            "X" => Piece::Text((extra.parse::<u32>().unwrap_or(0) + self.dxf_offset).to_string()),
            "A" => {
                let (field, original) = extra.split_once('=').unwrap_or(("", "0"));
                let value = self.areas.get(id).copied().flatten().and_then(|a| {
                    let b = a.b.unwrap_or(a.a);
                    match field {
                        "c1" => a.a.col,
                        "r1" => a.a.row,
                        "c2" => b.col,
                        "r2" => b.row,
                        _ => None,
                    }
                    .map(|n| n - 1)
                });
                Piece::Text(value.map(|v| v.to_string()).unwrap_or_else(|| original.to_string()))
            }
            "N" => {
                let (field, _) = extra.split_once('=').unwrap_or(("", "0"));
                match self.areas.get(id).copied().flatten() {
                    Some(a) => Piece::Text(if field == "r" { a.a.row.unwrap_or(1) - 1 } else { a.a.col.unwrap_or(1) - 1 }.to_string()),
                    None => Piece::Drop,
                }
            }
            "V" => {
                let mut it = extra.splitn(3, ',');
                let (Some(r0), Some(c0), Some(anchor)) = (it.next(), it.next(), it.next()) else { return Piece::Text(extra.to_string()) };
                let (r0, c0): (i32, i32) = (r0.parse().unwrap_or(0), c0.parse().unwrap_or(0));
                match self.areas.get(id).copied().flatten() {
                    Some(a) => {
                        let dr = a.a.row.unwrap_or(1) - 1 - r0;
                        let dc = a.a.col.unwrap_or(1) - 1 - c0;
                        let nums: Vec<i32> = anchor.split(',').filter_map(|n| n.trim().parse().ok()).collect();
                        if nums.len() != 8 {
                            return Piece::Text(anchor.to_string());
                        }
                        let moved: Vec<String> = nums
                            .iter()
                            .enumerate()
                            .map(|(i, n)| match i {
                                0 | 4 => (n + dc).max(0),
                                2 | 6 => (n + dr).max(0),
                                _ => *n,
                            }
                            .to_string())
                            .collect();
                        Piece::Text(moved.join(", "))
                    }
                    None => Piece::Drop,
                }
            }
            _ => Piece::Text(String::new()),
        }
    }

    fn render(&self, template: &str) -> String {
        let mut out = String::with_capacity(template.len());
        // Inside a unit: its text so far, whether it is dropped, and its sqref counts.
        let mut unit: Option<(String, bool, usize, usize)> = None;
        let mut chars = template.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            match c {
                UNIT_START => unit = Some((String::new(), false, 0, 0)),
                UNIT_END => {
                    if let Some((text, dropped, sqrefs, empty)) = unit.take() {
                        if !dropped && !(sqrefs > 0 && empty == sqrefs) {
                            out.push_str(&text);
                        }
                    }
                }
                TOK => {
                    let rest = &template[i + 1..];
                    let len = rest.find(TOK).unwrap_or(rest.len());
                    let body = &rest[..len];
                    for _ in 0..body.chars().count() + 1 {
                        chars.next();
                    }
                    let piece = self.piece(body);
                    let is_sqref = body.starts_with('Q');
                    let target = match unit.as_mut() {
                        Some((text, dropped, sqrefs, empty)) => {
                            if is_sqref {
                                *sqrefs += 1;
                            }
                            match &piece {
                                Piece::Drop => *dropped = true,
                                Piece::Empty => *empty += 1,
                                Piece::Text(_) => {}
                            }
                            text
                        }
                        None => &mut out,
                    };
                    if let Piece::Text(t) = piece {
                        target.push_str(&t);
                    }
                }
                _ => match unit.as_mut() {
                    Some((text, ..)) => text.push(c),
                    None => out.push(c),
                },
            }
        }
        out
    }
}

/// The marker's id and its (displaced) reference, if this rule is a marker.
fn marker_parts(rule: &CfRule) -> Option<(usize, String)> {
    let CfRule::Formula { formula, .. } = rule else { return None };
    let at = formula.find(MARK)? + MARK.len();
    let id = formula[at..].split('"').next()?.parse().ok()?;
    let r = formula.find("ISREF(")? + "ISREF(".len();
    let end = formula.rfind("))")?;
    Some((id, formula.get(r..end)?.to_string()))
}

pub(crate) fn is_marker(rule: &CfRule) -> bool {
    matches!(rule, CfRule::Formula { formula, .. } if formula.contains(MARK))
}

// MARK: - The carried package

/// The worksheet elements IronCalc writes. Everything else is carried.
const SHEET_OWNED: &[&str] = &["dimension", "sheetViews", "cols", "sheetData", "mergeCells", "conditionalFormatting", "hyperlinks"];

/// CT_Worksheet child order.
const SHEET_ORDER: &[&str] = &[
    "sheetPr", "dimension", "sheetViews", "sheetFormatPr", "cols", "sheetData", "sheetCalcPr", "sheetProtection",
    "protectedRanges", "scenarios", "autoFilter", "sortState", "dataConsolidate", "customSheetViews", "mergeCells",
    "phoneticPr", "conditionalFormatting", "dataValidations", "hyperlinks", "printOptions", "pageMargins", "pageSetup",
    "headerFooter", "rowBreaks", "colBreaks", "customProperties", "cellWatches", "ignoredErrors", "smartTags", "drawing",
    "legacyDrawing", "legacyDrawingHF", "drawingHF", "picture", "oleObjects", "controls", "webPublishItems", "tableParts",
    "extLst",
];

/// CT_Workbook child order; IronCalc writes bookViews, sheets, definedNames, calcPr.
const WORKBOOK_ORDER: &[&str] = &[
    "fileVersion", "fileSharing", "workbookPr", "workbookProtection", "bookViews", "sheets", "functionGroups",
    "externalReferences", "definedNames", "calcPr", "oleSize", "customWorkbookViews", "pivotCaches", "smartTagPr",
    "smartTagTypes", "webPublishing", "fileRecoveryPr", "webPublishObjects", "extLst",
];
const WORKBOOK_OWNED: &[&str] = &["bookViews", "sheets", "definedNames", "calcPr"];

/// Workbook relationships IronCalc writes itself, or that must not survive (calcChain).
const WORKBOOK_RELS_DROPPED: &[&str] =
    &["worksheet", "chartsheet", "dialogsheet", "macrosheet", "styles", "sharedStrings", "theme", "sheetMetadata", "calcChain", "volatileDependencies"];

struct SheetCarry {
    root_tag: String,
    /// Carried top-level elements as templates, by local name.
    fragments: Vec<(String, String)>,
    /// Carried <ext> elements of the sheet's extLst.
    exts: Vec<String>,
    /// Carried relationships; targets are absolute part names.
    rels: Vec<Rel>,
    /// Row and column outline attributes, per tracked run.
    rows: Vec<(usize, String)>,
    cols: Vec<(usize, String)>,
}

struct Templated {
    text: String,
    /// For table parts: the sheet whose header cells name the columns.
    table_sheet: Option<u32>,
}

pub(crate) struct Preserved {
    original: Parts,
    trackers: Vec<Tracker>,
    sheets: HashMap<u32, SheetCarry>,
    workbook_root: String,
    workbook_fragments: Vec<(String, String)>,
    workbook_rels: Vec<Rel>,
    workbook_type: Option<String>,
    package_rels: Vec<Rel>,
    core_part: Option<String>,
    /// Parts copied from the original; some are templates.
    copied: BTreeSet<String>,
    templates: HashMap<String, Templated>,
    dxfs: Vec<String>,
    table_styles: Option<String>,
    /// Defined names that are only references (print areas, print titles, named
    /// ranges): (name, localSheetId, original text, template). IronCalc does not move
    /// defined names when rows or columns move; these are moved here, as long as the
    /// name still reads as it did in the file.
    names: Vec<(String, Option<String>, String, String)>,
}

impl Preserved {
    /// Reads what saving must keep from the original package and adds the markers
    /// to `model`. Call before the model is wrapped in a UserModel.
    pub(crate) fn build(original: Parts, model: &mut Model) -> Result<Preserved, String> {
        let package_rels = parse_rels(&text(&original, "_rels/.rels").ok_or("missing _rels/.rels")?);
        let wb_part = package_rels
            .iter()
            .find(|r| r.short_kind() == "officeDocument")
            .map(|r| resolve("", &r.target))
            .ok_or("no workbook in the package")?;
        let wb_xml = text(&original, &wb_part).ok_or("missing workbook part")?;
        let wb_doc = parse_doc(&wb_xml)?;
        let wb_rels_all = parse_rels(&text(&original, &rels_path(&wb_part)).unwrap_or_default());

        // Sheets: name and sheetId → original part.
        let mut sheet_parts: HashMap<u32, String> = HashMap::new();
        let mut sheet_ids: HashMap<String, u32> = HashMap::new();
        for e in all_elements(&wb_xml)?.iter().filter(|e| local(&e.name) == "sheet") {
            let tag = &wb_xml[e.start..e.tag_end];
            let (Some(name), Some(id)) = (attr(tag, "name"), attr(tag, "sheetId").and_then(|v| v.parse::<u32>().ok())) else { continue };
            sheet_ids.insert(name.to_lowercase(), id);
            let rid = attrs(tag).into_iter().find(|(k, _)| k.ends_with(":id")).map(|(_, v)| v);
            if let Some(rel) = rid.and_then(|rid| wb_rels_all.iter().find(|r| r.id == rid)) {
                if rel.short_kind() == "worksheet" {
                    sheet_parts.insert(id, resolve(&wb_part, &rel.target));
                }
            }
        }

        let mut reg = Registry::default();
        let mut sheets = HashMap::new();
        let mut templates: HashMap<String, Templated> = HashMap::new();
        let mut copied = BTreeSet::new();
        let mut rel_counter = 0usize;

        for ws in &model.workbook.worksheets {
            let Some(part) = sheet_parts.get(&ws.sheet_id) else { continue };
            let Some(xml) = text(&original, part) else { continue };
            let doc = parse_doc(&xml)?;

            // Relationships: hyperlinks are IronCalc's; the rest are carried under new ids.
            let mut rel_ids = HashMap::new();
            let mut rels = Vec::new();
            for r in parse_rels(&text(&original, &rels_path(part)).unwrap_or_default()) {
                if r.short_kind() == "hyperlink" {
                    continue;
                }
                rel_counter += 1;
                let id = format!("gw{rel_counter}");
                rel_ids.insert(r.id.clone(), id.clone());
                let target = if r.external { r.target.clone() } else { resolve(part, &r.target) };
                rels.push(Rel { id, kind: r.kind.clone(), target, external: r.external });
            }
            let ctx = Ctx { sheet_id: ws.sheet_id, sheet_ids: &sheet_ids, rel_ids: &rel_ids };

            let mut fragments = Vec::new();
            let mut exts = Vec::new();
            let mut rows = Vec::new();
            let mut cols = Vec::new();
            for child in &doc.children {
                let name = local(&child.name).to_string();
                let fragment = &xml[child.start..child.end];
                match name.as_str() {
                    "extLst" => {
                        let ext_doc = parse_doc(fragment)?;
                        for ext in &ext_doc.children {
                            let ext_xml = &fragment[ext.start..ext.end];
                            if attr(&fragment[ext.start..ext.tag_end], "uri").as_deref() != Some(CF_EXT_URI) {
                                exts.push(template_xml(ext_xml, &ctx, &mut reg)?);
                            }
                        }
                    }
                    "sheetData" => rows = outline_runs(fragment, "row", &ctx, &mut reg)?,
                    "cols" => cols = outline_runs(fragment, "col", &ctx, &mut reg)?,
                    n if SHEET_OWNED.contains(&n) => {}
                    _ => fragments.push((name, template_xml(fragment, &ctx, &mut reg)?)),
                }
            }

            // Parts the sheet points to (drawings, comments, tables, …), and theirs.
            for r in rels.iter().filter(|r| !r.external) {
                collect_parts(&original, &r.target, Some(r.short_kind()), &ctx, &mut reg, &mut copied, &mut templates)?;
            }

            sheets.insert(
                ws.sheet_id,
                SheetCarry { root_tag: xml[doc.root.start..doc.root.tag_end].to_string(), fragments, exts, rels, rows, cols },
            );
        }

        // Workbook-level: carried elements and relationships (macros, custom XML, …).
        let mut wb_rel_ids = HashMap::new();
        let mut workbook_rels = Vec::new();
        for r in &wb_rels_all {
            if WORKBOOK_RELS_DROPPED.contains(&r.short_kind()) {
                continue;
            }
            rel_counter += 1;
            let id = format!("gw{rel_counter}");
            wb_rel_ids.insert(r.id.clone(), id.clone());
            let target = if r.external { r.target.clone() } else { resolve(&wb_part, &r.target) };
            workbook_rels.push(Rel { id, kind: r.kind.clone(), target, external: r.external });
        }
        let first_sheet = model.workbook.worksheets.first().map(|w| w.sheet_id).unwrap_or(0);
        let wb_ctx = Ctx { sheet_id: first_sheet, sheet_ids: &sheet_ids, rel_ids: &wb_rel_ids };
        let mut workbook_fragments = Vec::new();
        for child in &wb_doc.children {
            let name = local(&child.name).to_string();
            if !WORKBOOK_OWNED.contains(&name.as_str()) {
                workbook_fragments.push((name, template_xml(&wb_xml[child.start..child.end], &wb_ctx, &mut reg)?));
            }
        }
        for r in workbook_rels.iter().filter(|r| !r.external) {
            collect_parts(&original, &r.target, None, &wb_ctx, &mut reg, &mut copied, &mut templates)?;
        }
        let mut names = Vec::new();
        for e in all_elements(&wb_xml)?.iter().filter(|e| local(&e.name) == "definedName" && e.end > e.tag_end) {
            let tag = &wb_xml[e.start..e.tag_end];
            let Some(name) = attr(tag, "name") else { continue };
            let scope = attr(tag, "localSheetId");
            let close = e.end - (e.name.len() + 3);
            let body = unescape(wb_xml[e.tag_end..close].trim());
            let mut pieces = Vec::new();
            for item in body.split(',') {
                match ref_token(&wb_ctx, &mut reg, item.trim(), 'k') {
                    Some(t) if split_sheet(item.trim()).0.is_some() => pieces.push(t),
                    _ => {
                        pieces.clear();
                        break;
                    }
                }
            }
            if !pieces.is_empty() {
                names.push((name, scope, body, pieces.join(",")));
            }
        }

        // Package-level: custom properties, thumbnail. Core properties are merged.
        let core_part = package_rels.iter().find(|r| r.short_kind() == "core-properties").map(|r| resolve("", &r.target));
        let mut kept_package_rels = Vec::new();
        for r in &package_rels {
            if matches!(r.short_kind(), "officeDocument" | "core-properties" | "extended-properties") {
                continue;
            }
            rel_counter += 1;
            let target = if r.external { r.target.clone() } else { resolve("", &r.target) };
            kept_package_rels.push(Rel { id: format!("gw{rel_counter}"), kind: r.kind.clone(), target, external: r.external });
        }
        for r in kept_package_rels.iter().filter(|r| !r.external) {
            collect_parts(&original, &r.target, None, &wb_ctx, &mut reg, &mut copied, &mut templates)?;
        }

        // Styles that carried markup refers to by index.
        let styles_part = wb_rels_all.iter().find(|r| r.short_kind() == "styles").map(|r| resolve(&wb_part, &r.target));
        let (dxfs, table_styles) = match styles_part.and_then(|p| text(&original, &p)) {
            Some(styles) => original_dxfs(&styles, &wb_ctx, &mut reg)?,
            None => (vec![], None),
        };

        let content_types = ContentTypes::parse(&text(&original, "[Content_Types].xml").unwrap_or_default());
        let workbook_type = content_types.override_for(&wb_part).map(str::to_string);

        // Markers: one never-matching CF rule per tracked reference, on its sheet.
        for (id, t) in reg.trackers.iter().enumerate() {
            let Some(ws) = model.workbook.worksheets.iter_mut().find(|w| w.sheet_id == t.sheet_id) else { continue };
            let priority = 1_000_000 + id as u32;
            ws.conditional_formatting.push(ConditionalFormatting {
                range: "A1".to_string(),
                cf_rule: CfRule::Formula {
                    formula: format!("=AND(FALSE,{MARK}{id}\",ISREF({}))", fmt_area(&t.area)),
                    dxf_id: 0,
                    stop_if_true: false,
                },
                priority,
            });
        }

        Ok(Preserved {
            workbook_root: wb_xml[wb_doc.root.start..wb_doc.root.tag_end].to_string(),
            original,
            trackers: reg.trackers,
            sheets,
            workbook_fragments,
            workbook_rels,
            workbook_type,
            package_rels: kept_package_rels,
            core_part,
            copied,
            templates,
            dxfs,
            table_styles,
            names,
        })
    }

    /// Writes the workbook: IronCalc's output with everything carried put back.
    pub(crate) fn save(&self, model: &Model) -> Result<Vec<u8>, String> {
        let cursor = ironcalc::export::save_xlsx_to_writer(model, Cursor::new(Vec::new())).map_err(|e| e.to_string())?;
        let mut out = read_zip(&cursor.into_inner())?;

        let styles = text(&out, "xl/styles.xml").ok_or("IronCalc wrote no styles")?;
        let dxf_offset = dxf_count(&styles);
        let res = Resolver::new(model, &self.trackers, dxf_offset);
        let mut types = ContentTypes::parse(&text(&out, "[Content_Types].xml").unwrap_or_default());
        let original_types = ContentTypes::parse(&text(&self.original, "[Content_Types].xml").unwrap_or_default());

        // Worksheets.
        for (index, ws) in model.workbook.worksheets.iter().enumerate() {
            let part = format!("xl/worksheets/sheet{}.xml", index + 1);
            let Some(xml) = text(&out, &part) else { continue };
            let xml = strip_markers(&xml)?;
            let merged = match self.sheets.get(&ws.sheet_id) {
                Some(carry) => {
                    let (sheet_xml, rels) = self.merge_sheet(&xml, carry, &part, &res, &out)?;
                    if !rels.is_empty() {
                        out.insert(rels_path(&part), write_rels(&rels).into_bytes());
                    }
                    sheet_xml
                }
                None => xml,
            };
            out.insert(part, merged.into_bytes());
        }

        // Workbook.
        let wb = text(&out, "xl/workbook.xml").ok_or("IronCalc wrote no workbook")?;
        out.insert("xl/workbook.xml".into(), self.merge_workbook(&wb, &res)?.into_bytes());
        let mut wb_rels = parse_rels(&text(&out, "xl/_rels/workbook.xml.rels").unwrap_or_default());
        for r in &self.workbook_rels {
            wb_rels.push(Rel { target: target_from("xl/workbook.xml", r), ..r.clone() });
        }
        out.insert("xl/_rels/workbook.xml.rels".into(), write_rels(&wb_rels).into_bytes());
        if let Some(t) = &self.workbook_type {
            types.set_override("xl/workbook.xml", t);
        }

        // Package relationships and document properties.
        let mut pkg = parse_rels(&text(&out, "_rels/.rels").unwrap_or_default());
        for r in &self.package_rels {
            pkg.push(Rel { target: target_from("", r), ..r.clone() });
        }
        out.insert("_rels/.rels".into(), write_rels(&pkg).into_bytes());
        if let Some(core) = self.core_part.as_ref().and_then(|p| text(&self.original, p)) {
            let ours = text(&out, "docProps/core.xml").unwrap_or_default();
            out.insert("docProps/core.xml".into(), merge_core(&core, &ours).into_bytes());
        }

        // Styles: the original dxfs (re-based) and custom table styles.
        out.insert("xl/styles.xml".into(), self.merge_styles(&styles, &res)?.into_bytes());

        // Carried parts.
        for name in &self.copied {
            if out.contains_key(name) {
                continue;
            }
            let bytes = match self.templates.get(name) {
                Some(t) => {
                    let mut rendered = res.render(&t.text);
                    if let Some(sheet_id) = t.table_sheet {
                        rendered = fix_table_columns(&rendered, model, sheet_id)?;
                    }
                    rendered.into_bytes()
                }
                None => match self.original.get(name) {
                    Some(b) => b.clone(),
                    None => continue,
                },
            };
            out.insert(name.clone(), bytes);
            if let Some(t) = original_types.override_for(name) {
                types.set_override(name, t);
            }
            if let Some(ext) = name.rsplit('.').next() {
                if !types.has_default(ext) {
                    if let Some((x, t)) = original_types.defaults.iter().find(|(x, _)| x.eq_ignore_ascii_case(ext)) {
                        types.defaults.push((x.clone(), t.clone()));
                    }
                }
            }
        }
        out.insert("[Content_Types].xml".into(), types.write().into_bytes());
        write_zip(&out)
    }

    fn merge_sheet(&self, xml: &str, carry: &SheetCarry, part: &str, res: &Resolver, out: &Parts) -> Result<(String, Vec<Rel>), String> {
        let doc = parse_doc(xml)?;
        let mut children: Vec<(usize, String)> = Vec::new();
        let rank = |n: &str| SHEET_ORDER.iter().position(|x| *x == n).unwrap_or(SHEET_ORDER.len());
        let mut ext_items: Vec<String> = Vec::new();
        for c in &doc.children {
            let name = local(&c.name);
            let frag = &xml[c.start..c.end];
            match name {
                "extLst" => {
                    let ext_doc = parse_doc(frag)?;
                    ext_items.extend(ext_doc.children.iter().map(|e| frag[e.start..e.end].to_string()));
                }
                "sheetData" if !carry.rows.is_empty() => children.push((rank(name), with_row_outline(frag, &carry.rows, res)?)),
                "cols" if !carry.cols.is_empty() => children.push((rank(name), with_col_outline(Some(frag), &carry.cols, res)?)),
                _ => children.push((rank(name), frag.to_string())),
            }
        }
        if !carry.cols.is_empty() && !doc.children.iter().any(|c| local(&c.name) == "cols") {
            let cols = with_col_outline(None, &carry.cols, res)?;
            if !cols.is_empty() {
                children.push((rank("cols"), cols));
            }
        }
        for (name, template) in &carry.fragments {
            let rendered = res.render(template);
            let rendered = fix_counts(&rendered);
            if !rendered.trim().is_empty() {
                children.push((rank(name), rendered));
            }
        }
        ext_items.extend(carry.exts.iter().map(|t| fix_counts(&res.render(t))).filter(|t| !t.trim().is_empty()));
        if !ext_items.is_empty() {
            children.push((rank("extLst"), format!("<extLst>{}</extLst>", ext_items.join(""))));
        }
        children.sort_by_key(|(r, _)| *r);

        let root = merge_root(&xml[doc.root.start..doc.root.tag_end], &carry.root_tag);
        let body: String = children.into_iter().map(|(_, s)| s).collect();
        let merged = format!("{}{root}{body}{}", &xml[..doc.root.start], &xml[doc.content_end..]);

        let mut rels = parse_rels(&text(out, &rels_path(part)).unwrap_or_default());
        for r in &carry.rels {
            rels.push(Rel { target: target_from(part, r), ..r.clone() });
        }
        Ok((merged, rels))
    }

    fn merge_workbook(&self, xml: &str, res: &Resolver) -> Result<String, String> {
        let doc = parse_doc(xml)?;
        let rank = |n: &str| WORKBOOK_ORDER.iter().position(|x| *x == n).unwrap_or(WORKBOOK_ORDER.len());
        let mut children: Vec<(usize, String)> = doc
            .children
            .iter()
            .map(|c| {
                let frag = &xml[c.start..c.end];
                let frag = if local(&c.name) == "definedNames" { self.move_names(frag, res) } else { frag.to_string() };
                (rank(local(&c.name)), frag)
            })
            .collect();
        for (name, template) in &self.workbook_fragments {
            children.push((rank(name), res.render(template)));
        }
        children.sort_by_key(|(r, _)| *r);
        let root = merge_root(&xml[doc.root.start..doc.root.tag_end], &self.workbook_root);
        let body: String = children.into_iter().map(|(_, s)| s).collect();
        Ok(format!("{}{root}{body}{}", &xml[..doc.root.start], &xml[doc.content_end..]))
    }

    /// Moves reference-only defined names the user has not changed.
    fn move_names(&self, xml: &str, res: &Resolver) -> String {
        let Ok(elements) = all_elements(xml) else { return xml.to_string() };
        let same = |a: &str, b: &str| a.replace(['\'', '$'], "").eq_ignore_ascii_case(&b.replace(['\'', '$'], ""));
        let mut edits = Vec::new();
        for e in elements.iter().filter(|e| local(&e.name) == "definedName" && e.end > e.tag_end) {
            let tag = &xml[e.start..e.tag_end];
            let (Some(name), scope) = (attr(tag, "name"), attr(tag, "localSheetId")) else { continue };
            let close = e.end - (e.name.len() + 3);
            let now = unescape(xml[e.tag_end..close].trim());
            let found = self.names.iter().find(|(n, s, original, _)| *n == name && *s == scope && same(original, &now));
            if let Some((_, _, _, template)) = found {
                edits.push((e.tag_end, close, res.render(template)));
            }
        }
        apply_edits(xml, edits)
    }

    fn merge_styles(&self, xml: &str, res: &Resolver) -> Result<String, String> {
        if self.dxfs.is_empty() && self.table_styles.is_none() {
            return Ok(xml.to_string());
        }
        let doc = parse_doc(xml)?;
        let mut out = String::with_capacity(xml.len() + 1024);
        out.push_str(&xml[..doc.root.tag_end]);
        let mut wrote_dxfs = false;
        let dxfs_xml = |ours: Option<&str>| -> Result<String, String> {
            let mut items: Vec<String> = Vec::new();
            if let Some(ours) = ours {
                let d = parse_doc(ours)?;
                items.extend(d.children.iter().map(|c| ours[c.start..c.end].to_string()));
            }
            items.extend(self.dxfs.iter().cloned());
            Ok(format!("<dxfs count=\"{}\">{}</dxfs>", items.len(), items.join("")))
        };
        for c in &doc.children {
            let frag = &xml[c.start..c.end];
            match local(&c.name) {
                "dxfs" => {
                    out.push_str(&dxfs_xml(Some(frag))?);
                    wrote_dxfs = true;
                    if let Some(t) = &self.table_styles {
                        out.push_str(&res.render(t));
                    }
                }
                "tableStyles" if self.table_styles.is_some() => {}
                _ => out.push_str(frag),
            }
        }
        if !wrote_dxfs {
            out.push_str(&dxfs_xml(None)?);
            if let Some(t) = &self.table_styles {
                out.push_str(&res.render(t));
            }
        }
        out.push_str(&xml[doc.content_end..]);
        Ok(out)
    }
}

/// Copies a part and everything it links to, templating the kinds that hold cell
/// references.
fn collect_parts(
    original: &Parts,
    part: &str,
    kind: Option<&str>,
    ctx: &Ctx,
    reg: &mut Registry,
    copied: &mut BTreeSet<String>,
    templates: &mut HashMap<String, Templated>,
) -> Result<(), String> {
    if copied.contains(part) || !original.contains_key(part) || part.starts_with("xl/worksheets/sheet") {
        return Ok(());
    }
    copied.insert(part.to_string());
    let no_ids = HashMap::new();
    let part_ctx = Ctx { sheet_id: ctx.sheet_id, sheet_ids: ctx.sheet_ids, rel_ids: &no_ids };
    let templated = match kind {
        Some("drawing") => Some(Templated { text: template_drawing(&text(original, part).unwrap_or_default(), &part_ctx, reg)?, table_sheet: None }),
        Some("vmlDrawing") => Some(Templated { text: template_vml(&text(original, part).unwrap_or_default(), &part_ctx, reg), table_sheet: None }),
        Some("comments") | Some("threadedComment") | Some("chart") => {
            Some(Templated { text: template_xml(&text(original, part).unwrap_or_default(), &part_ctx, reg)?, table_sheet: None })
        }
        Some("table") => Some(Templated {
            text: template_xml(&text(original, part).unwrap_or_default(), &part_ctx, reg)?,
            table_sheet: Some(ctx.sheet_id),
        }),
        _ => None,
    };
    if let Some(t) = templated {
        templates.insert(part.to_string(), t);
    }
    let rels_name = rels_path(part);
    if let Some(rels) = text(original, &rels_name) {
        copied.insert(rels_name);
        for r in parse_rels(&rels).iter().filter(|r| !r.external) {
            let target = resolve(part, &r.target);
            collect_parts(original, &target, Some(r.short_kind()), ctx, reg, copied, templates)?;
        }
    }
    Ok(())
}

fn target_from(owner: &str, r: &Rel) -> String {
    if r.external {
        r.target.clone()
    } else {
        relative(owner, &r.target)
    }
}

/// Runs of rows (or columns) with the same outline attributes, each tracked.
fn outline_runs(fragment: &str, element: &str, ctx: &Ctx, reg: &mut Registry) -> Result<Vec<(usize, String)>, String> {
    let mut items: Vec<(i32, i32, String)> = Vec::new();
    for e in all_elements(fragment)?.iter().filter(|e| local(&e.name) == element) {
        let tag = &fragment[e.start..e.tag_end];
        let level = attr(tag, "outlineLevel").filter(|v| v != "0");
        let collapsed = attr(tag, "collapsed").filter(|v| v == "1" || v == "true");
        if level.is_none() && collapsed.is_none() {
            continue;
        }
        let mut attrs = String::new();
        if let Some(l) = level {
            attrs.push_str(&format!(" outlineLevel=\"{l}\""));
        }
        if collapsed.is_some() {
            attrs.push_str(" collapsed=\"1\"");
        }
        let (lo, hi) = if element == "row" {
            let r = attr(tag, "r").and_then(|v| v.parse().ok()).unwrap_or(0);
            (r, r)
        } else {
            (attr(tag, "min").and_then(|v| v.parse().ok()).unwrap_or(0), attr(tag, "max").and_then(|v| v.parse().ok()).unwrap_or(0))
        };
        if lo < 1 || hi < lo {
            continue;
        }
        match items.last_mut() {
            Some((_, last_hi, last_attrs)) if *last_hi + 1 == lo && *last_attrs == attrs => *last_hi = hi,
            _ => items.push((lo, hi, attrs)),
        }
    }
    Ok(items
        .into_iter()
        .map(|(lo, hi, attrs)| {
            let end = |n: i32| {
                if element == "row" {
                    End { col: None, row: Some(n), abs_col: false, abs_row: true }
                } else {
                    End { col: Some(n), row: None, abs_col: true, abs_row: false }
                }
            };
            (reg.track(ctx.sheet_id, &Area { a: end(lo), b: Some(end(hi)) }), attrs)
        })
        .collect())
}

/// Adds outline attributes to IronCalc's rows, adding empty rows where needed.
fn with_row_outline(sheet_data: &str, runs: &[(usize, String)], res: &Resolver) -> Result<String, String> {
    let mut wanted: std::collections::BTreeMap<i32, &str> = std::collections::BTreeMap::new();
    for (id, attrs) in runs {
        let Some(a) = res.areas.get(*id).copied().flatten() else { continue };
        let (lo, hi) = (a.a.row.unwrap_or(1), a.b.and_then(|b| b.row).unwrap_or(a.a.row.unwrap_or(1)));
        for r in lo..=hi {
            wanted.insert(r, attrs);
        }
    }
    if wanted.is_empty() {
        return Ok(sheet_data.to_string());
    }
    let doc = parse_doc(sheet_data)?;
    let mut out = String::with_capacity(sheet_data.len() + wanted.len() * 32);
    out.push_str(&sheet_data[..doc.root.tag_end.min(doc.content_end)]);
    let mut pending = wanted.iter().peekable();
    let root_is_empty = doc.root.end == doc.root.tag_end && sheet_data[..doc.root.tag_end].ends_with("/>");
    let open_tag = if root_is_empty { format!("{}>", sheet_data[..doc.root.tag_end].trim_end_matches("/>")) } else { String::new() };
    if root_is_empty {
        out.clear();
        out.push_str(&open_tag);
    }
    for c in &doc.children {
        let frag = &sheet_data[c.start..c.end];
        let tag = &sheet_data[c.start..c.tag_end];
        let r: i32 = attr(tag, "r").and_then(|v| v.parse().ok()).unwrap_or(0);
        while let Some((&pr, attrs)) = pending.peek() {
            if pr >= r {
                break;
            }
            out.push_str(&format!("<row r=\"{pr}\"{attrs}/>"));
            pending.next();
        }
        if pending.peek().is_some_and(|(&pr, _)| pr == r) {
            let (_, attrs) = pending.next().unwrap_or((&0, &""));
            let mut new_tag = tag.to_string();
            for (k, v) in attrs_list(attrs) {
                new_tag = set_attr(&new_tag, &k, &v);
            }
            out.push_str(&new_tag);
            out.push_str(&frag[tag.len()..]);
        } else {
            out.push_str(frag);
        }
    }
    for (pr, attrs) in pending {
        out.push_str(&format!("<row r=\"{pr}\"{attrs}/>"));
    }
    if root_is_empty {
        out.push_str("</sheetData>");
    } else {
        out.push_str(&sheet_data[doc.content_end..]);
    }
    Ok(out)
}

fn attrs_list(attrs: &str) -> Vec<(String, String)> {
    crate::xmlparts::attrs(&format!("<x{attrs}/>")).into_iter().map(|(k, v)| (k, unescape(&v))).collect()
}

/// Adds outline attributes to IronCalc's <cols>, splitting ranges as needed.
fn with_col_outline(cols: Option<&str>, runs: &[(usize, String)], res: &Resolver) -> Result<String, String> {
    // Column → its attributes (without min/max), from IronCalc's output.
    let mut per: std::collections::BTreeMap<i32, Vec<(String, String)>> = std::collections::BTreeMap::new();
    if let Some(cols) = cols {
        for e in all_elements(cols)?.iter().filter(|e| local(&e.name) == "col") {
            let tag = &cols[e.start..e.tag_end];
            let min: i32 = attr(tag, "min").and_then(|v| v.parse().ok()).unwrap_or(0);
            let max: i32 = attr(tag, "max").and_then(|v| v.parse().ok()).unwrap_or(0);
            let rest: Vec<(String, String)> =
                attrs(tag).into_iter().filter(|(k, _)| k != "min" && k != "max").map(|(k, v)| (k, unescape(&v))).collect();
            for c in min.max(1)..=max.min(LAST_COLUMN) {
                per.insert(c, rest.clone());
            }
        }
    }
    for (id, extra) in runs {
        let Some(a) = res.areas.get(*id).copied().flatten() else { continue };
        let (lo, hi) = (a.a.col.unwrap_or(1), a.b.and_then(|b| b.col).unwrap_or(a.a.col.unwrap_or(1)));
        for c in lo..=hi {
            let entry = per.entry(c).or_default();
            for (k, v) in attrs_list(extra) {
                entry.retain(|(x, _)| *x != k);
                entry.push((k, v));
            }
        }
    }
    if per.is_empty() {
        return Ok(cols.map(str::to_string).unwrap_or_default());
    }
    let mut out = String::from("<cols>");
    let mut iter = per.into_iter().peekable();
    while let Some((start, attrs)) = iter.next() {
        let mut end = start;
        while let Some((next, next_attrs)) = iter.peek() {
            if *next == end + 1 && *next_attrs == attrs {
                end = *next;
                iter.next();
            } else {
                break;
            }
        }
        let a: String = attrs.iter().map(|(k, v)| format!(" {k}=\"{}\"", escape(v))).collect();
        out.push_str(&format!("<col min=\"{start}\" max=\"{end}\"{a}/>"));
    }
    out.push_str("</cols>");
    Ok(out)
}

/// Removes marker rules from IronCalc's conditional formatting.
fn strip_markers(xml: &str) -> Result<String, String> {
    if !xml.contains("&quot;gw:") && !xml.contains("\"gw:") {
        return Ok(xml.to_string());
    }
    let doc = parse_doc(xml)?;
    let mut edits = Vec::new();
    for c in doc.children.iter().filter(|c| local(&c.name) == "conditionalFormatting") {
        let frag = &xml[c.start..c.end];
        let inner = parse_doc(frag)?;
        let rules: Vec<&Span> = inner.children.iter().filter(|r| local(&r.name) == "cfRule").collect();
        let markers: Vec<&&Span> = rules.iter().filter(|r| frag[r.start..r.end].contains("&quot;gw:")).collect();
        if markers.is_empty() {
            continue;
        }
        if markers.len() == rules.len() {
            edits.push((c.start, c.end, String::new()));
        } else {
            for m in markers {
                edits.push((c.start + m.start, c.start + m.end, String::new()));
            }
        }
    }
    Ok(apply_edits(xml, edits))
}

/// Recounts containers whose items may have been dropped; removes empty ones.
fn fix_counts(xml: &str) -> String {
    let mut s = xml.to_string();
    for (container, item) in [("dataValidations", "dataValidation"), ("x14:dataValidations", "x14:dataValidation")] {
        let open = format!("<{container}");
        let Some(start) = s.find(&open) else { continue };
        let close = format!("</{container}>");
        let Some(end_rel) = s[start..].find(&close) else { continue };
        let end = start + end_rel + close.len();
        let block = &s[start..end];
        let count = block.matches(&format!("<{item} ")).count() + block.matches(&format!("<{item}>")).count();
        let replacement = if count == 0 {
            String::new()
        } else {
            let tag_end = block.find('>').unwrap_or(0) + 1;
            let tag = set_attr(&block[..tag_end], "count", &count.to_string());
            format!("{tag}{}", &block[tag_end..])
        };
        s.replace_range(start..end, &replacement);
    }
    // An x14 extension left without validations.
    if s.contains("<ext") && !s.contains("dataValidation") && s.contains("{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}") {
        return String::new();
    }
    s
}

fn dxf_count(styles: &str) -> u32 {
    parse_doc(styles)
        .ok()
        .and_then(|d| {
            let c = d.children.iter().find(|c| local(&c.name) == "dxfs")?;
            Some(parse_doc(&styles[c.start..c.end]).ok()?.children.len() as u32)
        })
        .unwrap_or(0)
}

fn original_dxfs(styles: &str, ctx: &Ctx, reg: &mut Registry) -> Result<(Vec<String>, Option<String>), String> {
    let doc = parse_doc(styles)?;
    let mut dxfs = Vec::new();
    let mut table_styles = None;
    for c in &doc.children {
        let frag = &styles[c.start..c.end];
        match local(&c.name) {
            "dxfs" => {
                let d = parse_doc(frag)?;
                dxfs = d.children.iter().map(|x| frag[x.start..x.end].to_string()).collect();
            }
            "tableStyles" if frag.contains("<tableStyle ") => table_styles = Some(template_xml(frag, ctx, reg)?),
            _ => {}
        }
    }
    Ok((dxfs, table_styles))
}

/// The original core properties (author, title, created) with IronCalc's modified time.
fn merge_core(original: &str, ours: &str) -> String {
    let grab = |s: &str| -> Option<(usize, usize)> {
        let start = s.find("<dcterms:modified")?;
        let end = start + s[start..].find("</dcterms:modified>")? + "</dcterms:modified>".len();
        Some((start, end))
    };
    match (grab(original), grab(ours)) {
        (Some((a, b)), Some((c, d))) => format!("{}{}{}", &original[..a], &ours[c..d], &original[b..]),
        _ => original.to_string(),
    }
}

/// A table's column names must match its header cells; rebuilds <tableColumns> from
/// the cells after edits, keeping each surviving column's own settings.
fn fix_table_columns(xml: &str, model: &Model, sheet_id: u32) -> Result<String, String> {
    let doc = parse_doc(xml)?;
    let root = &xml[doc.root.start..doc.root.tag_end];
    if attr(root, "headerRowCount").as_deref() == Some("0") {
        return Ok(xml.to_string());
    }
    let Some(area) = attr(root, "ref").as_deref().and_then(parse_area) else { return Ok(xml.to_string()) };
    let Some(sheet) = model.workbook.worksheets.iter().position(|w| w.sheet_id == sheet_id) else { return Ok(xml.to_string()) };
    let Some(cols_span) = doc.children.iter().find(|c| local(&c.name) == "tableColumns") else { return Ok(xml.to_string()) };
    let cols_xml = &xml[cols_span.start..cols_span.end];
    let cols_doc = parse_doc(cols_xml)?;
    let existing: Vec<(String, String, u32)> = cols_doc
        .children
        .iter()
        .map(|c| {
            let tag = &cols_xml[c.start..c.tag_end];
            (attr(tag, "name").unwrap_or_default(), cols_xml[c.start..c.end].to_string(), attr(tag, "id").and_then(|v| v.parse().ok()).unwrap_or(0))
        })
        .collect();
    let (Some(c1), Some(r1)) = (area.a.col, area.a.row) else { return Ok(xml.to_string()) };
    let c2 = area.b.and_then(|b| b.col).unwrap_or(c1);
    let mut next_id = existing.iter().map(|e| e.2).max().unwrap_or(0) + 1;
    let mut used: Vec<String> = Vec::new();
    let mut items = Vec::new();
    for (n, col) in (c1..=c2).enumerate() {
        let mut name = model.get_formatted_cell_value(sheet as u32, r1, col).unwrap_or_default().trim().to_string();
        if name.is_empty() {
            name = format!("Column{}", n + 1);
        }
        let base = name.clone();
        let mut k = 2;
        while used.iter().any(|u| u.eq_ignore_ascii_case(&name)) {
            name = format!("{base}{k}");
            k += 1;
        }
        used.push(name.clone());
        match existing.iter().find(|e| e.0 == name) {
            Some((_, item, _)) => items.push(item.clone()),
            None => {
                items.push(format!("<tableColumn id=\"{next_id}\" name=\"{}\"/>", escape(&name)));
                next_id += 1;
            }
        }
    }
    let unchanged = items.len() == existing.len() && items.iter().zip(&existing).all(|(a, b)| *a == b.1);
    if unchanged {
        return Ok(xml.to_string());
    }
    let tag = set_attr(&cols_xml[..cols_doc.root.tag_end], "count", &items.len().to_string());
    let tag = if tag.ends_with("/>") { format!("{}>", tag.trim_end_matches("/>")) } else { tag };
    let rebuilt = format!("{tag}{}</{}>", items.join(""), cols_doc.root.name);
    Ok(format!("{}{rebuilt}{}", &xml[..cols_span.start], &xml[cols_span.end..]))
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn areas_parse_and_print() {
        for s in ["B2", "$B$2:$D$40", "A:A", "$5:$9", "$C:$E", "XFD1048576"] {
            assert_eq!(fmt_area(&parse_area(s).unwrap()), s);
        }
        assert!(parse_area("B0").is_none());
        assert!(parse_area("A1:5").is_none());
    }

    #[test]
    fn deleted_edges_keep_the_size() {
        let orig = parse_area("$B$2:$D$42").unwrap();
        assert_eq!(fmt_area(&resolve_area(&orig, "$B$2:#REF!").unwrap()), "$B$2:$D$42");
        assert_eq!(fmt_area(&resolve_area(&orig, "#REF!:$D$30").unwrap()), "$B$1:$D$30");
        assert!(resolve_area(&orig, "#REF!:#REF!").is_none());
        let cell = parse_area("C9").unwrap();
        assert!(resolve_area(&cell, "#REF!").is_none());
    }

    #[test]
    fn units_drop_with_their_cells() {
        let r = Resolver {
            areas: vec![Some(parse_area("$B$5").unwrap()), None],
            trackers: vec![Tracker { sheet_id: 1, area: parse_area("$B$2").unwrap() }, Tracker { sheet_id: 1, area: parse_area("$C$3").unwrap() }],
            names: HashMap::from([(1, "Data".to_string())]),
            dxf_offset: 3,
        };
        let t = format!(
            "<x>{UNIT_START}<a ref=\"{}\"/>{UNIT_END}{UNIT_START}<a ref=\"{}\"/>{UNIT_END}<b dxfId=\"{}\"/></x>",
            token('R', 'd', 0, "B2"),
            token('R', 'd', 1, "C3"),
            token('X', 'k', 0, "1")
        );
        assert_eq!(r.render(&t), "<x><a ref=\"B5\"/><b dxfId=\"4\"/></x>");
        let q = format!("<v sqref=\"{}\"/>", token('Q', 'e', 0, "0=A1:A3;1=C3"));
        assert!(r.render(&format!("{UNIT_START}{q}{UNIT_END}")).contains("sqref=\"B5\""));
    }
}
