//! Small helpers for working on the XML parts of an .xlsx package as text.
//!
//! Saving keeps whatever IronCalc does not understand from the original file, and
//! splices it into IronCalc's output. That is done on the source text, with byte
//! spans from quick-xml, so foreign markup is copied exactly as it was written.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

use quick_xml::events::Event;
use quick_xml::Reader;

/// The parts of a package by path ("xl/workbook.xml"), without a leading slash.
pub(crate) type Parts = BTreeMap<String, Vec<u8>>;

pub(crate) fn read_zip(bytes: &[u8]) -> Result<Parts, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut parts = Parts::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().map_err(|e| e.to_string())?.trim_start_matches('/').to_string();
        let mut data = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut data).map_err(|e| e.to_string())?;
        parts.insert(name, data);
    }
    Ok(parts)
}

/// Writes a package. `[Content_Types].xml` goes first, as Office expects.
pub(crate) fn write_zip(parts: &Parts) -> Result<Vec<u8>, String> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let first = "[Content_Types].xml";
    let order = parts.keys().filter(|k| k.as_str() == first).chain(parts.keys().filter(|k| k.as_str() != first));
    for name in order {
        zip.start_file(name.as_str(), options).map_err(|e| e.to_string())?;
        zip.write_all(&parts[name]).map_err(|e| e.to_string())?;
    }
    let cursor = zip.finish().map_err(|e| e.to_string())?;
    Ok(cursor.into_inner())
}

pub(crate) fn text(parts: &Parts, name: &str) -> Option<String> {
    parts.get(name).map(|b| String::from_utf8_lossy(b).into_owned())
}

// MARK: Element spans

/// An element in a document: its qualified name as written, and its byte span.
#[derive(Clone, Debug)]
pub(crate) struct Span {
    pub name: String,
    pub start: usize,
    pub end: usize,
    /// End of the start tag (the whole element, for an empty element).
    pub tag_end: usize,
}

/// The root element's start tag span and its direct children.
pub(crate) struct Doc {
    pub root: Span,
    pub children: Vec<Span>,
    /// Where the root's end tag starts (its content ends here).
    pub content_end: usize,
}

