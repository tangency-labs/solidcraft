//! SprutCAM's OSD: a recorded OpenGL drawing. Its triangles come in as mesh bodies, in
//! millimetres, one body for each colour of each drawing when the parts fit the body limit.
//!
//! After a preamble of 170 bytes the file is a row of records, each an opcode and its values:
//!
//! | Opcode | Record |
//! |---|---|
//! | 0, 1 | start of a primitive (OpenGL's own number for it), and its end |
//! | 2, 3, 4 | normal, vertex and colour, three 32-bit floats each |
//! | 5 | start of a pass: 1 fills, 0 draws outlines |
//! | 7 | placement, a column-major 4×4 matrix; the first record, and there is one |
//! | 8, 9, 10 | a plane, a line and an arc of the original shape, which a mesh has no place for |

use std::collections::HashMap;

use cad_geom::retained_triangle::triangle_unit_normal;
use cad_values::Vec3;
use solidcraft_doc::{Mat, apply_point, apply_vector, exact_placement, rotation_deviation};

use super::{FormatReader, FormatSpec, ImportSpec, ImportTarget, Imported, ReadOptions, Role, SourceFile};
use crate::{IoError, MeshObject, Result};

pub static FORMAT: FormatSpec = FormatSpec {
    id: "osd",
    label: "SprutCAM OSD",
    extensions: &["osd"],
    role: Role::Artifact,
    writes: &[],
    import: Some(ImportSpec { target: ImportTarget::Mesh, options: &[], native_only: false, also_as: &[], also_takes: &[], reader: Some(&Reader) }),
    export: None,
};

/// How a file starts, by the program that wrote it.
const SIGNATURES: [&[u8]; 2] = [b"+SprutCAM: OpenGL stream file (version 2.00)", b"+ The CAM: OpenGL stream file (version 2.00)"];
/// Where the first record is, the placement.
const PREAMBLE: usize = 170;
const MAX_TRIANGLES: usize = 5_000_000;
/// More colours than this in one drawing are shades of a picture, not parts: it stays one body.
const MAX_COLORS: usize = 256;
/// Leave room in the saved design for other parts. Each mesh body needs a package entry.
const MAX_BODIES: usize = 2_048;

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let (objects, warnings) = read_osd(file.bytes, &crate::mesh_stem(file.path))?;
        crate::mesh_objects_read(objects, warnings, file.path, options.mm_per_unit, false)
    }

    fn detects(&self, bytes: &[u8]) -> bool {
        SIGNATURES.iter().any(|s| bytes.starts_with(s))
    }
}

fn invalid(why: impl std::fmt::Display) -> IoError {
    IoError::Invalid(format!("the OSD file can't be read: {why}"))
}

type Rgb = [u8; 3];

/// A corner as the file has it, before the placement.
#[derive(Clone, Copy)]
struct Corner {
    at: [f32; 3],
    normal: Option<[f32; 3]>,
    color: Option<Rgb>,
}

type Triangle = [Corner; 3];
type ColorGroup<'a> = (Option<Rgb>, Vec<&'a Triangle>);

struct Drawings {
    placement: Mat,
    triangles: Vec<Triangle>,
    ranges: Vec<std::ops::Range<usize>>,
}

/// The meshes of an OSD file called `name`, and what to tell about them.
fn read_osd(bytes: &[u8], name: &str) -> Result<(Vec<MeshObject>, Vec<String>)> {
    let Drawings { placement, triangles, ranges } = drawings(bytes)?;
    if triangles.is_empty() {
        return Err(invalid("it has no triangles"));
    }
    if ranges.len() > MAX_BODIES {
        let warning = format!("{name}: more than {MAX_BODIES} drawings, so the file came in as one body without colors");
        return Ok((vec![body(name.to_string(), None, triangles.iter(), &placement)], vec![warning]));
    }
    // Count the bodies before building any. If splitting by colour would make too many,
    // keep the drawings separate, including the ones we have already counted.
    let drawings: Vec<_> = ranges.into_iter().filter_map(|range| triangles.get(range)).collect();
    let mut groups = Vec::new();
    let mut count = 0;
    for drawing in &drawings {
        let colors = color_groups(drawing);
        count += colors.as_ref().map_or(1, Vec::len);
        if count > MAX_BODIES {
            let warning = format!("{name}: splitting by color would exceed {MAX_BODIES} bodies, so each drawing came in as one body without colors");
            let objects = (1..).zip(drawings).map(|(i, d)| body(format!("{name} {i}"), None, d.iter(), &placement)).collect();
            return Ok((objects, vec![warning]));
        }
        groups.push(colors);
    }
    let mut objects = Vec::with_capacity(count);
    let mut warnings = Vec::new();
    let many = drawings.len() > 1;
    for (i, (drawing, colors)) in (1..).zip(drawings.into_iter().zip(groups)) {
        let name = if many { format!("{name} {i}") } else { name.to_string() };
        let Some(colors) = colors else {
            warnings.push(format!("{name}: has {} colors or more, so it came in as one body without them", MAX_COLORS + 1));
            objects.push(body(name, None, drawing.iter(), &placement));
            continue;
        };
        let split = colors.len() > 1;
        if split {
            warnings.push(format!("{name}: came in as {} bodies, one for each of its colors", colors.len()));
        }
        for (color, group) in colors {
            let part = match color {
                _ if !split => name.clone(),
                Some([r, g, b]) => format!("{name} #{r:02X}{g:02X}{b:02X}"),
                None => format!("{name} (no color)"),
            };
            objects.push(body(part, color, group.iter().copied(), &placement));
        }
    }
    Ok((objects, warnings))
}

