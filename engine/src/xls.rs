//! Excel 97–2003 workbooks (.xls, BIFF8): read and turned into an .xlsx package, which
//! then loads like any other. Cells, formulas, names, formatting, column widths, row
//! heights, merges, frozen panes, hyperlinks and filter ranges come across; what does
//! not (charts, pictures, comments, macros…) is listed so the app can say so.
//!
//! References: [MS-XLS] and [MS-OSHARED].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Cursor, Read};

use crate::xls_functions::{FTAB, FTAB_ARGC};

pub struct Converted {
    pub xlsx: Vec<u8>,
    /// Features of the file that did not come across, for the user.
    pub left_out: Vec<String>,
}

type R<T> = Result<T, String>;

fn bad(what: &str) -> String {
    format!("The file is damaged ({what}).")
}

/// Converts an .xls file's bytes to an .xlsx package.
pub fn convert(bytes: &[u8]) -> R<Converted> {
    let mut ole = cfb::CompoundFile::open(Cursor::new(bytes)).map_err(|_| "This is not an Excel workbook.".to_string())?;
    let mut left_out = BTreeSet::new();
    if ole.exists("/_VBA_PROJECT_CUR") {
        left_out.insert("Macros");
    }
    let stream = if ole.exists("/Workbook") {
        "/Workbook"
    } else if ole.exists("/Book") {
        return Err("This workbook was made by Excel 95 or earlier, which Gridwork can’t open. Save it in a newer format in Excel or LibreOffice.".into());
    } else {
        return Err("This file has no workbook in it.".into());
    };
    let mut data = Vec::new();
    ole.open_stream(stream).map_err(|e| e.to_string())?.read_to_end(&mut data).map_err(|e| e.to_string())?;
    let records = records(&data)?;
    let mut book = Book::read_globals(&records)?;
    for i in 0..book.bound.len() {
        let b = book.bound[i].clone();
        match b.kind {
            0 => {
                let start = records.iter().position(|r| r.offset == b.offset).ok_or_else(|| bad("sheet position"))?;
                let sheet = book.read_sheet(&records[start..], &mut left_out)?;
                book.sheets.push((i, sheet));
            }
            1 => {
                left_out.insert("Macro sheets");
            }
            2 => {
                left_out.insert("Chart sheets");
            }
            _ => {}
        }
    }
    if book.sheets.is_empty() {
        return Err("This workbook has no worksheets Gridwork can show.".into());
    }
    left_out.extend(book.left_out.iter().copied());
    let xlsx = book.write()?;
    Ok(Converted { xlsx, left_out: left_out.into_iter().map(String::from).collect() })
}

// MARK: - Records

struct Rec {
    typ: u16,
    data: Vec<u8>,
    /// Where each CONTINUE record's data starts within `data`.
    breaks: Vec<usize>,
    offset: usize,
}

const CONTINUE: u16 = 0x003C;

fn records(stream: &[u8]) -> R<Vec<Rec>> {
    let mut out: Vec<Rec> = Vec::new();
    let mut pos = 0;
    while pos + 4 <= stream.len() {
        let typ = u16::from_le_bytes([stream[pos], stream[pos + 1]]);
        let len = u16::from_le_bytes([stream[pos + 2], stream[pos + 3]]) as usize;
        let body = stream.get(pos + 4..pos + 4 + len).ok_or_else(|| bad("record length"))?;
        if typ == CONTINUE {
            if let Some(last) = out.last_mut() {
                last.breaks.push(last.data.len());
                last.data.extend_from_slice(body);
            }
        } else if typ != 0 || len != 0 {
            out.push(Rec { typ, data: body.to_vec(), breaks: vec![], offset: pos });
        }
        pos += 4 + len;
    }
    Ok(out)
}

/// Reads a record's fields in order.
struct Rd<'a> {
    d: &'a [u8],
    breaks: &'a [usize],
    pos: usize,
}

impl<'a> Rd<'a> {
    fn new(r: &'a Rec) -> Self {
        Rd { d: &r.data, breaks: &r.breaks, pos: 0 }
    }
    fn plain(d: &'a [u8]) -> Self {
        Rd { d, breaks: &[], pos: 0 }
    }
    fn left(&self) -> usize {
        self.d.len().saturating_sub(self.pos)
    }
    fn bytes(&mut self, n: usize) -> R<&'a [u8]> {
        let s = self.d.get(self.pos..self.pos + n).ok_or_else(|| bad("short record"))?;
        self.pos += n;
        Ok(s)
    }
    fn skip(&mut self, n: usize) -> R<()> {
        self.bytes(n).map(|_| ())
    }
    fn u8(&mut self) -> R<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn u16(&mut self) -> R<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> R<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f64(&mut self) -> R<f64> {
        let b = self.bytes(8)?;
        Ok(f64::from_le_bytes(b.try_into().unwrap()))
    }

    /// The characters of a string whose length has been read: a flags byte, then
    /// one or two bytes a character. Where a CONTINUE record splits the characters,
    /// it starts with a new flags byte. With `extras`, rich-text runs and phonetic
    /// data (as in the shared string table) are skipped.
    fn chars(&mut self, cch: usize, extras: bool) -> R<String> {
        let flags = self.u8()?;
        let mut wide = flags & 1 != 0;
        let runs = if extras && flags & 8 != 0 { self.u16()? as usize } else { 0 };
        let ext = if extras && flags & 4 != 0 { self.u32()? as usize } else { 0 };
        let mut units: Vec<u16> = Vec::with_capacity(cch);
        let mut left = cch;
        while left > 0 {
            let next = self.breaks.iter().copied().find(|&b| b >= self.pos).unwrap_or(self.d.len());
            let w = if wide { 2 } else { 1 };
            let avail = (next - self.pos) / w;
            if avail == 0 {
                if next >= self.d.len() {
                    return Err(bad("string"));
                }
                self.pos = next;
                wide = self.u8()? & 1 != 0;
                continue;
            }
            let n = avail.min(left);
            let b = self.bytes(n * w)?;
            if wide {
                units.extend(b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])));
            } else {
                units.extend(b.iter().map(|&c| c as u16));
            }
            left -= n;
        }
        self.skip((runs * 4 + ext).min(self.left()))?;
        Ok(String::from_utf16_lossy(&units))
    }

    /// XLUnicodeString: a 2-byte length, flags, characters.
    fn string16(&mut self) -> R<String> {
        let cch = self.u16()? as usize;
        self.chars(cch, false)
    }

    /// ShortXLUnicodeString: a 1-byte length, flags, characters.
    fn string8(&mut self) -> R<String> {
        let cch = self.u8()? as usize;
        self.chars(cch, false)
    }
}

fn rk(v: u32) -> f64 {
    let n = if v & 2 != 0 { ((v as i32) >> 2) as f64 } else { f64::from_bits(((v & 0xFFFF_FFFC) as u64) << 32) };
    if v & 1 != 0 {
        n / 100.0
    } else {
        n
    }
}

// MARK: - Globals

#[derive(Clone)]
struct Bound {
    name: String,
    offset: usize,
    state: u8,
    kind: u8,
}

#[derive(Clone, Default)]
struct Font {
    height: u16,
    italic: bool,
    strike: bool,
    color: u16,
    weight: u16,
    script: u16,
    underline: u8,
    family: u8,
    name: String,
}

#[derive(Clone, Copy, Default)]
struct Xf {
    font: u16,
    format: u16,
    style: bool,
    parent: u16,
    align: u8,
    rotation: u8,
    indent: u8,
    used: u8,
    border1: u32,
    border2: u32,
    colors: u16,
}

enum SupBook {
    Internal,
    AddIn,
    External,
}

struct Xti {
    book: u16,
    first: i16,
    last: i16,
}

struct Name {
    name: String,
    sheet: u16,
    hidden: bool,
    function: bool,
    rgce: Vec<u8>,
}

struct Book {
    date1904: bool,
    fonts: Vec<Font>,
    formats: HashMap<u16, String>,
    xfs: Vec<Xf>,
    palette: Vec<[u8; 3]>,
    bound: Vec<Bound>,
    sst: Vec<String>,
    supbooks: Vec<SupBook>,
    /// The names in each supporting workbook (add-in functions such as "_xlfn.IFERROR").
    extern_names: Vec<Vec<String>>,
    xtis: Vec<Xti>,
    names: Vec<Name>,
    /// Sheets read, with their place among the bound sheets.
    sheets: Vec<(usize, Sheet)>,
    left_out: BTreeSet<&'static str>,
}

