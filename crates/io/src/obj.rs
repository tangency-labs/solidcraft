//! Wavefront OBJ import: polygon meshes (`v`, `f` with any of `v`, `v/vt`, `v//vn`, `v/vt/vn`,
//! negative indices counting back), one mesh body per object (`o`, else group `g`). Polygons
//! are split into fans, or for a concave one into triangles inside its outline, and the
//! diagonals a split adds inside a face are recorded so the viewport keeps them out of the drawn
//! edges. Authored corner normals and smoothing groups are retained. A body whose faces all have
//! one colour takes it from the material library the file names (`mtllib`, `usemtl`); textures and
//! texture coordinates are not consumed. The file is untrusted: counts are capped and bad lines
//! become warnings.

use cad_values::Vec3;
use solidcraft_geom::prelude::*;

#[derive(Clone, Copy)]
struct Corner {
    vertex: u32,
    normal: Option<u32>,
}

struct Face {
    corners: [Corner; 3],
    smoothing: u32,
}

/// Whether a line is a data line (a vertex, normal, texture coordinate or element) that ends in a
/// backslash, which the format reads as continuing on the next line. A name line is not one:
/// a name may end in a backslash.
fn continues(line: &str) -> bool {
    // A backslash inside a comment continues nothing: the comment ends the line.
    let line = line.split('#').next().unwrap_or("").trim_end();
    line.ends_with('\\') && matches!(line.split_whitespace().next(), Some("v" | "vn" | "vt" | "vp" | "f" | "l" | "p"))
}

/// `first`, a line for which [`continues`] is true, joined with the lines after it that its
/// backslashes continue, one space where each backslash was.
fn join_continued<'a>(first: &str, rest: &mut impl Iterator<Item = &'a str>) -> String {
    let mut joined = first.split('#').next().unwrap_or("").trim_end().trim_end_matches('\\').to_string();
    for next in rest.by_ref() {
        joined.push(' ');
        let next = next.split('#').next().unwrap_or("").trim_end();
        match next.strip_suffix('\\') {
            Some(more) => joined.push_str(more),
            None => {
                joined.push_str(next);
                break;
            }
        }
    }
    joined
}

fn index(token: &str, len: usize) -> Option<u32> {
    let value: i64 = token.parse().ok()?;
    let len = i64::try_from(len).ok()?;
    let value = if value < 0 { len.checked_add(value)? } else { value.checked_sub(1)? };
    (0..len).contains(&value).then(|| u32::try_from(value).ok()).flatten()
}

fn parse_vec3_coords(it: &mut std::str::SplitWhitespace<'_>) -> Option<[f64; 3]> {
    let mut c = [0.0f64; 3];
    let mut n = 0usize;
    for tok in it.take(3) {
        if let Ok(v) = tok.parse::<f64>()
            && let Some(slot) = c.get_mut(n)
        {
            *slot = v;
            n += 1;
        }
    }
    (n == 3).then_some(c)
}

use crate::polygon::beyond_a_fan;
use crate::threemf::MeshObject;
use crate::{IoError, Result};

/// Most vertices and triangles we read from one file.
const MAX_VERTICES: usize = 20_000_000;
const MAX_TRIANGLES: usize = 20_000_000;

/// Most material libraries read for one file.
const MAX_LIBRARIES: usize = 16;

/// The materials the faces of each object use: `None` for faces before any `usemtl`.
#[derive(Default)]
struct Materials {
    names: Vec<String>,
    index: std::collections::HashMap<String, usize>,
    current: Option<usize>,
    /// What the `mtllib` lines name, each library once, and whether they name more than we read.
    libraries: Vec<String>,
    more_libraries: bool,
    of_object: Vec<std::collections::BTreeSet<Option<usize>>>,
}

impl Materials {
    /// `usemtl name`: the faces after it have that material.
    fn select(&mut self, name: &str) {
        self.current = (!name.is_empty()).then(|| {
            *self.index.entry(name.to_string()).or_insert_with(|| {
                self.names.push(name.to_string());
                self.names.len() - 1
            })
        });
    }

    /// A face of the object at `place` has the current material.
    fn use_on(&mut self, place: usize) {
        if self.of_object.len() <= place {
            self.of_object.resize_with(place + 1, Default::default);
        }
        if let Some(used) = self.of_object.get_mut(place) {
            used.insert(self.current);
        }
    }

    /// `mtllib names`: one library or several. A name may hold spaces, so it runs to its `.mtl`.
    fn look_in(&mut self, names: &str) {
        let lower = names.to_ascii_lowercase();
        let ends = lower.match_indices(".mtl").map(|(at, ending)| at + ending.len());
        let ends = ends.filter(|&end| lower.get(end..).is_some_and(|after| after.chars().next().is_none_or(char::is_whitespace)));
        let mut start = 0;
        for end in ends.chain([names.len()]) {
            let name = names.get(start..end).unwrap_or("").trim();
            start = end;
            if name.is_empty() || self.libraries.iter().any(|l| l == name) {
                continue;
            }
            if self.libraries.len() < MAX_LIBRARIES {
                self.libraries.push(name.to_string());
            } else {
                self.more_libraries = true;
            }
        }
    }

