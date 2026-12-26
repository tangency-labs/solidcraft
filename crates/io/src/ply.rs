//! PLY (polygon file format) import, from the format's public description: a text header naming
//! elements and their properties, then the elements' rows in ASCII or binary (little- or
//! big-endian). The vertices (`x`, `y`, `z` of any numeric type, and `red`, `green`, `blue` when
//! present) become a point cloud, and the faces (`vertex_indices`) a mesh. Every other element
//! and property (normals, intensity, edges, …) is passed over. The file is untrusted: counts are
//! checked against its size and capped.

use solidcraft_values::Vec3;

use crate::threemf::MeshObject;
use crate::{IoError, Result};

/// Largest header read (bytes).
const MAX_HEADER: usize = 1 << 20;
const MAX_ELEMENTS: usize = 64;
const MAX_PROPERTIES: usize = 256;
/// Most indices in one face.
const MAX_FACE: usize = 1024;
/// Most vertices and triangles of a mesh read from one file (as OBJ).
const MAX_MESH_VERTICES: usize = 20_000_000;
const MAX_TRIANGLES: usize = 20_000_000;

fn invalid(m: impl std::fmt::Display) -> IoError {
    IoError::Invalid(format!("PLY: {m}"))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Scalar {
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
    fn parse(s: &str) -> Option<Scalar> {
        Some(match s {
            "char" | "int8" => Scalar::I8,
            "uchar" | "uint8" => Scalar::U8,
            "short" | "int16" => Scalar::I16,
            "ushort" | "uint16" => Scalar::U16,
            "int" | "int32" => Scalar::I32,
            "uint" | "uint32" => Scalar::U32,
            "float" | "float32" => Scalar::F32,
            "double" | "float64" => Scalar::F64,
            _ => return None,
        })
    }
    pub(crate) fn size(self) -> usize {
        match self {
            Scalar::I8 | Scalar::U8 => 1,
            Scalar::I16 | Scalar::U16 => 2,
            Scalar::I32 | Scalar::U32 | Scalar::F32 => 4,
            Scalar::F64 => 8,
        }
    }
    /// The value at the start of `b`.
    fn read(self, b: &[u8], big: bool) -> Option<f64> {
        fn take<const N: usize>(b: &[u8], big: bool) -> Option<[u8; N]> {
            let mut a: [u8; N] = b.get(..N)?.try_into().ok()?;
            if big {
                a.reverse();
            }
            Some(a)
        }
        Some(match self {
            Scalar::I8 => f64::from(i8::from_le_bytes(take(b, big)?)),
            Scalar::U8 => f64::from(*b.first()?),
            Scalar::I16 => f64::from(i16::from_le_bytes(take(b, big)?)),
            Scalar::U16 => f64::from(u16::from_le_bytes(take(b, big)?)),
            Scalar::I32 => f64::from(i32::from_le_bytes(take(b, big)?)),
            Scalar::U32 => f64::from(u32::from_le_bytes(take(b, big)?)),
            Scalar::F32 => f64::from(f32::from_le_bytes(take(b, big)?)),
            Scalar::F64 => f64::from_le_bytes(take(b, big)?),
        })
    }
    /// A colour channel of this type as a byte: integers by their range, floats from 0..1.
    pub(crate) fn channel(self, v: f64) -> u8 {
        let v = match self {
            Scalar::F32 | Scalar::F64 => v * 255.0,
            Scalar::U16 | Scalar::I16 => v / 257.0,
            Scalar::U32 | Scalar::I32 => v / 16_843_009.0,
            Scalar::U8 | Scalar::I8 => v,
        };
        if v.is_finite() { v.round().clamp(0.0, 255.0) as u8 } else { 0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Scalar(Scalar),
    /// The count's type and the items' type.
    List(Scalar, Scalar),
}

#[derive(Clone, Debug)]
pub(crate) struct Property {
    pub(crate) name: String,
    pub(crate) kind: Kind,
}

#[derive(Clone, Debug)]
pub(crate) struct Element {
    pub(crate) name: String,
    pub(crate) count: u64,
    pub(crate) properties: Vec<Property>,
}

impl Element {
    /// Bytes per row in a binary file, when every property is a scalar.
    fn row_size(&self) -> Option<usize> {
        self.properties.iter().try_fold(0usize, |n, p| match p.kind {
            Kind::Scalar(s) => n.checked_add(s.size()),
            Kind::List(..) => None,
        })
    }
    fn find(&self, names: &[&str]) -> Option<usize> {
        names.iter().find_map(|n| self.properties.iter().position(|p| p.name.eq_ignore_ascii_case(n) && matches!(p.kind, Kind::Scalar(_))))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Encoding {
    Ascii,
    Little,
    Big,
}

/// What the header says, and where the rows start.
#[derive(Debug)]
pub(crate) struct Header {
    pub(crate) encoding: Encoding,
    pub(crate) elements: Vec<Element>,
    pub(crate) body: usize,
    /// The text of the `comment` lines.
    pub(crate) comments: Vec<String>,
}

/// Does `bytes` start like a PLY file?
pub fn is_ply(bytes: &[u8]) -> bool {
    bytes.starts_with(b"ply") && bytes.get(3).is_some_and(|b| matches!(b, b'\n' | b'\r'))
}

pub(crate) fn header(bytes: &[u8]) -> Result<Header> {
    if !is_ply(bytes) {
        return Err(invalid("not a PLY file (it must start with `ply`)"));
    }
    let head = bytes.get(..bytes.len().min(MAX_HEADER)).unwrap_or(bytes);
    // Comments and obj_info may mention the marker. Only a complete directive line ends the header.
    let mut offset = 0;
    let (end, mut body) = head
        .split_inclusive(|b| matches!(b, b'\n' | b'\r'))
        .find_map(|line| {
            let start = offset;
            offset += line.len();
            let complete = line.ends_with(b"\n") || line.ends_with(b"\r") || offset == bytes.len();
            (complete && line.trim_ascii() == b"end_header").then_some((start, offset))
        })
        .ok_or_else(|| invalid("no `end_header` in the first megabyte"))?;
    // split_inclusive stops at CR; consume the LF of CRLF without consuming any binary data.
    if bytes.get(body.saturating_sub(1)) == Some(&b'\r') && bytes.get(body) == Some(&b'\n') {
        body += 1;
    }
    let text = String::from_utf8_lossy(head.get(..end).unwrap_or_default());
    let mut encoding = None;
    let mut elements: Vec<Element> = Vec::new();
    let mut comments = Vec::new();
    for line in text.split(['\n', '\r']).skip(1) {
        if let Some(c) = line.strip_prefix("comment ") {
            comments.push(c.trim().to_string());
            continue;
        }
        let mut it = line.split_whitespace();
        match it.next() {
            Some("format") => {
                encoding = Some(match it.next() {
                    Some("ascii") => Encoding::Ascii,
                    Some("binary_little_endian") => Encoding::Little,
                    Some("binary_big_endian") => Encoding::Big,
                    other => return Err(invalid(format!("unknown format `{}`", other.unwrap_or("")))),
                });
            }
            Some("element") => {
                let name = it.next().ok_or_else(|| invalid("an element without a name"))?.to_string();
                let count = it.next().and_then(|c| c.parse::<u64>().ok()).ok_or_else(|| invalid(format!("element `{name}` has no count")))?;
                if elements.len() >= MAX_ELEMENTS {
                    return Err(invalid("too many elements"));
                }
                elements.push(Element { name, count, properties: Vec::new() });
            }
            Some("property") => {
                let e = elements.last_mut().ok_or_else(|| invalid("a property before any element"))?;
                if e.properties.len() >= MAX_PROPERTIES {
                    return Err(invalid("too many properties"));
                }
                let first = it.next().unwrap_or("");
                let kind = if first == "list" {
                    let count = it.next().and_then(Scalar::parse).ok_or_else(|| invalid("a list property without a count type"))?;
                    let item = it.next().and_then(Scalar::parse).ok_or_else(|| invalid("a list property without an item type"))?;
                    if matches!(count, Scalar::F32 | Scalar::F64) {
                        return Err(invalid("a list's count must be an integer"));
                    }
                    Kind::List(count, item)
                } else {
                    Kind::Scalar(Scalar::parse(first).ok_or_else(|| invalid(format!("unknown property type `{first}`")))?)
                };
                let name = it.next().ok_or_else(|| invalid("a property without a name"))?.to_string();
                e.properties.push(Property { name, kind });
            }
            // `comment`, `obj_info` and blank lines.
            _ => {}
        }
    }
    let encoding = encoding.ok_or_else(|| invalid("no `format` line"))?;
    Ok(Header { encoding, elements, body, comments })
}

/// A row's values, read one after another.
pub(crate) enum Rows<'a> {
    Binary { b: &'a [u8], pos: usize, big: bool },
    Ascii { tokens: std::slice::Split<'a, u8, fn(&u8) -> bool> },
}

fn space(b: &u8) -> bool {
    b.is_ascii_whitespace()
}

/// Whether `s` is "not a number" as a C library prints it: `nan`, `-nan(ind)`, `1.#QNAN`, or `-1.#IND00`
/// with zeros up to the asked precision. A word that only starts like one of them is not.
fn is_printed_nan(s: &str) -> bool {
    let bare = s.strip_prefix(['+', '-']).unwrap_or(s).to_ascii_lowercase();
    if let Some(payload) = bare.strip_prefix("nan") {
        return payload.is_empty() || (payload.starts_with('(') && payload.ends_with(')'));
    }
    ["1.#qnan", "1.#snan", "1.#ind"].iter().any(|name| bare.strip_prefix(name).is_some_and(|rest| rest.bytes().all(|b| b == b'0')))
}

impl<'a> Rows<'a> {
    pub(crate) fn new(h: &Header, bytes: &'a [u8]) -> Rows<'a> {
        let b = bytes.get(h.body..).unwrap_or_default();
        match h.encoding {
            Encoding::Ascii => Rows::Ascii { tokens: b.split(space as fn(&u8) -> bool) },
            Encoding::Little => Rows::Binary { b, pos: 0, big: false },
            Encoding::Big => Rows::Binary { b, pos: 0, big: true },
        }
    }
    pub(crate) fn value(&mut self, t: Scalar) -> Result<f64> {
        match self {
            Rows::Binary { b, pos, big } => {
                let v = b.get(*pos..).and_then(|r| t.read(r, *big)).ok_or_else(|| invalid("the file ends early"))?;
                *pos += t.size();
                Ok(v)
            }
            Rows::Ascii { tokens } => loop {
                let tok = tokens.next().ok_or_else(|| invalid("the file ends early"))?;
                if tok.is_empty() {
                    continue;
                }
                let s = std::str::from_utf8(tok).map_err(|_| invalid("a value is not a number"))?;
                // Integers written as decimals (`255.0`) are taken too, and "not a number" however a
                // C library prints it: programs write it for a normal or a quality they don't have.
                return match s.parse::<f64>() {
                    Err(_) if is_printed_nan(s) => Ok(f64::NAN),
                    value => value.map_err(|_| invalid(format!("`{}` is not a number", s.chars().take(32).collect::<String>()))),
                };
            },
        }
    }
    /// Pass over `n` values of type `t`.
    fn skip(&mut self, t: Scalar, n: usize) -> Result<()> {
        match self {
            Rows::Binary { b, pos, .. } => {
                *pos = n
                    .checked_mul(t.size())
                    .and_then(|k| pos.checked_add(k))
                    .filter(|p| *p <= b.len())
                    .ok_or_else(|| invalid("the file ends early"))?;
                Ok(())
            }
            Rows::Ascii { .. } => {
                for _ in 0..n {
                    self.value(t)?;
                }
                Ok(())
            }
        }
    }
    pub(crate) fn count(&mut self, t: Scalar) -> Result<usize> {
        let n = self.value(t)?;
        if !(n >= 0.0 && n <= MAX_FACE as f64 && n.fract() == 0.0) {
            return Err(invalid("a list is longer than SolidCraft reads"));
        }
        Ok(n as usize)
    }
}

/// What to read from an element's rows.
struct Wanted {
    /// Property indices of x, y, z.
    xyz: Option<[usize; 3]>,
    /// Property indices of red, green, blue and their types.
    rgb: Option<[(usize, Scalar); 3]>,
    /// The face list's property index.
    faces: Option<usize>,
}

impl Wanted {
    fn of(e: &Element) -> Wanted {
        let scalar = |i: usize| match e.properties.get(i).map(|p| p.kind) {
            Some(Kind::Scalar(s)) => Some(s),
            _ => None,
        };
        let is_vertex = e.name == "vertex";
        let xyz = is_vertex.then(|| Some([e.find(&["x"])?, e.find(&["y"])?, e.find(&["z"])?])).flatten();
        let rgb = is_vertex
            .then(|| {
                let r = e.find(&["red", "r", "diffuse_red"])?;
                let g = e.find(&["green", "g", "diffuse_green"])?;
                let b = e.find(&["blue", "b", "diffuse_blue"])?;
                Some([(r, scalar(r)?), (g, scalar(g)?), (b, scalar(b)?)])
            })
            .flatten();
        let faces = (e.name == "face")
            .then(|| {
                e.properties.iter().position(|p| matches!(p.name.as_str(), "vertex_indices" | "vertex_index") && matches!(p.kind, Kind::List(..)))
            })
            .flatten();
        Wanted { xyz, rgb, faces }
    }
}

/// A vertex as read: its position (file units) and colour.
pub(crate) type Vertex = ([f64; 3], Option<[u8; 3]>);

/// A PLY file's vertices, rows `keep` says to keep, and their count in the file. Faces are read
/// into `faces` when given: a fan of triangles per face, and for each face of more than three
/// corners where its fan starts and how many triangles it has.
struct Read {
    vertices: u64,
    bad_faces: usize,
}

/// The triangles of a file's faces, and the fans among them of faces with more than three corners.
type Faces<'a> = (&'a mut Vec<[u32; 3]>, &'a mut Vec<(usize, usize)>);

fn walk(bytes: &[u8], keep: &mut dyn FnMut(u64) -> bool, on_vertex: &mut dyn FnMut(Vertex), mut faces: Option<Faces<'_>>) -> Result<Read> {
    let h = header(bytes)?;
    let vertex = h.elements.iter().find(|e| e.name == "vertex").ok_or_else(|| invalid("no `vertex` element"))?;
    let w = Wanted::of(vertex);
    if w.xyz.is_none() {
        return Err(invalid("the vertices have no `x`, `y` and `z`"));
    }
    let mut out = Read { vertices: vertex.count, bad_faces: 0 };
    let body = bytes.len().saturating_sub(h.body) as u64;
    let mut rows = Rows::new(&h, bytes);
    let mut slots = vec![0.0f64; MAX_PROPERTIES];
    let mut face: Vec<f64> = Vec::new();
    for e in &h.elements {
        let w = Wanted::of(e);
        let wanted_faces = w.faces.is_some() && faces.is_some();
        // A binary element of scalars that isn't needed (or has rows to pass over) is a block
        // of bytes: check its size against the file before reading any of it.
        if let (Rows::Binary { b, pos, .. }, Some(size)) = (&mut rows, e.row_size()) {
            let total = e
                .count
                .checked_mul(size as u64)
                .filter(|n| *n <= (b.len() - *pos) as u64)
                .ok_or_else(|| invalid(format!("the file is too short for its {} {}", e.count, e.name)))?;
            if w.xyz.is_none() {
                *pos += total as usize;
                continue;
            }
            // The vertices: only the rows kept are read.
            let start = *pos;
            let big = matches!(h.encoding, Encoding::Big);
            let offsets: Vec<usize> = e
                .properties
                .iter()
                .scan(0usize, |o, p| {
                    let at = *o;
                    *o += match p.kind {
                        Kind::Scalar(s) => s.size(),
                        Kind::List(..) => 0,
                    };
                    Some(at)
                })
                .collect();
            let get = |row: &[u8], i: usize| -> Option<f64> {
                match e.properties.get(i)?.kind {
                    Kind::Scalar(s) => s.read(row.get(*offsets.get(i)?..)?, big),
                    Kind::List(..) => None,
                }
            };
            for r in 0..e.count {
                if !keep(r) {
                    continue;
                }
                let at = start + (r as usize) * size;
                let row = b.get(at..at + size).ok_or_else(|| invalid("the file ends early"))?;
                let Some([x, y, z]) = w.xyz else { break };
                let p = [get(row, x), get(row, y), get(row, z)];
                let [Some(x), Some(y), Some(z)] = p else { return Err(invalid("the file ends early")) };
                let rgb = match w.rgb.map(|c| c.map(|(i, t)| get(row, i).map(|v| t.channel(v)))) {
                    Some([Some(r), Some(g), Some(b)]) => Some([r, g, b]),
                    _ => None,
                };
                on_vertex(([x, y, z], rgb));
            }
            *pos += total as usize;
            // A point cloud needs nothing after its vertices.
            if faces.is_none() {
                break;
            }
            continue;
        }
        // Row by row: ASCII, or rows with lists. A row takes at least a byte, so a count larger
        // than the file is damage, not a long loop.
        if e.count > body {
            return Err(invalid(format!("the file is too short for its {} {}", e.count, e.name)));
        }
        for r in 0..e.count {
            for (i, p) in e.properties.iter().enumerate() {
                match p.kind {
                    Kind::Scalar(t) => {
                        let v = rows.value(t)?;
                        if let Some(s) = slots.get_mut(i) {
                            *s = v;
                        }
                    }
                    Kind::List(c, t) => {
                        let n = rows.count(c)?;
                        if wanted_faces && w.faces == Some(i) {
                            face.clear();
                            for _ in 0..n {
                                face.push(rows.value(t)?);
                            }
                        } else {
                            rows.skip(t, n)?;
                        }
                    }
                }
            }
            if let Some([x, y, z]) = w.xyz {
                if keep(r) {
                    let v = |i: usize| slots.get(i).copied().unwrap_or(0.0);
                    let rgb = w.rgb.map(|c| c.map(|(i, t)| t.channel(v(i))));
                    on_vertex(([v(x), v(y), v(z)], rgb));
                }
            } else if wanted_faces && let Some((tris, fans)) = faces.as_mut() {
                let n = out.vertices;
                let idx: Option<Vec<u32>> =
                    face.iter().map(|v| (*v >= 0.0 && *v < n as f64 && v.fract() == 0.0).then(|| u32::try_from(*v as u64).ok()).flatten()).collect();
                match idx {
                    Some(p) if p.len() >= 3 => {
                        if p.len() > 3 {
                            fans.push((tris.len(), p.len() - 2));
                        }
                        for k in 1..p.len() - 1 {
                            tris.push([p[0], p[k], p[k + 1]]);
                        }
                        if tris.len() > MAX_TRIANGLES {
                            return Err(invalid(format!("more than {MAX_TRIANGLES} triangles")));
                        }
                    }
                    _ => out.bad_faces += 1,
                }
            }
        }
        if w.xyz.is_some() && faces.is_none() {
            break;
        }
    }
    Ok(out)
}

/// The faces among `fans` (where each starts in `triangles`, and how many triangles it has) that a
/// fan does not fill, a concave one such as an L, split into triangles inside their outlines.
fn split_concave_faces(positions: &[Vec3], triangles: &mut [[u32; 3]], fans: &[(usize, usize)]) {
    for &(start, count) in fans {
        let Some(fan) = triangles.get_mut(start..start + count) else { continue };
        let Some(&[first, second, _]) = fan.first() else { continue };
        let face: Vec<u32> = [first, second].into_iter().chain(fan.iter().map(|t| t[2])).collect();
        let corners: Vec<Vec3> = face.iter().filter_map(|i| positions.get(*i as usize).copied()).collect();
        let Some(split) = crate::polygon::beyond_a_fan(&corners) else { continue };
        for (to, places) in fan.iter_mut().zip(split) {
            *to = places.map(|i| face.get(i).copied().unwrap_or(first));
        }
    }
}

/// How many vertices and faces a PLY file says it has (from its header alone).
pub fn ply_counts(bytes: &[u8]) -> Result<(u64, u64)> {
    let h = header(bytes)?;
    let count = |name: &str| h.elements.iter().find(|e| e.name == name).map_or(0, |e| e.count);
    Ok((count("vertex"), count("face")))
}

/// A PLY file's faces as a mesh named `name` (each face split into triangles; colours, normals and
/// texture coordinates are not read), with what could not be read.
pub fn read_ply_mesh(bytes: &[u8], name: &str) -> Result<(Vec<MeshObject>, Vec<String>)> {
    let (vertices, faces) = ply_counts(bytes)?;
    if faces == 0 {
        return Err(invalid("the file has no faces: it is a point cloud (insert it with pointcloud.insert)"));
    }
    if vertices > MAX_MESH_VERTICES as u64 {
        return Err(invalid(format!("more than {MAX_MESH_VERTICES} vertices")));
    }
    let mut positions: Vec<Vec3> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    // Each face of more than three corners: where its fan starts, and its length. The faces may
    // come before the vertices, so concave ones are split once all of both are read.
    let mut fans: Vec<(usize, usize)> = Vec::new();
    let mut finite = true;
    let r = walk(
        bytes,
        &mut |_| true,
        &mut |([x, y, z], _)| {
            finite &= x.is_finite() && y.is_finite() && z.is_finite();
            positions.push(Vec3::new(x, y, z));
        },
        Some((&mut triangles, &mut fans)),
    )?;
    if !finite {
        return Err(invalid("a vertex is not a finite number"));
    }
    if triangles.is_empty() {
        return Err(invalid("no face could be read"));
    }
    split_concave_faces(&positions, &mut triangles, &fans);
    let mut warnings = Vec::new();
    if r.bad_faces > 0 {
        warnings.push(format!("{} face(s) could not be read and were left out", r.bad_faces));
    }
    Ok((vec![MeshObject { name: name.to_string(), positions, triangles, ..Default::default() }], warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The vertices kept from at most `max` of them, how many the file has, and whether it has colours.
    fn vertices(bytes: &[u8], max: usize) -> Result<(Vec<Vertex>, u64, bool)> {
        let r = crate::ply_complex::read_ply_cloud(bytes, max)?;
        let colors = r.colors.as_ref();
        let out = r.positions.iter().enumerate().map(|(i, p)| (*p, colors.and_then(|c| c.get(i).copied()))).collect();
        Ok((out, r.vertices, colors.is_some()))
    }

    fn binary(big: bool) -> Vec<u8> {
        let order = if big { "big" } else { "little" };
        let mut b = format!(
            "ply\r\nformat binary_{order}_endian 1.0\r\ncomment made by hand\r\nelement camera 1\r\nproperty double k\r\nelement vertex 3\r\nproperty float32 x\r\nproperty float32 y\r\nproperty float32 z\r\nproperty uchar red\r\nproperty uchar green\r\nproperty uchar blue\r\nproperty float intensity\r\nelement face 1\r\nproperty list uchar int vertex_indices\r\nend_header\r\n"
        )
        .into_bytes();
        let f = |v: f32| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        b.extend(if big { 9.5f64.to_be_bytes() } else { 9.5f64.to_le_bytes() });
        for (i, p) in [[0.0f32, 0.0, 0.0], [1.5, 0.0, 0.0], [0.0, 2.5, -3.0]].iter().enumerate() {
            for v in p {
                b.extend(f(*v));
            }
            b.extend([10 * i as u8, 20, 255]);
            b.extend(f(0.5));
        }
        b.push(3);
        for i in [0i32, 1, 2] {
            b.extend(if big { i.to_be_bytes() } else { i.to_le_bytes() });
        }
        b
    }

    #[test]
    fn binary_little_and_big_endian_with_colours_and_other_elements() {
        for big in [false, true] {
            let (v, n, colored) = vertices(&binary(big), 3).unwrap();
            assert_eq!((n, colored), (3, true));
            assert_eq!(v[1], ([1.5, 0.0, 0.0], Some([10, 20, 255])));
            assert_eq!(v[2].0, [0.0, 2.5, -3.0]);
            // A thinned file leaves its face out: it would lose a corner.
            let thin = crate::ply_complex::read_ply_cloud(&binary(big), 2).unwrap();
            assert_eq!((thin.positions.len(), thin.complex.triangle_count(), thin.cells_left_out), (2, 0, 1));
            let (mesh, warnings) = read_ply_mesh(&binary(big), "Tri").unwrap();
            assert!(warnings.is_empty());
            assert_eq!(mesh[0].triangles, [[0, 1, 2]]);
            assert_eq!(ply_counts(&binary(big)).unwrap(), (3, 1));
        }
    }

    #[test]
    fn ascii_with_float_colours_lists_and_a_quad() {
        let src = "ply\nformat ascii 1.0\nelement vertex 4\nproperty double x\nproperty double y\nproperty double z\nproperty float red\nproperty float green\nproperty float blue\n\
                   element face 1\nproperty list uchar uint vertex_index\nend_header\n\
                   0 0 0 1 0 0\n1 0 0 0 1 0\n1 1 0 0 0 1\n0 1 0 0.5 0.5 0.5\n4 0 1 2 3\n";
        let (v, n, colored) = vertices(src.as_bytes(), 4).unwrap();
        assert_eq!((n, colored, v.len()), (4, true, 4));
        assert_eq!(v[0].1, Some([255, 0, 0]));
        assert_eq!(v[3], ([0.0, 1.0, 0.0], Some([128, 128, 128])));
        let (mesh, _) = read_ply_mesh(src.as_bytes(), "Quad").unwrap();
        assert_eq!(mesh[0].triangles, [[0, 1, 2], [0, 2, 3]]);
        // The same corners with one pushed in, from a corner that does not see the one opposite:
        // the quad is cut along its other diagonal. Its faces may come before its vertices.
        let (vertex, face) =
            ("element vertex 4\nproperty float x\nproperty float y\nproperty float z\n", "element face 1\nproperty list uchar uint vertex_index\n");
        let (points, corners) = ("4 0 0\n1 1 0\n0 4 0\n0 0 0\n", "4 0 1 2 3\n");
        for (elements, rows) in [(format!("{vertex}{face}"), format!("{points}{corners}")), (format!("{face}{vertex}"), format!("{corners}{points}"))]
        {
            let src = format!("ply\nformat ascii 1.0\n{elements}end_header\n{rows}");
            let (mesh, _) = read_ply_mesh(src.as_bytes(), "Dart").unwrap();
            let mut triangles = mesh[0].triangles.clone();
            for t in &mut triangles {
                t.sort_unstable();
            }
            triangles.sort_unstable();
            assert_eq!(triangles, [[0, 1, 3], [1, 2, 3]]);
        }
        // Only points (as the glim maps are written): no colours, no faces.
        let points =
            "ply\nformat ascii 1.0\nelement vertex 2\nproperty float32 x\nproperty float32 y\nproperty float32 z\nend_header\n1 2 3\n4 5 6\n";
        let (v, n, colored) = vertices(points.as_bytes(), 2).unwrap();
        assert_eq!((v.len(), n, colored), (2, 2, false));
        assert_eq!(v[1], ([4.0, 5.0, 6.0], None));
        // Points alone are thinned: every second one.
        let (v, _, _) = vertices(points.as_bytes(), 1).unwrap();
        assert_eq!(v, [([1.0, 2.0, 3.0], None)]);
        assert!(read_ply_mesh(points.as_bytes(), "x").is_err(), "a point cloud is not a mesh");
    }

    /// "Not a number" in a property that is not used, a missing normal say, does not refuse the file,
    /// however the program's C library prints it. In a position it is still refused.
    #[test]
    fn an_unused_value_that_is_not_a_number_does_not_refuse_the_file() {
        let src = |x: &str, nx: &str| {
            format!(
                "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nproperty float nx\n\
                 element face 1\nproperty list uchar int vertex_indices\nend_header\n{x} 0 0 {nx}\n1 0 0 0\n0 1 0 0\n3 0 1 2\n"
            )
        };
        for nan in ["nan", "-nan", "-nan(ind)", "nan(0x8000000000000)", "1.#QNAN", "-1.#IND", "1.#QNAN0", "-1.#IND00"] {
            let (mesh, warnings) = read_ply_mesh(src("0", nan).as_bytes(), "Tri").unwrap();
            assert!(warnings.is_empty(), "{nan}: {warnings:?}");
            assert_eq!((mesh[0].positions.len(), &mesh[0].triangles[..]), (3, &[[0, 1, 2]][..]), "{nan}");
            assert_eq!(vertices(src("0", nan).as_bytes(), 3).unwrap().0.len(), 3, "{nan}");
            assert!(read_ply_mesh(src(nan, "0").as_bytes(), "Tri").is_err(), "{nan} as a position");
        }
        for word in ["north", "nanobot", "nan(ind", "1.#one", "1.#QNANs"] {
            let refused = read_ply_mesh(src("0", word).as_bytes(), "Tri").unwrap_err().to_string();
            assert!(refused.contains(&format!("`{word}` is not a number")), "{refused}");
        }
    }

    #[test]
    fn header_marker_inside_comments_does_not_end_the_header() {
        for ending in ["\n", "\r\n", "\r"] {
            for comment in ["comment end_header", "comment end_header marks the data", "comment prefix_end_header", "obj_info end_header"] {
                let src = format!(
                    "ply\nformat ascii 1.0\n{comment}\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\n\
                     element face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0\n1 0 0\n0 1 0\n3 0 1 2\n"
                )
                .replace('\n', ending);
                assert_eq!(ply_counts(src.as_bytes()).unwrap(), (3, 1), "{comment:?}, {ending:?}");
                let (mesh, warnings) = read_ply_mesh(src.as_bytes(), "Tri").unwrap();
                assert!(warnings.is_empty());
                assert_eq!(mesh[0].positions, [Vec3::ZERO, Vec3::X, Vec3::Y]);
                assert_eq!(mesh[0].triangles, [[0, 1, 2]]);
            }
        }
    }

    #[test]
    fn binary_header_marker_in_comment_keeps_the_data_offset() {
        for big in [false, true] {
            let original = binary(big);
            let mut src = b"ply\r\ncomment end_header\r\n".to_vec();
            src.extend_from_slice(&original[5..]);
            assert_eq!(ply_counts(&src).unwrap(), (3, 1));
            let (mesh, warnings) = read_ply_mesh(&src, "Tri").unwrap();
            assert!(warnings.is_empty());
            assert_eq!(mesh[0].positions, [Vec3::ZERO, Vec3::new(1.5, 0.0, 0.0), Vec3::new(0.0, 2.5, -3.0)]);
            assert_eq!(mesh[0].triangles, [[0, 1, 2]]);
        }
    }

    #[test]
    fn header_limit_preserves_complete_directives_and_line_endings() {
        let padded = |len: usize| {
            let mut bytes = b"ply\nformat ascii 1.0\ncomment ".to_vec();
            bytes.resize(len - 1, b' ');
            bytes.push(b'\n');
            bytes
        };
        let mut bytes = padded(MAX_HEADER - b"end_header".len());
        bytes.extend(b"end_header_suffix\n");
        assert!(header(&bytes).is_err(), "a line cut off by the header limit is not a directive");
        bytes.truncate(MAX_HEADER);
        assert_eq!(header(&bytes).unwrap().body, MAX_HEADER, "a complete directive at EOF needs no newline");

        let mut bytes = padded(MAX_HEADER - b"end_header\r".len());
        bytes.extend(b"end_header\r\npayload");
        let body = header(&bytes).unwrap().body;
        assert_eq!(body, MAX_HEADER + 1, "consume both bytes of CRLF at the header limit");
        assert_eq!(&bytes[body..], b"payload");
    }

    #[test]
    fn hostile_ply_never_panics() {
        let good = binary(false);
        let mut cases: Vec<Vec<u8>> = vec![
            b"".to_vec(),
            b"ply".to_vec(),
            b"ply\nformat ascii 1.0\n".to_vec(),
            b"ply\nformat ascii 1.0\nelement vertex 18446744073709551615\nproperty float x\nproperty float y\nproperty float z\nend_header\n1 2 3".to_vec(),
            b"ply\nformat binary_little_endian 1.0\nelement vertex 18446744073709551615\nproperty float x\nproperty float y\nproperty float z\nend_header\n1234".to_vec(),
            b"ply\nformat binary_little_endian 1.0\nelement vertex 1\nproperty list uchar float x\nproperty float y\nproperty float z\nend_header\n\xff".to_vec(),
            b"ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nend_header\n1".to_vec(),
            b"ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0 1 0 0 0 1 0 3 0 1 99\n".to_vec(),
            b"ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nproperty float y\nproperty float z\nend_header\nnan inf -inf\n".to_vec(),
            b"ply\nformat ascii 1.0\nproperty float x\nend_header\n".to_vec(),
            b"ply\nformat binary_big_endian 1.0\nelement face 2\nproperty list float int vertex_indices\nend_header\n".to_vec(),
        ];
        // Every truncation of a good file.
        for n in 0..good.len() {
            cases.push(good[..n].to_vec());
        }
        for c in &cases {
            let r = std::panic::catch_unwind(|| {
                let _ = vertices(c, 1);
                let _ = vertices(c, 1000);
                let _ = read_ply_mesh(c, "x");
                let _ = ply_counts(c);
            });
            assert!(r.is_ok(), "{:?}", String::from_utf8_lossy(c));
        }
        assert!(vertices(&good[..good.len() - 30], 1000).is_err(), "a cut-off file is refused");
        // A face naming a vertex that isn't there is left out, with a warning.
        let tri = "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 2\nproperty list uchar int vertex_indices\nend_header\n0 0 0 1 0 0 0 1 0\n3 0 1 2\n3 0 1 99\n";
        let (mesh, warnings) = read_ply_mesh(tri.as_bytes(), "x").unwrap();
        assert_eq!((mesh[0].triangles.len(), warnings.len()), (1, 1));
    }
}