pub(crate) fn parse_doc(xml: &str) -> Result<Doc, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut depth = 0usize;
    let mut root: Option<Span> = None;
    let mut children = Vec::new();
    let mut open: Option<Span> = None;
    let mut content_end = xml.len();
    loop {
        let before = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|e| format!("XML error at {}: {e}", reader.error_position()))?;
        let after = reader.buffer_position() as usize;
        match event {
            Event::Start(e) => {
                let name = e.name().into_inner().to_string();
                if depth == 0 {
                    root = Some(Span { name, start: before, end: after, tag_end: after });
                } else if depth == 1 {
                    open = Some(Span { name, start: before, end: after, tag_end: after });
                }
                depth += 1;
            }
            Event::Empty(e) => {
                let name = e.name().into_inner().to_string();
                if depth == 0 {
                    root = Some(Span { name, start: before, end: after, tag_end: after });
                    content_end = after;
                } else if depth == 1 {
                    children.push(Span { name, start: before, end: after, tag_end: after });
                }
            }
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if depth == 1 {
                    if let Some(mut span) = open.take() {
                        span.end = after;
                        children.push(span);
                    }
                } else if depth == 0 {
                    content_end = before;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let root = root.ok_or("empty document")?;
    Ok(Doc { root, children, content_end })
}

/// Every element in `xml` (any depth), in document order.
pub(crate) fn all_elements(xml: &str) -> Result<Vec<Span>, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<usize> = Vec::new();
    let mut out: Vec<Span> = Vec::new();
    loop {
        let before = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|e| format!("XML error at {}: {e}", reader.error_position()))?;
        let after = reader.buffer_position() as usize;
        match event {
            Event::Start(e) => {
                let name = e.name().into_inner().to_string();
                stack.push(out.len());
                out.push(Span { name, start: before, end: after, tag_end: after });
            }
            Event::Empty(e) => {
                let name = e.name().into_inner().to_string();
                out.push(Span { name, start: before, end: after, tag_end: after });
            }
            Event::End(_) => {
                if let Some(i) = stack.pop() {
                    out[i].end = after;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// The local part of a qualified name: "x14:dataValidation" → "dataValidation".
pub(crate) fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

// MARK: Attributes

/// The byte range of an attribute's value inside a start tag.
pub(crate) fn attr_range(tag: &str, name: &str) -> Option<(usize, usize)> {
    let bytes = tag.as_bytes();
    let mut i = 0;
    // Skip the element name.
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/' {
        i += 1;
    }
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'>' || bytes[i] == b'/' {
            return None;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key = &tag[key_start..i];
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'=') {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let quote = bytes[i];
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let value_start = i + 1;
        let mut j = value_start;
        while j < bytes.len() && bytes[j] != quote {
            j += 1;
        }
        if key == name {
            return Some((value_start, j));
        }
        i = j + 1;
    }
}

pub(crate) fn attr(tag: &str, name: &str) -> Option<String> {
    attr_range(tag, name).map(|(a, b)| unescape(&tag[a..b]))
}

/// All attributes of a start tag, as (qualified name, raw value).
pub(crate) fn attrs(tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = tag.as_bytes();
    let mut i = 1;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/' {
        i += 1;
    }
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'>' || bytes[i] == b'/' {
            return out;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key = tag[key_start..i].to_string();
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'=') {
            i += 1;
        }
        if i >= bytes.len() {
            return out;
        }
        let quote = bytes[i];
        let value_start = i + 1;
        let mut j = value_start;
        while j < bytes.len() && bytes[j] != quote {
            j += 1;
        }
        out.push((key, tag[value_start..j.min(bytes.len())].to_string()));
        i = j + 1;
    }
}

/// Sets (or adds) an attribute on a start tag.
pub(crate) fn set_attr(tag: &str, name: &str, value: &str) -> String {
    let value = escape(value);
    if let Some((a, b)) = attr_range(tag, name) {
        return format!("{}{}{}", &tag[..a], value, &tag[b..]);
    }
    let insert_at = if tag.ends_with("/>") { tag.len() - 2 } else { tag.len() - 1 };
    format!("{} {name}=\"{value}\"{}", tag[..insert_at].trim_end(), &tag[insert_at..])
}

pub(crate) fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub(crate) fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

// MARK: Relationships

#[derive(Clone, Debug)]
pub(crate) struct Rel {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub external: bool,
}

impl Rel {
    /// The last segment of the relationship type, e.g. "worksheet" or "vbaProject".
    pub fn short_kind(&self) -> &str {
        self.kind.rsplit('/').next().unwrap_or(&self.kind)
    }
}

pub(crate) fn parse_rels(xml: &str) -> Vec<Rel> {
    let Ok(elements) = all_elements(xml) else { return vec![] };
    elements
        .iter()
        .filter(|e| local(&e.name) == "Relationship")
        .filter_map(|e| {
            let tag = &xml[e.start..e.tag_end];
            Some(Rel {
                id: attr(tag, "Id")?,
                kind: attr(tag, "Type")?,
                target: attr(tag, "Target")?,
                external: attr(tag, "TargetMode").as_deref() == Some("External"),
            })
        })
        .collect()
}

pub(crate) fn write_rels(rels: &[Rel]) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    for r in rels {
        let mode = if r.external { " TargetMode=\"External\"" } else { "" };
        s.push_str(&format!(
            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{mode}/>",
            escape(&r.id),
            escape(&r.kind),
            escape(&r.target)
        ));
    }
    s.push_str("</Relationships>");
    s
}

/// "xl/worksheets/sheet1.xml" → "xl/worksheets/_rels/sheet1.xml.rels".
pub(crate) fn rels_path(part: &str) -> String {
    match part.rfind('/') {
        Some(i) => format!("{}/_rels/{}.rels", &part[..i], &part[i + 1..]),
        None => format!("_rels/{part}.rels"),
    }
}

/// Resolves a relationship target against the part that owns the relationship.
pub(crate) fn resolve(owner: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return normalize(abs);
    }
    let dir = match owner.rfind('/') {
        Some(i) => &owner[..i],
        None => "",
    };
    normalize(&if dir.is_empty() { target.to_string() } else { format!("{dir}/{target}") })
}

fn normalize(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    out.join("/")
}

/// The target to write in `owner`'s relationships to reach `part`.
pub(crate) fn relative(owner: &str, part: &str) -> String {
    let from: Vec<&str> = owner.split('/').collect();
    let from_dir = &from[..from.len().saturating_sub(1)];
    let to: Vec<&str> = part.split('/').collect();
    let mut common = 0;
    while common < from_dir.len() && common < to.len() - 1 && from_dir[common] == to[common] {
        common += 1;
    }
    let mut segs: Vec<String> = vec!["..".to_string(); from_dir.len() - common];
    segs.extend(to[common..].iter().map(|s| s.to_string()));
    segs.join("/")
}