    /// Give each of `objects` (its place among the file's objects, and the mesh) the colour all its
    /// faces have. `load` reads a library beside the file.
    fn color(self, objects: &mut [(usize, MeshObject)], load: crate::Loader<'_>, warnings: &mut Vec<String>) {
        if self.names.is_empty() || self.libraries.is_empty() {
            return;
        }
        let mut colors = std::collections::HashMap::new();
        for name in &self.libraries {
            match beside(name).and_then(&mut *load) {
                Ok(bytes) => library_colors(&bytes, &mut colors),
                Err(e) => warnings.push(format!("the material library `{name}` could not be read, so bodies keep the default colour: {e}")),
            }
        }
        if self.more_libraries {
            warnings.push(format!(
                "only the first {MAX_LIBRARIES} material libraries were read, so bodies with materials of the others keep the default colour"
            ));
        }
        let mut several = 0usize;
        for (place, object) in objects {
            let mut found = self
                .of_object
                .get(*place)
                .into_iter()
                .flatten()
                .map(|m| m.and_then(|m| self.names.get(m)).and_then(|name| colors.get(name)).copied());
            let first = found.next().flatten();
            if found.all(|color| color == first) {
                object.color = first;
            } else {
                several += 1;
            }
        }
        if several > 0 {
            warnings.push(format!("{several} body(ies) have faces of more than one colour and keep the default colour"));
        }
    }
}

/// The name after `keyword` on a line, without a comment. A `#` with a space on both sides starts
/// one; any other is part of the name, as in `Material #25`.
fn named<'a>(line: &'a str, keyword: &str) -> &'a str {
    let rest = line.trim().strip_prefix(keyword).unwrap_or("");
    rest.split(" # ").next().unwrap_or("").trim()
}

/// The library `name` as a file in the OBJ's own folder, wherever the program that wrote it kept it.
fn beside(name: &str) -> std::result::Result<&str, String> {
    let file = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if file.is_empty() || file == "." || file == ".." || file.contains(':') {
        return Err("it is not the name of a file".into());
    }
    Ok(file)
}

/// The diffuse colour (`Kd`) of each material (`newmtl`) of a library, into `colors`.
fn library_colors(bytes: &[u8], colors: &mut std::collections::HashMap<String, [f32; 3]>) {
    let text = String::from_utf8_lossy(crate::without_byte_order_mark(bytes));
    let mut material = None;
    for line in crate::text_lines(&text).map(str::trim) {
        match line.split_once(char::is_whitespace) {
            Some(("newmtl", _)) => material = Some(named(line, "newmtl").to_string()),
            Some(("Kd", values)) => {
                let kd: Vec<f32> = values.split_whitespace().map_while(|v| v.parse().ok()).filter(|v: &f32| v.is_finite()).collect();
                // One number stands for all three; `Kd spectral` and `Kd xyz` give no numbers here.
                let kd = match kd[..] {
                    [r, g, b, ..] => [r, g, b],
                    [grey] => [grey; 3],
                    _ => continue,
                };
                if let Some(name) = &material {
                    colors.insert(name.clone(), kd.map(|v| v.clamp(0.0, 1.0)));
                }
            }
            _ => {}
        }
    }
}

