//! A PLY file read with everything a point cloud can hold: the vertices with all their
//! properties, and the `edge` and `face` elements as segments and triangles (a face as a fan)
//! with theirs. Positions are `x`, `y`, `z` and colours `red`, `green`, `blue`; every other
//! scalar property becomes a column named as in the file, whole-numbered when its type is an
//! integer. A comment `property: 0 name, 1 name` names the values of a whole-numbered property.
//! A file whose vertices all stay keeps its edges and faces. One that is thinned leaves them
//! out, since thinning would cut them.

use solidcraft_doc::point_cloud::{Column, Complex, Floats, Indices, MAX_CELLS, MAX_COLUMNS, Names, On};

use crate::ply::{Element, Kind, Rows, Scalar, header};
use crate::point_cloud::{Pick, Thin};
use crate::{IoError, Result};

fn invalid(m: impl std::fmt::Display) -> IoError {
    IoError::Invalid(format!("PLY: {m}"))
}

/// What a PLY file holds, positions in the file's units.
pub(crate) struct PlyCloud {
    pub positions: Vec<[f64; 3]>,
    pub colors: Option<Vec<[u8; 3]>>,
    pub complex: Complex,
    /// Vertices in the file.
    pub vertices: u64,
    /// Faces whose indices could not be read.
    pub bad_faces: usize,
    /// Edges and faces in the file, left out because its vertices were thinned.
    pub cells_left_out: u64,
    /// Points left out before thinning because they have no position (PCD, E57).
    pub skipped: u64,
}

fn integer(s: Scalar) -> bool {
    !matches!(s, Scalar::F32 | Scalar::F64)
}

fn named(e: &Element, names: &[&str]) -> Option<usize> {
    names.iter().find_map(|n| e.properties.iter().position(|p| p.name.eq_ignore_ascii_case(n) && matches!(p.kind, Kind::Scalar(_))))
}

/// The columns an element's scalar properties fill, leaving out those at `taken`.
fn columns_of(e: &Element, on: On, taken: &[usize]) -> Vec<(usize, Column)> {
    e.properties
        .iter()
        .enumerate()
        .filter(|(i, _)| !taken.contains(i))
        .filter_map(|(i, p)| match p.kind {
            Kind::Scalar(s) => Some((i, Column { name: p.name.clone(), on, integer: integer(s), values: Floats::default() })),
            Kind::List(..) => None,
        })
        .collect()
}

fn too_many() -> IoError {
    invalid(format!("more than {MAX_COLUMNS} properties"))
}

fn too_many_cells() -> IoError {
    invalid(format!("more than {MAX_CELLS} edges or triangles"))
}

/// Give back the memory of the edges and faces read so far. Their columns stay, without values.
fn drop_cells(segments: &mut Vec<u32>, triangles: &mut Vec<u32>, columns: &mut [(On, Vec<f32>, Column)]) {
    *segments = Vec::new();
    *triangles = Vec::new();
    for (_, values, _) in columns.iter_mut().filter(|(on, ..)| *on != On::Point) {
        *values = Vec::new();
    }
}

/// An index into `n` vertices, or `None` for anything else.
fn index(v: f64, n: usize) -> Option<u32> {
    (v >= 0.0 && v < n as f64 && v.fract() == 0.0).then(|| u32::try_from(v as u64).ok()).flatten()
}

