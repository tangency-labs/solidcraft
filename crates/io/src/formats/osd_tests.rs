//! The five OSD files Dizory made for SolidCraft (`fixtures/osd/README.md` says what each holds),
//! and streams written here record by record.

use std::collections::HashMap;

use cad_geom::det::DetMath;

use solidcraft_geom::prelude::*;

use super::*;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/src/formats/fixtures/osd/{name}.osd", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn volume<'a>(objects: impl IntoIterator<Item = &'a MeshObject>) -> f64 {
    let of =
        |o: &MeshObject| -> f64 { o.triangles.iter().map(|t| t.map(|i| o.positions[i as usize])).map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum() };
    objects.into_iter().map(of).sum()
}

/// Whether every side of a triangle is the side of one other, which runs along it the other way.
fn closed<'a>(objects: impl IntoIterator<Item = &'a MeshObject>) -> bool {
    let mut sides: HashMap<_, i32> = HashMap::new();
    for o in objects {
        for t in &o.triangles {
            let p = t.map(|i| <[f64; 3]>::from(o.positions[i as usize]).map(f64::to_bits));
            for (a, b) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])] {
                *sides.entry((a, b)).or_default() += 1;
            }
        }
    }
    sides.iter().all(|((a, b), n)| *n == 1 && sides.get(&(*b, *a)) == Some(&1))
}

fn extent(o: &MeshObject) -> ([f64; 3], [f64; 3]) {
    let mut box_ = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in &o.positions {
        let p = <[f64; 3]>::from(*p);
        box_ = (std::array::from_fn(|k| box_.0[k].min(p[k])), std::array::from_fn(|k| box_.1[k].max(p[k])));
    }
    box_
}

/// `n` corners on a circle of radius `r`: the area they enclose.
fn polygon(n: f64, r: f64) -> f64 {
    n * r * r * (std::f64::consts::TAU / n).det_sin() / 2.0
}

#[test]
fn a_cube_is_one_closed_body_in_millimetres() {
    let (objects, warnings) = read_osd(&fixture("Cube"), "Cube").unwrap();
    let [cube] = objects.as_slice() else { panic!("one body") };
    assert_eq!((cube.name.as_str(), cube.triangles.len(), cube.positions.len()), ("Cube", 12, 8));
    assert_eq!(extent(cube), ([0.0; 3], [10.0; 3]));
    assert!(closed([cube]) && (volume([cube]) - 1000.0).abs() < 1e-9);
    assert_eq!(cube.corner_normals.len(), 12);
    assert!(cube.color.is_some() && warnings.is_empty(), "{warnings:?}");
}