/// Groups in first-use order. Stop as soon as the drawing has too many colours to split.
fn color_groups(triangles: &[Triangle]) -> Option<Vec<ColorGroup<'_>>> {
    // A triangle has a colour when its corners agree on one.
    let color_of = |t: &Triangle| t[0].color.filter(|_| t[0].color == t[1].color && t[0].color == t[2].color);
    let mut groups: Vec<ColorGroup<'_>> = Vec::new();
    let mut place = HashMap::new();
    for t in triangles {
        let color = color_of(t);
        let k = *place.entry(color).or_insert(groups.len());
        match groups.get_mut(k) {
            Some((_, group)) => group.push(t),
            None => {
                groups.push((color, vec![t]));
                if groups.len() > MAX_COLORS {
                    return None;
                }
            }
        }
    }
    Some(groups)
}

fn body<'a>(name: String, color: Option<Rgb>, group: impl Iterator<Item = &'a Triangle> + Clone, placement: &Mat) -> MeshObject {
    let mut positions = Vec::new();
    let mut ids = HashMap::new();
    // Corners at one point are one vertex, so that faces that meet are joined.
    let mut vertex = |p: [f32; 3]| {
        // Adding 0 makes -0 and 0 one number.
        *ids.entry(p.map(|x| (x + 0.0).to_bits())).or_insert_with(|| {
            positions.push(apply_point(placement, vec3(p)));
            // Three for each of at most MAX_TRIANGLES.
            (positions.len() - 1) as u32
        })
    };
    let triangles = group.clone().map(|t| t.map(|c| vertex(c.at))).collect();
    // Shaded as the file says, or flat when it has no normals. A corner without one beside others
    // that have theirs is shaded flat.
    let normals = |t: &Triangle| {
        t.map(|c| {
            let normal = c.normal.map(vec3).or_else(|| triangle_unit_normal(t.map(|c| vec3(c.at)))).unwrap_or(Vec3::Z);
            apply_vector(placement, normal)
        })
    };
    let shaded = group.clone().any(|t| t.iter().any(|c| c.normal.is_some()));
    let corner_normals = if shaded { group.map(normals).collect() } else { Vec::new() };
    MeshObject { name, positions, triangles, corner_normals, color: color.map(|c| c.map(|x| f32::from(x) / 255.0)), ..MeshObject::default() }
}

fn vec3(v: [f32; 3]) -> Vec3 {
    Vec3::from(v.map(f64::from))
}

/// Reads the records one after the other.
struct Records<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Records<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        let found = self.bytes.get(self.at..).and_then(|rest| rest.first_chunk::<N>());
        let found = *found.ok_or_else(|| invalid(format!("it ends in the middle of a record, at byte {}", self.at)))?;
        self.at += N;
        Ok(found)
    }

    fn floats(&mut self) -> Result<[f32; 3]> {
        let mut v = [0.0; 3];
        for x in &mut v {
            *x = f32::from_le_bytes(self.take()?);
        }
        Ok(v)
    }

    fn doubles<const N: usize>(&mut self) -> Result<[f64; N]> {
        let mut v = [0.0; N];
        for x in &mut v {
            *x = f64::from_le_bytes(self.take()?);
        }
        Ok(v)
    }

    /// Some files have zeros before the plane that ends their last outline. They are passed over
    /// only when that plane is all that follows them.
    fn skip_padding(&mut self) {
        const PLANE: usize = 1 + 6 * 8;
        let rest = self.bytes.get(self.at..).unwrap_or_default();
        let Some(pad) = rest.len().checked_sub(PLANE).filter(|pad| (1..=16).contains(pad)) else { return };
        if rest.get(pad) == Some(&8) && rest.iter().take(pad).all(|b| *b == 0) {
            self.at += pad;
        }
    }
}

/// The matrix that puts the model in its place, if it only turns and moves it.
fn placement(columns: [f64; 16]) -> Result<Mat> {
    // How far the axes may be off, for files whose matrix was rounded.
    const TOLERANCE: f64 = 2e-5;
    let mut m = solidcraft_doc::IDENTITY;
    m.iter_mut().flatten().zip(columns).for_each(|(to, x)| *to = x);
    if rotation_deviation(&m) > TOLERANCE || exact_placement(&m).is_none() {
        return Err(invalid("its placement scales, shears or mirrors the model"));
    }
    Ok(m)
}

/// The triangles being drawn: at most two corners are kept for the next one.
#[derive(Default)]
struct Primitive {
    kind: u32,
    first: Option<Corner>,
    second: Option<Corner>,
    /// Every other triangle of a strip runs the other way round.
    odd: bool,
}