/// Read a PLY file: every vertex with the edges and faces when they fit, else the vertices alone,
/// thinned as `thin` says.
pub(crate) fn read_ply_cloud(bytes: &[u8], thin: impl Into<Thin>) -> Result<PlyCloud> {
    let thin = thin.into();
    let h = header(bytes)?;
    let vertex = h.elements.iter().find(|e| e.name == "vertex").ok_or_else(|| invalid("no `vertex` element"))?;
    let mut picker = thin.picker(vertex.count)?;
    // False once a vertex is thinned out. A spacing finds that out only as it reads them.
    let mut whole = thin.stride(vertex.count) == 1;
    let is_cell = |e: &Element| e.name == "edge" || e.name == "face";
    let has_cells = h.elements.iter().any(|e| is_cell(e) && e.count > 0);
    let body = bytes.len().saturating_sub(h.body) as u64;
    let mut rows = Rows::new(&h, bytes);
    let mut out = PlyCloud {
        positions: Vec::new(),
        colors: None,
        complex: Complex::default(),
        vertices: vertex.count,
        bad_faces: 0,
        cells_left_out: 0,
        skipped: 0,
    };
    let mut columns: Vec<(On, Vec<f32>, Column)> = Vec::new();
    let (mut segments, mut triangles) = (Vec::new(), Vec::new());
    let mut row = vec![0.0f64; e_max(&h.elements)];
    let mut list: Vec<f64> = Vec::new();
    // Why the edges and faces don't fit, before the vertices say whether they stay. Nothing more
    // of them is stored from then on.
    let mut over: Option<IoError> = None;
    for e in &h.elements {
        if e.count > body {
            return Err(invalid(format!("the file is too short for its {} {}", e.count, e.name)));
        }
        let (on, taken, xyz, rgb, ends, face) = match e.name.as_str() {
            "vertex" => {
                let xyz = [named(e, &["x"]), named(e, &["y"]), named(e, &["z"])];
                let [Some(x), Some(y), Some(z)] = xyz else { return Err(invalid("the vertices have no `x`, `y` and `z`")) };
                let rgb =
                    [named(e, &["red", "r", "diffuse_red"]), named(e, &["green", "g", "diffuse_green"]), named(e, &["blue", "b", "diffuse_blue"])];
                let rgb = match rgb {
                    [Some(r), Some(g), Some(b)] => Some([r, g, b]),
                    _ => None,
                };
                let mut taken = vec![x, y, z];
                taken.extend(rgb.into_iter().flatten());
                (Some(On::Point), taken, Some([x, y, z]), rgb, None, None)
            }
            "edge" if whole => {
                let (Some(a), Some(b)) = (named(e, &["vertex1"]), named(e, &["vertex2"])) else {
                    return Err(invalid("the edges have no `vertex1` and `vertex2`"));
                };
                (Some(On::Segment), vec![a, b], None, None, Some([a, b]), None)
            }
            "face" if whole => {
                let face = e
                    .properties
                    .iter()
                    .position(|p| matches!(p.name.as_str(), "vertex_indices" | "vertex_index") && matches!(p.kind, Kind::List(..)));
                (face.map(|_| On::Triangle), Vec::new(), None, None, None, face)
            }
            _ => (None, Vec::new(), None, None, None, None),
        };
        let mine: Vec<(usize, Column)> = on.map(|on| columns_of(e, on, &taken)).unwrap_or_default();
        let first = columns.len();
        let slots: Vec<usize> = mine.iter().map(|(i, _)| *i).collect();
        columns.extend(mine.into_iter().map(|(_, c)| (c.on, Vec::new(), c)));
        if columns.len() > MAX_COLUMNS {
            // With a spacing, those of the edges and faces count only if they stay.
            if thin.spacing.is_none() || columns.iter().filter(|(on, ..)| *on == On::Point).count() > MAX_COLUMNS {
                return Err(too_many());
            }
            over.get_or_insert_with(too_many);
            drop_cells(&mut segments, &mut triangles, &mut columns);
        }
        if rgb.is_some() {
            out.colors = Some(Vec::new());
        }
        for _ in 0..e.count {
            list.clear();
            for (i, p) in e.properties.iter().enumerate() {
                match p.kind {
                    Kind::Scalar(t) => {
                        let v = rows.value(t)?;
                        if let Some(s) = row.get_mut(i) {
                            *s = v;
                        }
                    }
                    Kind::List(c, t) => {
                        let n = rows.count(c)?;
                        for _ in 0..n {
                            let v = rows.value(t)?;
                            if face == Some(i) {
                                list.push(v);
                            }
                        }
                    }
                }
            }
            if over.is_some() && xyz.is_none() {
                continue;
            }
            let v = |i: usize| row.get(i).copied().unwrap_or(0.0);
            // How many elements this row stands for: a vertex kept, a segment, a fan's triangles.
            let copies = if let Some([x, y, z]) = xyz {
                match picker.take([v(x), v(y), v(z)])? {
                    Pick::Keep => {}
                    Pick::Drop => {
                        whole = false;
                        continue;
                    }
                    // Its place among the vertices is kept for the edges and faces to name.
                    Pick::Unread if has_cells => {}
                    Pick::Unread => {
                        out.skipped += 1;
                        continue;
                    }
                }
                out.positions.push([v(x), v(y), v(z)]);
                if let (Some(c), Some(ks)) = (out.colors.as_mut(), rgb) {
                    let t = |i: usize| match e.properties.get(i).map(|p| p.kind) {
                        Some(Kind::Scalar(s)) => s.channel(v(i)),
                        _ => 0,
                    };
                    c.push(ks.map(t));
                }
                1
            } else if let Some([a, b]) = ends {
                let n = vertex.count as usize;
                let (Some(a), Some(b)) = (index(v(a), n), index(v(b), n)) else { return Err(invalid("an edge names a missing vertex")) };
                segments.extend([a, b]);
                1
            } else if face.is_some() {
                let n = vertex.count as usize;
                match list.iter().map(|x| index(*x, n)).collect::<Option<Vec<u32>>>() {
                    Some(p) if p.len() >= 3 => {
                        for k in 1..p.len() - 1 {
                            triangles.extend([p[0], p[k], p[k + 1]]);
                        }
                        p.len() - 2
                    }
                    _ => {
                        out.bad_faces += 1;
                        0
                    }
                }
            } else {
                0
            };
            for (k, slot) in slots.iter().enumerate() {
                if let Some((_, values, _)) = columns.get_mut(first + k) {
                    values.extend(std::iter::repeat_n(v(*slot) as f32, copies));
                }
            }
            if segments.len() / 2 > MAX_CELLS || triangles.len() / 3 > MAX_CELLS {
                if thin.spacing.is_none() {
                    return Err(too_many_cells());
                }
                over = Some(too_many_cells());
                drop_cells(&mut segments, &mut triangles, &mut columns);
            }
        }
    }
    if whole {
        if let Some(why) = over {
            return Err(why);
        }
    } else {
        // Also those read before the vertices.
        out.cells_left_out = h.elements.iter().filter(|e| is_cell(e)).fold(0, |n, e| n.saturating_add(e.count));
        out.bad_faces = 0;
        segments.clear();
        triangles.clear();
        columns.retain(|(on, ..)| *on == On::Point);
    }
    let columns: Vec<Column> = columns.into_iter().map(|(_, values, c)| Column { values: Floats(values.into()), ..c }).collect();
    // Names only for whole-numbered properties the file has, the first comment for each.
    let mut names: Vec<Names> = Vec::new();
    for n in h.comments.iter().filter_map(|c| Names::parse(c)) {
        let label = columns.iter().any(|c| c.name == n.property) && columns.iter().filter(|c| c.name == n.property).all(|c| c.integer);
        if label && !names.iter().any(|m| m.property == n.property) && names.len() < MAX_COLUMNS {
            names.push(n);
        }
    }
    out.complex = Complex { segments: Indices(segments.into()), triangles: Indices(triangles.into()), columns, names };
    Ok(out)
}