// MARK: Content types

pub(crate) struct ContentTypes {
    pub defaults: Vec<(String, String)>,
    pub overrides: Vec<(String, String)>,
}

impl ContentTypes {
    pub fn parse(xml: &str) -> ContentTypes {
        let mut defaults = Vec::new();
        let mut overrides = Vec::new();
        if let Ok(elements) = all_elements(xml) {
            for e in elements {
                let tag = &xml[e.start..e.tag_end];
                match local(&e.name) {
                    "Default" => {
                        if let (Some(x), Some(t)) = (attr(tag, "Extension"), attr(tag, "ContentType")) {
                            defaults.push((x, t));
                        }
                    }
                    "Override" => {
                        if let (Some(p), Some(t)) = (attr(tag, "PartName"), attr(tag, "ContentType")) {
                            overrides.push((p.trim_start_matches('/').to_string(), t));
                        }
                    }
                    _ => {}
                }
            }
        }
        ContentTypes { defaults, overrides }
    }

    pub fn override_for(&self, part: &str) -> Option<&str> {
        self.overrides.iter().find(|(p, _)| p == part).map(|(_, t)| t.as_str())
    }

    pub fn set_override(&mut self, part: &str, kind: &str) {
        match self.overrides.iter_mut().find(|(p, _)| p == part) {
            Some(o) => o.1 = kind.to_string(),
            None => self.overrides.push((part.to_string(), kind.to_string())),
        }
    }

    pub fn remove_override(&mut self, part: &str) {
        self.overrides.retain(|(p, _)| p != part);
    }

    pub fn has_default(&self, ext: &str) -> bool {
        self.defaults.iter().any(|(x, _)| x.eq_ignore_ascii_case(ext))
    }

    pub fn write(&self) -> String {
        let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">");
        for (x, t) in &self.defaults {
            s.push_str(&format!("<Default Extension=\"{}\" ContentType=\"{}\"/>", escape(x), escape(t)));
        }
        for (p, t) in &self.overrides {
            s.push_str(&format!("<Override PartName=\"/{}\" ContentType=\"{}\"/>", escape(p), escape(t)));
        }
        s.push_str("</Types>");
        s
    }
}

/// Namespace declarations (and mc:Ignorable) on a root start tag.
pub(crate) fn namespace_attrs(root_tag: &str) -> Vec<(String, String)> {
    attrs(root_tag)
        .into_iter()
        .filter(|(k, _)| k.starts_with("xmlns") || k == "mc:Ignorable")
        .collect()
}

/// Adds the original root's namespace declarations to IronCalc's root tag, so
/// carried markup (xr:uid, x14ac:…, mc:AlternateContent) stays well-formed.
pub(crate) fn merge_root(ours: &str, original: &str) -> String {
    let mut tag = ours.to_string();
    let have: Vec<String> = attrs(ours).into_iter().map(|(k, _)| k).collect();
    for (k, v) in namespace_attrs(original) {
        if !have.contains(&k) {
            tag = set_attr(&tag, &k, &unescape(&v));
        }
    }
    tag
}

/// The package with absolute relationship targets ("/xl/tables/table1.xml", as
/// openpyxl and others write) made relative. IronCalc's reader only follows relative
/// targets; both are valid. None if nothing needed changing.
pub(crate) fn with_relative_targets(parts: &Parts) -> Option<Parts> {
    let mut changed = false;
    let mut out = parts.clone();
    for (name, bytes) in parts.iter().filter(|(n, _)| n.ends_with(".rels")) {
        let xml = String::from_utf8_lossy(bytes);
        let rels = parse_rels(&xml);
        if !rels.iter().any(|r| !r.external && r.target.starts_with('/')) {
            continue;
        }
        let owner = name.replace("_rels/", "").trim_end_matches(".rels").to_string();
        let fixed: Vec<Rel> = rels
            .into_iter()
            .map(|r| if !r.external && r.target.starts_with('/') { Rel { target: relative(&owner, &resolve(&owner, &r.target)), ..r } } else { r })
            .collect();
        out.insert(name.clone(), write_rels(&fixed).into_bytes());
        changed = true;
    }
    changed.then_some(out)
}