const DEFAULT_PALETTE: [[u8; 3]; 56] = [
    [0x00, 0x00, 0x00], [0xFF, 0xFF, 0xFF], [0xFF, 0x00, 0x00], [0x00, 0xFF, 0x00], [0x00, 0x00, 0xFF], [0xFF, 0xFF, 0x00], [0xFF, 0x00, 0xFF],
    [0x00, 0xFF, 0xFF], [0x80, 0x00, 0x00], [0x00, 0x80, 0x00], [0x00, 0x00, 0x80], [0x80, 0x80, 0x00], [0x80, 0x00, 0x80], [0x00, 0x80, 0x80],
    [0xC0, 0xC0, 0xC0], [0x80, 0x80, 0x80], [0x99, 0x99, 0xFF], [0x99, 0x33, 0x66], [0xFF, 0xFF, 0xCC], [0xCC, 0xFF, 0xFF], [0x66, 0x00, 0x66],
    [0xFF, 0x80, 0x80], [0x00, 0x66, 0xCC], [0xCC, 0xCC, 0xFF], [0x00, 0x00, 0x80], [0xFF, 0x00, 0xFF], [0xFF, 0xFF, 0x00], [0x00, 0xFF, 0xFF],
    [0x80, 0x00, 0x80], [0x80, 0x00, 0x00], [0x00, 0x80, 0x80], [0x00, 0x00, 0xFF], [0x00, 0xCC, 0xFF], [0xCC, 0xFF, 0xFF], [0xCC, 0xFF, 0xCC],
    [0xFF, 0xFF, 0x99], [0x99, 0xCC, 0xFF], [0xFF, 0x99, 0xCC], [0xCC, 0x99, 0xFF], [0xFF, 0xCC, 0x99], [0x33, 0x66, 0xFF], [0x33, 0xCC, 0xCC],
    [0x99, 0xCC, 0x00], [0xFF, 0xCC, 0x00], [0xFF, 0x99, 0x00], [0xFF, 0x66, 0x00], [0x66, 0x66, 0x99], [0x96, 0x96, 0x96], [0x00, 0x33, 0x66],
    [0x33, 0x99, 0x66], [0x00, 0x33, 0x00], [0x33, 0x33, 0x00], [0x99, 0x33, 0x00], [0x99, 0x33, 0x66], [0x33, 0x33, 0x99], [0x33, 0x33, 0x33],
];

const BOF: u16 = 0x0809;
const EOF: u16 = 0x000A;

impl Book {
    fn read_globals(records: &[Rec]) -> R<Book> {
        let first = records.first().ok_or_else(|| bad("empty"))?;
        if first.typ != BOF || first.data.len() < 4 {
            return Err(bad("no start record"));
        }
        let version = u16::from_le_bytes([first.data[0], first.data[1]]);
        if version != 0x0600 {
            return Err("This workbook was made by Excel 95 or earlier, which Gridwork can’t open. Save it in a newer format in Excel or LibreOffice.".into());
        }
        let mut b = Book {
            date1904: false,
            fonts: vec![],
            formats: HashMap::new(),
            xfs: vec![],
            palette: DEFAULT_PALETTE.to_vec(),
            bound: vec![],
            sst: vec![],
            supbooks: vec![],
            extern_names: vec![],
            xtis: vec![],
            names: vec![],
            sheets: vec![],
            left_out: BTreeSet::new(),
        };
        for r in &records[1..] {
            let mut d = Rd::new(r);
            match r.typ {
                EOF => break,
                0x002F => return Err("This workbook is protected with a password. Remove the password in Excel, then open it here.".into()),
                0x0022 => b.date1904 = d.u16()? == 1,
                0x0031 => {
                    let height = d.u16()?;
                    let flags = d.u16()?;
                    let color = d.u16()?;
                    let weight = d.u16()?;
                    let script = d.u16()?;
                    let underline = d.u8()?;
                    let family = d.u8()?;
                    d.skip(2)?;
                    let name = d.string8()?;
                    b.fonts.push(Font { height, italic: flags & 2 != 0, strike: flags & 8 != 0, color, weight, script, underline, family, name });
                }
                0x041E => {
                    let id = d.u16()?;
                    b.formats.insert(id, d.string16()?);
                }
                0x00E0 => {
                    let font = d.u16()?;
                    let format = d.u16()?;
                    let flags = d.u16()?;
                    let align = d.u8()?;
                    let rotation = d.u8()?;
                    let indent = d.u8()?;
                    let used = d.u8()?;
                    let border1 = d.u32()?;
                    let border2 = d.u32()?;
                    let colors = d.u16()?;
                    b.xfs.push(Xf { font, format, style: flags & 4 != 0, parent: flags >> 4, align, rotation, indent, used, border1, border2, colors });
                }
                0x0092 => {
                    let n = d.u16()? as usize;
                    for i in 0..n.min(56) {
                        let c = d.bytes(4)?;
                        b.palette[i] = [c[0], c[1], c[2]];
                    }
                }
                0x0085 => {
                    let offset = d.u32()? as usize;
                    let state = d.u8()?;
                    let kind = d.u8()?;
                    let name = d.string8()?;
                    b.bound.push(Bound { name, offset, state, kind });
                }
                0x00FC => {
                    d.skip(4)?;
                    let n = d.u32()? as usize;
                    b.sst.reserve(n.min(1 << 20));
                    for _ in 0..n {
                        if d.left() < 3 {
                            break;
                        }
                        let cch = d.u16()? as usize;
                        b.sst.push(d.chars(cch, true)?);
                    }
                }
                0x01AE => {
                    d.skip(2)?;
                    let cch = d.u16()?;
                    b.supbooks.push(match cch {
                        0x0401 => SupBook::Internal,
                        0x3A01 => SupBook::AddIn,
                        _ => SupBook::External,
                    });
                    b.extern_names.push(vec![]);
                }
                0x0023 => {
                    // ExternName: flags, then four bytes, then the name, for both add-in
                    // functions and names in other workbooks.
                    let _ = d.u16()?;
                    d.skip(4)?;
                    let name = d.string8().unwrap_or_default();
                    if let Some(list) = b.extern_names.last_mut() {
                        list.push(name);
                    }
                }
                0x0017 => {
                    let n = d.u16()?;
                    for _ in 0..n {
                        let book = d.u16()?;
                        let first = d.u16()? as i16;
                        let last = d.u16()? as i16;
                        b.xtis.push(Xti { book, first, last });
                    }
                }
                0x0018 => {
                    let flags = d.u16()?;
                    d.skip(1)?;
                    let cch = d.u8()? as usize;
                    let cce = d.u16()? as usize;
                    d.skip(2)?;
                    let sheet = d.u16()?;
                    d.skip(4)?;
                    let builtin = flags & 0x20 != 0;
                    let name = if builtin {
                        let wide = d.u8()? & 1 != 0;
                        let code = if wide { d.u16()? } else { d.u8()? as u16 };
                        if cch > 1 {
                            d.skip((cch - 1) * if wide { 2 } else { 1 }).ok();
                        }
                        BUILTIN_NAMES.get(code as usize).map(|n| format!("_xlnm.{n}")).unwrap_or_default()
                    } else {
                        d.chars(cch, false)?
                    };
                    let rgce = d.d[d.pos..].to_vec();
                    let mut rgce_with_len = (cce as u16).to_le_bytes().to_vec();
                    rgce_with_len.extend(rgce);
                    b.names.push(Name { name, sheet, hidden: flags & 1 != 0, function: flags & 0x0E != 0, rgce: rgce_with_len });
                }
                0x00EB | 0x00EC => {
                    // Drawing group: pictures and shapes are described in each sheet.
                }
                _ => {}
            }
        }
        if b.fonts.is_empty() {
            b.fonts.push(Font { height: 200, weight: 400, color: 0x7FFF, name: "Arial".into(), ..Default::default() });
        }
        Ok(b)
    }