/// Meshes of an OBJ file and what could not be read. `load` reads the material libraries it names,
/// by their file names.
pub fn read_obj(bytes: &[u8], default_name: &str, load: crate::Loader<'_>) -> Result<(Vec<MeshObject>, Vec<String>)> {
    // A byte order mark, as Windows editors write, is no part of the first line: left on, that line
    // is not read, and when it is a vertex every face names the wrong corners.
    let text = String::from_utf8_lossy(crate::without_byte_order_mark(bytes));
    let mut verts: Vec<Vec3> = Vec::new();
    // Objects: name, polygons as vertex indices into `verts`, and the fan diagonals
    // (file-vertex pairs) their splits add inside a face.
    let mut objects: Vec<(String, Vec<Face>, Vec<[u32; 2]>)> = vec![(default_name.to_string(), Vec::new(), Vec::new())];
    let mut warnings: Vec<String> = Vec::new();
    let mut bad_lines = 0usize;
    // Elements that are not faces: polylines, points, and free-form curves and surfaces.
    let (mut polylines, mut points, mut free_form) = (0usize, 0usize, 0usize);
    let mut triangles = 0usize;
    // Face lines read, usable or not.
    let mut face_lines = 0usize;
    let mut named_by_o = false;
    let mut materials = Materials::default();
    let mut normals = Vec::<Vec3>::new();
    let mut smoothing = 0u32;
    let mut corners_buf: Vec<Corner> = Vec::new();
    let mut poly_pts: Vec<Vec3> = Vec::new();
    let mut places: Vec<[usize; 3]> = Vec::new();
    let mut side: std::collections::HashSet<(u32, u32)> = std::collections::HashSet::new();
    let mut lines = crate::text_lines(&text);
    while let Some(first) = lines.next() {
        let joined;
        let raw = if continues(first) {
            joined = join_continued(first, &mut lines);
            joined.as_str()
        } else {
            first
        };
        let line = raw.split('#').next().unwrap_or("").trim();
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                match parse_vec3_coords(&mut it) {
                    Some([x, y, z]) if x.is_finite() && y.is_finite() && z.is_finite() => verts.push(Vec3::new(x, y, z)),
                    _ => {
                        // Keep the numbering: later faces count vertices by position.
                        verts.push(Vec3::new(f64::NAN, f64::NAN, f64::NAN));
                        bad_lines += 1;
                    }
                }
                if verts.len() > MAX_VERTICES {
                    return Err(IoError::Invalid(format!("OBJ with more than {MAX_VERTICES} vertices")));
                }
            }
            Some("vn") => {
                let normal = parse_vec3_coords(&mut it).and_then(|[x, y, z]| Vec3::new(x, y, z).normalized().filter(|n| n.is_finite()));
                normals.push(normal.unwrap_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN)));
                if normal.is_none() {
                    bad_lines += 1;
                }
                if normals.len() > MAX_VERTICES {
                    return Err(IoError::Invalid(format!("OBJ with more than {MAX_VERTICES} normals")));
                }
            }
            Some("s") => {
                smoothing = match it.next() {
                    Some("off" | "0") | None => 0,
                    Some("on") => 1,
                    Some(v) => v.parse::<u32>().unwrap_or(0),
                };
            }
            Some("o") | Some("g") => {
                let is_o = line.starts_with('o');
                // The name is the rest of the line as written, with its own spacing: `A  B` and
                // `A B` are two names. A `#` in it is part of the name (`o Part #2`, as this
                // crate's writer names a body called that), not a comment. A `#` right after the
                // keyword (`o# note`) leaves no name at all. A tab or other control character
                // becomes a space, as this crate's writer writes one: a body's name holds none.
                let name = match raw.trim_start().split_once(char::is_whitespace) {
                    Some(("o" | "g", rest)) => {
                        let spaced: String = rest.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
                        spaced.trim().to_string()
                    }
                    _ => String::new(),
                };
                if name.is_empty() || (!is_o && named_by_o) {
                    continue;
                }
                named_by_o |= is_o;
                match objects.last_mut() {
                    // An empty object takes the name instead of starting another.
                    Some((n, tris, _)) if tris.is_empty() => *n = name,
                    _ => objects.push((name, Vec::new(), Vec::new())),
                }
            }
            Some("f") => {
                face_lines += 1;
                corners_buf.clear();
                let mut valid_face = true;
                for tok in it {
                    let mut fields = tok.split('/');
                    let Some(vertex) = fields.next().and_then(|v| index(v, verts.len())) else {
                        valid_face = false;
                        break;
                    };
                    fields.next(); // UVs do not replace the saved procedural material mapping.
                    let normal = fields.next().filter(|v| !v.is_empty()).and_then(|v| index(v, normals.len()));
                    corners_buf.push(Corner { vertex, normal });
                }
                if valid_face
                    && corners_buf.len() >= 3
                    && corners_buf.iter().all(|i| verts.get(i.vertex as usize).is_some_and(|v| v.is_finite()))
                {
                    let added = corners_buf.len() - 2;
                    triangles = triangles.checked_add(added).ok_or_else(|| IoError::Invalid("OBJ triangle count overflow".into()))?;
                    if triangles > MAX_TRIANGLES {
                        return Err(IoError::Invalid(format!("OBJ with more than {MAX_TRIANGLES} triangles")));
                    }
                    materials.use_on(objects.len() - 1);
                    if let Some((_, tris, diags)) = objects.last_mut() {
                        if let [c0, c1, c2] = corners_buf.as_slice() {
                            tris.push(Face { corners: [*c0, *c1, *c2], smoothing });
                        } else {
                            poly_pts.clear();
                            poly_pts.extend(corners_buf.iter().filter_map(|c| verts.get(c.vertex as usize).copied()));
                            places.clear();
                            if let Some(split) = beyond_a_fan(&poly_pts) {
                                places.extend(split);
                            } else {
                                places.extend((1..corners_buf.len() - 1).map(|k| [0, k, k + 1]));
                            }
                            for &[i, j, k] in &places {
                                if let (Some(&ci), Some(&cj), Some(&ck)) =
                                    (corners_buf.get(i), corners_buf.get(j), corners_buf.get(k))
                                {
                                    tris.push(Face { corners: [ci, cj, ck], smoothing });
                                }
                            }
                            // The split's diagonals: the sides it adds inside the polygon.
                            // A triangle face adds none. A pair that is a side of the polygon's
                            // own perimeter is the outline, not a split's side (a face listing
                            // its first corner again, as `f 1 2 3 1` does), so it is left out:
                            // marking it would hide a boundary (#26924).
                            side.clear();
                            let len = corners_buf.len();
                            for i in 0..len {
                                if let (Some(ca), Some(cb)) = (corners_buf.get(i), corners_buf.get((i + 1) % len)) {
                                    let (a, b) = (ca.vertex, cb.vertex);
                                    if a != b {
                                        side.insert((a.min(b), a.max(b)));
                                    }
                                }
                            }
                            // Two triangles share each diagonal: it is listed once.
                            for &[i, j, k] in &places {
                                if let (Some(ci), Some(cj), Some(ck)) =
                                    (corners_buf.get(i), corners_buf.get(j), corners_buf.get(k))
                                {
                                    for (a, b) in [(ci.vertex, cj.vertex), (cj.vertex, ck.vertex), (ck.vertex, ci.vertex)] {
                                        if a != b && side.insert((a.min(b), a.max(b))) {
                                            diags.push([a.min(b), a.max(b)]);
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    bad_lines += 1;
                }
                if triangles > MAX_TRIANGLES {
                    return Err(IoError::Invalid(format!("OBJ with more than {MAX_TRIANGLES} triangles")));
                }
            }
            // The name is the rest of the line as written, as an object's is.
            Some(keyword @ ("mtllib" | "usemtl")) => {
                let name = named(raw, keyword);
                if keyword == "usemtl" {
                    materials.select(name);
                } else {
                    materials.look_in(name);
                }
            }
            Some("l") => polylines += 1,
            Some("p") => points += 1,
            Some("curv" | "curv2" | "surf") => free_form += 1,
            _ => {}
        }
    }
    if bad_lines > 0 {
        warnings.push(format!("{bad_lines} vertex or face line(s) could not be read and were left out"));
    }
    // Only faces make a solid: say what else the file held that was left out.
    for (count, what) in [(polylines, "line (l)"), (points, "point (p)"), (free_form, "free-form curve or surface (curv, curv2, surf)")] {
        if count > 0 {
            warnings.push(format!("{count} {what} element(s) are not faces and were left out"));
        }
    }
    let mut out = Vec::new();
    for (place, (name, tris, diags)) in objects.into_iter().enumerate() {
        if tris.is_empty() {
            continue;
        }
        // Each object keeps only its own vertices.
        let mut map = std::collections::HashMap::new();
        let mut positions = Vec::new();
        let mut triangles = Vec::with_capacity(tris.len());
        for t in &tris {
            let mut nt = [0u32; 3];
            for (k, i) in t.corners.iter().enumerate() {
                let next = u32::try_from(positions.len()).map_err(|_| IoError::Invalid("OBJ too large".into()))?;
                nt[k] = *map.entry(i.vertex).or_insert_with(|| {
                    positions.push(verts.get(i.vertex as usize).copied().unwrap_or(Vec3::ZERO));
                    next
                });
            }
            triangles.push(nt);
        }
        // Every face corner is a triangle corner, so the diagonals' vertices are all in
        // `map`; give them the object's own indices like the triangles.
        let fan_diagonals: Vec<[u32; 2]> = diags.iter().filter_map(|&[a, b]| Some([*map.get(&a)?, *map.get(&b)?])).collect();
        let mesh = solidcraft_geom::Mesh { positions, triangles, ..Default::default() };
        let annotated = tris.iter().any(|f| f.smoothing != 0 || f.corners.iter().any(|c| c.normal.is_some()));
        let mut corner_normals = Vec::new();
        if annotated {
            let groups: Vec<u32> = tris.iter().map(|f| f.smoothing).collect();
            corner_normals = mesh.crease_corner_normals(std::f64::consts::PI, Some(&groups)).map_err(IoError::Invalid)?;
            for (f, n) in tris.iter().zip(&mut corner_normals) {
                for (corner, shading) in f.corners.iter().zip(n) {
                    if let Some(normal) = corner.normal.and_then(|k| normals.get(k as usize)).copied().filter(|n| n.is_finite()) {
                        *shading = normal;
                    }
                }
            }
        }
        let object = MeshObject { name, positions: mesh.positions, triangles: mesh.triangles, corner_normals, fan_diagonals, ..Default::default() };
        out.push((place, object));
    }
    if out.is_empty() {
        // Faces that were all left out are not a file without faces: say what was wrong with them.
        return Err(IoError::Invalid(if face_lines > 0 && bad_lines > 0 {
            format!(
                "OBJ has no usable faces: {bad_lines} vertex, normal or face line(s) could not be read (a coordinate is not a finite number, a normal does not have three numbers, or a face has fewer than three corners or names a vertex the file does not have)"
            )
        } else {
            "OBJ has no faces".into()
        }));
    }
    materials.color(&mut out, load, &mut warnings);
    Ok((out.into_iter().map(|(_, object)| object).collect(), warnings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// [`super::read_obj`] of a file on its own: it can read no material library.
    fn read_obj(bytes: &[u8], name: &str) -> Result<(Vec<MeshObject>, Vec<String>)> {
        super::read_obj(bytes, name, &mut |_| Err("no files here".into()))
    }

    /// Bodies written with their colours by this crate's own writer, and a file as other programs
    /// write one, come back in the colours of the material library beside it.
    #[test]
    fn bodies_take_the_colours_of_the_material_library() {
        let mesh = solidcraft_geom::Mesh { positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y], triangles: vec![[0, 1, 2]], ..Default::default() };
        let body = |name, color| crate::ObjBody { name, mesh: &mesh, color: Some(color) };
        let written = crate::obj_files(&[body("Red one", [1.0, 0.0, 0.0]), body("Teal", [0.0, 0.5, 0.25])], "two parts.mtl");
        let mut asked = Vec::new();
        let (objs, warnings) = super::read_obj(written.obj.as_bytes(), "x", &mut |name| {
            asked.push(name.to_string());
            Ok(written.mtl.clone().into_bytes())
        })
        .unwrap();
        assert_eq!(asked, ["two parts.mtl"]);
        assert_eq!(objs.iter().map(|o| o.color).collect::<Vec<_>>(), [Some([1.0, 0.0, 0.0]), Some([0.0, 0.5, 0.25])]);
        assert!(warnings.is_empty(), "{warnings:?}");

        // Two libraries on one line, one kept elsewhere when the file was written; grey as one
        // number; a colour past 1; two materials of one colour; and two of different colours.
        let faces = "v 0 0 0\nv 1 0 0\nv 0 1 0\n";
        let src = format!(
            "mtllib C:\\work\\a.mtl b.mtl\n{faces}o Grey\nusemtl grey\nf 1 2 3\no Same\nusemtl hot\nf 1 2 3\nusemtl hot too\nf 1 2 3\no Two\nf 1 2 3\nusemtl grey\nf 1 2 3\no Unknown\nusemtl gone\nf 1 2 3\n"
        );
        let mut library = |name: &str| match name {
            "a.mtl" => Ok("\u{feff}newmtl grey\nKd 0.5\n".as_bytes().to_vec()),
            "b.mtl" => Ok(b"newmtl hot\n\tKa 0 0 0\n\tKd 2 0.25 0\nnewmtl hot too\nKd 1 0.25 0\nnewmtl odd\nKd spectral f.rfl\n".to_vec()),
            other => Err(format!("no {other}")),
        };
        let (objs, warnings) = super::read_obj(src.as_bytes(), "x", &mut library).unwrap();
        assert_eq!(objs.iter().map(|o| o.color).collect::<Vec<_>>(), [Some([0.5; 3]), Some([1.0, 0.25, 0.0]), None, None]);
        assert_eq!(warnings, ["1 body(ies) have faces of more than one colour and keep the default colour"]);
    }

    /// The ways an OBJ names its libraries and materials: a library that is missing does not hide the
    /// next one, a comment is no part of a name, and a `#` in a name is.
    #[test]
    fn material_and_library_names_are_read_as_programs_write_them() {
        let colors = |libraries: &str, materials: &[&str]| {
            let used: String = materials.iter().map(|m| format!("usemtl {m}\nf 1 2 3\n")).collect();
            let src = format!("{libraries}\nv 0 0 0\nv 1 0 0\nv 0 1 0\n{used}");
            let mut asked = Vec::new();
            let (objs, warnings) = super::read_obj(src.as_bytes(), "x", &mut |name| {
                asked.push(name.to_string());
                match name {
                    "a.mtl" => {
                        Ok(b"newmtl red # as on the drawing\nKd 1 0 0\nnewmtl Material #25\nKd 0 1 0\nnewmtl Material #26\nKd 0 0 1\n".to_vec())
                    }
                    "b one.MTL" => Ok(b"newmtl blue\nKd 0 0 1\n".to_vec()),
                    _ => Err("no such file".into()),
                }
            })
            .unwrap();
            (objs[0].color, asked, warnings.len())
        };
        let (red, green, blue) = (Some([1.0, 0.0, 0.0]), Some([0.0, 1.0, 0.0]), Some([0.0, 0.0, 1.0]));
        assert_eq!(colors("mtllib a.mtl # colours", &["red # note"]), (red, vec!["a.mtl".into()], 0));
        assert_eq!(colors("mtllib a.mtl", &["Material #25"]).0, green);
        assert_eq!(colors("mtllib a.mtl", &["Material #26"]).0, blue);
        assert_eq!(colors("mtllib gone.mtl a.mtl", &["red"]), (red, vec!["gone.mtl".into(), "a.mtl".into()], 1));
        assert_eq!(colors("mtllib a.mtl sub/b one.MTL", &["blue"]), (blue, vec!["a.mtl".into(), "b one.MTL".into()], 0));
        assert_eq!(colors("mtllib a.mtl sub/b one.MTL", &["red"]).0, red);
        // Every name on a line counts to the most that are read, and the rest are not passed over in silence.
        let many: String = (0..20).map(|k| format!(" {k}.mtl")).collect();
        let (color, asked, warnings) = colors(&format!("mtllib{many}"), &["red"]);
        assert_eq!((color, asked.len(), warnings), (None, MAX_LIBRARIES, MAX_LIBRARIES + 1));
        // One colour among many materials is still another colour.
        let used: Vec<String> = (0..100).map(|k| format!("gone {k}")).chain(["red".into()]).collect();
        let used: Vec<&str> = used.iter().map(String::as_str).collect();
        assert_eq!(colors("mtllib a.mtl", &used), (None, vec!["a.mtl".into()], 1));
    }

    /// A library that is not there is named in a warning and the bodies still come in; one no face
    /// uses is not read; and a name never leaves the file's folder.
    #[test]
    fn a_missing_material_library_is_a_warning() {
        let src = "mtllib gone.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl red\nf 1 2 3\n";
        let (objs, warnings) = read_obj(src.as_bytes(), "x").unwrap();
        assert_eq!((objs.len(), objs[0].color), (1, None));
        assert_eq!(warnings, ["the material library `gone.mtl` could not be read, so bodies keep the default colour: no files here"]);
        let (_, warnings) = read_obj(src.replace("usemtl red\n", "").as_bytes(), "x").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        for (name, file) in [("../../a.mtl", Some("a.mtl")), ("/etc/a.mtl", Some("a.mtl")), ("..", None), ("C:a.mtl", None), ("a/", None)] {
            assert_eq!(beside(name).ok(), file, "{name}");
        }
    }

    #[test]
    fn lines_points_and_free_form_elements_are_counted_as_left_out() {
        let src = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\nl 1 2\nl 2 3\np 1\ncurv 0 1 1 2 3\nsurf 0 1 0 1 1 2 3\n";
        let (objs, warnings) = read_obj(src.as_bytes(), "x").unwrap();
        assert_eq!(objs.len(), 1);
        assert_eq!(
            warnings,
            [
                "2 line (l) element(s) are not faces and were left out",
                "1 point (p) element(s) are not faces and were left out",
                "2 free-form curve or surface (curv, curv2, surf) element(s) are not faces and were left out"
            ]
        );
    }

    #[test]
    fn authored_corner_normals_and_smoothing_groups_survive_import() {
        let vertices = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 -0.8660254037844386 0.5\n";
        let authored = format!("{vertices}vn 0 0 1\nvn 0 0.5 0.8660254037844386\nf 1//-2 2//-2 3//-2\nf 2//-1 1//-1 4//-1\n");
        let (objects, warnings) = read_obj(authored.as_bytes(), "corners").unwrap();
        assert!(warnings.is_empty());
        assert_eq!(objects[0].positions.len(), 4);
        assert_eq!(objects[0].corner_normals.len(), 2);
        assert_eq!(objects[0].corner_normals[0], [Vec3::Z; 3]);
        assert!((objects[0].corner_normals[1][0] - Vec3::new(0., 0.5, 0.8660254037844386)).len() < 1e-12);
        let grouped = format!("{vertices}s 5\nf 1 2 3\nf 2 1 4\n");
        let (objects, _) = read_obj(grouped.as_bytes(), "smooth").unwrap();
        assert_eq!(objects[0].corner_normals[0][0], objects[0].corner_normals[1][1]);
        assert!(objects[0].corner_normals[0][0].y > 0.2);
        let separated = format!("{vertices}s 5\nf 1 2 3\ns off\nf 2 1 4\n");
        let (objects, _) = read_obj(separated.as_bytes(), "crease").unwrap();
        assert_eq!(objects[0].corner_normals[0][0], Vec3::Z);
        let old = format!("{vertices}f 1 2 3\nf 2 1 4\n");
        assert!(read_obj(old.as_bytes(), "flat").unwrap().0[0].corner_normals.is_empty());
    }

    #[test]
    fn smoothing_groups_ignore_repeated_index_faces_without_losing_normals() {
        let src = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 -0.8660254037844386 0.5\ns 1\nf 1 2 3\nf 1 1 2\nf 2 1 4\n";
        let (objects, warnings) = read_obj(src.as_bytes(), "fold").unwrap();
        assert!(warnings.is_empty());
        assert_eq!(objects.len(), 1);
        let object = &objects[0];
        assert_eq!(object.triangles.len(), 3);
        assert_eq!(object.corner_normals.len(), 3);
        let theta = 15f64.to_radians();
        let shared = Vec3::new(0., theta.det_sin(), theta.det_cos());
        assert!((object.corner_normals[0][0] - shared).len() < 1e-12);
        assert_eq!(object.corner_normals[0][0], object.corner_normals[2][1]);
        assert!(object.corner_normals[1].iter().all(|n| n.is_finite() && (n.len() - 1.).abs() < 1e-12));
        let body = solidcraft_kernel::mesh_body_with_normals(&object.positions, &object.triangles, &object.corner_normals).unwrap();
        assert_eq!(body.triangle_mesh().unwrap().1, &[[0, 1, 2], [1, 0, 3]]);
        assert_eq!(body.triangle_corner_normals().unwrap(), &[object.corner_normals[0], object.corner_normals[2]]);
    }

    #[test]
    fn objects_quads_and_negative_indices() {
        let src = "# cube\no Cube\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\n\
                   f 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 2/1 3/2 7/3 6/4\nf 3//1 4//1 8//1 7//1\nf -4 -8 -5 -1\n\
                   o Tri\nv 5 5 5\nv 6 5 5\nv 5 6 5\nf -3 -2 -1\n";
        let (objs, warnings) = read_obj(src.as_bytes(), "x").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(objs.len(), 2);
        assert_eq!(objs[0].name, "Cube");
        assert_eq!(objs[0].triangles.len(), 12);
        assert_eq!(objs[0].positions.len(), 8);
        assert_eq!(objs[1].name, "Tri");
        assert_eq!(objs[1].triangles.len(), 1);
    }

    /// A body's name may hold a `#` ("Plate #2"), and the writer writes it as it is. Read back,
    /// each body keeps its name and its own triangles: a `#` in a name line is not a comment.
    #[test]
    fn a_name_with_a_hash_in_it_reads_back_as_written() {
        let tetrahedron = solidcraft_geom::Mesh {
            positions: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)],
            triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]],
            ..Default::default()
        };
        let names = ["Plate #1", "#2", "Plate", "a#b # c"];
        let written = crate::obj(&names.map(|name| (name.to_string(), tetrahedron.clone())));
        let (objs, warnings) = read_obj(written.as_bytes(), "x").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(objs.iter().map(|o| (o.name.as_str(), o.triangles.len(), o.positions.len())).collect::<Vec<_>>(), names.map(|name| (name, 4, 4)));
        // A comment is still a comment: on its own line, and after the numbers of another line.
        let src = "# o Not a name\no Tri\nv 0 0 0 # origin\nv 1 0 0\nv 0 1 0\nf 1 2 3 # the face\n";
        let (objs, warnings) = read_obj(src.as_bytes(), "x").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(objs.iter().map(|o| (o.name.as_str(), o.triangles.len())).collect::<Vec<_>>(), [("Tri", 1)]);
        // A comment right after the keyword names nothing, so the groups after it are still read.
        let src = "o# a note\nv 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\ng First\nf 1 2 3\ng Second\nf 1 2 4\n";
        let (objs, _) = read_obj(src.as_bytes(), "x").unwrap();
        assert_eq!(objs.iter().map(|o| (o.name.as_str(), o.triangles.len())).collect::<Vec<_>>(), [("First", 1), ("Second", 1)]);
    }

    /// Names that differ only in their spacing are different names, and each reads back as
    /// written. Spacing round the name is not part of it.
    #[test]
    fn a_name_keeps_the_spacing_inside_it() {
        let tetrahedron = solidcraft_geom::Mesh {
            positions: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)],
            triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]],
            ..Default::default()
        };
        let names = ["Base  plate", "Base plate", "Left   side"];
        let written = crate::obj(&names.map(|name| (name.to_string(), tetrahedron.clone())));
        let (objs, warnings) = read_obj(written.as_bytes(), "x").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(objs.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), names);
        // A tab or other control character in a name is one space, one at its edge none.
        let src = " \to \t Spaced \t out\u{1}of\tdoors \u{1}\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        let (objs, _) = read_obj(src.as_bytes(), "x").unwrap();
        assert_eq!(objs.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Spaced   out of doors"]);
    }

    #[test]
    fn polygons_record_the_diagonals_their_fan_split_added() {
        // Two quads: each fan adds one diagonal, from the face's first corner to the corner
        // the first triangle does not use, as the object's own vertex indices (#26924).
        let src = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\nf 1 2 3 4\nf 5 6 7 8\n";
        let (objs, warnings) = read_obj(src.as_bytes(), "quads").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(objs[0].fan_diagonals, [[0, 2], [4, 6]]);
        // A pentagon's fan adds two diagonals; a triangle's face adds none.
        let pent = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0.5 0.5 1\nf 1 2 3 4 5\n";
        let (objs, _) = read_obj(pent.as_bytes(), "pent").unwrap();
        assert_eq!(objs[0].fan_diagonals, [[0, 2], [0, 3]]);
        let tri = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        let (objs, _) = read_obj(tri.as_bytes(), "tri").unwrap();
        assert!(objs[0].fan_diagonals.is_empty());
        // A face repeating a corner marks no side for the pair that collapsed onto it, and
        // none that is a side of the polygon's own perimeter: `f 1 2 3 1`'s split side is
        // the closing boundary edge 2-0, and `f 1 2 1 3 4`'s fan side 0-2 is its perimeter
        // 0-2, not a diagonal inside the face. Marking either would hide an outline.
        let rep = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 2 3 1\nf 1 1 1 1\nf 1 2 1 3 4\n";
        let (objs, _) = read_obj(rep.as_bytes(), "rep").unwrap();
        assert!(objs[0].fan_diagonals.is_empty());
        // The diagonals name the same vertices as the triangles they came from.
        let (objs, _) = read_obj(src.as_bytes(), "quads").unwrap();
        let object = &objs[0];
        for &[a, b] in &object.fan_diagonals {
            assert!(object.triangles.iter().any(|t| t.contains(&a) && t.contains(&b)), "diagonal {a}-{b} lies on a triangle side");
        }
    }

    /// An L-shaped plate whose top and bottom are one six-sided face each, as a modeller writes
    /// them, starting at any corner: 3 x 1 of volume in a closed body, not a notch filled in.
    #[test]
    fn a_concave_face_keeps_its_notch() {
        let ell = [(0, 0), (2, 0), (2, 1), (1, 1), (1, 2), (0, 2)];
        for start in 0..6 {
            let mut src = String::new();
            for z in [0, 1] {
                for (x, y) in ell {
                    src += &format!("v {x} {y} {z}\n");
                }
            }
            let round = |k: usize| (start + k) % 6;
            let face =
                |corners: &mut dyn Iterator<Item = usize>| format!("f {}\n", corners.map(|c| (c + 1).to_string()).collect::<Vec<_>>().join(" "));
            src += &face(&mut (0..6).rev().map(round));
            src += &face(&mut (0..6).map(|k| round(k) + 6));
            for k in 0..6 {
                let next = (k + 1) % 6;
                src += &face(&mut [k, next, next + 6, k + 6].into_iter());
            }
            let (objs, warnings) = read_obj(src.as_bytes(), "plate").unwrap();
            assert!(warnings.is_empty(), "{warnings:?}");
            let plate = &objs[0];
            assert_eq!(plate.triangles.len(), 2 * 4 + 6 * 2);
            let area: f64 = plate
                .triangles
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|i| plate.positions[i as usize]);
                    0.5 * (b - a).cross(c - a).len()
                })
                .sum();
            assert!((area - (2.0 * 3.0 + 8.0)).abs() < 1e-12, "corner {start}: area {area}");
            // Three diagonals inside each L, one in each side.
            assert_eq!(plate.fan_diagonals.len(), 2 * 3 + 6);
            let volume: f64 = plate
                .triangles
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|i| plate.positions[i as usize]);
                    a.dot(b.cross(c)) / 6.0
                })
                .sum();
            assert!((volume - 3.0).abs() < 1e-12, "corner {start}: volume {volume}");
        }
    }

    /// A file whose faces are all unreadable is not a file with no faces: the error says how many
    /// lines could not be read and why they can fail. A file with no face lines keeps its message.
    #[test]
    fn a_file_whose_faces_are_all_unreadable_says_so() {
        for src in [
            "v nan 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 4\n",
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 0 1 2\n",
            "v 0 0 0\nv 1 0 0\nf 1 2\n",
        ] {
            let error = read_obj(src.as_bytes(), "x").unwrap_err().to_string();
            assert!(error.starts_with("OBJ has no usable faces: ") && error.contains("could not be read"), "{src:?}: {error}");
        }
        let error = read_obj(b"v nan 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n", "x").unwrap_err().to_string();
        assert!(error.contains(": 2 vertex, normal or face line(s)"), "{error}");
        // A normal with too few numbers is counted too, and named in the reasons.
        let error = read_obj(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nvn 0 0\nf 1 2 4\n", "x").unwrap_err().to_string();
        assert!(error.contains(": 2 vertex, normal or face line(s)") && error.contains("a normal does not have three numbers"), "{error}");
        for src in ["", "v 0 0 0\nv 1 0 0\n", "v 0 0 0\nl 1 1\n", "v nan 0 0\n"] {
            assert_eq!(read_obj(src.as_bytes(), "x").unwrap_err().to_string(), "OBJ has no faces", "{src:?}");
        }
    }

    /// A data line that ends in a backslash goes on in the next line, as the format says, so a long
    /// face may be written over several lines. A name that ends in a backslash is only a name.
    #[test]
    fn a_data_line_ending_in_a_backslash_goes_on_in_the_next() {
        let (objs, warnings) = read_obj(b"v 0 0 0\nv 1 0 \\\n0\nv 0 1 0\nv 1 1 0\nf 1 2 \\\n  3 \\\n4\n", "x").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(objs.len(), 1);
        assert_eq!(objs[0].positions.len(), 4);
        assert_eq!(objs[0].triangles.len(), 2, "the quad over three lines is two triangles");
        assert_eq!(objs[0].positions[1], Vec3::new(1.0, 0.0, 0.0), "a vertex over two lines keeps its z");
        let (objs, warnings) = read_obj(b"o C:\\parts\\\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n", "x").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!((objs[0].name.as_str(), objs[0].triangles.len()), ("C:\\parts\\", 1));
        // A continued last line is the whole file, with nothing after it to join.
        let (objs, _) = read_obj(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3 \\", "x").unwrap();
        assert_eq!(objs[0].triangles.len(), 1);
        // A backslash inside a comment ends nothing: the next line is still its own record.
        let (objs, warnings) = read_obj(b"v 0 0 0\nv 1 0 0\nv 0 1 0 # note \\\nf 1 2 3\n", "x").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(objs[0].triangles.len(), 1, "a comment's backslash does not swallow the face");
        // A comment after a real continuation is dropped, and the next line still joins.
        let (objs, _) = read_obj(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 \\\n3 # done\n", "x").unwrap();
        assert_eq!(objs[0].triangles.len(), 1);
    }

    /// A byte order mark in front of the first line is no part of it. Left on a first vertex, the
    /// vertex is lost and each face takes the corners one further on.
    #[test]
    fn a_byte_order_mark_does_not_lose_the_first_line() {
        let src = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 9 9 9\nf 1 2 3\n";
        let (objs, warnings) = read_obj(format!("\u{feff}{src}").as_bytes(), "x").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(objs[0].positions, [Vec3::ZERO, Vec3::X, Vec3::Y]);
        assert_eq!(objs[0].triangles, [[0, 1, 2]]);
        let (objs, _) = read_obj("\u{feff}o Plate\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n".as_bytes(), "x").unwrap();
        assert_eq!(objs[0].name, "Plate");
    }

    #[test]
    fn hostile_obj_never_panics() {
        for src in [
            "",
            "f 1 2 3",
            "v 1 2\nf 1 1 1",
            "v nan 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3",
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 99999999999999999999",
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf -1 -2 -9",
            "o\ng\nf",
            "\u{0}\u{ff}v 1 1 1",
        ] {
            let r = std::panic::catch_unwind(|| read_obj(src.as_bytes(), "x").map(|(o, _)| o.len()));
            assert!(r.is_ok(), "{src:?}");
        }
        assert!(read_obj(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\nf 1 2 x", "x").unwrap().1.len() == 1);
    }

    #[test]
    fn carriage_return_line_ends_read_like_line_feeds() {
        let lf = "o Tri # note\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 \\\n2 3\n";
        for text in [lf.to_string(), lf.replace('\n', "\r\n"), lf.replace('\n', "\r")] {
            let (objects, warnings) = read_obj(text.as_bytes(), "x").unwrap_or_else(|e| panic!("{text:?}: {e}"));
            assert!(warnings.is_empty(), "{text:?}: {warnings:?}");
            assert_eq!(objects.len(), 1, "{text:?}");
            assert_eq!((objects[0].positions.len(), objects[0].triangles.len()), (3, 1), "{text:?}");
        }
    }

    /// A material library with classic Mac line ends colours the bodies as one with line feeds does.
    #[test]
    fn a_material_library_with_carriage_return_line_ends_is_read() {
        let obj = "mtllib a.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl red\nf 1 2 3\n";
        let mtl = "newmtl grey\nKd 0.5 0.5 0.5\nnewmtl red\nKd 1 0 0\n";
        for end in ["\n", "\r\n", "\r"] {
            let (objects, warnings) = super::read_obj(obj.as_bytes(), "x", &mut |_| Ok(mtl.replace('\n', end).into_bytes())).unwrap();
            assert_eq!(objects.first().and_then(|o| o.color), Some([1.0, 0.0, 0.0]), "{end:?}");
            assert!(warnings.is_empty(), "{end:?}: {warnings:?}");
        }
    }
}