/// The most properties of any element: the row buffer's length.
fn e_max(elements: &[Element]) -> usize {
    elements.iter().map(|e| e.properties.len()).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_faces_and_every_property_are_kept() {
        let text = "ply\nformat ascii 1.0\ncomment role: 7 wall, -1 none\ncomment t: seconds since the start\ncomment width: 0 thin\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\nproperty double t\n\
            element edge 2\nproperty int vertex1\nproperty int vertex2\nproperty int role\nproperty double width\n\
            element face 1\nproperty list uchar int vertex_indices\nproperty int layer\nend_header\n\
            0 0 0 0.5\n1 0 0 1.5\n1 1 0 2.5\n0 1 0 3.5\n0 1 7 0.42\n1 2 -1 0\n4 0 1 2 3 9\n";
        let r = read_ply_cloud(text.as_bytes(), 10).unwrap();
        assert_eq!(r.positions.len(), 4);
        assert_eq!(&*r.complex.segments.0, &[0, 1, 1, 2]);
        assert_eq!(&*r.complex.triangles.0, &[0, 1, 2, 0, 2, 3], "a quad is a fan of two");
        let col = |n: &str, on| r.complex.column(n, on).unwrap();
        assert_eq!(&*col("t", On::Point).values.0, &[0.5, 1.5, 2.5, 3.5]);
        assert!(col("role", On::Segment).integer && !col("width", On::Segment).integer);
        assert_eq!(&*col("role", On::Segment).values.0, &[7.0, -1.0]);
        assert_eq!(&*col("layer", On::Triangle).values.0, &[9.0, 9.0], "each triangle of the fan has the face's");
        r.complex.check(4).unwrap();
        // Names for the whole-numbered `role` only: `t` is no list and `width` is not whole.
        assert_eq!(r.complex.names.len(), 1);
        assert_eq!(r.complex.names("role").and_then(|n| n.name(-1)), Some("none"));
        // Too many vertices: thinned, with the edges and faces that thinning would cut left out.
        let thin = read_ply_cloud(text.as_bytes(), 3).unwrap();
        assert_eq!((thin.positions.len(), thin.cells_left_out), (2, 3));
        assert!(thin.complex.segments.0.is_empty() && thin.complex.triangles.0.is_empty());
        assert_eq!(&*thin.complex.column("t", On::Point).unwrap().values.0, &[0.5, 2.5]);
        assert!(thin.complex.column("role", On::Segment).is_none());
        thin.complex.check(2).unwrap();
        let bad = text.replace("1 2 -1 0", "1 9 -1 0");
        assert!(read_ply_cloud(bad.as_bytes(), 10).is_err(), "an edge to a missing vertex");
    }

    /// The properties of edges that thinning leaves out do not count towards the most a cloud
    /// has, also when the file has its edges before its points.
    #[test]
    fn a_spacing_counts_the_properties_that_stay() {
        let numbered = |n: usize, k: &str| (0..n).map(|i| format!("property float {k}{i}\n")).collect::<String>();
        let zeros = |n: usize| " 0".repeat(n);
        // Three points along x, the second at `x`, and an edge between the outer two before them.
        let read = |x: f64| {
            let head = format!(
                "ply\nformat ascii 1.0\nelement edge 1\nproperty int vertex1\nproperty int vertex2\n{}element vertex 3\n\
                 property float x\nproperty float y\nproperty float z\n{}end_header\n0 2{}\n",
                numbered(32, "e"),
                numbered(33, "p"),
                zeros(32)
            );
            let points: String = [0.0, x, 1.0].iter().map(|x| format!("{x} 0 0{}\n", zeros(33))).collect();
            let options = crate::formats::ReadOptions { mm_per_unit: 1.0, max_points: 10, spacing: Some(0.5), ..Default::default() };
            read_ply_cloud((head + &points).as_bytes(), &options)
        };
        let thin = read(0.0).unwrap();
        assert_eq!((thin.positions.len(), thin.cells_left_out, thin.complex.columns.len()), (2, 1, 33));
        assert!(read(0.5).is_err(), "every point stays, and the edge with them: 65 properties");
    }

    /// Faces with more properties than a cloud has, before the points: left out with a point that
    /// is thinned out, refused for their properties when every point stays.
    #[test]
    fn faces_with_too_many_properties_count_only_if_they_stay() {
        let read = |x: f64, spacing: Option<f64>| {
            let properties: String = (0..=MAX_COLUMNS).map(|i| format!("property uchar f{i}\n")).collect();
            let text = format!(
                "ply\nformat ascii 1.0\nelement face 2\nproperty list uchar int vertex_indices\n{properties}element vertex 3\n\
                 property float x\nproperty float y\nproperty float z\nproperty float t\nend_header\n{}0 0 0 5\n{x} 0 0 6\n1 0 0 7\n",
                format!("3 0 1 2{}\n", " 1".repeat(MAX_COLUMNS + 1)).repeat(2)
            );
            let options = crate::formats::ReadOptions { mm_per_unit: 1.0, max_points: 10, spacing, ..Default::default() };
            read_ply_cloud(text.as_bytes(), &options)
        };
        let thin = read(0.1, Some(0.5)).unwrap();
        assert_eq!((thin.positions.len(), thin.cells_left_out, thin.complex.columns.len()), (2, 2, 1));
        assert_eq!(&*thin.complex.column("t", On::Point).unwrap().values.0, &[5.0, 7.0]);
        thin.complex.check(2).unwrap();
        for spacing in [Some(0.5), None] {
            let refused = read(0.5, spacing).err().map(|e| e.to_string());
            assert_eq!(refused, Some(too_many().to_string()), "spacing {spacing:?}");
        }
    }
}
