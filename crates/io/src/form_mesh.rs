//! Mesh files as editable Form cages: the faces of an OBJ, STL or 3MF file become the control
//! cage of a Form, the way a Blender mesh object does ([`crate::blend`]). The files are read by
//! the same readers as a mesh import, and each face keeps the corners the reader read: an OBJ
//! face of any number of corners stays that face, and an STL or 3MF triangle is a face. Corners
//! closer than the weld distance of a mesh export are merged, so the separate triangle corners
//! of an STL meet; nothing else is changed. A face that loses a corner that way is told, and so
//! is one left with fewer than three. The cage must then be one a Form can edit
//! (`Cage::validate`): every edge on one or two faces, wound one way, every corner on one fan
//! of faces, and within the editable budget. A mesh that is not is named with the reason and
//! left out.
use crate::blend::{Import, Object};
use crate::{IoError, MeshObject, Result};
use solidcraft_feature_forms::{Cage, MAX_FACES, MAX_POINTS};

/// Largest mesh file read as Forms: far beyond any editable cage, which the budget refuses.
pub const MAX_FORM_MESH_BYTES: usize = 256 << 20;
/// The subdivision level a cage opens with, as a Blender object without a subdivision modifier.
const LEVELS: usize = 2;
/// Most corners of one face of an editable cage (`Cage::validate`).
const MAX_FACE_CORNERS: usize = 32;
/// Most meshes read from one file.
const MAX_MESHES: usize = 1024;

fn bad(message: impl Into<String>) -> IoError {
    IoError::Invalid(message.into())
}

/// The file kinds read as Forms, by the extension of `path`: `obj`, `stl` or `3mf`.
pub fn kind(path: &str) -> Option<&'static str> {
    crate::formats::for_path(path).map(|f| f.id).filter(|id| matches!(*id, "obj" | "stl" | "3mf"))
}

/// Read the meshes of an OBJ, STL or 3MF file (by the extension of `path`) named in `objects`,
/// or every mesh when it is empty, as editable cages in millimetres. An STL's or OBJ's
/// coordinates are in units of `mm_per_unit` millimetres; a 3MF file states its own and is read
/// in it. `bytes` is the whole file, read within the limits its format has in a mesh import; the
/// limits of a cage and of one import are checked only after that. A mesh that cannot be a cage is
/// in `rejected` with the reason, and so is what the reader left out of the file and what merging
/// close corners changed.
pub fn read(bytes: &[u8], path: &str, mm_per_unit: f64, objects: &[String]) -> Result<Import> {
    if !mm_per_unit.is_finite() || mm_per_unit <= 0.0 {
        return Err(bad("the unit must be a positive number of millimetres"));
    }
    let stem = crate::mesh_stem(path);
    let (meshes, warnings) = match kind(path) {
        Some("obj") => crate::obj::read_obj_faces(bytes, &stem, None)?,
        Some("stl") => {
            let (object, warnings) = crate::stl_mesh_object(bytes, path)?;
            (vec![object], warnings)
        }
        Some("3mf") => crate::read_3mf(bytes)?,
        _ => return Err(bad("choose an OBJ, STL or 3MF file")),
    };
    let mm_per_unit = if kind(path) == Some("3mf") { 1.0 } else { mm_per_unit };
    // A whole STL is welded so its separate triangle corners meet; in an OBJ or 3MF, whose faces
    // share their corners already, a join is a change worth telling.
    let tell_joins = kind(path) != Some("stl");
    if objects.is_empty() && meshes.len() > MAX_MESHES {
        return Err(bad(format!("the file has {} meshes, more than the {MAX_MESHES} read as Forms; name some of them in `objects`", meshes.len())));
    }
    let file = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |s| s.to_string_lossy().to_string());
    let mut out = Import { objects: Vec::new(), rejected: warnings.into_iter().map(|w| format!("{file}: {w}")).collect() };
    let names = unique(meshes.iter().map(|m| name(&m.name, &stem)).collect());
    if let Some(missing) = objects.iter().find(|wanted| !names.contains(wanted)) {
        return Err(bad(format!("the file has no mesh named `{missing}`")));
    }
    // Every mesh worked on counts its faces against the budget before the work, a refused one
    // too; the points of the cages made count against theirs.
    let (mut total_points, mut total_faces) = (0usize, 0usize);
    let over = |what: &str, limit: usize| {
        bad(format!("the meshes have more than {limit} {what} in all, more than are read as Forms at once; name some of them in `objects`"))
    };
    for (name, mesh) in names.into_iter().zip(meshes) {
        if !objects.is_empty() && !objects.contains(&name) {
            continue;
        }
        if mm_per_unit != 1.0
            && let Some(message) = crate::mesh_out_of_range(&mesh, mm_per_unit)
        {
            out.rejected.push(format!("{name}: {message}"));
            continue;
        }
        // The reader's faces: an OBJ's as the file has them, else each triangle.
        let MeshObject { positions, triangles, polygons, .. } = mesh;
        let faces = if polygons.is_empty() { triangles.len() } else { polygons.len() };
        // Limits a mesh is refused by before any work is done on it.
        if faces > MAX_FACES {
            out.rejected.push(format!("{name}: {faces} faces are more than the {MAX_FACES} of an editable cage"));
            continue;
        }
        if let Some(face) = polygons.iter().find(|f| f.len() > MAX_FACE_CORNERS) {
            out.rejected.push(format!("{name}: a face has {} corners, more than the {MAX_FACE_CORNERS} of an editable cage", face.len()));
            continue;
        }
        total_faces += faces;
        if total_faces > crate::blend::MAX_TOTAL_FACES {
            return Err(over("faces", crate::blend::MAX_TOTAL_FACES));
        }
        let faces: Vec<Vec<u32>> = if polygons.is_empty() { triangles.into_iter().map(Vec::from).collect() } else { polygons };
        match cage(&positions, &faces, mm_per_unit, tell_joins) {
            Ok((cage, changed)) => {
                total_points += cage.points.len();
                if total_points > crate::blend::MAX_TOTAL_POINTS {
                    return Err(over("points", crate::blend::MAX_TOTAL_POINTS));
                }
                if let Some(changed) = changed {
                    out.rejected.push(format!("{name}: {changed}"));
                }
                out.objects.push(Object { name, cage, levels: LEVELS });
            }
            Err(e) => out.rejected.push(format!("{name}: {e}")),
        }
    }
    Ok(out)
}

