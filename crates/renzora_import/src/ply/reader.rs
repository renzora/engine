//! A PLY reader with no dependencies.
//!
//! Replaces `ply-rs`, whose build script pulled in `skeptic` and with it
//! `cargo_metadata`, `pulldown-cmark`, `error-chain` and a dozen more crates,
//! plus an old `peg`, to read a format whose whole grammar fits on a page.
//!
//! It reads every element in the file, not only the ones a caller asks for,
//! because a binary PLY cannot skip an element without parsing it: list
//! properties make row sizes variable. Each property becomes a column, so a
//! caller asks for `vertex.x` by name and gets one slice back.
//!
//! Kept free of anything outside `std` on purpose: a native plugin cannot link
//! this crate, so a plugin that reads `.ply` (a gaussian-splat renderer reads
//! the same files) copies this module whole.
//!
//! Scalars are stored as `f32`, which is what every consumer here wants and
//! what a GPU takes. `double` coordinates lose precision past about seven
//! digits, which only matters for geo-referenced scans far from the origin.
//! List values are stored as `f64`, so face indices of any integer type up to
//! `u32` come back exact.

/// A parsed PLY file: every element, in file order.
#[derive(Debug)]
pub struct Ply {
    pub elements: Vec<Element>,
}

impl Ply {
    /// The element called `name` (`"vertex"`, `"face"`, ...).
    pub fn element(&self, name: &str) -> Option<&Element> {
        self.elements.iter().find(|e| e.name == name)
    }
}

/// One element block: `count` rows, one column per property.
#[derive(Debug)]
pub struct Element {
    pub name: String,
    pub count: usize,
    pub columns: Vec<Column>,
}

impl Element {
    /// A scalar property's values, one per row.
    pub fn scalar(&self, name: &str) -> Option<&[f32]> {
        self.columns.iter().find(|c| c.name == name).and_then(|c| match &c.data {
            ColumnData::Scalar(v) => Some(v.as_slice()),
            ColumnData::List(_) => None,
        })
    }

    /// The first of `names` that is a scalar property. PLY exporters disagree
    /// on names (`s`/`u`/`texture_u`), so callers pass every spelling.
    pub fn scalar_any(&self, names: &[&str]) -> Option<&[f32]> {
        names.iter().find_map(|n| self.scalar(n))
    }

    /// A list property's values.
    pub fn list(&self, name: &str) -> Option<&List> {
        self.columns.iter().find(|c| c.name == name).and_then(|c| match &c.data {
            ColumnData::List(l) => Some(l),
            ColumnData::Scalar(_) => None,
        })
    }

    /// The first of `names` that is a list property.
    pub fn list_any(&self, names: &[&str]) -> Option<&List> {
        names.iter().find_map(|n| self.list(n))
    }
}

/// One property of an element, for every row.
#[derive(Debug)]
pub struct Column {
    pub name: String,
    pub data: ColumnData,
}

#[derive(Debug)]
pub enum ColumnData {
    Scalar(Vec<f32>),
    List(List),
}

/// A list property, flattened: row `i` is `values[offsets[i]..offsets[i + 1]]`.
#[derive(Debug, Default)]
pub struct List {
    offsets: Vec<usize>,
    values: Vec<f64>,
}