impl Primitive {
    const TRIANGLES: u32 = 4;
    const STRIP: u32 = 5;
    const FAN: u32 = 6;

    fn fills(&self) -> bool {
        self.kind >= Self::TRIANGLES
    }

    fn corner(&mut self, c: Corner) -> Option<Triangle> {
        let Some(a) = self.first else {
            self.first = Some(c);
            return None;
        };
        let Some(b) = self.second else {
            self.second = Some(c);
            return None;
        };
        let triangle = if self.odd { [b, a, c] } else { [a, b, c] };
        match self.kind {
            Self::STRIP => (self.first, self.second, self.odd) = (Some(b), Some(c), !self.odd),
            Self::FAN => self.second = Some(c),
            _ => (self.first, self.second) = (None, None),
        }
        Some(triangle)
    }
}

/// The file's placement, and the triangles of each drawing in it.
fn drawings(bytes: &[u8]) -> Result<Drawings> {
    if !Reader.detects(bytes) {
        return Err(invalid("it is no SprutCAM drawing of version 2.00"));
    }
    if bytes.get(101..106) != Some(&[2, 0, 0, 0, 6]) || bytes.get(PREAMBLE) != Some(&7) {
        return Err(invalid("it does not start as version 2.00 does"));
    }
    let mut r = Records { bytes, at: PREAMBLE + 1 };
    let placement = placement(r.doubles()?)?;
    let mut triangles: Vec<Triangle> = Vec::new();
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut finish_drawing = |end| {
        // Empty passes cost no bodies. One extra range tells us to combine them all.
        if start < end && ranges.len() <= MAX_BODIES {
            ranges.push(start..end);
        }
        start = end;
    };
    let mut last_pass = None;
    // Whether the file is nothing but drawings, each a fill and then its outline.
    let mut in_turn = bytes.get(r.at) == Some(&5);
    let mut drawn: Option<Primitive> = None;
    let (mut color, mut normal) = (None, None);
    let mut count = 0;
    while r.at < bytes.len() {
        if last_pass == Some(0) && drawn.is_none() {
            r.skip_padding();
        }
        let at = r.at;
        let [op] = r.take()?;
        match (op, &mut drawn) {
            (0, None) => {
                let kind = u32::from_le_bytes(r.take()?);
                if !(1..=Primitive::FAN).contains(&kind) {
                    return Err(invalid(format!("unknown primitive {kind} at byte {at}")));
                }
                drawn = Some(Primitive { kind, ..Primitive::default() });
            }
            (1, Some(p)) => {
                if p.kind == Primitive::TRIANGLES && p.first.is_some() {
                    return Err(invalid(format!("a triangle without all its corners at byte {at}")));
                }
                drawn = None;
            }
            (3, Some(p)) => {
                let v = r.floats()?;
                if !p.fills() {
                    continue;
                }
                if !v.iter().all(|x| x.is_finite()) {
                    return Err(invalid(format!("a point that is no number at byte {at}")));
                }
                let Some(t) = p.corner(Corner { at: v, normal, color }) else { continue };
                count += 1;
                if count > MAX_TRIANGLES {
                    return Err(invalid(format!("it has more than {MAX_TRIANGLES} triangles")));
                }
                // One with two corners at a point turns a strip round too, but is nothing to keep.
                let [a, b, c] = t.map(|c| c.at);
                if a != b && b != c && c != a {
                    triangles.push(t);
                }
            }
            (2, _) => {
                let v = r.floats()?;
                normal = Some(v).filter(|v| v.iter().all(|x| x.is_finite()) && v.iter().any(|x| x.abs() > 1e-6));
            }
            (4, _) => {
                let v = r.floats()?;
                color = v.iter().all(|x| x.is_finite()).then(|| v.map(|x| (255.0 * x.clamp(0.0, 1.0)).round() as u8));
            }
            (5, _) => {
                let [pass] = r.take()?;
                match (last_pass, pass) {
                    (None | Some(0), 1) => finish_drawing(triangles.len()),
                    (Some(1), 0) => {}
                    _ => in_turn = false,
                }
                last_pass = Some(pass);
            }
            (7, _) => return Err(invalid(format!("a second placement at byte {at}, which is not supported yet"))),
            (8, None) => drop(r.doubles::<6>()?),
            (9, None) => drop(r.doubles::<9>()?),
            (10, None) => drop(r.doubles::<13>()?),
            _ => return Err(invalid(format!("unknown record {op} at byte {at}"))),
        }
    }
    if drawn.is_some() {
        return Err(invalid("it ends in the middle of a primitive"));
    }
    finish_drawing(triangles.len());
    // Anything else than one fill and outline after the other is taken for a single drawing.
    if !in_turn || last_pass != Some(0) || ranges.len() < 2 {
        ranges.clear();
        ranges.push(0..triangles.len());
    }
    Ok(Drawings { placement, triangles, ranges })
}

#[cfg(test)]
#[path = "osd_tests.rs"]
mod tests;