/// A Form's name for a mesh: its own, else the file's, without NUL characters and at most 256
/// bytes long.
fn name(raw: &str, stem: &str) -> String {
    let clean: String = raw.trim().chars().filter(|&c| c != '\0').collect();
    let name = if clean.is_empty() { stem.chars().filter(|&c| c != '\0').collect() } else { clean };
    shortened(&name, 256).to_string()
}

/// `text` cut to at most `bytes` bytes, at a character boundary.
fn shortened(text: &str, bytes: usize) -> &str {
    let mut end = text.len().min(bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// `names` made unique, so that each mesh can be named in `objects`: the first of a name keeps
/// it, the next are numbered (`Clip`, `Clip (2)`, `Clip (3)`), skipping a number another mesh of
/// the file is really named, and each still at most 256 bytes long.
fn unique(names: Vec<String>) -> Vec<String> {
    let real: std::collections::HashSet<String> = names.iter().cloned().collect();
    let mut taken = std::collections::HashSet::new();
    // Long names that are cut to one prefix share its count, so no number is tried twice.
    let mut next: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        if taken.insert(name.clone()) {
            out.push(name);
            continue;
        }
        let k = next.entry(shortened(&name, 256 - " (99999999)".len()).to_string()).or_insert(2);
        loop {
            let suffix = format!(" ({k})");
            *k += 1;
            let numbered = format!("{}{suffix}", shortened(&name, 256 - suffix.len()));
            if !real.contains(&numbered) && taken.insert(numbered.clone()) {
                out.push(numbered);
                break;
            }
        }
    }
    out
}

/// The cage of the mesh of `positions` (in units of `mm_per_unit` millimetres) and `faces` (the
/// corners of each), in millimetres, and what merging close corners changed, if anything; with
/// `tell_joins`, also how many corners were joined to another.
fn cage(positions: &[cad_values::Vec3], faces: &[Vec<u32>], mm_per_unit: f64, tell_joins: bool) -> Result<(Cage, Option<String>)> {
    let positions: Vec<_> = positions.iter().map(|&p| p * mm_per_unit).collect();
    let bounds: solidcraft_geom::Aabb3 = positions.iter().copied().collect();
    let eps = solidcraft_geom::weld_distance(bounds.diagonal());
    let loops: Vec<Vec<_>> = faces
        .iter()
        .map(|f| f.iter().map(|&v| positions.get(v as usize).copied().unwrap_or(cad_values::Vec3::new(f64::NAN, 0.0, 0.0))).collect())
        .collect();
    // Only the corners are welded: with no triangles there is nothing to fold or split.
    let (points, _, _, welded) = crate::threemf::weld_tagged_lines(&positions, &[], &[], eps, &loops);
    // Corners the faces use, before and after: the difference were joined to another.
    let before: std::collections::BTreeSet<u32> = faces.iter().flatten().copied().collect();
    let after: std::collections::BTreeSet<u32> = welded.iter().flatten().copied().collect();
    let joined = before.len().saturating_sub(after.len());
    let (mut smaller, mut dropped) = (0usize, 0usize);
    let mut cage = Cage { points, ..Default::default() };
    for (face, mut corners) in faces.iter().zip(welded) {
        if corners.is_empty() {
            return Err(bad("a face has a corner that is not a finite point"));
        }
        // `weld_tagged_lines` merges neighbours in the list; the last and the first are
        // neighbours too.
        while corners.len() > 1 && corners.first() == corners.last() {
            corners.pop();
        }
        let mut seen = corners.clone();
        seen.sort_unstable();
        seen.dedup();
        if seen.len() != corners.len() {
            return Err(bad("a face comes back to a corner it already passed"));
        }
        if corners.len() < 3 {
            dropped += 1;
            continue;
        }
        if corners.len() < face.len() {
            smaller += 1;
        }
        cage.faces.push(corners.into_iter().map(|v| v as usize).collect());
    }
    let merged = format!("corners closer than {eps:.3e} mm were merged");
    if cage.faces.is_empty() {
        return Err(bad(format!("no faces are left once {merged}")));
    }
    // Only the points the faces use, in the order of the welded points.
    let cage = crate::blend::compact(cage)?;
    if cage.points.len() > MAX_POINTS {
        return Err(bad(format!("{} points are more than the {MAX_POINTS} of an editable cage", cage.points.len())));
    }
    cage.validate().map_err(|e| bad(format!("not an editable cage: {e}")))?;
    let mut told = Vec::new();
    if tell_joins && joined > 0 {
        told.push(format!("{joined} corner(s) were joined to another"));
    }
    if smaller > 0 {
        told.push(format!("{smaller} face(s) have a corner fewer"));
    }
    if dropped > 0 {
        told.push(format!("{dropped} face(s) left with fewer than three corners were left out"));
    }
    Ok((cage, (!told.is_empty()).then(|| format!("{merged}: {}", told.join(", ")))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;

    fn cube_obj(faces: &str) -> String {
        format!("o Box\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\n{faces}")
    }
    const CUBE_QUADS: &str = "f 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";

    /// A regular octahedron of half-diagonal `r`, outward, as triangle corners.
    fn octahedron(r: f64) -> Vec<[Vec3; 3]> {
        let (x, y, z) = (Vec3::new(r, 0., 0.), Vec3::new(0., r, 0.), Vec3::new(0., 0., r));
        let mut out = Vec::new();
        for (sx, sy, sz) in
            [(1., 1., 1.), (-1., 1., 1.), (-1., -1., 1.), (1., -1., 1.), (1., 1., -1.), (-1., 1., -1.), (-1., -1., -1.), (1., -1., -1.)]
        {
            let (a, b, c) = (x * sx, y * sy, z * sz);
            // Outward when the signs' product is positive, else the other way round.
            out.push(if sx * sy * sz > 0.0 { [a, b, c] } else { [a, c, b] });
        }
        out
    }

    fn stl(triangles: &[[Vec3; 3]]) -> Vec<u8> {
        let positions = triangles.iter().flatten().copied().collect();
        let n = u32::try_from(triangles.len()).unwrap();
        let mesh = solidcraft_geom::Mesh { positions, triangles: (0..n).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect(), ..Default::default() };
        crate::stl_binary(&[mesh], "cage")
    }

    #[test]
    fn an_obj_quad_box_comes_back_as_the_six_quads_it_was() {
        // A Form has no colour, so the material library is not looked for and nothing is said.
        let text = format!("mtllib box.mtl\nusemtl red\n{}", cube_obj(CUBE_QUADS));
        let import = read(text.as_bytes(), "box.obj", 1.0, &[]).unwrap();
        assert!(import.rejected.is_empty(), "{:?}", import.rejected);
        let [object] = import.objects.as_slice() else { panic!("one Form") };
        assert_eq!((object.name.as_str(), object.levels), ("Box", 2));
        assert_eq!(object.cage.points.len(), 8);
        // Each face keeps its own corners in the file's order, from its first corner.
        let points = |face: &[usize]| face.iter().map(|&i| object.cage.points[i]).collect::<Vec<_>>();
        let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        assert_eq!(object.cage.faces.len(), 6);
        assert!(object.cage.faces.iter().all(|f| f.len() == 4));
        assert_eq!(points(&object.cage.faces[0]), [p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)]);
        assert_eq!(points(&object.cage.faces[3]), [p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)]);
        assert_eq!(object.cage.edges().unwrap().len(), 12);
    }

    /// The reader splits an L-shaped face otherwise than a fan; the cage keeps it as one face of
    /// its six corners, whichever corner the file starts it at.
    #[test]
    fn an_obj_face_with_a_notch_stays_one_face() {
        let ell = [(0, 0), (2, 0), (2, 1), (1, 1), (1, 2), (0, 2)];
        for start in 0..6 {
            let mut text = String::from("o Plate\n");
            for z in [0, 1] {
                for (x, y) in ell {
                    text += &format!("v {x} {y} {z}\n");
                }
            }
            let at = |k: usize| (start + k) % 6;
            let mut expected: Vec<Vec<usize>> = vec![(0..6).rev().map(at).collect(), (0..6).map(|k| at(k) + 6).collect()];
            expected.extend((0..6).map(|k| vec![k, (k + 1) % 6, (k + 1) % 6 + 6, k + 6]));
            for face in &expected {
                text += &format!("f {}\n", face.iter().map(|c| (c + 1).to_string()).collect::<Vec<_>>().join(" "));
            }
            let import = read(text.as_bytes(), "plate.obj", 1.0, &[]).unwrap();
            assert!(import.rejected.is_empty(), "corner {start}: {:?}", import.rejected);
            let cage = &import.objects[0].cage;
            // The corners by place: welding may number them anew.
            let places = |points: &[Vec3], faces: &[Vec<usize>]| -> Vec<Vec<[f64; 3]>> {
                faces.iter().map(|f| f.iter().map(|&v| [points[v].x, points[v].y, points[v].z]).collect()).collect()
            };
            let corners: Vec<Vec3> = [0.0, 1.0].iter().flat_map(|&z| ell.map(|(x, y)| Vec3::new(f64::from(x), f64::from(y), z))).collect();
            assert_eq!(places(&cage.points, &cage.faces), places(&corners, &expected), "corner {start}");
        }
    }

    #[test]
    fn an_obj_keeps_triangles_and_faces_of_more_corners_beside_quads() {
        // A square pyramid (a quad base, four triangles), and an open sheet of a triangle and a
        // pentagon side by side: faces of three, four and five corners.
        let pyramid = "o Pyramid\nv 0 0 0\nv 2 0 0\nv 2 2 0\nv 0 2 0\nv 1 1 1\nf 1 4 3 2\nf 1 2 5\nf 2 3 5\nf 3 4 5\nf 4 1 5\n";
        let sheet = "o Sheet\nv 0 0 5\nv 1 0 5\nv 1 1 5\nv 2 0 5\nv 3 0.5 5\nv 2.5 1.5 5\nf 6 7 8\nf 7 9 10 11 8\n";
        let import = read(format!("{pyramid}{sheet}").as_bytes(), "mixed.obj", 1.0, &[]).unwrap();
        assert!(import.rejected.is_empty(), "{:?}", import.rejected);
        let sizes = |o: &Object| o.cage.faces.iter().map(Vec::len).collect::<Vec<_>>();
        assert_eq!(import.objects.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Pyramid", "Sheet"]);
        assert_eq!(sizes(&import.objects[0]), [4, 3, 3, 3, 3]);
        assert_eq!((import.objects[0].cage.points.len(), import.objects[0].cage.edges().unwrap().len()), (5, 8));
        assert_eq!(sizes(&import.objects[1]), [3, 5]);
        assert_eq!((import.objects[1].cage.points.len(), import.objects[1].cage.edges().unwrap().len()), (6, 7));
        // The pentagon keeps its five corners in the file's order: 2, 4, 5, 6, 3 of the sheet's vertices.
        let sheet = &import.objects[1].cage;
        let pentagon: Vec<_> = sheet.faces[1].iter().map(|&i| sheet.points[i]).collect();
        assert_eq!(pentagon, [Vec3::new(1., 0., 5.), Vec3::new(2., 0., 5.), Vec3::new(3., 0.5, 5.), Vec3::new(2.5, 1.5, 5.), Vec3::new(1., 1., 5.)]);
    }

    #[test]
    fn an_stl_becomes_a_cage_of_triangles_whose_separate_corners_are_welded() {
        let import = read(&stl(&octahedron(10.0)), "folder/octa.STL", 1.0, &[]).unwrap();
        assert!(import.rejected.is_empty(), "{:?}", import.rejected);
        let [object] = import.objects.as_slice() else { panic!("one Form") };
        assert_eq!(object.name, "octa");
        // 24 triangle corners in the file, 6 points once they meet; 12 edges, closed.
        assert_eq!((object.cage.points.len(), object.cage.faces.len(), object.cage.edges().unwrap().len()), (6, 8, 12));
        assert!(object.cage.faces.iter().all(|f| f.len() == 3));
        // Corners a hair apart (well inside a millionth of the size) still meet.
        let mut nudged = octahedron(10.0);
        nudged[0][0].x += 2e-6;
        let import = read(&stl(&nudged), "octa.stl", 1.0, &[]).unwrap();
        assert_eq!(import.objects[0].cage.points.len(), 6);
        // Inches are scaled to millimetres as the file is read.
        let inches = read(&stl(&octahedron(1.0)), "octa.stl", 25.4, &[]).unwrap();
        let reach = inches.objects[0].cage.points.iter().map(|p| p.x.abs().max(p.y.abs()).max(p.z.abs())).fold(0.0, f64::max);
        assert!((reach - 25.4).abs() < 1e-5, "{reach}");
    }

    #[test]
    fn a_3mf_build_item_becomes_a_cage_of_its_shared_triangles() {
        let triangles = octahedron(4.0);
        let mut positions: Vec<Vec3> = Vec::new();
        let mut indexed = Vec::new();
        for t in &triangles {
            let mut tri = [0u32; 3];
            for (slot, p) in tri.iter_mut().zip(t) {
                *slot = match positions.iter().position(|q| q == p) {
                    Some(i) => i as u32,
                    None => {
                        positions.push(*p);
                        positions.len() as u32 - 1
                    }
                };
            }
            indexed.push(tri);
        }
        let object = MeshObject { name: "Nose".into(), positions, triangles: indexed, ..Default::default() };
        let bytes = crate::write_3mf(&[object]).unwrap();
        let import = read(&bytes, "plane.3mf", 1.0, &[]).unwrap();
        assert!(import.rejected.is_empty(), "{:?}", import.rejected);
        let [object] = import.objects.as_slice() else { panic!("one Form") };
        assert_eq!(object.name, "Nose");
        assert_eq!((object.cage.points.len(), object.cage.faces.len(), object.cage.edges().unwrap().len()), (6, 8, 12));
        // A 3MF file states its own unit: a unit given for it changes nothing.
        assert_eq!(read(&bytes, "plane.3mf", 25.4, &[]).unwrap().objects[0].cage.points, object.cage.points);
    }

    #[test]
    fn meshes_a_form_cannot_edit_are_named_and_left_out() {
        // Three triangles on one edge, and a box whose top face runs the wrong way round.
        let fan = "o Fan\nv 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 -1 0\nv 0 0 1\nf 1 2 3\nf 2 1 4\nf 1 2 5\n";
        // OBJ numbers vertices across the whole file: each box's faces count past the vertices
        // before it.
        let shift = |faces: &str, by: usize| -> String {
            faces
                .lines()
                .map(|l| format!("f{}\n", l[1..].split_whitespace().map(|v| format!(" {}", v.parse::<usize>().unwrap() + by)).collect::<String>()))
                .collect()
        };
        let flipped = cube_obj(&shift("f 1 4 3 2\nf 8 7 6 5\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n", 5)).replace("o Box", "o Flipped");
        let good = cube_obj(&shift(CUBE_QUADS, 13));
        let import = read(format!("{fan}{flipped}{good}").as_bytes(), "set.obj", 1.0, &[]).unwrap();
        assert_eq!(import.objects.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Box"]);
        assert_eq!(
            import.rejected,
            [
                "Fan: not an editable cage: subdivision: nonmanifold edge or inconsistent winding",
                "Flipped: not an editable cage: subdivision: nonmanifold edge or inconsistent winding",
            ]
        );
        // A face whose corners fold back onto each other has no single outline.
        let folded = "o Folded\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3 2\n";
        let import = read(folded.as_bytes(), "folded.obj", 1.0, &[]).unwrap();
        assert!(import.objects.is_empty());
        assert_eq!(import.rejected.len(), 1, "{:?}", import.rejected);
        assert!(import.rejected[0].starts_with("Folded: "), "{:?}", import.rejected);
        // What the reader left out of the file is said too, against the file's name.
        let import = read(format!("{}l 1 2\n", cube_obj(CUBE_QUADS)).as_bytes(), "dir/lines.obj", 1.0, &[]).unwrap();
        assert_eq!(import.objects.len(), 1);
        assert_eq!(import.rejected, ["lines.obj: 1 line (l) element(s) are not faces and were left out"]);
    }

    /// An OBJ strip named `name` of `n` triangles, its vertices numbered from `first`, the first
    /// triangle wound the wrong way when `flipped`.
    fn strip(name: &str, n: usize, first: usize, flipped: bool) -> String {
        let mut text = format!("o {name}\n");
        for i in 0..=n / 2 + 1 {
            text.push_str(&format!("v {i} 0 0\nv {i} 1 0\n"));
        }
        for t in 0..n {
            let (a, b, c) = if (t % 2 == 0) != (flipped && t == 0) { (t + 1, t + 2, t + 3) } else { (t + 2, t + 1, t + 3) };
            text.push_str(&format!("f {} {} {}\n", a + first, b + first, c + first));
        }
        text
    }

    #[test]
    fn meshes_worked_on_count_against_the_budget_refused_or_not_and_named_ones_are_picked_first() {
        // Six strips of 25,001 triangles, each refused for its first triangle: 150,006 faces
        // worked on, past the 150,000 of one import.
        let n = 25_001;
        let per = 2 * (n / 2 + 2);
        let text: String = (0..6).map(|k| strip(&format!("S{k}"), n, k * per, true)).collect();
        assert_eq!(
            read(text.as_bytes(), "strips.obj", 1.0, &[]).unwrap_err().to_string(),
            "the meshes have more than 150000 faces in all, more than are read as Forms at once; name some of them in `objects`"
        );
        // One named strip is the only one worked on.
        let import = read(text.as_bytes(), "strips.obj", 1.0, &["S4".into()]).unwrap();
        assert!(import.objects.is_empty());
        assert_eq!(import.rejected, ["S4: not an editable cage: subdivision: nonmanifold edge or inconsistent winding"]);
        assert_eq!(read(text.as_bytes(), "strips.obj", 1.0, &["S9".into()]).unwrap_err().to_string(), "the file has no mesh named `S9`");
    }

    #[test]
    fn a_face_of_more_corners_than_a_cage_takes_is_refused_before_work() {
        // Corners on a parabola, closed by the chord back to the first: a convex 33-gon.
        let corners: String = (0..33).map(|i| format!("v {i} {} 0\n", i * i)).collect();
        let face: String = (1..=33).map(|i| format!(" {i}")).collect();
        let import = read(format!("o Disc\n{corners}f{face}\n").as_bytes(), "disc.obj", 1.0, &[]).unwrap();
        assert_eq!(import.rejected, ["Disc: a face has 33 corners, more than the 32 of an editable cage"]);
    }

    #[test]
    fn the_points_of_the_cages_made_count_against_the_budget_of_one_import() {
        // Six meshes of 1250 separate 32-gons, 40000 points each: 240000 in all.
        let mut text = String::new();
        let mut next = 1;
        for m in 0..6 {
            text.push_str(&format!("o M{m}\n"));
            for f in 0..1250 {
                let (x, y) = (f % 50 * 40 + m * 2100, f / 50 * 1000);
                text.extend((0..32).map(|i| format!("v {} {} 0\n", x + i, y + i * i)));
                text.push('f');
                text.extend((next..next + 32).map(|v| format!(" {v}")));
                text.push('\n');
                next += 32;
            }
        }
        assert_eq!(
            read(text.as_bytes(), "many.obj", 1.0, &[]).unwrap_err().to_string(),
            "the meshes have more than 200000 points in all, more than are read as Forms at once; name some of them in `objects`"
        );
        // Five of them fit.
        let five: Vec<String> = (0..5).map(|m| format!("M{m}")).collect();
        assert_eq!(read(text.as_bytes(), "many.obj", 1.0, &five).unwrap().objects.len(), 5);
    }

    #[test]
    fn corners_merged_as_close_are_told_and_a_face_left_with_two_is_left_out() {
        // Corner 5 lies a nanometre from corner 2: the pentagon becomes the square, and the
        // triangle on corners 2, 1 and 5 keeps two.
        // The triangle lists corner 5 last, after corner 2 first: the last and the first merge.
        let sheet = "o Sheet\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 1.000000001 0 0\nf 1 5 2 3 4\nf 2 1 5\n";
        let import = read(sheet.as_bytes(), "sheet.obj", 1.0, &[]).unwrap();
        assert_eq!(import.objects.len(), 1);
        assert_eq!(import.objects[0].cage.faces, [vec![0, 1, 2, 3]]);
        assert_eq!(
            import.rejected,
            [
                "Sheet: corners closer than 1.414e-6 mm were merged: 1 corner(s) were joined to another, 1 face(s) have a corner fewer, 1 face(s) left with fewer than three corners were left out"
            ]
        );
    }

    #[test]
    fn corners_joined_without_a_face_losing_one_are_told_for_an_obj() {
        // Two squares side by side, each with its own four points: two of them meet.
        let sheets = "o Sheets\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 1 0 0\nv 2 0 0\nv 2 1 0\nv 1 1 0\nf 1 2 3 4\nf 5 6 7 8\n";
        let import = read(sheets.as_bytes(), "sheets.obj", 1.0, &[]).unwrap();
        assert_eq!((import.objects[0].cage.points.len(), import.objects[0].cage.faces.len()), (6, 2));
        assert_eq!(import.rejected, ["Sheets: corners closer than 2.236e-6 mm were merged: 2 corner(s) were joined to another"]);
    }

    #[test]
    fn meshes_of_one_name_are_numbered_so_each_can_be_named() {
        let triangle = |name: &str, k: usize| format!("o {name}\nv {k} 0 0\nv {k}.5 0 0\nv {k} 1 0\nf {} {} {}\n", 3 * k + 1, 3 * k + 2, 3 * k + 3);
        let long = "a".repeat(256);
        let text = [triangle("Clip", 0), triangle("Clip", 1), triangle("Clip (2)", 2), triangle(&long, 3), triangle(&long, 4)].concat();
        let import = read(text.as_bytes(), "clips.obj", 1.0, &[]).unwrap();
        let names: Vec<&str> = import.objects.iter().map(|o| o.name.as_str()).collect();
        // The second Clip skips the number a mesh of the file really has.
        assert_eq!(names[..3], ["Clip", "Clip (3)", "Clip (2)"]);
        assert_eq!(names[3], long);
        assert_eq!(names[4], format!("{} (2)", "a".repeat(252)));
        let picked = read(text.as_bytes(), "clips.obj", 1.0, &["Clip (3)".into()]).unwrap();
        assert_eq!(picked.objects.iter().map(|o| o.cage.points[0].x).collect::<Vec<_>>(), [1.0]);
    }

    /// Names that share the bytes a numbered name keeps share their count too: each number is tried
    /// once, however many such names a file has.
    #[test]
    fn long_names_cut_to_one_prefix_share_their_numbers() {
        let (b, c) = (format!("{}{}", "a".repeat(245), "b".repeat(11)), format!("{}{}", "a".repeat(245), "c".repeat(11)));
        let out = unique(vec![b.clone(), c.clone(), b.clone(), c.clone()]);
        // 256 bytes in all, four of them the number.
        assert_eq!(out, [b.clone(), c.clone(), format!("{} (2)", &b[..252]), format!("{} (3)", &c[..252])]);
    }

    #[test]
    fn a_mesh_past_the_editable_budget_is_refused_with_its_count() {
        // A strip of one more triangle than a cage may have.
        let n = MAX_FACES + 1;
        let mut text = String::from("o Strip\n");
        for i in 0..=n / 2 + 1 {
            text.push_str(&format!("v {i} 0 0\nv {i} 1 0\n"));
        }
        for t in 0..n {
            let (a, b, c) = if t % 2 == 0 { (t + 1, t + 2, t + 3) } else { (t + 2, t + 1, t + 3) };
            text.push_str(&format!("f {a} {b} {c}\n"));
        }
        let import = read(text.as_bytes(), "strip.obj", 1.0, &[]).unwrap();
        assert!(import.objects.is_empty());
        assert_eq!(import.rejected, [format!("Strip: {n} faces are more than the {MAX_FACES} of an editable cage")]);
    }

    #[test]
    fn only_obj_stl_and_3mf_files_and_positive_units_are_read() {
        assert_eq!(
            (kind("a.OBJ"), kind("b.stl"), kind("c.3mf"), kind("d.blend"), kind("e.step")),
            (Some("obj"), Some("stl"), Some("3mf"), None, None)
        );
        assert_eq!(read(b"", "part.step", 1.0, &[]).unwrap_err().to_string(), "choose an OBJ, STL or 3MF file");
        for unit in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(read(cube_obj(CUBE_QUADS).as_bytes(), "box.obj", unit, &[]).is_err());
        }
        assert_eq!(name("", "stem"), "stem");
        assert_eq!(name(" a\0b ", "stem"), "ab");
        assert_eq!(name(&"é".repeat(200), "stem").len(), 256);
    }

    fn obj(text: &str) -> Import {
        read(text.as_bytes(), "t.obj", 1.0, &[]).unwrap()
    }

    #[test]
    fn a_face_written_with_a_bridge_to_its_hole_is_refused_not_split_in_two() {
        // A square with a square hole, the hole joined to the outline by an edge walked twice.
        let import = obj("o Holed\nv 0 0 0\nv 3 0 0\nv 3 3 0\nv 0 3 0\nv 1 1 0\nv 1 2 0\nv 2 2 0\nv 2 1 0\nf 1 2 3 4 1 5 6 7 8 5\n");
        assert!(import.objects.is_empty(), "{:?}", import.objects.iter().map(|o| &o.cage.faces).collect::<Vec<_>>());
        assert_eq!(import.rejected, ["Holed: a face comes back to a corner it already passed"]);
    }

    #[test]
    fn two_boxes_meeting_on_a_whole_face_are_refused_not_merged() {
        // Each box has its own eight points; the top of the lower lies on the bottom of the upper.
        let upper = "v 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\nv 0 0 2\nv 1 0 2\nv 1 1 2\nv 0 1 2\n\
                     f 9 12 11 10\nf 13 14 15 16\nf 9 10 14 13\nf 10 11 15 14\nf 11 12 16 15\nf 12 9 13 16\n";
        let import = obj(&format!("{}{upper}", cube_obj(CUBE_QUADS).replace("o Box", "o Boxes")));
        assert!(import.objects.is_empty(), "{:?}", import.objects.iter().map(|o| (o.cage.points.len(), o.cage.faces.len())).collect::<Vec<_>>());
        assert_eq!(import.rejected, ["Boxes: not an editable cage: subdivision: repeated vertex or duplicate face"]);
    }

    #[test]
    fn a_face_that_comes_back_to_a_corner_refuses_its_mesh() {
        for face in ["f 9 10 11 10\n", "f 9 10 9 11 12\n"] {
            let import = obj(&format!("{}v 5 5 5\nv 6 5 5\nv 6 6 5\nv 5 6 5\n{face}", cube_obj(CUBE_QUADS)));
            assert!(import.objects.is_empty(), "{face}: {:?}", import.objects.iter().map(|o| &o.cage.faces).collect::<Vec<_>>());
            assert_eq!(import.rejected, ["Box: a face comes back to a corner it already passed"], "{face}");
        }
    }

    #[test]
    fn a_corner_on_another_face_side_is_refused_as_the_file_has_it() {
        // The point (1, 1) lies on the side from (2, 1) to (0, 1) of the first quad.
        let sheet = "o Sheet\nv 0 0 0\nv 2 0 0\nv 2 1 0\nv 0 1 0\nv 1 1 0\nv 0 2 0\nv 1 2 0\nv 2 2 0\nf 1 2 3 4\nf 4 5 7 6\nf 5 3 8 7\n";
        let import = obj(sheet);
        assert!(import.objects.is_empty());
        assert_eq!(import.rejected, ["Sheet: not an editable cage: subdivision: unused or nonmanifold vertex"]);
    }

    #[test]
    fn an_edge_of_the_mesh_across_a_quad_is_kept() {
        // A quad and two triangles closing it, one edge of theirs joining two opposite corners
        // of the quad.
        let import = obj("o Wedge\nv 0 0 0\nv 1 0 0\nv 1 1 1\nv 0 1 0\nf 1 2 3 4\nf 1 3 2\nf 1 4 3\n");
        assert!(import.rejected.is_empty(), "{:?}", import.rejected);
        assert_eq!(import.objects[0].cage.faces.iter().map(Vec::len).collect::<Vec<_>>(), [4, 3, 3]);
        assert_eq!(import.objects[0].cage.points.len(), 4);
    }
}