impl List {
    /// Number of rows.
    pub fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    /// Row `i`'s values.
    pub fn get(&self, i: usize) -> &[f64] {
        &self.values[self.offsets[i]..self.offsets[i + 1]]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Format {
    Ascii,
    BinaryLittleEndian,
    BinaryBigEndian,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Scalar {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Scalar {
    /// Both spellings the spec allows: the original (`uchar`) and the sized
    /// one (`uint8`). Exporters use either.
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "char" | "int8" => Self::I8,
            "uchar" | "uint8" => Self::U8,
            "short" | "int16" => Self::I16,
            "ushort" | "uint16" => Self::U16,
            "int" | "int32" => Self::I32,
            "uint" | "uint32" => Self::U32,
            "float" | "float32" => Self::F32,
            "double" | "float64" => Self::F64,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }

    fn is_integer(self) -> bool {
        !matches!(self, Self::F32 | Self::F64)
    }
}

#[derive(Debug)]
enum PropertyDef {
    Scalar { name: String, ty: Scalar },
    List { name: String, count: Scalar, item: Scalar },
}

#[derive(Debug)]
struct ElementDef {
    name: String,
    count: usize,
    properties: Vec<PropertyDef>,
}

/// Parse a whole PLY file held in memory.
pub fn parse(bytes: &[u8]) -> Result<Ply, String> {
    let (format, defs, body_start) = parse_header(bytes)?;
    let body = &bytes[body_start..];
    let elements = match format {
        Format::Ascii => {
            let text = std::str::from_utf8(body)
                .map_err(|_| "ASCII PLY body is not valid text".to_string())?;
            read_ascii(text, &defs)?
        }
        Format::BinaryLittleEndian => read_binary(body, &defs, false)?,
        Format::BinaryBigEndian => read_binary(body, &defs, true)?,
    };
    Ok(Ply { elements })
}

/// Read the header, returning the format, the element layout and the offset
/// of the first body byte.
fn parse_header(bytes: &[u8]) -> Result<(Format, Vec<ElementDef>, usize), String> {
    let mut pos = 0;
    let mut next_line = || header_line(bytes, &mut pos);

    if next_line().map(str::trim) != Some("ply") {
        return Err("not a PLY file (missing `ply` magic line)".into());
    }

    let mut format = None;
    let mut defs: Vec<ElementDef> = Vec::new();
    loop {
        let Some(line) = next_line() else {
            return Err("PLY header has no `end_header`".into());
        };
        let mut words = line.split_whitespace();
        match words.next() {
            Some("end_header") => break,
            Some("format") => {
                format = Some(match words.next() {
                    Some("ascii") => Format::Ascii,
                    Some("binary_little_endian") => Format::BinaryLittleEndian,
                    Some("binary_big_endian") => Format::BinaryBigEndian,
                    other => return Err(format!("unknown PLY format {other:?}")),
                });
            }
            Some("element") => {
                let name = words.next().ok_or("PLY element with no name")?.to_string();
                let count = words
                    .next()
                    .and_then(|c| c.parse().ok())
                    .ok_or_else(|| format!("PLY element `{name}` has no valid count"))?;
                defs.push(ElementDef { name, count, properties: Vec::new() });
            }
            Some("property") => {
                let element = defs.last_mut().ok_or("PLY property before any element")?;
                let first = words.next().ok_or("PLY property with no type")?;
                let prop = if first == "list" {
                    let count = words.next().and_then(Scalar::parse);
                    let item = words.next().and_then(Scalar::parse);
                    let name = words.next();
                    match (count, item, name) {
                        (Some(count), Some(item), Some(name)) if count.is_integer() => {
                            PropertyDef::List { name: name.to_string(), count, item }
                        }
                        _ => return Err(format!("malformed PLY list property: `{line}`")),
                    }
                } else {
                    let ty = Scalar::parse(first)
                        .ok_or_else(|| format!("unknown PLY property type `{first}`"))?;
                    let name = words.next().ok_or("PLY property with no name")?;
                    PropertyDef::Scalar { name: name.to_string(), ty }
                };
                element.properties.push(prop);
            }
            // `comment`, `obj_info` and blank lines carry nothing to read.
            _ => {}
        }
    }

    let format = format.ok_or("PLY header has no `format` line")?;
    Ok((format, defs, pos))
}

/// The header line starting at `pos`, advancing `pos` past its `\n`. `None` at
/// the end of the file, or for a line that is not text (which no valid header
/// has).
fn header_line<'a>(bytes: &'a [u8], pos: &mut usize) -> Option<&'a str> {
    if *pos >= bytes.len() {
        return None;
    }
    let start = *pos;
    let end = bytes[start..].iter().position(|&b| b == b'\n').map_or(bytes.len(), |i| start + i);
    *pos = (end + 1).min(bytes.len());
    let line = &bytes[start..end];
    // `\r\n` files are common from Windows tools; the `\r` would otherwise end
    // up glued to the last word of every line.
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    std::str::from_utf8(line).ok()
}

/// Columns sized for `count` rows, without trusting `count` for the
/// allocation: a corrupt header can claim billions of rows, and the read
/// fails on the missing bytes long before the vectors would fill.
fn empty_columns(def: &ElementDef, cap: usize) -> Vec<Column> {
    def.properties
        .iter()
        .map(|p| match p {
            PropertyDef::Scalar { name, .. } => Column {
                name: name.clone(),
                data: ColumnData::Scalar(Vec::with_capacity(cap)),
            },
            PropertyDef::List { name, .. } => {
                let mut offsets = Vec::with_capacity(cap + 1);
                offsets.push(0);
                Column {
                    name: name.clone(),
                    data: ColumnData::List(List { offsets, values: Vec::new() }),
                }
            }
        })
        .collect()
}

fn read_binary(body: &[u8], defs: &[ElementDef], big_endian: bool) -> Result<Vec<Element>, String> {
    let mut pos = 0usize;
    let mut out = Vec::with_capacity(defs.len());
    for def in defs {
        // Every row takes at least one byte per property, which bounds what a
        // truthful header could claim.
        let min_row = def.properties.len().max(1);
        let cap = def.count.min(body.len().saturating_sub(pos) / min_row);
        let mut columns = empty_columns(def, cap);
        for row in 0..def.count {
            for (prop, column) in def.properties.iter().zip(columns.iter_mut()) {
                match (prop, &mut column.data) {
                    (PropertyDef::Scalar { ty, .. }, ColumnData::Scalar(values)) => {
                        let v = read_value(body, &mut pos, *ty, big_endian)
                            .ok_or_else(|| truncated(&def.name, row))?;
                        values.push(v as f32);
                    }
                    (PropertyDef::List { count, item, .. }, ColumnData::List(list)) => {
                        let n = read_value(body, &mut pos, *count, big_endian)
                            .ok_or_else(|| truncated(&def.name, row))?;
                        if n < 0.0 {
                            return Err(format!("PLY `{}` row {row} has a negative list length", def.name));
                        }
                        let n = n as usize;
                        if body.len().saturating_sub(pos) < n * item.size() {
                            return Err(truncated(&def.name, row));
                        }
                        for _ in 0..n {
                            let v = read_value(body, &mut pos, *item, big_endian)
                                .ok_or_else(|| truncated(&def.name, row))?;
                            list.values.push(v);
                        }
                        list.offsets.push(list.values.len());
                    }
                    _ => unreachable!("columns are built from the same property list"),
                }
            }
        }
        out.push(Element { name: def.name.clone(), count: def.count, columns });
    }
    Ok(out)
}

fn truncated(element: &str, row: usize) -> String {
    format!("PLY file ends early, in `{element}` row {row}")
}

/// Read one binary value of type `ty` at `pos`, advancing it. `None` when the
/// file ends first.
fn read_value(body: &[u8], pos: &mut usize, ty: Scalar, big_endian: bool) -> Option<f64> {
    let size = ty.size();
    let bytes = body.get(*pos..*pos + size)?;
    *pos += size;
    macro_rules! num {
        ($t:ty) => {{
            let arr = bytes.try_into().ok()?;
            if big_endian { <$t>::from_be_bytes(arr) } else { <$t>::from_le_bytes(arr) }
        }};
    }
    Some(match ty {
        Scalar::I8 => bytes[0] as i8 as f64,
        Scalar::U8 => bytes[0] as f64,
        Scalar::I16 => num!(i16) as f64,
        Scalar::U16 => num!(u16) as f64,
        Scalar::I32 => num!(i32) as f64,
        Scalar::U32 => num!(u32) as f64,
        Scalar::F32 => num!(f32) as f64,
        Scalar::F64 => num!(f64),
    })
}

fn read_ascii(text: &str, defs: &[ElementDef]) -> Result<Vec<Element>, String> {
    // A token stream rather than a line per row: the spec puts one row on a
    // line, but exporters that wrap long lists exist, and reading tokens
    // accepts both.
    let mut tokens = text.split_ascii_whitespace();
    let mut next = |element: &str, row: usize| -> Result<f64, String> {
        let token = tokens.next().ok_or_else(|| truncated(element, row))?;
        token
            .parse::<f64>()
            .map_err(|_| format!("PLY `{element}` row {row}: `{token}` is not a number"))
    };

    let mut out = Vec::with_capacity(defs.len());
    for def in defs {
        let cap = def.count.min(text.len() / 2);
        let mut columns = empty_columns(def, cap);
        for row in 0..def.count {
            for column in columns.iter_mut() {
                match &mut column.data {
                    ColumnData::Scalar(values) => values.push(next(&def.name, row)? as f32),
                    ColumnData::List(list) => {
                        let n = next(&def.name, row)?;
                        if n < 0.0 || n.fract() != 0.0 {
                            return Err(format!("PLY `{}` row {row} has an invalid list length", def.name));
                        }
                        for _ in 0..n as usize {
                            list.values.push(next(&def.name, row)?);
                        }
                        list.offsets.push(list.values.len());
                    }
                }
            }
        }
        out.push(Element { name: def.name.clone(), count: def.count, columns });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASCII_QUAD: &str = "ply\r\n\
format ascii 1.0\r\n\
comment made by hand\r\n\
element vertex 4\r\n\
property float x\r\n\
property float y\r\n\
property float z\r\n\
property uchar red\r\n\
element face 1\r\n\
property list uchar int vertex_indices\r\n\
end_header\r\n\
0 0 0 255\r\n\
1 0 0 0\r\n\
1 1 0 0\r\n\
0 1 0 0\r\n\
4 0 1 2 3\r\n";

    #[test]
    fn reads_ascii_with_crlf_lines() {
        let ply = parse(ASCII_QUAD.as_bytes()).unwrap();
        let vertex = ply.element("vertex").unwrap();
        assert_eq!(vertex.count, 4);
        assert_eq!(vertex.scalar("x").unwrap(), &[0.0, 1.0, 1.0, 0.0]);
        assert_eq!(vertex.scalar("red").unwrap()[0], 255.0);
        let faces = ply.element("face").unwrap().list("vertex_indices").unwrap();
        assert_eq!(faces.len(), 1);
        assert_eq!(faces.get(0), &[0.0, 1.0, 2.0, 3.0]);
    }

    /// One header, both byte orders, so a swapped endianness shows up as a
    /// wrong number rather than passing by symmetry.
    fn binary(big_endian: bool) -> Vec<u8> {
        let order = if big_endian { "binary_big_endian" } else { "binary_little_endian" };
        let mut out = format!(
            "ply\nformat {order} 1.0\nelement vertex 2\nproperty double x\n\
             property short y\nproperty uint8 z\nelement extra 1\n\
             property list uchar float junk\nelement face 1\n\
             property list uint8 uint32 vertex_index\nend_header\n"
        )
        .into_bytes();
        let mut put = |bytes_le: &[u8]| {
            let mut b = bytes_le.to_vec();
            if big_endian {
                b.reverse();
            }
            out.extend_from_slice(&b);
        };
        // vertex 0
        put(&1.5f64.to_le_bytes());
        put(&(-3i16).to_le_bytes());
        put(&[7]);
        // vertex 1
        put(&(-2.25f64).to_le_bytes());
        put(&300i16.to_le_bytes());
        put(&[0]);
        // the element nobody asks for, which still has to be read past
        put(&[2]);
        put(&9.0f32.to_le_bytes());
        put(&8.0f32.to_le_bytes());
        // face
        put(&[3]);
        put(&0u32.to_le_bytes());
        put(&1u32.to_le_bytes());
        put(&70_000u32.to_le_bytes());
        out
    }

    #[test]
    fn reads_binary_in_both_byte_orders() {
        for big_endian in [false, true] {
            let ply = parse(&binary(big_endian)).unwrap();
            let vertex = ply.element("vertex").unwrap();
            assert_eq!(vertex.scalar("x").unwrap(), &[1.5, -2.25], "big_endian={big_endian}");
            assert_eq!(vertex.scalar("y").unwrap(), &[-3.0, 300.0]);
            assert_eq!(vertex.scalar("z").unwrap(), &[7.0, 0.0]);
            let face = ply.element("face").unwrap().list_any(&["vertex_indices", "vertex_index"]).unwrap();
            assert_eq!(face.get(0), &[0.0, 1.0, 70_000.0]);
        }
    }

    #[test]
    fn truncated_body_is_an_error_not_a_panic() {
        let full = binary(false);
        for cut in 1..60 {
            let short = &full[..full.len() - cut];
            assert!(parse(short).is_err(), "cut {cut} bytes and still parsed");
        }
    }

    #[test]
    fn a_huge_claimed_count_does_not_allocate_it() {
        let ply = b"ply\nformat binary_little_endian 1.0\nelement vertex 4000000000\n\
                    property float x\nend_header\n\x00\x00\x80\x3f";
        assert!(parse(ply).is_err());
    }

    #[test]
    fn rejects_files_that_are_not_ply() {
        assert!(parse(b"solid cube\nfacet normal 0 0 1\n").is_err());
        assert!(parse(b"ply\nformat ascii 1.0\nelement vertex 1\n").is_err());
        assert!(parse(b"ply\nformat ascii 1.0\nelement vertex 1\nproperty quaternion q\nend_header\n").is_err());
    }
}