    fn color(&self, icv: u16) -> Option<String> {
        let rgb = match icv {
            0..=7 => DEFAULT_PALETTE[icv as usize],
            8..=63 => self.palette[icv as usize - 8],
            _ => return None,
        };
        Some(format!("FF{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]))
    }
}

const BUILTIN_NAMES: [&str; 14] = [
    "Consolidate_Area", "Auto_Open", "Auto_Close", "Extract", "Database", "Criteria", "Print_Area", "Print_Titles", "Recorder", "Data_Form",
    "Auto_Activate", "Auto_Deactivate", "Sheet_Title", "_FilterDatabase",
];

// MARK: - Sheets

enum Value {
    Number(f64),
    Text(String),
    Bool(bool),
    Error(&'static str),
    Blank,
}

struct Cell {
    xf: u16,
    value: Value,
    formula: Option<Formula>,
}

enum Formula {
    Text(String),
    Array { text: String, area: (u32, u32, u32, u32) },
}

#[derive(Default)]
struct RowInfo {
    height: Option<f64>,
    hidden: bool,
    level: u8,
    xf: Option<u16>,
}

struct ColInfo {
    first: u16,
    last: u16,
    width: f64,
    xf: u16,
    hidden: bool,
    level: u8,
}

enum Link {
    Url(String),
    Location(String),
}

#[derive(Default)]
struct Sheet {
    cells: BTreeMap<(u32, u32), Cell>,
    rows: BTreeMap<u32, RowInfo>,
    cols: Vec<ColInfo>,
    merges: Vec<(u32, u32, u32, u32)>,
    frozen: Option<(u32, u32)>,
    grid_lines: bool,
    links: Vec<((u32, u32, u32, u32), Link, Option<String>)>,
    filter: bool,
    default_width: Option<f64>,
    default_height: Option<f64>,
}

const ERRORS: [(u8, &str); 7] = [(0x00, "#NULL!"), (0x07, "#DIV/0!"), (0x0F, "#VALUE!"), (0x17, "#REF!"), (0x1D, "#NAME?"), (0x24, "#NUM!"), (0x2A, "#N/A")];

fn error(code: u8) -> &'static str {
    ERRORS.iter().find(|e| e.0 == code).map(|e| e.1).unwrap_or("#N/A")
}

impl Book {
    fn read_sheet(&mut self, records: &[Rec], left_out: &mut BTreeSet<&'static str>) -> R<Sheet> {
        let mut s = Sheet { grid_lines: true, ..Default::default() };
        let mut shared: HashMap<(u32, u32), ((u32, u32, u32, u32), Vec<u8>)> = HashMap::new();
        let mut arrays: HashMap<(u32, u32), ((u32, u32, u32, u32), Vec<u8>)> = HashMap::new();
        // Formula cells whose text waits for a SHRFMLA/ARRAY record that follows them.
        let mut pending: Vec<((u32, u32), Vec<u8>)> = vec![];
        // Where a STRING record's cached text goes.
        let mut string_for: Option<(u32, u32)> = None;
        let mut depth = 0;
        for r in records {
            let mut d = Rd::new(r);
            match r.typ {
                BOF => {
                    depth += 1;
                    if depth > 1 {
                        left_out.insert("Charts");
                    }
                    continue;
                }
                EOF => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    continue;
                }
                _ if depth > 1 => continue,
                _ => {}
            }
            match r.typ {
                0x0208 => {
                    let row = d.u16()? as u32;
                    d.skip(4)?;
                    let height = d.u16()?;
                    d.skip(4)?;
                    let flags = d.u16()?;
                    let xf = d.u16()? & 0x0FFF;
                    let info = s.rows.entry(row).or_default();
                    info.level = (flags & 7) as u8;
                    info.hidden = flags & 0x20 != 0;
                    if flags & 0x40 != 0 && height & 0x8000 == 0 {
                        info.height = Some((height & 0x7FFF) as f64 / 20.0);
                    }
                    if flags & 0x80 != 0 {
                        info.xf = Some(xf);
                    }
                }
                0x007D => {
                    let first = d.u16()?;
                    let last = d.u16()?;
                    let width = d.u16()? as f64 / 256.0;
                    let xf = d.u16()?;
                    let flags = d.u16()?;
                    s.cols.push(ColInfo { first, last: last.min(255), width, xf, hidden: flags & 1 != 0, level: ((flags >> 8) & 7) as u8 });
                }
                0x0055 => s.default_width = Some(d.u16()? as f64),
                0x0225 => {
                    d.skip(2)?;
                    s.default_height = Some(d.u16()? as f64 / 20.0);
                }
                0x0203 => {
                    let (row, col, xf) = (d.u16()? as u32, d.u16()? as u32, d.u16()?);
                    s.cells.insert((row, col), Cell { xf, value: Value::Number(d.f64()?), formula: None });
                }
                0x027E => {
                    let (row, col, xf) = (d.u16()? as u32, d.u16()? as u32, d.u16()?);
                    s.cells.insert((row, col), Cell { xf, value: Value::Number(rk(d.u32()?)), formula: None });
                }
                0x00BD => {
                    let row = d.u16()? as u32;
                    let first = d.u16()? as u32;
                    let n = (d.left().saturating_sub(2)) / 6;
                    for i in 0..n as u32 {
                        let xf = d.u16()?;
                        s.cells.insert((row, first + i), Cell { xf, value: Value::Number(rk(d.u32()?)), formula: None });
                    }
                }
                0x00FD => {
                    let (row, col, xf) = (d.u16()? as u32, d.u16()? as u32, d.u16()?);
                    let text = self.sst.get(d.u32()? as usize).cloned().unwrap_or_default();
                    s.cells.insert((row, col), Cell { xf, value: Value::Text(text), formula: None });
                }
                0x0204 | 0x00D6 => {
                    let (row, col, xf) = (d.u16()? as u32, d.u16()? as u32, d.u16()?);
                    s.cells.insert((row, col), Cell { xf, value: Value::Text(d.string16()?), formula: None });
                }
                0x0201 => {
                    let (row, col, xf) = (d.u16()? as u32, d.u16()? as u32, d.u16()?);
                    s.cells.insert((row, col), Cell { xf, value: Value::Blank, formula: None });
                }
                0x00BE => {
                    let row = d.u16()? as u32;
                    let first = d.u16()? as u32;
                    let n = (d.left().saturating_sub(2)) / 2;
                    for i in 0..n as u32 {
                        let xf = d.u16()?;
                        s.cells.insert((row, first + i), Cell { xf, value: Value::Blank, formula: None });
                    }
                }
                0x0205 => {
                    let (row, col, xf) = (d.u16()? as u32, d.u16()? as u32, d.u16()?);
                    let v = d.u8()?;
                    let value = if d.u8()? == 0 { Value::Bool(v != 0) } else { Value::Error(error(v)) };
                    s.cells.insert((row, col), Cell { xf, value, formula: None });
                }
                0x0006 => {
                    let (row, col, xf) = (d.u16()? as u32, d.u16()? as u32, d.u16()?);
                    let cached = d.bytes(8)?;
                    d.skip(6)?;
                    let rgce = d.d[d.pos..].to_vec();
                    let value = if cached[6] == 0xFF && cached[7] == 0xFF {
                        match cached[0] {
                            0 => {
                                string_for = Some((row, col));
                                Value::Text(String::new())
                            }
                            1 => Value::Bool(cached[2] != 0),
                            2 => Value::Error(error(cached[2])),
                            _ => Value::Text(String::new()),
                        }
                    } else {
                        Value::Number(f64::from_le_bytes(cached.try_into().unwrap()))
                    };
                    s.cells.insert((row, col), Cell { xf, value, formula: None });
                    pending.push(((row, col), rgce));
                }
                0x0207 => {
                    if let Some(at) = string_for.take() {
                        let text = d.string16()?;
                        if let Some(c) = s.cells.get_mut(&at) {
                            c.value = Value::Text(text);
                        }
                    }
                }
                0x04BC | 0x0221 => {
                    let r1 = d.u16()? as u32;
                    let r2 = d.u16()? as u32;
                    let c1 = d.u8()? as u32;
                    let c2 = d.u8()? as u32;
                    d.skip(if r.typ == 0x04BC { 2 } else { 6 })?;
                    let entry = ((r1, c1, r2, c2), d.d[d.pos..].to_vec());
                    if r.typ == 0x04BC {
                        shared.insert((r1, c1), entry);
                    } else {
                        arrays.insert((r1, c1), entry);
                    }
                }
                0x0236 => {
                    left_out.insert("Data tables");
                }
                0x00E5 => {
                    let n = d.u16()?;
                    for _ in 0..n {
                        let (r1, r2, c1, c2) = (d.u16()? as u32, d.u16()? as u32, d.u16()? as u32, d.u16()? as u32);
                        if r1 != r2 || c1 != c2 {
                            s.merges.push((r1, c1, r2, c2));
                        }
                    }
                }
                0x023E => {
                    let flags = d.u16()?;
                    s.grid_lines = flags & 2 != 0;
                    if flags & 8 != 0 {
                        s.frozen = Some((0, 0));
                    }
                }
                0x0041 => {
                    let cols = d.u16()? as u32;
                    let rows = d.u16()? as u32;
                    if s.frozen.is_some() {
                        s.frozen = Some((rows, cols));
                    }
                }
                0x01B8 => {
                    if let Ok(link) = read_link(&mut d) {
                        s.links.push(link);
                    }
                }
                0x009D => s.filter = true,
                0x009E => {
                    left_out.insert("Filter settings");
                }
                0x001C => {
                    left_out.insert("Comments");
                }
                0x01B0 | 0x01B1 => {
                    left_out.insert("Conditional formatting");
                }
                0x01B2 | 0x01BE => {
                    left_out.insert("Data validation");
                }
                0x0012 => {
                    if d.u16().unwrap_or(0) != 0 {
                        left_out.insert("Sheet protection");
                    }
                }
                0x005D => {
                    // ftCmo: ft, cb, then the object type.
                    if d.u16()? == 0x15 {
                        d.skip(2)?;
                        match d.u16()? {
                            0x05 => left_out.insert("Charts"),
                            0x08 => left_out.insert("Pictures"),
                            0x19 => left_out.insert("Comments"),
                            0x14 => false, // filter dropdowns
                            0x07 | 0x0B..=0x13 => left_out.insert("Controls"),
                            _ => left_out.insert("Shapes"),
                        };
                    }
                }
                _ => {}
            }
        }
        // Formula text, now that shared and array formulas are known.
        for ((row, col), rgce) in pending {
            let formula = self.cell_formula(&rgce, row, col, &shared, &arrays);
            match formula {
                Ok(Some(f)) => {
                    if let Some(c) = s.cells.get_mut(&(row, col)) {
                        c.formula = Some(f);
                    }
                }
                Ok(None) => {}
                Err(Uncovertible::External) => {
                    self.left_out.insert("Links to other workbooks");
                }
                Err(Uncovertible::Other) => {
                    self.left_out.insert("Some formulas (kept as values)");
                }
            }
        }
        Ok(s)
    }

    /// The formula for a FORMULA record: its own tokens, or the shared or array
    /// formula it points to. Array formulas are given only for their first cell.
    fn cell_formula(
        &self,
        rgce: &[u8],
        row: u32,
        col: u32,
        shared: &HashMap<(u32, u32), ((u32, u32, u32, u32), Vec<u8>)>,
        arrays: &HashMap<(u32, u32), ((u32, u32, u32, u32), Vec<u8>)>,
    ) -> Result<Option<Formula>, Uncovertible> {
        if rgce.len() >= 7 && rgce[2] == 0x01 && u16::from_le_bytes([rgce[0], rgce[1]]) == 5 {
            let key = (u16::from_le_bytes([rgce[3], rgce[4]]) as u32, u16::from_le_bytes([rgce[5], rgce[6]]) as u32);
            if let Some((area, tokens)) = arrays.get(&key) {
                if (row, col) != key {
                    return Ok(None);
                }
                let text = self.decompile(tokens, (row, col))?;
                return Ok(Some(Formula::Array { text, area: *area }));
            }
            if let Some((_, tokens)) = shared.get(&key) {
                return Ok(Some(Formula::Text(self.decompile(tokens, (row, col))?)));
            }
            return Err(Uncovertible::Other);
        }
        if rgce.len() >= 3 && rgce[2] == 0x02 {
            // A what-if data table's cell: its value stays.
            return Ok(None);
        }
        Ok(Some(Formula::Text(self.decompile(rgce, (row, col))?)))
    }
}

/// HLINK: the range, a class id, then a hyperlink object ([MS-OSHARED] 2.3.7.1).
fn read_link(d: &mut Rd) -> R<((u32, u32, u32, u32), Link, Option<String>)> {
    let (r1, r2, c1, c2) = (d.u16()? as u32, d.u16()? as u32, d.u16()? as u32, d.u16()? as u32);
    d.skip(16)?;
    d.skip(4)?;
    let flags = d.u32()?;
    fn hstring(d: &mut Rd) -> R<String> {
        let n = d.u32()? as usize;
        let b = d.bytes(n * 2)?;
        let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        Ok(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string())
    }
    let display = if flags & 0x14 == 0x14 { Some(hstring(d)?) } else { None };
    if flags & 0x80 != 0 {
        hstring(d)?;
    }
    let mut url = None;
    if flags & 0x01 != 0 {
        if flags & 0x100 != 0 {
            url = Some(hstring(d)?);
        } else {
            let clsid = d.bytes(16)?;
            const URL_MONIKER: [u8; 16] = [0xE0, 0xC9, 0xEA, 0x79, 0xF9, 0xBA, 0xCE, 0x11, 0x8C, 0x82, 0x00, 0xAA, 0x00, 0x4B, 0xA9, 0x0B];
            if clsid == URL_MONIKER {
                let n = d.u32()? as usize;
                let b = d.bytes(n)?;
                let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                let text = String::from_utf16_lossy(&units);
                url = Some(text.split('\0').next().unwrap_or("").to_string());
            } else {
                return Err("file links are not kept".into());
            }
        }
    }
    let location = if flags & 0x08 != 0 { Some(hstring(d)?) } else { None };
    let link = match (url, location) {
        (Some(u), Some(l)) if !l.is_empty() => Link::Url(format!("{u}#{l}")),
        (Some(u), _) => Link::Url(u),
        (None, Some(l)) => Link::Location(l),
        (None, None) => return Err("empty link".into()),
    };
    Ok(((r1, c1, r2, c2), link, display))
}

// MARK: - Formulas

enum Uncovertible {
    /// Points into another workbook.
    External,
    Other,
}

impl From<String> for Uncovertible {
    fn from(_: String) -> Self {
        Uncovertible::Other
    }
}

fn column_name(mut c: u32) -> String {
    let mut s = Vec::new();
    c += 1;
    while c > 0 {
        let r = (c - 1) % 26;
        s.push(b'A' + r as u8);
        c = (c - 1) / 26;
    }
    s.reverse();
    String::from_utf8(s).unwrap()
}

fn cell_name(row: u32, col: u32) -> String {
    format!("{}{}", column_name(col), row + 1)
}

fn quote_sheet(name: &str) -> String {
    let plain = !name.is_empty()
        && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        && !name.chars().next().unwrap().is_ascii_digit()
        && !looks_like_reference(name);
    if plain {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// "A1", "XFD20", "R1C1": names Excel would read as references.
fn looks_like_reference(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    let letters = up.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    let rest = &up[letters..];
    if (1..=3).contains(&letters) && !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    up.starts_with('R') && up[1..].chars().all(|c| c.is_ascii_digit() || c == 'C')
}

/// A reference's row and column with its relative flags (BIFF8: column bits 0–13,
/// bit 14 relative column, bit 15 relative row).
fn reference(row: u32, colw: u16, anchor: Option<(u32, u32)>) -> String {
    let col_rel = colw & 0x4000 != 0;
    let row_rel = colw & 0x8000 != 0;
    let (mut r, mut c) = (row, (colw & 0x3FFF) as u32);
    if let Some((ar, ac)) = anchor {
        // Shared formulas: relative parts are offsets from the cell.
        if row_rel {
            r = (ar as i64 + (row as u16 as i16) as i64).rem_euclid(65536) as u32;
        }
        if col_rel {
            c = (ac as i64 + ((colw & 0xFF) as u8 as i8) as i64).rem_euclid(256) as u32;
        }
    }
    format!("{}{}{}{}", if col_rel { "" } else { "$" }, column_name(c), if row_rel { "" } else { "$" }, r + 1)
}

fn area(r1: u32, r2: u32, c1w: u16, c2w: u16, anchor: Option<(u32, u32)>) -> String {
    let (c1, c2) = ((c1w & 0x3FFF) as u32, (c2w & 0x3FFF) as u32);
    if anchor.is_none() && r1 == 0 && r2 == 0xFFFF {
        let d = |w: u16, c: u32| format!("{}{}", if w & 0x4000 != 0 { "" } else { "$" }, column_name(c));
        return format!("{}:{}", d(c1w, c1), d(c2w, c2));
    }
    if anchor.is_none() && c1 == 0 && c2 == 0xFF {
        let d = |w: u16, r: u32| format!("{}{}", if w & 0x8000 != 0 { "" } else { "$" }, r + 1);
        return format!("{}:{}", d(c1w, r1), d(c2w, r2));
    }
    format!("{}:{}", reference(r1, c1w, anchor), reference(r2, c2w, anchor))
}

fn number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

impl Book {
    /// The sheet part of a 3-D reference: "Sheet1!", "'My sheet'!", "Jan:Mar!".
    fn sheet_prefix(&self, ixti: u16) -> Result<String, Uncovertible> {
        let xti = self.xtis.get(ixti as usize).ok_or(Uncovertible::Other)?;
        match self.supbooks.get(xti.book as usize) {
            Some(SupBook::Internal) => {}
            Some(SupBook::External) => return Err(Uncovertible::External),
            _ => return Err(Uncovertible::Other),
        }
        let name = |i: i16| self.bound.get(i as usize).map(|b| b.name.clone());
        if xti.first < 0 {
            return Ok("#REF!".into());
        }
        let first = name(xti.first).ok_or(Uncovertible::Other)?;
        if xti.last != xti.first && xti.last >= 0 {
            let last = name(xti.last).ok_or(Uncovertible::Other)?;
            let both = format!("{first}:{last}");
            let quoted = if quote_sheet(&first).starts_with('\'') || quote_sheet(&last).starts_with('\'') {
                format!("'{}'", both.replace('\'', "''"))
            } else {
                both
            };
            return Ok(format!("{quoted}!"));
        }
        Ok(format!("{}!", quote_sheet(&first)))
    }

    /// Formula text, without "=", from `cce` and its tokens (CellParsedFormula), for the
    /// cell at `anchor`.
    fn decompile(&self, rgce: &[u8], anchor: (u32, u32)) -> Result<String, Uncovertible> {
        let mut d = Rd::plain(rgce);
        let cce = d.u16()? as usize;
        let tokens = d.bytes(cce)?;
        // Array constants and memory areas keep their data after the tokens.
        let mut extra = Rd::plain(&rgce[2 + cce..]);
        let mut t = Rd::plain(tokens);
        let mut stack: Vec<String> = Vec::new();
        let pop = |stack: &mut Vec<String>| stack.pop().ok_or(Uncovertible::Other);
        while t.left() > 0 {
            let ptg = t.u8()?;
            // Reference tokens come in three classes (0x2_, 0x4_, 0x6_); the base type
            // is the same.
            let base = if ptg >= 0x20 { (ptg & 0x1F) | 0x20 } else { ptg };
            match base {
                0x01 | 0x02 => return Err(Uncovertible::Other),
                0x03..=0x11 => {
                    let b = pop(&mut stack)?;
                    let a = pop(&mut stack)?;
                    let op = ["+", "-", "*", "/", "^", "&", "<", "<=", "=", ">=", ">", "<>", " ", ",", ":"][(ptg - 3) as usize];
                    stack.push(format!("{a}{op}{b}"));
                }
                0x12 => {
                    let a = pop(&mut stack)?;
                    stack.push(format!("+{a}"));
                }
                0x13 => {
                    let a = pop(&mut stack)?;
                    stack.push(format!("-{a}"));
                }
                0x14 => {
                    let a = pop(&mut stack)?;
                    stack.push(format!("{a}%"));
                }
                0x15 => {
                    let a = pop(&mut stack)?;
                    stack.push(format!("({a})"));
                }
                0x16 => stack.push(String::new()),
                0x17 => {
                    let s = t.string8()?;
                    stack.push(format!("\"{}\"", s.replace('"', "\"\"")));
                }
                0x18 => return Err(Uncovertible::Other),
                0x19 => {
                    let kind = t.u8()?;
                    match kind {
                        0x04 => {
                            let n = t.u16()? as usize;
                            t.skip(2 * (n + 1))?;
                        }
                        0x10 => {
                            t.skip(2)?;
                            let a = pop(&mut stack)?;
                            stack.push(format!("SUM({a})"));
                        }
                        _ => t.skip(2)?,
                    }
                }
                0x1C => {
                    let e = t.u8()?;
                    stack.push(error(e).to_string());
                }
                0x1D => {
                    let b = t.u8()?;
                    stack.push(if b != 0 { "TRUE" } else { "FALSE" }.into());
                }
                0x1E => stack.push(t.u16()?.to_string()),
                0x1F => stack.push(number(t.f64()?)),
                0x20 => {
                    t.skip(7)?;
                    let cols = extra.u8()? as usize + 1;
                    let rows = extra.u16()? as usize + 1;
                    let mut out = String::from("{");
                    for r in 0..rows {
                        if r > 0 {
                            out.push(';');
                        }
                        for c in 0..cols {
                            if c > 0 {
                                out.push(',');
                            }
                            match extra.u8()? {
                                0x01 => out.push_str(&number(extra.f64()?)),
                                0x02 => {
                                    let s = extra.string16()?;
                                    out.push_str(&format!("\"{}\"", s.replace('"', "\"\"")));
                                }
                                0x04 => {
                                    let b = extra.u8()?;
                                    extra.skip(7)?;
                                    out.push_str(if b != 0 { "TRUE" } else { "FALSE" });
                                }
                                0x10 => {
                                    let e = extra.u8()?;
                                    extra.skip(7)?;
                                    out.push_str(error(e));
                                }
                                _ => extra.skip(8)?,
                            }
                        }
                    }
                    out.push('}');
                    stack.push(out);
                }
                0x21 | 0x22 => {
                    let (argc, index) = if base == 0x22 {
                        let argc = (t.u8()? & 0x7F) as usize;
                        (argc, t.u16()? & 0x7FFF)
                    } else {
                        let index = t.u16()?;
                        let argc = *FTAB_ARGC.get(index as usize).ok_or(Uncovertible::Other)? as usize;
                        (argc, index)
                    };
                    if stack.len() < argc {
                        return Err(Uncovertible::Other);
                    }
                    let mut args = stack.split_off(stack.len() - argc);
                    let name = if index == 255 {
                        // A user-defined or newer function: its name is the first argument.
                        if args.is_empty() {
                            return Err(Uncovertible::Other);
                        }
                        let n = args.remove(0);
                        n.strip_prefix("_xlfn.").unwrap_or(&n).to_string()
                    } else {
                        let n = *FTAB.get(index as usize).ok_or(Uncovertible::Other)?;
                        if n.is_empty() || n.contains('.') {
                            return Err(Uncovertible::Other);
                        }
                        n.to_string()
                    };
                    stack.push(format!("{name}({})", args.join(",")));
                }
                0x23 => {
                    let i = t.u32()? as usize;
                    let n = i.checked_sub(1).and_then(|i| self.names.get(i)).ok_or(Uncovertible::Other)?;
                    stack.push(n.name.clone());
                }
                0x24 => {
                    let row = t.u16()? as u32;
                    let colw = t.u16()?;
                    stack.push(reference(row, colw, None));
                }
                0x25 => {
                    let (r1, r2, c1, c2) = (t.u16()? as u32, t.u16()? as u32, t.u16()?, t.u16()?);
                    stack.push(area(r1, r2, c1, c2, None));
                }
                0x26 | 0x27 | 0x28 => {
                    t.skip(6)?;
                    if base == 0x26 {
                        let n = extra.u16()? as usize;
                        extra.skip(8 * n)?;
                    }
                }
                0x29 | 0x2E | 0x2F => t.skip(2)?,
                0x2A => {
                    t.skip(4)?;
                    stack.push("#REF!".into());
                }
                0x2B => {
                    t.skip(8)?;
                    stack.push("#REF!".into());
                }
                0x2C => {
                    let row = t.u16()? as u32;
                    let colw = t.u16()?;
                    stack.push(reference(row, colw, Some(anchor)));
                }
                0x2D => {
                    let (r1, r2, c1, c2) = (t.u16()? as u32, t.u16()? as u32, t.u16()?, t.u16()?);
                    stack.push(area(r1, r2, c1, c2, Some(anchor)));
                }
                0x39 => {
                    let ixti = t.u16()?;
                    let i = t.u16()? as usize;
                    t.skip(2)?;
                    let xti = self.xtis.get(ixti as usize).ok_or(Uncovertible::Other)?;
                    if matches!(self.supbooks.get(xti.book as usize), Some(SupBook::External)) {
                        return Err(Uncovertible::External);
                    }
                    let name = self
                        .extern_names
                        .get(xti.book as usize)
                        .and_then(|l| i.checked_sub(1).and_then(|i| l.get(i)))
                        .ok_or(Uncovertible::Other)?;
                    stack.push(name.clone());
                }
                0x3A => {
                    let ixti = t.u16()?;
                    let row = t.u16()? as u32;
                    let colw = t.u16()?;
                    stack.push(format!("{}{}", self.sheet_prefix(ixti)?, reference(row, colw, None)));
                }
                0x3B => {
                    let ixti = t.u16()?;
                    let (r1, r2, c1, c2) = (t.u16()? as u32, t.u16()? as u32, t.u16()?, t.u16()?);
                    stack.push(format!("{}{}", self.sheet_prefix(ixti)?, area(r1, r2, c1, c2, None)));
                }
                0x3C => {
                    let ixti = t.u16()?;
                    t.skip(4)?;
                    stack.push(format!("{}#REF!", self.sheet_prefix(ixti)?));
                }
                0x3D => {
                    let ixti = t.u16()?;
                    t.skip(8)?;
                    stack.push(format!("{}#REF!", self.sheet_prefix(ixti)?));
                }
                _ => return Err(Uncovertible::Other),
            }
        }
        if stack.len() == 1 {
            Ok(stack.pop().unwrap())
        } else {
            Err(Uncovertible::Other)
        }
    }
}

// MARK: - Writing .xlsx

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => out.push_str(&format!("_x{:04X}_", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// xlsx numFmtIds every reader knows; others need their code written out.
fn standard_format(id: u16) -> bool {
    matches!(id, 0..=4 | 9..=22 | 37..=40 | 45..=49)
}

/// Built-in date and time formats.
fn is_date_format(id: u16, code: Option<&str>) -> bool {
    if matches!(id, 14..=22 | 45..=47) {
        return true;
    }
    let Some(code) = code else { return false };
    let mut quoted = false;
    let mut bracket = false;
    let mut prev = ' ';
    for c in code.chars() {
        match c {
            '"' => quoted = !quoted,
            '[' if !quoted => bracket = true,
            ']' if !quoted => bracket = false,
            _ if quoted || bracket || prev == '\\' => {}
            'd' | 'D' | 'm' | 'M' | 'y' | 'Y' | 'h' | 'H' | 's' | 'S' => return true,
            _ => {}
        }
        prev = c;
    }
    false
}

/// xls cell format 15 is the default for cells, as 0 is in xlsx: they swap places.
fn xf_index(i: u16) -> u16 {
    match i {
        15 => 0,
        0..=14 => i + 1,
        _ => i,
    }
}

impl Book {
    /// A cell format with what it doesn't set taken from its parent style.
    fn resolved_xf(&self, i: usize) -> Xf {
        let mut x = self.xfs[i];
        if !x.style {
            if let Some(p) = self.xfs.get(x.parent as usize).copied() {
                // Bits 2–7: number format, font, alignment, border, fill, protection
                // are set here (1) or come from the style (0).
                if x.used & 0x04 == 0 {
                    x.format = p.format;
                }
                if x.used & 0x08 == 0 {
                    x.font = p.font;
                }
                if x.used & 0x10 == 0 {
                    x.align = p.align;
                    x.rotation = p.rotation;
                    x.indent = p.indent;
                }
                if x.used & 0x20 == 0 {
                    x.border1 = p.border1;
                    x.border2 = (x.border2 & 0xFC00_0000) | (p.border2 & 0x03FF_FFFF);
                }
                if x.used & 0x40 == 0 {
                    x.border2 = (x.border2 & 0x03FF_FFFF) | (p.border2 & 0xFC00_0000);
                    x.colors = p.colors;
                }
            }
        }
        x
    }

    fn styles_xml(&self, date_xfs: &mut BTreeSet<u16>) -> String {
        // Number formats: codes not every reader knows get ids from 164.
        let mut fmt_ids: HashMap<u16, u16> = HashMap::new();
        let mut num_fmts = String::new();
        let mut next = 164;
        let mut ids: Vec<_> = self.formats.keys().copied().collect();
        ids.sort();
        let mut count = 0;
        for id in ids {
            if standard_format(id) {
                continue;
            }
            // Some writers spell out "General" (in any case) as a format of their own.
            if self.formats[&id].trim().eq_ignore_ascii_case("general") {
                fmt_ids.insert(id, 0);
                continue;
            }
            fmt_ids.insert(id, next);
            num_fmts.push_str(&format!(r#"<numFmt numFmtId="{next}" formatCode="{}"/>"#, esc(&self.formats[&id])));
            next += 1;
            count += 1;
        }

        let mut fonts = String::new();
        for f in &self.fonts {
            fonts.push_str("<font>");
            if f.weight >= 700 {
                fonts.push_str("<b/>");
            }
            if f.italic {
                fonts.push_str("<i/>");
            }
            if f.strike {
                fonts.push_str("<strike/>");
            }
            match f.underline {
                0x01 => fonts.push_str("<u/>"),
                0x02 => fonts.push_str(r#"<u val="double"/>"#),
                0x21 => fonts.push_str(r#"<u val="singleAccounting"/>"#),
                0x22 => fonts.push_str(r#"<u val="doubleAccounting"/>"#),
                _ => {}
            }
            match f.script {
                1 => fonts.push_str(r#"<vertAlign val="superscript"/>"#),
                2 => fonts.push_str(r#"<vertAlign val="subscript"/>"#),
                _ => {}
            }
            fonts.push_str(&format!(r#"<sz val="{}"/>"#, number(f.height as f64 / 20.0)));
            if let Some(c) = self.color(f.color) {
                fonts.push_str(&format!(r#"<color rgb="{c}"/>"#));
            }
            fonts.push_str(&format!(r#"<name val="{}"/>"#, esc(&f.name)));
            if (1..=5).contains(&f.family) {
                fonts.push_str(&format!(r#"<family val="{}"/>"#, f.family));
            }
            fonts.push_str("</font>");
        }

        const PATTERNS: [&str; 19] = [
            "none", "solid", "mediumGray", "darkGray", "lightGray", "darkHorizontal", "darkVertical", "darkDown", "darkUp", "darkGrid", "darkTrellis",
            "lightHorizontal", "lightVertical", "lightDown", "lightUp", "lightGrid", "lightTrellis", "gray125", "gray0625",
        ];
        const LINES: [&str; 14] = [
            "", "thin", "medium", "dashed", "dotted", "thick", "double", "hair", "mediumDashed", "dashDot", "mediumDashDot", "dashDotDot",
            "mediumDashDotDot", "slantDashDot",
        ];
        let mut fills: Vec<String> = vec![r#"<fill><patternFill patternType="none"/></fill>"#.into(), r#"<fill><patternFill patternType="gray125"/></fill>"#.into()];
        let mut borders: Vec<String> = vec!["<border><left/><right/><top/><bottom/><diagonal/></border>".into()];
        const PLAIN_XF: &str = r#"<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>"#;
        let mut xfs = vec![PLAIN_XF.to_string(); self.xfs.len().max(16)];
        for i in 0..self.xfs.len() {
            let x = self.resolved_xf(i);
            // Fill
            let pattern = ((x.border2 >> 26) & 0x3F) as usize;
            let fill = if pattern == 0 || pattern >= PATTERNS.len() {
                0
            } else {
                let fg = self.color(x.colors & 0x7F);
                let bg = self.color((x.colors >> 7) & 0x7F);
                let mut f = format!(r#"<fill><patternFill patternType="{}">"#, PATTERNS[pattern]);
                if let Some(c) = fg {
                    f.push_str(&format!(r#"<fgColor rgb="{c}"/>"#));
                }
                if let Some(c) = bg {
                    f.push_str(&format!(r#"<bgColor rgb="{c}"/>"#));
                }
                f.push_str("</patternFill></fill>");
                fills.iter().position(|e| *e == f).unwrap_or_else(|| {
                    fills.push(f);
                    fills.len() - 1
                })
            };
            // Border
            let side = |name: &str, style: u32, color: u32| -> String {
                let style = style as usize;
                if style == 0 || style >= LINES.len() {
                    return format!("<{name}/>");
                }
                let c = self.color(color as u16).map(|c| format!(r#"<color rgb="{c}"/>"#)).unwrap_or_default();
                format!(r#"<{name} style="{}">{c}</{name}>"#, LINES[style])
            };
            let b1 = x.border1;
            let b2 = x.border2;
            let diag = (b1 >> 30) & 3;
            let mut b = String::from("<border");
            if diag & 1 != 0 {
                b.push_str(r#" diagonalDown="1""#);
            }
            if diag & 2 != 0 {
                b.push_str(r#" diagonalUp="1""#);
            }
            b.push('>');
            b.push_str(&side("left", b1 & 0xF, (b1 >> 16) & 0x7F));
            b.push_str(&side("right", (b1 >> 4) & 0xF, (b1 >> 23) & 0x7F));
            b.push_str(&side("top", (b1 >> 8) & 0xF, b2 & 0x7F));
            b.push_str(&side("bottom", (b1 >> 12) & 0xF, (b2 >> 7) & 0x7F));
            b.push_str(&side("diagonal", if diag != 0 { (b2 >> 21) & 0xF } else { 0 }, (b2 >> 14) & 0x7F));
            b.push_str("</border>");
            let border = borders.iter().position(|e| *e == b).unwrap_or_else(|| {
                borders.push(b);
                borders.len() - 1
            });
            // Font: there is no font 4.
            let font = match x.font {
                f if f < 4 => f,
                4 => 0,
                f => f - 1,
            };
            let font = if (font as usize) < self.fonts.len() { font } else { 0 };
            let fmt = if standard_format(x.format) { x.format } else { fmt_ids.get(&x.format).copied().unwrap_or(0) };
            if is_date_format(x.format, self.formats.get(&x.format).map(|s| s.as_str())) {
                date_xfs.insert(i as u16);
            }
            // Alignment
            const H: [&str; 8] = ["", "left", "center", "right", "fill", "justify", "centerContinuous", "distributed"];
            const V: [&str; 5] = ["top", "center", "", "justify", "distributed"];
            let mut align = String::new();
            let h = H.get((x.align & 7) as usize).copied().unwrap_or("");
            if !h.is_empty() {
                align.push_str(&format!(r#" horizontal="{h}""#));
            }
            let v = V.get(((x.align >> 4) & 7) as usize).copied().unwrap_or("");
            if !v.is_empty() {
                align.push_str(&format!(r#" vertical="{v}""#));
            }
            if x.align & 8 != 0 {
                align.push_str(r#" wrapText="1""#);
            }
            if x.rotation != 0 {
                align.push_str(&format!(r#" textRotation="{}""#, x.rotation));
            }
            if x.indent & 0xF != 0 {
                align.push_str(&format!(r#" indent="{}""#, x.indent & 0xF));
            }
            if x.indent & 0x10 != 0 {
                align.push_str(r#" shrinkToFit="1""#);
            }
            let mut xml = format!(
                r#"<xf numFmtId="{fmt}" fontId="{font}" fillId="{fill}" borderId="{border}" xfId="0" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1""#
            );
            if align.is_empty() {
                xml.push_str("/>");
            } else {
                xml.push_str(&format!(r#" applyAlignment="1"><alignment{align}/></xf>"#));
            }
            xfs[xf_index(i as u16) as usize] = xml;
        }
        let num_fmts = if count > 0 { format!(r#"<numFmts count="{count}">{num_fmts}</numFmts>"#) } else { String::new() };
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{num_fmts}<fonts count="{}">{fonts}</fonts><fills count="{}">{}</fills><borders count="{}">{}</borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="{}">{}</cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#,
            self.fonts.len(),
            fills.len(),
            fills.join(""),
            borders.len(),
            borders.join(""),
            xfs.len(),
            xfs.join("")
        )
    }

    fn write(&self) -> R<Vec<u8>> {
        let mut parts: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut date_xfs = BTreeSet::new();
        parts.insert("xl/styles.xml".into(), self.styles_xml(&mut date_xfs).into_bytes());

        // Strings: the file's table, plus any text kept outside it.
        let mut strings: Vec<String> = self.sst.clone();
        let mut string_ids: HashMap<String, usize> = HashMap::new();
        for (i, s) in strings.iter().enumerate() {
            string_ids.entry(s.clone()).or_insert(i);
        }

        // Written sheets' positions, by their place among all bound sheets.
        let local: HashMap<usize, usize> = self.sheets.iter().enumerate().map(|(n, (i, _))| (*i, n)).collect();
        let mut filters: HashMap<usize, String> = HashMap::new();
        let mut names_xml = String::new();
        for n in &self.names {
            if n.function || n.name.is_empty() {
                continue;
            }
            let Ok(formula) = self.decompile(&n.rgce, (0, 0)) else { continue };
            let sheet = if n.sheet > 0 {
                match local.get(&(n.sheet as usize - 1)) {
                    Some(s) => Some(*s),
                    None => continue,
                }
            } else {
                None
            };
            if n.name == "_xlnm._FilterDatabase" {
                if let Some(s) = sheet {
                    filters.insert(s, formula.rsplit('!').next().unwrap_or("").replace('$', ""));
                }
            }
            names_xml.push_str(&format!(
                r#"<definedName name="{}"{}{}>{}</definedName>"#,
                esc(&n.name),
                sheet.map(|s| format!(r#" localSheetId="{s}""#)).unwrap_or_default(),
                if n.hidden { r#" hidden="1""# } else { "" },
                esc(&formula)
            ));
        }

        let mut sheets_xml = String::new();
        let mut workbook_rels = String::new();
        let mut content_sheets = String::new();
        for (n, (i, s)) in self.sheets.iter().enumerate() {
            let b = &self.bound[*i];
            let id = n + 1;
            let state = match b.state & 3 {
                1 => r#" state="hidden""#,
                2 => r#" state="veryHidden""#,
                _ => "",
            };
            sheets_xml.push_str(&format!(r#"<sheet name="{}" sheetId="{id}"{state} r:id="rId{id}"/>"#, esc(&b.name)));
            workbook_rels.push_str(&format!(
                r#"<Relationship Id="rId{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{id}.xml"/>"#
            ));
            content_sheets.push_str(&format!(
                r#"<Override PartName="/xl/worksheets/sheet{id}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
            ));
            let filter = if s.filter { filters.get(&n).cloned() } else { None };
            let (xml, rels) = self.sheet_xml(s, &mut strings, &mut string_ids, &date_xfs, filter);
            parts.insert(format!("xl/worksheets/sheet{id}.xml"), xml.into_bytes());
            if let Some(rels) = rels {
                parts.insert(format!("xl/worksheets/_rels/sheet{id}.xml.rels"), rels.into_bytes());
            }
        }
        let n = self.sheets.len();
        workbook_rels.push_str(&format!(
            r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>"#,
            n + 1,
            n + 2
        ));

        let mut sst = String::new();
        for s in &strings {
            let space = if s.starts_with(char::is_whitespace) || s.ends_with(char::is_whitespace) { r#" xml:space="preserve""# } else { "" };
            sst.push_str(&format!("<si><t{space}>{}</t></si>", esc(s)));
        }
        parts.insert(
            "xl/sharedStrings.xml".into(),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="{0}" uniqueCount="{0}">{sst}</sst>"#,
                strings.len()
            )
            .into_bytes(),
        );
        let names_xml = if names_xml.is_empty() { String::new() } else { format!("<definedNames>{names_xml}</definedNames>") };
        parts.insert(
            "xl/workbook.xml".into(),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><workbookPr/><bookViews><workbookView/></bookViews><sheets>{sheets_xml}</sheets>{names_xml}</workbook>"#
            )
            .into_bytes(),
        );
        parts.insert(
            "xl/_rels/workbook.xml.rels".into(),
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{workbook_rels}</Relationships>"#)
            .into_bytes(),
        );
        parts.insert(
            "_rels/.rels".into(),
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
                .to_vec(),
        );
        parts.insert(
            "[Content_Types].xml".into(),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>{content_sheets}<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#
            )
            .into_bytes(),
        );
        crate::xmlparts::write_zip(&parts)
    }

    fn sheet_xml(
        &self,
        s: &Sheet,
        strings: &mut Vec<String>,
        string_ids: &mut HashMap<String, usize>,
        date_xfs: &BTreeSet<u16>,
        filter: Option<String>,
    ) -> (String, Option<String>) {
        let xf_count = self.xfs.len() as u16;
        let xf = |i: u16| if i < xf_count { xf_index(i) } else { 0 };
        let mut out = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
        );
        out.push_str(&format!(r#"<sheetViews><sheetView workbookViewId="0"{}>"#, if s.grid_lines { "" } else { r#" showGridLines="0""# }));
        if let Some((rows, cols)) = s.frozen.filter(|f| f.0 > 0 || f.1 > 0) {
            let mut pane = String::from("<pane");
            if cols > 0 {
                pane.push_str(&format!(r#" xSplit="{cols}""#));
            }
            if rows > 0 {
                pane.push_str(&format!(r#" ySplit="{rows}""#));
            }
            pane.push_str(&format!(r#" topLeftCell="{}" state="frozen"/>"#, cell_name(rows, cols)));
            out.push_str(&pane);
        }
        out.push_str("</sheetView></sheetViews>");
        out.push_str(&format!(
            r#"<sheetFormatPr defaultRowHeight="{}"{}/>"#,
            number(s.default_height.unwrap_or(12.75)),
            s.default_width.map(|w| format!(r#" baseColWidth="{}""#, number(w))).unwrap_or_default()
        ));
        if !s.cols.is_empty() {
            out.push_str("<cols>");
            for c in &s.cols {
                out.push_str(&format!(r#"<col min="{}" max="{}" width="{}" customWidth="1""#, c.first + 1, c.last + 1, number((c.width * 256.0).round() / 256.0)));
                if c.xf != 15 && c.xf < xf_count {
                    out.push_str(&format!(r#" style="{}""#, xf(c.xf)));
                }
                if c.hidden {
                    out.push_str(r#" hidden="1""#);
                }
                if c.level > 0 {
                    out.push_str(&format!(r#" outlineLevel="{}""#, c.level));
                }
                out.push_str("/>");
            }
            out.push_str("</cols>");
        }
        out.push_str("<sheetData>");
        let mut rows: BTreeSet<u32> = s.rows.keys().copied().collect();
        rows.extend(s.cells.keys().map(|k| k.0));
        for row in rows {
            let info = s.rows.get(&row);
            let cells: Vec<_> = s.cells.range((row, 0)..(row + 1, 0)).collect();
            let mut attrs = String::new();
            if let Some(i) = info {
                if let Some(h) = i.height {
                    attrs.push_str(&format!(r#" ht="{}" customHeight="1""#, number(h)));
                }
                if i.hidden {
                    attrs.push_str(r#" hidden="1""#);
                }
                if i.level > 0 {
                    attrs.push_str(&format!(r#" outlineLevel="{}""#, i.level));
                }
                if let Some(x) = i.xf.filter(|&x| x != 15 && x < xf_count) {
                    attrs.push_str(&format!(r#" s="{}" customFormat="1""#, xf(x)));
                }
            }
            if cells.is_empty() && attrs.is_empty() {
                continue;
            }
            out.push_str(&format!(r#"<row r="{}"{attrs}>"#, row + 1));
            for (&(r, c), cell) in cells {
                let style = xf(cell.xf);
                let s_attr = if style != 0 { format!(r#" s="{style}""#) } else { String::new() };
                let at = cell_name(r, c);
                let f = match &cell.formula {
                    Some(Formula::Text(t)) => format!("<f>{}</f>", esc(t)),
                    Some(Formula::Array { text, area }) => {
                        format!(r#"<f t="array" ref="{}:{}">{}</f>"#, cell_name(area.0, area.1), cell_name(area.2, area.3), esc(text))
                    }
                    None => String::new(),
                };
                match &cell.value {
                    Value::Number(v) => {
                        let mut v = *v;
                        if self.date1904 && date_xfs.contains(&cell.xf) && cell.formula.is_none() {
                            v += 1462.0;
                        }
                        out.push_str(&format!(r#"<c r="{at}"{s_attr}>{f}<v>{}</v></c>"#, number(v)));
                    }
                    Value::Text(t) if cell.formula.is_some() => {
                        out.push_str(&format!(r#"<c r="{at}"{s_attr} t="str">{f}<v>{}</v></c>"#, esc(t)));
                    }
                    Value::Text(t) => {
                        let id = *string_ids.entry(t.clone()).or_insert_with(|| {
                            strings.push(t.clone());
                            strings.len() - 1
                        });
                        out.push_str(&format!(r#"<c r="{at}"{s_attr} t="s"><v>{id}</v></c>"#));
                    }
                    Value::Bool(b) => out.push_str(&format!(r#"<c r="{at}"{s_attr} t="b">{f}<v>{}</v></c>"#, *b as u8)),
                    Value::Error(e) => out.push_str(&format!(r#"<c r="{at}"{s_attr} t="e">{f}<v>{e}</v></c>"#)),
                    Value::Blank if !f.is_empty() => out.push_str(&format!(r#"<c r="{at}"{s_attr}>{f}</c>"#)),
                    Value::Blank => out.push_str(&format!(r#"<c r="{at}"{s_attr}/>"#)),
                }
            }
            out.push_str("</row>");
        }
        out.push_str("</sheetData>");
        if let Some(f) = filter.filter(|f| !f.is_empty() && !f.contains('#')) {
            out.push_str(&format!(r#"<autoFilter ref="{}"/>"#, esc(&f)));
        }
        if !s.merges.is_empty() {
            out.push_str(&format!(r#"<mergeCells count="{}">"#, s.merges.len()));
            for m in &s.merges {
                out.push_str(&format!(r#"<mergeCell ref="{}:{}"/>"#, cell_name(m.0, m.1), cell_name(m.2, m.3)));
            }
            out.push_str("</mergeCells>");
        }
        let mut rels = String::new();
        if !s.links.is_empty() {
            out.push_str("<hyperlinks>");
            for (i, (a, link, display)) in s.links.iter().enumerate() {
                let r = if a.0 == a.2 && a.1 == a.3 { cell_name(a.0, a.1) } else { format!("{}:{}", cell_name(a.0, a.1), cell_name(a.2, a.3)) };
                let display = display.as_ref().map(|d| format!(r#" display="{}""#, esc(d))).unwrap_or_default();
                match link {
                    Link::Url(u) => {
                        out.push_str(&format!(r#"<hyperlink ref="{r}" r:id="rIdL{i}"{display}/>"#));
                        rels.push_str(&format!(
                            r#"<Relationship Id="rIdL{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="{}" TargetMode="External"/>"#,
                            esc(u)
                        ));
                    }
                    Link::Location(l) => out.push_str(&format!(r#"<hyperlink ref="{r}" location="{}"{display}/>"#, esc(l))),
                }
            }
            out.push_str("</hyperlinks>");
        }
        out.push_str("</worksheet>");
        let rels = (!rels.is_empty()).then(|| {
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#)
        });
        (out, rels)
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    fn rec(typ: u16, body: &[u8]) -> Vec<u8> {
        let mut v = typ.to_le_bytes().to_vec();
        v.extend((body.len() as u16).to_le_bytes());
        v.extend(body);
        v
    }

    /// A one-sheet workbook: globals with `extra` records, then a sheet with `sheet` records.
    fn workbook(version: u16, extra: &[Vec<u8>], sheet: &[Vec<u8>]) -> Vec<u8> {
        let bof = |dt: u16| rec(BOF, &[version.to_le_bytes(), dt.to_le_bytes(), [0, 0], [0, 0], [0, 0], [0, 0], [0, 0], [0, 0]].concat());
        let mut font = vec![200, 0, 0, 0, 0xFF, 0x7F, 0x90, 1, 0, 0, 0, 0, 0, 0, 5, 0];
        font.extend(b"Arial");
        let xf = rec(0x00E0, &[0u8; 20]);
        let name = b"Sheet1";
        let mut globals = vec![bof(5)];
        globals.extend(extra.iter().cloned());
        globals.push(rec(0x0031, &font));
        globals.extend(std::iter::repeat_n(xf, 16));
        let bound_at = globals.iter().map(|r| r.len()).sum::<usize>();
        globals.push(rec(0x0085, &[[0u8; 4].as_slice(), &[0, 0, name.len() as u8, 0], name].concat()));
        globals.push(rec(EOF, &[]));
        let mut stream: Vec<u8> = globals.concat();
        let sheet_at = stream.len() as u32;
        stream[bound_at + 4..bound_at + 8].copy_from_slice(&sheet_at.to_le_bytes());
        stream.extend(bof(0x10));
        for r in sheet {
            stream.extend(r);
        }
        stream.extend(rec(EOF, &[]));
        let mut ole = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        std::io::Write::write_all(&mut ole.create_stream("/Workbook").unwrap(), &stream).unwrap();
        ole.into_inner().into_inner()
    }

    fn sheet_xml(c: &Converted) -> String {
        let parts = crate::xmlparts::read_zip(&c.xlsx).unwrap();
        String::from_utf8(parts["xl/worksheets/sheet1.xml"].clone()).unwrap()
    }

    #[test]
    fn frozen_panes_numbers_and_left_out_features() {
        let number = rec(0x0203, &[[1u8, 0, 2, 0, 15, 0].as_slice(), &2.5f64.to_le_bytes()].concat());
        let window = rec(0x023E, &[0x0A, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let pane = rec(0x0041, &[1, 0, 2, 0, 2, 0, 1, 0, 0, 0]);
        let chart = rec(0x005D, &[0x15, 0, 0x12, 0, 5, 0]);
        let note = rec(0x001C, &[0; 8]);
        let c = convert(&workbook(0x0600, &[], &[number, window, pane, chart, note])).unwrap();
        let xml = sheet_xml(&c);
        assert!(xml.contains(r#"<pane xSplit="1" ySplit="2" topLeftCell="B3" state="frozen"/>"#), "{xml}");
        assert!(xml.contains(r#"<c r="C2"><v>2.5</v></c>"#), "{xml}");
        assert_eq!(c.left_out, ["Charts", "Comments"]);
    }

    #[test]
    fn protected_and_old_files_are_refused_with_reasons() {
        let password = rec(0x002F, &[0, 0, 0, 0, 0, 0]);
        let e = convert(&workbook(0x0600, &[password], &[])).err().unwrap();
        assert!(e.contains("password"), "{e}");
        let e = convert(&workbook(0x0500, &[], &[])).err().unwrap();
        assert!(e.contains("Excel 95"), "{e}");
        assert!(convert(b"not a workbook").is_err());
    }

    #[test]
    fn rk_numbers() {
        assert_eq!(rk((123 << 2) | 2), 123.0);
        assert_eq!(rk((12345 << 2) | 3), 123.45);
        assert_eq!(rk(((-7i32 << 2) | 2) as u32), -7.0);
    }

    #[test]
    fn sheet_names_are_quoted_when_needed() {
        assert_eq!(quote_sheet("Sheet1"), "Sheet1");
        assert_eq!(quote_sheet("My sheet"), "'My sheet'");
        assert_eq!(quote_sheet("A1"), "'A1'");
        assert_eq!(quote_sheet("2024"), "'2024'");
        assert_eq!(quote_sheet("Bob's"), "'Bob''s'");
    }

    #[test]
    fn relative_references_in_shared_formulas() {
        // B$1 relative column +1, absolute row 0, from C5.
        assert_eq!(reference(0, 0x4000 | 1, Some((4, 2))), "D$1");
        // Row offset -1, column offset -2 from C5: A4.
        assert_eq!(reference(0xFFFF, 0xC000 | 0xFE, Some((4, 2))), "A4");
    }
}

#[cfg(test)]
pub(crate) fn test_column(c: i32) -> String {
    column_name(c as u32 - 1)
}

/// How many records of each type the workbook stream holds.
#[cfg(test)]
pub(crate) fn record_counts(bytes: &[u8]) -> BTreeMap<u16, usize> {
    let mut ole = cfb::CompoundFile::open(Cursor::new(bytes)).unwrap();
    let mut data = Vec::new();
    ole.open_stream("/Workbook").unwrap().read_to_end(&mut data).unwrap();
    let mut counts = BTreeMap::new();
    for r in records(&data).unwrap() {
        *counts.entry(r.typ).or_insert(0) += 1;
    }
    counts
}