/// Each drawing is a body of its own, though all three have one colour.
#[test]
fn three_drawings_are_three_bodies() {
    let (objects, warnings) = read_osd(&fixture("Assembly"), "Assembly").unwrap();
    assert_eq!(objects.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Assembly 1", "Assembly 2", "Assembly 3"]);
    for (o, v) in objects.iter().zip([864.0, 336.0, 432.0]) {
        assert!(closed([o]) && (volume([o]) - v).abs() < 1e-6, "{}: {}", o.name, volume([o]));
        assert_eq!((o.triangles.len(), o.color), (12, objects[0].color));
    }
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// A body has one colour, so a drawing of three is three bodies, which close only together. The
/// import says so.
#[test]
fn a_drawing_of_three_colors_is_a_body_for_each() {
    let (objects, warnings) = read_osd(&fixture("Colored"), "Block").unwrap();
    let mut names: Vec<_> = objects.iter().map(|o| o.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Block #16AD8D", "Block #3A85BF", "Block #F29C35"]);
    assert!(objects.iter().all(|o| o.triangles.len() == 4 && !closed([o])));
    assert!(closed(&objects) && (volume(&objects) - 16.0 * 12.0 * 8.0).abs() < 1e-6);
    assert_eq!(warnings, ["Block: came in as 3 bodies, one for each of its colors"]);
}

#[test]
fn round_parts_keep_every_facet() {
    let flange = 6.0 * (polygon(48.0, 20.0) + polygon(48.0, 10.0) - 2.0 * polygon(48.0, 5.0) - 4.0 * polygon(20.0, 2.0));
    let quill = 8.0 * polygon(48.0, 10.0) + 24.0 * polygon(48.0, 8.0) + (8.0 + 2.0 * 3f64.sqrt()) * polygon(48.0, 6.0);
    for (name, triangles, v) in [("Flange", 912, flange), ("Quill", 574, quill)] {
        let (objects, _) = read_osd(&fixture(name), name).unwrap();
        let [part] = objects.as_slice() else { panic!("{name}: one body") };
        assert_eq!(part.triangles.len(), triangles, "{name}");
        assert!(closed([part]) && (volume([part]) - v).abs() < 1e-3, "{name}: {} for {v}", volume([part]));
    }
}

/// The bodies of `state` written as an OSD file, and its meshes read back.
fn there_and_back(state: &solidcraft_doc::ModelState) -> (Vec<u8>, Vec<MeshObject>) {
    let bytes = crate::export(state, &[], crate::Format::from_name("a.osd").unwrap(), "a").unwrap();
    let (objects, _) = read_osd(&bytes, "Part").unwrap();
    (bytes, objects)
}

/// The bodies of an OSD file, as a design holds them.
fn opened(name: &str) -> std::sync::Arc<solidcraft_doc::ModelState> {
    let read = super::super::read_mesh(&fixture(name), &format!("{name}.osd"), &ReadOptions::default(), &mut |_| Err("no".into())).unwrap();
    let mut doc = solidcraft_doc::Document::new("m");
    doc.add_feature(read.import.feature.kind, None).unwrap();
    let mut model = solidcraft_doc::Model::new();
    model.evaluate(&doc);
    model.state()
}

/// Opened and exported, each file keeps its triangles, colours and drawings, and the preamble
/// its program wrote: the version's marks and the box around the model.
#[test]
fn an_export_of_what_was_opened_is_the_same_mesh() {
    for name in ["Cube", "Assembly", "Flange", "Quill"] {
        let (first, _) = read_osd(&fixture(name), "Part").unwrap();
        let (bytes, second) = there_and_back(&opened(name));
        assert_eq!(bytes[..PREAMBLE], fixture(name)[..PREAMBLE], "{name}");
        assert_eq!(first.len(), second.len(), "{name}");
        for (a, b) in first.iter().zip(&second) {
            assert_eq!((&a.name, a.color, a.triangles.len(), extent(a)), (&b.name, b.color, b.triangles.len(), extent(b)), "{name}");
            assert!(closed([b]) && (volume([a]) - volume([b])).abs() < 1e-6, "{name}: {}", volume([b]));
        }
    }
    // Each drawing states its colour and a normal before its first corner, so it can be read alone.
    let (bytes, _) = there_and_back(&opened("Assembly"));
    let starts: Vec<usize> =
        (0..bytes.len() - 20).filter(|i| bytes[*i..].starts_with(&[5, 1, 4]) && bytes[i + 15..].starts_with(&[0, 4, 0, 0, 0, 2])).collect();
    assert_eq!(starts.len(), 3);
    // Its three colours came in as a body each, and so are a drawing each.
    let (_, block) = there_and_back(&opened("Colored"));
    assert_eq!(block.len(), 3);
    assert!(closed(&block) && (volume(&block) - 16.0 * 12.0 * 8.0).abs() < 1e-6);
}

/// A solid with a painted face is one drawing in two colours, closed over both. One without a
/// colour is grey, not in the colour of the drawing before it, its round side shaded smooth.
#[test]
fn a_solid_is_written_with_the_colors_of_its_faces_and_smooth_normals() {
    use solidcraft_kernel::{FacePaint, Paint};
    let mut doc = solidcraft_doc::Document::new("m");
    for x in ["0", "50"] {
        let cylinder = solidcraft_doc::FeatureKind::Cylinder {
            base: [x.into(), "0".into(), "0".into()],
            axis: solidcraft_doc::dir_expr(Vec3::Z),
            radius: "5".into(),
            height: "10".into(),
            operation: solidcraft_doc::Operation::NewBody,
            references: Vec::new(),
        };
        doc.add_feature(cylinder, None).unwrap();
    }
    let mut model = solidcraft_doc::Model::new();
    model.evaluate(&doc);
    let mut state = (*model.state()).clone();
    assert_eq!(state.bodies.len(), 2);
    let blue = FacePaint { face: 0, color: [0., 0., 1.], opacity: 1., name: None };
    let paint = Paint { opacity: 1., faces: vec![blue], name: None, layer: None };
    state.bodies[0].body = state.bodies[0].body.clone().with_color(Some([1., 0., 0.])).with_paint(Some(paint));

    let (_, objects) = there_and_back(&state);
    let mut names: Vec<_> = objects.iter().map(|o| o.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Part 1 #0000FF", "Part 1 #FF0000", "Part 2"]);
    let [a, b, grey] = objects.as_slice() else { panic!("three bodies") };
    assert!(closed([a, b]) && !closed([a]) && closed([grey]));
    assert!(grey.color.unwrap().iter().all(|x| (x - 0.7).abs() < 0.01), "{:?}", grey.color);
    let mut round = 0;
    for (t, normals) in grey.triangles.iter().zip(&grey.corner_normals).filter(|(_, n)| n[0].z.abs() < 0.5) {
        // Each corner has the normal the cylinder has there, not that of its facet.
        for (i, n) in t.iter().zip(normals) {
            let p = grey.positions[*i as usize];
            let off = *n - Vec3::new((p.x - 50.0) / 5.0, p.y / 5.0, 0.0);
            assert!(off.dot(off) < 1e-10, "{n:?} at {p:?}");
        }
        round += 1;
    }
    assert!(round > 30);
}

#[test]
fn an_export_without_triangles_is_refused() {
    assert!(Stream::new().finish().is_err());
}

/// The file goes the way every mesh does, and comes out as a feature with its bodies built.
#[test]
fn an_osd_file_is_read_as_a_mesh_by_its_name() {
    let read = super::super::read_mesh(&fixture("Assembly"), "dir/Machine.OSD", &ReadOptions::default(), &mut |_| Err("no".into())).unwrap();
    assert_eq!(read.import.feature.body_names, ["Machine 1", "Machine 2", "Machine 3"]);
    assert_eq!(read.import.feature.name, "Machine");
    assert!(read.prepared.is_some());
}

/// A file written record by record.
struct Written(Vec<u8>);

const UNIT: [f64; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

impl Written {
    fn new(placement: [f64; 16]) -> Self {
        let mut b = vec![0; PREAMBLE];
        b[..SIGNATURES[1].len()].copy_from_slice(SIGNATURES[1]);
        b[101..106].copy_from_slice(&[2, 0, 0, 0, 6]);
        b.push(7);
        b.extend(placement.iter().flat_map(|x| x.to_le_bytes()));
        Self(b)
    }

    fn triple(mut self, op: u8, v: [f32; 3]) -> Self {
        self.0.push(op);
        self.0.extend(v.iter().flat_map(|x| x.to_le_bytes()));
        self
    }

    fn pass(mut self, pass: u8) -> Self {
        self.0.extend([5, pass]);
        self
    }

    fn draw(mut self, kind: u32, points: &[[f32; 3]]) -> Self {
        self.0.push(0);
        self.0.extend(kind.to_le_bytes());
        self = points.iter().fold(self, |s, p| s.triple(3, *p));
        self.0.push(1);
        self
    }

    fn plane(mut self) -> Self {
        self.0.push(8);
        self.0.extend([0.0f64, 0.0, 0.0, 0.0, 0.0, 1.0].iter().flat_map(|x| x.to_le_bytes()));
        self
    }

    fn read(&self) -> (Vec<MeshObject>, Vec<String>) {
        read_osd(&self.0, "Part").unwrap()
    }

    fn refused(&self) -> String {
        read_osd(&self.0, "Part").unwrap_err().to_string()
    }
}

const TRIANGLE: [[f32; 3]; 3] = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];

/// A strip turns every other triangle round, also after one with two corners at a point, which is left out; a
/// fan keeps its first corner. Lines are not part of the mesh.
#[test]
fn strips_and_fans_become_triangles_that_face_one_way() {
    let strip = [[0., 0., 0.], [0., -0., 0.], [1., 0., 0.], [1., 1., 0.], [2., 1., 0.]];
    let fan = [[0., 0., 0.], [1., 0., 0.], [2., 1., 0.], [3., 1., 0.]];
    let (objects, _) = Written::new(UNIT).draw(5, &strip).draw(6, &fan).draw(1, &[[9.; 3], [8.; 3]]).draw(2, &[]).draw(3, &strip).read();
    let [part] = objects.as_slice() else { panic!("one body") };
    let corners: Vec<_> = part.triangles.iter().map(|t| t.map(|i| (part.positions[i as usize].x, part.positions[i as usize].y))).collect();
    assert_eq!(
        corners,
        [[(1., 0.), (0., 0.), (1., 1.)], [(1., 0.), (1., 1.), (2., 1.)], [(0., 0.), (1., 0.), (2., 1.)], [(0., 0.), (2., 1.), (3., 1.)]]
    );
    assert!(part.corner_normals.is_empty() && part.color.is_none());
}

/// The placement moves the points and turns the normals. A corner that has no normal beside others
/// that do is shaded flat.
#[test]
fn the_placement_moves_points_and_turns_normals() {
    // A quarter turn about X, so Z goes to -Y, then a move.
    let placed = [1., 0., 0., 0., 0., 0., 1., 0., 0., -1., 0., 0., 100., 200., 300., 1.];
    let up = [0., 0., 5.];
    let far = [[0., 0., 7.], [1., 0., 7.], [0., 1., 7.]];
    let (objects, _) = Written::new(placed).draw(4, &TRIANGLE).triple(2, up).draw(4, &far).read();
    let [part] = objects.as_slice() else { panic!("one body") };
    assert_eq!(extent(part), ([100., 193., 300.], [101., 200., 301.]));
    let [flat, given] = part.corner_normals.as_slice() else { panic!("two triangles") };
    assert_eq!((flat, given), (&[Vec3::new(0., -1., 0.); 3], &[Vec3::new(0., -5., 0.); 3]));
}

#[test]
fn a_placement_that_scales_shears_or_mirrors_is_refused() {
    let with = |i: usize, x: f64| {
        let mut m = UNIT;
        m[i] = x;
        Written::new(m).draw(4, &TRIANGLE)
    };
    assert_eq!(with(0, 1.0000165).read().0.len(), 1, "a rounded matrix is taken");
    for (i, x) in [(0, 1.00003), (1, 0.00003), (0, -1.0), (0, 0.0), (3, 1.0), (12, f64::NAN), (13, f64::INFINITY)] {
        let refused = with(i, x).refused();
        assert!(refused.contains("scales, shears or mirrors"), "{i} {x}: {refused}");
    }
}

/// Only a file of fills, each followed by its outline, holds several drawings.
#[test]
fn passes_out_of_turn_are_one_drawing() {
    let fill = |s: Written| s.pass(1).draw(4, &TRIANGLE);
    let two = |s: Written| fill(fill(s).pass(0));
    let count = |s: Written| s.read().0.len();
    assert_eq!(count(two(Written::new(UNIT)).pass(0)), 2);
    assert_eq!(count(two(Written::new(UNIT))), 1, "the last has no outline");
    assert_eq!(count(two(Written::new(UNIT).triple(4, [1.; 3])).pass(0)), 1, "something stands before the first");
    assert_eq!(count(fill(Written::new(UNIT)).pass(1).pass(0)), 1);
}

/// The colour and normal in force stay so into the next drawing, those its outline set too, until
/// it sets its own (Dizory's case).
#[test]
fn color_and_normal_last_into_the_next_drawing() {
    let first = || {
        let fill = Written::new(UNIT).pass(1).triple(4, [1., 0., 0.]).triple(2, [0.6, 0., 0.8]).draw(4, &TRIANGLE);
        fill.pass(0).triple(4, [0., 1., 0.]).triple(2, [0., 0.8, 0.6]).pass(1)
    };
    let second = |s: Written| {
        let (objects, _) = s.draw(4, &TRIANGLE).pass(0).read();
        let [a, b] = objects.as_slice() else { panic!("two bodies") };
        assert_eq!((a.color, a.corner_normals[0][0]), (Some([1., 0., 0.]), vec3([0.6, 0., 0.8])));
        assert_eq!(b.corner_normals, [[vec3([0., 0.8, 0.6]); 3]]);
        b.color
    };
    assert_eq!(second(first().triple(4, [0., 0., 1.])), Some([0., 0., 1.]));
    assert_eq!(second(first()), Some([0., 1., 0.]));
}

#[test]
fn the_next_fill_inherits_color_and_normal_independently_from_the_outline() {
    let green = [0., 1., 0.];
    let blue = [0., 0., 1.];
    let normal = [0., 0.8, 0.6];
    for (color, direction) in [(None, None), (Some(blue), None), (None, Some([0., 0., 1.])), (Some(blue), Some([0., 0., 1.]))] {
        let mut s = Written::new(UNIT)
            .pass(1)
            .triple(4, [1., 0., 0.])
            .triple(2, [0.6, 0., 0.8])
            .draw(4, &TRIANGLE)
            .pass(0)
            .triple(4, green)
            .triple(2, normal)
            .draw(1, &TRIANGLE[..2])
            .pass(1);
        if let Some(c) = color {
            s = s.triple(4, c);
        }
        if let Some(n) = direction {
            s = s.triple(2, n);
        }
        let (objects, warnings) = s.draw(4, &TRIANGLE).pass(0).read();
        let [_, second] = objects.as_slice() else { panic!("two drawings") };
        assert!(warnings.is_empty());
        assert_eq!(second.color, Some(color.unwrap_or(green)));
        assert_eq!(second.corner_normals, [[vec3(direction.unwrap_or(normal)); 3]]);
    }
}

#[test]
fn too_many_bodies_from_colors_keep_one_mesh_per_drawing() {
    let mut s = Written::new(UNIT);
    for _ in 0..40 {
        s = s.pass(1);
        for i in 0..256 {
            s = s.triple(4, [i as f32 / 255., 0., 0.]).draw(4, &TRIANGLE);
        }
        s = s.pass(0);
    }
    let (objects, warnings) = s.read();
    assert_eq!(objects.len(), 40);
    assert!(objects.iter().all(|o| o.triangles.len() == 256 && o.color.is_none()));
    assert_eq!(warnings, ["Part: splitting by color would exceed 2048 bodies, so each drawing came in as one body without colors"]);
}

#[test]
fn too_many_drawings_keep_every_triangle_in_one_mesh() {
    let mut s = Written::new(UNIT);
    for _ in 0..10_001 {
        s = s.pass(1).draw(4, &TRIANGLE).pass(0);
    }
    let (objects, warnings) = s.read();
    let [part] = objects.as_slice() else { panic!("one body") };
    assert_eq!((part.name.as_str(), part.triangles.len()), ("Part", 10_001));
    assert_eq!(warnings, ["Part: more than 2048 drawings, so the file came in as one body without colors"]);
}

/// Corners of different colours give no colour, and shades of many colours stay one body.
#[test]
fn mixed_and_countless_colors_make_no_body_each() {
    let mixed = Written::new(UNIT).triple(4, [1., 0., 0.]).draw(4, &TRIANGLE);
    let mut mixed = mixed;
    mixed.0.extend([0, 4, 0, 0, 0]);
    let mixed = mixed.triple(3, [5., 0., 0.]).triple(4, [0., 1., 0.]).triple(3, [6., 0., 0.]).triple(3, [5., 1., 0.]);
    let mixed = {
        let mut m = mixed;
        m.0.push(1);
        m
    };
    let (objects, _) = mixed.read();
    assert_eq!(
        objects.iter().map(|o| (o.name.as_str(), o.color)).collect::<Vec<_>>(),
        [("Part #FF0000", Some([1., 0., 0.])), ("Part (no color)", None)]
    );
    let shades = (0..=MAX_COLORS).fold(Written::new(UNIT), |s, i| s.triple(4, [(i % 256) as f32 / 255., (i / 256) as f32, 0.]).draw(4, &TRIANGLE));
    let (objects, warnings) = shades.read();
    assert_eq!((objects.len(), objects[0].color, objects[0].triangles.len()), (1, None, MAX_COLORS + 1));
    assert!(warnings[0].contains("has 257 colors"), "{warnings:?}");
}

/// Zeros are passed over only before the plane that ends the last outline.
#[test]
fn padding_is_passed_over_at_the_end_of_an_outline_only() {
    let pad = |mut s: Written, n: usize| {
        s.0.extend(vec![0; n]);
        s
    };
    let drawn = || Written::new(UNIT).pass(1).draw(4, &TRIANGLE);
    assert_eq!(pad(drawn().pass(0), 9).plane().read().0.len(), 1);
    assert_eq!(drawn().plane().pass(0).plane().read().0.len(), 1);
    pad(drawn(), 9).plane().refused();
    pad(drawn().pass(0), 17).plane().refused();
    pad(drawn().pass(0), 9).plane().plane().refused();
}

/// A broken file is refused with a reason: cut anywhere, of another kind, or with records that
/// don't belong.
#[test]
fn a_broken_file_is_refused() {
    let whole = Written::new(UNIT).triple(4, [1.; 3]).triple(2, [0., 0., 1.]).draw(4, &TRIANGLE);
    assert_eq!(whole.read().0.len(), 1);
    for end in 0..whole.0.len() {
        let e = read_osd(&whole.0[..end], "Part").unwrap_err().to_string();
        assert!(e.starts_with("the OSD file can't be read: "), "{end}: {e}");
    }
    let and = |more: &[u8]| Written([whole.0.as_slice(), more].concat()).refused();
    assert!(and(&[255]).contains("unknown record 255"));
    assert!(and(&[1]).contains("unknown record 1"));
    assert!(and(&[0, 9, 0, 0, 0]).contains("unknown primitive 9"));
    assert!(and(&[7]).contains("a second placement"));
    let nan = Written::new(UNIT).draw(4, &[[f32::NAN; 3]; 3]).refused();
    assert!(nan.contains("no number"), "{nan}");
    assert!(Written::new(UNIT).draw(4, &TRIANGLE[..2]).refused().contains("without all its corners"));
    assert!(Written::new(UNIT).pass(1).pass(0).refused().contains("no triangles"));
    assert!(Written::new(UNIT).draw(5, &TRIANGLE[..2]).refused().contains("no triangles"));
    let mut other = whole.0.clone();
    other[43] = b'1';
    other[41] = b'3';
    assert!(read_osd(&other, "Part").unwrap_err().to_string().contains("no SprutCAM drawing"));
}
