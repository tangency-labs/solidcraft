//! What an [`ExportModel`] becomes in cadmpeg's neutral model and in the files cadmpeg writes:
//! models built by hand from boxes and a cylinder, with the values the design's own readers give
//! (the design's walk, shown placements, looks) written out.

use std::collections::{HashMap, HashSet};

use solidcraft_doc::appearance::Look;
use solidcraft_doc::{IDENTITY, MAX_PLACEMENT_DEPTH};
use solidcraft_values::Vec3;

use super::*;
use crate::export_build::{self, Writes};

/// The mesh the design is drawn with for `body`, as io makes it.
fn mesh_of(body: &solidcraft_kernel::Body) -> Result<solidcraft_geom::Mesh, String> {
    body.mesh(&solidcraft_kernel::MeshTolerance::chord(body.size() * 2e-4)).map_err(|e| e.to_string())
}

/// A 10 × 20 × 30 mm box with its corner at `at`.
fn block(at: Vec3) -> solidcraft_kernel::Body {
    solidcraft_kernel::box_solid(at, at + Vec3::new(10.0, 20.0, 30.0)).unwrap()
}

fn body(name: &str, body: &solidcraft_kernel::Body) -> ExportBody {
    ExportBody {
        name: name.into(),
        definition: name.into(),
        is_mesh: body.is_mesh(),
        record: solidcraft_kernel::brep_body(body).map_err(|e| e.to_string()),
        mesh: Some(mesh_of(body)),
        offset: None,
        source_transform: IDENTITY,
        look: None,
        colour: None,
        opacity: 1.0,
        face_looks: Vec::new(),
    }
}

fn shown(b: ExportBody) -> ShownBody {
    ShownBody { body: b, hidden: false }
}

/// A model of the bodies `shown` (the whole design, with no components).
pub(crate) fn flat(name: &str, shown: Vec<ShownBody>) -> ExportModel {
    ExportModel {
        name: name.into(),
        whole: true,
        shown: Ok(shown),
        structure: None,
        physics: None,
        surfaces: Vec::new(),
        decals: Vec::new(),
        optics: Vec::new(),
    }
}

fn options(name: &str) -> ExportOptions {
    ExportOptions { name: name.into(), ..Default::default() }
}

/// `model` as CADIR for OpenUSD, as `export` builds it.
fn cadir(model: &ExportModel) -> export_build::Built {
    export_build::design_for(model, &options("design.usda"), &model.surfaces, &model.decals, "design", Writes::USD).unwrap()
}

fn placement(id: u64, component: u64, parent: u64, name: &str) -> ExportPlacement {
    ExportPlacement { id, component, parent, name: name.into(), transform: IDENTITY, grounded: false }
}

/// The ids of the galvanometer's frame and needle components, and of its placements: the frame at
/// the root, and the needle placed twice in it.
const FRAME: u64 = 1;
const NEEDLE: u64 = 2;
const FRAME_AT: u64 = 10;
const NEEDLE_AT: [u64; 2] = [11, 12];

/// A frame holding a needle placed twice, one body in each component (named `frame` and
/// `needle`); `hidden` holds the needle placements the view hides, and `hidden_in` how many of
/// the needle's shown placements hide its body.
fn galvanometer(frame: &solidcraft_kernel::Body, needle: &solidcraft_kernel::Body, hidden: &[usize], hidden_in: usize) -> ExportModel {
    let paths: Vec<Vec<u64>> = NEEDLE_AT.iter().map(|n| vec![FRAME_AT, *n]).collect();
    let shown_needles: Vec<Vec<u64>> = paths.iter().enumerate().filter(|(k, _)| !hidden.contains(k)).map(|(_, p)| p.clone()).collect();
    let part = |b: ExportBody, component, hidden_in| Part {
        body: b,
        frame_error: None,
        component,
        hidden_in,
        mass: None,
        collision: Default::default(),
        contact: None,
        closed: true,
    };
    let structure = Structure {
        components: vec![Component { id: FRAME, name: "Frame".into() }, Component { id: NEEDLE, name: "Needle".into() }],
        placements: vec![
            placement(FRAME_AT, FRAME, 0, "Frame:1"),
            placement(NEEDLE_AT[0], NEEDLE, FRAME, "Needle:1"),
            placement(NEEDLE_AT[1], NEEDLE, FRAME, "Needle:2"),
        ],
        parts: vec![part(body("frame", frame), FRAME, 0), part(body("needle", needle), NEEDLE, hidden_in)],
        walked: [vec![], vec![FRAME_AT], paths[0].clone(), paths[1].clone()].into_iter().collect(),
        complete: true,
        shown: HashMap::from([(0, vec![vec![]]), (FRAME, vec![vec![FRAME_AT]]), (NEEDLE, shown_needles)]),
        hidden_placements: hidden.iter().map(|k| paths[*k].clone()).collect(),
        unplaced: None,
    };
    ExportModel { structure: Some(structure), ..flat("Galvanometer", vec![shown(body("frame", frame)), shown(body("needle", needle))]) }
}

/// The two needle placements' paths.
fn needles() -> Vec<Vec<u64>> {
    NEEDLE_AT.iter().map(|n| vec![FRAME_AT, *n]).collect()
}

/// A 2 × 2 RGBA PNG.
fn tiny_png() -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[255u8; 16]).unwrap();
    }
    out
}

/// One box's surface plan: a base-colour image projected along x and y, 10 mm a repeat along x
/// and 20 mm along y, the image's v as stored.
fn box_surface(body: &str) -> SurfacePlan {
    SurfacePlan {
        setup: "Studio".into(),
        definition: body.into(),
        component: 0,
        path: Vec::new(),
        world: body.into(),
        origin: [0.0; 3],
        u: [10.0, 0.0, 0.0],
        v: [0.0, 20.0, 0.0],
        flip_v: false,
        normal_strength: 1.0,
        base_color: Some(SurfaceMap { sha256: "f00d".into(), bytes: std::sync::Arc::from(tiny_png()) }),
        normal: None,
        roughness: None,
        metallic: None,
    }
}

/// `plan` with its base-colour image named `sha`.
fn with_image(mut plan: SurfacePlan, sha: &str) -> SurfacePlan {
    plan.base_color = Some(SurfaceMap { sha256: sha.into(), bytes: std::sync::Arc::from(tiny_png()) });
    plan
}

/// Glass of index `ior`, without absorption, for body `body`.
fn glass(body: &str, ior: f64) -> OpticsPlan {
    OpticsPlan {
        setup: "Glass".into(),
        definition: body.into(),
        component: 0,
        path: Vec::new(),
        world: body.into(),
        ior,
        absorption_per_mm: [0.0; 3],
        thin_sheet: false,
    }
}

/// The OpenPBR transmission properties of the appearances of `built` with optics: each one's index
/// of refraction and base colour.
fn optical(built: &export_build::Built) -> Vec<(Option<f64>, Option<[f64; 4]>)> {
    built
        .ir
        .model
        .appearances
        .iter()
        .filter(|a| a.properties.keys().any(|k| k.as_str().ends_with("transmission_weight")))
        .map(|a| {
            let ior = a.properties.iter().find(|(k, _)| k.as_str() == "ior").map(|(_, v)| v.get());
            (ior, a.base_color.map(|c| [c.r(), c.g(), c.b(), c.a()]))
        })
        .collect()
}

/// A chain of components nested two levels past [`MAX_PLACEMENT_DEPTH`] is written as far as the
/// design's own walk (the display's) reaches it: one occurrence for each placement that walk
/// holds, its deepest one level past the depth, and a warning for the rest.
#[test]
fn placements_are_written_as_deep_as_the_design_walks_them() {
    let one = block(Vec3::ZERO);
    let levels = MAX_PLACEMENT_DEPTH as u64 + 2;
    let mut walked: HashSet<Vec<u64>> = HashSet::from([vec![]]);
    walked.extend((1..=MAX_PLACEMENT_DEPTH as u64 + 1).map(|k| (1..=k).collect::<Vec<u64>>()));
    let structure = Structure {
        components: (1..=levels).map(|k| Component { id: k, name: format!("Level {}", k - 1) }).collect(),
        placements: (1..=levels).map(|k| placement(k, k, k - 1, &format!("Level {}:1", k - 1))).collect(),
        parts: vec![Part {
            body: body("Body1", &one),
            frame_error: None,
            component: 0,
            hidden_in: 0,
            mass: None,
            collision: Default::default(),
            contact: None,
            closed: true,
        }],
        walked: walked.clone(),
        complete: false,
        shown: HashMap::new(),
        hidden_placements: HashSet::new(),
        unplaced: None,
    };
    let model = ExportModel { structure: Some(structure), ..flat("Chain", vec![shown(body("Body1", &one))]) };
    let built = cadir(&model);
    assert_eq!(walked.iter().map(Vec::len).max(), Some(MAX_PLACEMENT_DEPTH + 1));
    // The design's walk holds the root too, which is the root definition, placed by no occurrence.
    assert_eq!(built.ir.model.occurrences.len(), walked.len() - 1, "{:?}", built.warnings);
    assert!(built.warnings.iter().any(|w| w.contains("too large or too deep")), "{:?}", built.warnings);
}

/// A face with a look of its own becomes a triangle group of the mesh bound to its own material;
/// the rest keep the body's. The top face of the 10 × 20 × 30 mm box is the one at z = 30, so
/// every triangle of its group lies there.
#[test]
fn a_face_with_its_own_look_gets_its_own_material() {
    let one = block(Vec3::ZERO);
    let mesh = mesh_of(&one).unwrap();
    let on_top = |t: &[u32; 3]| t.iter().all(|&v| (mesh.positions[v as usize].z - 30.0).abs() < 1e-9);
    let top = mesh.triangles.iter().zip(&mesh.tri_face).find(|(t, _)| on_top(t)).map(|(_, f)| *f).unwrap();
    let mut red = Look::custom([255, 0, 0], 1.0);
    red.name = "Red".into();
    let mut b = body("Body1", &one);
    b.look = Some(Look::custom([200, 200, 200], 1.0));
    b.face_looks = vec![(top as usize, red)];
    let built = cadir(&flat("Box", vec![shown(b)]));
    let model_ir = &built.ir.model;
    let t = &model_ir.tessellations[0];
    let groups = t.triangle_groups();
    let top = groups.iter().find(|g| g.source_id.is_some()).unwrap_or_else(|| panic!("no face group: {groups:?}"));
    let (points, triangles) = (t.vertices(), t.triangles());
    for &i in &top.triangles {
        for &v in &triangles[i as usize] {
            assert!((points[v as usize].get().z - 30.0).abs() < 1e-9, "a triangle of the face's group is off the top face");
        }
    }
    // The top face is two triangles at least, and the other five faces are not in its group.
    assert!(top.triangles.len() >= 2 && top.triangles.len() < triangles.len());
    let red = model_ir.appearances.iter().find(|a| a.name.as_deref() == Some("Red")).unwrap();
    let bound = |pick: fn(&cadmpeg_ir::appearance::AppearanceTarget) -> bool| {
        model_ir.appearance_bindings.iter().filter(|b| b.appearance == red.id && pick(&b.target.entity)).count()
    };
    use cadmpeg_ir::appearance::AppearanceTarget as T;
    assert_eq!(bound(|t| matches!(t, T::TriangleGroup { .. })), 1);
    assert_eq!(bound(|t| matches!(t, T::Face(_))), 0);
}

/// Placements of a component the design does not have are left out once, and the rest keep their
/// order among their parent's children: a damaged design with many of them under a part placed
/// twice still finishes, the needles in the order the design gives them (CADIR 11 places a
/// component's children in its definition's list, so a placement left out leaves no gap).
#[test]
fn placements_of_missing_components_keep_the_others_order() {
    let (frame, needle) = (block(Vec3::ZERO), block(Vec3::new(5.0, 0.0, 0.0)));
    let mut model = galvanometer(&frame, &needle, &[], 0);
    let structure = model.structure.as_mut().unwrap();
    let missing = |i: u64, parent: u64| placement(u64::MAX - i, u64::MAX - i, parent, &format!("Missing {i}"));
    // One before the needles in their frame, and many under the needle placed twice.
    structure.placements.insert(1, missing(0, FRAME));
    structure.placements.extend((1..5_000).map(|i| missing(i, NEEDLE)));
    let built = cadir(&model);
    let occurrences = &built.ir.model.occurrences;
    assert!(occurrences.iter().all(|o| !o.name.as_deref().unwrap_or("").starts_with("Missing")));
    // Each frame placement's needles, in the order the design gives them.
    let name = |id: &cadmpeg_ir::ids::OccurrenceId| occurrences.iter().find(|o| o.id == *id).and_then(|o| o.name.clone()).unwrap_or_default();
    let lists: Vec<Vec<String>> = built
        .ir
        .model
        .product_definitions
        .iter()
        .map(|d| d.occurrences.iter().map(name).filter(|n| n.starts_with("Needle")).collect::<Vec<_>>())
        .filter(|l| !l.is_empty())
        .collect();
    assert!(!lists.is_empty() && lists.iter().all(|l| l == &["Needle:1", "Needle:2"]), "{lists:?}");
}

/// With physics, a frame placed twice grounds its grounded needle in both placements, as the
/// design does, and every placement of a part with mass is a rigid body, joined or not: the two
/// frames and the four needles. Each frame placement places its own needles, so the written
/// OpenUSD file holds a fixed joint for each, on two different needle prims.
#[test]
fn physics_grounds_every_placement_and_makes_each_placement_a_rigid_body() {
    let (frame, needle) = (block(Vec3::ZERO), block(Vec3::new(5.0, 0.0, 0.0)));
    let mut model = galvanometer(&frame, &needle, &[], 0);
    let second_frame_at = 13;
    let structure = model.structure.as_mut().unwrap();
    structure.placements.push(placement(second_frame_at, FRAME, 0, "Frame:2"));
    // Only the first needle placement is grounded.
    structure.placements.iter_mut().filter(|p| p.component == NEEDLE).take(1).for_each(|p| p.grounded = true);
    structure.walked.extend(needles().into_iter().map(|p| std::iter::once(second_frame_at).chain(p.into_iter().skip(1)).collect::<Vec<u64>>()));
    structure.walked.insert(vec![second_frame_at]);
    let mass = BodyMass { mass: 1.0, centre: Vec3::ZERO, inertia: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };
    structure.parts.iter_mut().for_each(|p| p.mass = Some(Ok(Some(mass))));
    model.physics = Some(ExportPhysics { joints: Vec::new(), links: Vec::new() });
    let options = ExportOptions { physics: true, ..options("design.usda") };
    let built = export_build::design_for(&model, &options, &[], &[], "design", Writes::USD).unwrap();
    let grounded = built.ir.design.features.iter().filter(|j| j.name.as_deref().is_some_and(|r| r.ends_with(" grounded"))).count();
    assert_eq!(grounded, 2, "{:?}", built.warnings);
    assert_eq!(built.ir.model.rigid_bodies.len(), 6, "{:?}", built.warnings);
    let usda = String::from_utf8(export(&model, Format::Usd, &options).unwrap().bytes).unwrap();
    let fixed: Vec<&str> = usda.split("def PhysicsFixedJoint").skip(1).collect();
    assert_eq!(fixed.len(), 2, "{usda}");
    let target = |joint: &str| joint.lines().find(|l| l.contains("physics:body0") || l.contains("physics:body1")).map(str::trim).map(str::to_string);
    let targets: std::collections::HashSet<_> = fixed.iter().filter_map(|j| target(j)).collect();
    assert_eq!(targets.len(), 2, "two needle prims: {fixed:?}");
}

/// A hidden placement's image does not count: the needle's shown placement has image B, its
/// hidden one image A, and B is written with no warning.
#[test]
fn the_shown_placements_image_is_written_when_a_hidden_one_differs() {
    let (frame, needle) = (block(Vec3::ZERO), block(Vec3::new(5.0, 0.0, 0.0)));
    let paths = needles();
    let plan = |path: &Vec<u64>, sha: &str| {
        let mut p = with_image(box_surface("needle"), sha);
        p.component = NEEDLE;
        p.path = path.clone();
        p
    };
    let mut model = galvanometer(&frame, &needle, &[0], 0);
    model.surfaces = vec![plan(&paths[0], "aaaa"), plan(&paths[1], "bbbb")];
    let built = cadir(&model);
    assert!(!built.warnings.iter().any(|w| w.contains("different images")), "{:?}", built.warnings);
    let assets: Vec<&str> = built.ir.model.assets.iter().map(|a| a.id.as_str()).collect();
    assert!(assets.iter().any(|a| a.ends_with("bbbb")) && !assets.iter().any(|a| a.ends_with("aaaa")), "{assets:?}");
}

/// Two placements with the same base colour and different half-strength normal maps, which are
/// left out of both, share the base colour.
#[test]
fn normal_maps_left_out_do_not_tell_placements_apart() {
    let (frame, needle) = (block(Vec3::ZERO), block(Vec3::new(5.0, 0.0, 0.0)));
    let plan = |path: &Vec<u64>, normal: &str| {
        let mut p = box_surface("needle");
        p.component = NEEDLE;
        p.path = path.clone();
        p.normal_strength = 0.5;
        p.normal = Some(SurfaceMap { sha256: normal.into(), bytes: std::sync::Arc::from(tiny_png()) });
        p
    };
    let paths = needles();
    let mut model = galvanometer(&frame, &needle, &[], 0);
    model.surfaces = vec![plan(&paths[0], "n1"), plan(&paths[1], "n2")];
    let built = cadir(&model);
    assert!(!built.warnings.iter().any(|w| w.contains("different images")), "{:?}", built.warnings);
    assert!(built.ir.model.assets.iter().any(|a| a.id.as_str().ends_with("f00d")), "{:?}", built.warnings);
}

/// Two bodies of colours (imported red and blue) and no look of their own.
fn coloured_pair(boxes: &[solidcraft_kernel::Body; 2]) -> ExportModel {
    let coloured = |name: &str, body_: &solidcraft_kernel::Body, colour| {
        let mut b = body(name, body_);
        b.colour = Some(colour);
        shown(b)
    };
    flat("Pair", vec![coloured("Body1", &boxes[0], [1.0, 0.0, 0.0]), coloured("Body2", &boxes[1], [0.0, 0.0, 1.0])])
}

/// Two bodies with no look of their own, one imported red and one blue, given the same roughness
/// image, keep their own colours: two textured appearances, not one.
#[test]
fn bodies_of_different_colours_with_one_image_keep_their_colours() {
    let boxes = [block(Vec3::ZERO), block(Vec3::new(50.0, 0.0, 0.0))];
    let mut model = coloured_pair(&boxes);
    model.surfaces = ["Body1", "Body2"]
        .iter()
        .map(|b| {
            let mut p = box_surface(b);
            p.roughness = p.base_color.take();
            p
        })
        .collect();
    let built = cadir(&model);
    let textured: Vec<_> = built.ir.model.appearances.iter().filter(|a| !a.textures.is_empty()).map(|a| a.base_color).collect();
    assert_eq!(textured.len(), 2, "{textured:?}");
    assert_ne!(textured[0], textured[1], "{textured:?}");
}

/// The pictures shown on the model are written with the whole design only: a picture belongs to
/// no body, so an export of chosen bodies cannot tell its own from another body's, and leaves them
/// out with a warning.
#[test]
fn chosen_bodies_leave_the_pictures_out() {
    let one = block(Vec3::ZERO);
    let corners = [[0.0, 0.0, 30.0], [10.0, 0.0, 30.0], [10.0, 5.0, 30.0], [0.0, 5.0, 30.0]];
    let image = SurfaceMap { sha256: "f00d".into(), bytes: std::sync::Arc::from(tiny_png()) };
    let decals = vec![DecalPlan { name: "Logo".into(), component: 0, local: corners, world: corners, image }];
    // A picture has no exact shape: it is a mesh of the design's root, under its own name.
    let logo = |built: &export_build::Built| mesh_names(&built.ir).contains(&"Logo".to_string());
    let mut model = flat("Box", vec![shown(body("Body1", &one))]);
    model.decals = decals;
    let all = cadir(&model);
    assert!(logo(&all), "{:?}", all.warnings);
    model.whole = false;
    let chosen = cadir(&model);
    assert!(!logo(&chosen));
    assert!(chosen.warnings.iter().any(|w| w.contains("pictures shown on the model are not written")), "{:?}", chosen.warnings);
}

/// A hidden placement's optics do not count: the needle's shown placement is glass of index
/// 1.52, its hidden one 1.33, and 1.52 is written with no warning.
#[test]
fn the_shown_placements_optics_are_written_when_a_hidden_one_differs() {
    let (frame, needle) = (block(Vec3::ZERO), block(Vec3::new(5.0, 0.0, 0.0)));
    let paths = needles();
    let plan = |path: &Vec<u64>, ior: f64| {
        let mut p = glass("needle", ior);
        p.component = NEEDLE;
        p.path = path.clone();
        p
    };
    let mut model = galvanometer(&frame, &needle, &[0], 0);
    model.optics = vec![plan(&paths[0], 1.33), plan(&paths[1], 1.52)];
    let built = cadir(&model);
    assert!(!built.warnings.iter().any(|w| w.contains("different optics")), "{:?}", built.warnings);
    let iors: Vec<Option<f64>> = optical(&built).into_iter().map(|(ior, _)| ior).collect();
    assert_eq!(iors, [Some(1.52)], "{:?}", built.warnings);
}

/// Two bodies with no look of their own, one imported red and one blue, given the same optics,
/// keep their own colours: two glass appearances, not one.
#[test]
fn bodies_of_different_colours_with_one_glass_keep_their_colours() {
    let boxes = [block(Vec3::ZERO), block(Vec3::new(50.0, 0.0, 0.0))];
    let mut model = coloured_pair(&boxes);
    model.optics = vec![glass("Body1", 1.5), glass("Body2", 1.5)];
    let built = cadir(&model);
    let colours: Vec<Option<[f64; 4]>> = optical(&built).into_iter().map(|(_, c)| c).collect();
    assert_eq!(colours.len(), 2, "{colours:?}");
    assert_ne!(colours[0], colours[1], "{colours:?}");
}

/// A Rhino file as cadmpeg reads it back.
fn rhino_model(bytes: &[u8]) -> cadmpeg_ir::document::CadIr {
    let (format, decoded) = crate::decode::decode("x.3dm", "3dm", bytes, &["rhino"], DEFAULT_MAX_BYTES).unwrap();
    assert_eq!(format, "rhino");
    decoded.into_parts().0
}

/// The bodies of an OpenUSD file as each reader names them: as B-rep records and as meshes.
fn names_read(bytes: &[u8]) -> [Vec<String>; 2] {
    let read = crate::import(bytes, Format::Usd, &crate::ImportOptions { meshes: true, ..crate::ImportOptions::new("design.usda") }).unwrap();
    let meshes = read.meshes.unwrap().unwrap().meshes.into_iter().map(|m| m.name).collect();
    [read.records.bodies.iter().map(|b| b.name.clone()).collect(), meshes].map(|mut names: Vec<String>| {
        names.sort();
        names
    })
}

/// The prims of an OpenUSD text file that are not a part of another's shape or look, in order.
fn prims(usda: &str) -> Vec<&str> {
    let named =
        |l: &str| ["def Xform \"", "def Mesh \""].iter().any(|kind| l.starts_with(kind)) && l != "def Mesh \"Mesh\"" && l != "def Mesh \"Mesh\" (";
    usda.lines().map(str::trim).filter(|l| named(l)).filter_map(|l| l.split('"').nth(1)).collect()
}

/// A body's whole name reaches an OpenUSD file and comes back, for a solid and for a mesh, in the
/// design itself: as the display name of the prim, whose own name is letters, digits and
/// underscores. A body whose name is a prim name as it is has no display name.
#[test]
fn a_body_keeps_its_whole_name_through_open_usd() {
    let solid = block(Vec3::new(0.0, 0.0, 0.0));
    let made = mesh_of(&solid).unwrap();
    let mesh = solidcraft_kernel::mesh_body(&made.positions, &made.triangles).unwrap();
    let names = ["My Box", "Box (2)", "2nd-Größe", "My_Box", "plain", "Scan 1"];
    let bodies = names.iter().map(|n| shown(body(n, if *n == "Scan 1" { &mesh } else { &solid }))).collect();
    let usda = String::from_utf8(export(&flat("Design", bodies), Format::Usd, &options("design.usda")).unwrap().bytes).unwrap();
    // The prims a body has, in the design's order, not one more.
    assert_eq!(prims(&usda), ["Design", "My_Box", "Box__2_", "_2nd_Gr__e", "My_Box_1", "plain", "Scan_1"], "{usda}");
    assert!(usda.contains("displayName = \"My Box\"") && !usda.contains("displayName = \"plain\""), "{usda}");
    let mut want = names.map(String::from).to_vec();
    want.sort();
    assert_eq!(names_read(usda.as_bytes()), [want.clone(), want]);

    let plain = flat("Design", vec![shown(body("plain", &solid)), shown(body("other", &solid))]);
    let usda = String::from_utf8(export(&plain, Format::Usd, &options("design.usda")).unwrap().bytes).unwrap();
    assert!(!usda.contains("displayName"), "{usda}");
}

/// The bodies of components keep their whole names too: several in one component, and the body of
/// a part placed twice, which both placements show.
#[test]
fn component_bodies_keep_their_whole_names_through_open_usd() {
    let solid = block(Vec3::new(0.0, 0.0, 0.0));
    let mut model = galvanometer(&solid, &solid, &[], 0);
    let structure = model.structure.as_mut().unwrap();
    structure.parts[0].body = body("Frame, left", &solid);
    let second = Part {
        body: body("Frame, right", &solid),
        frame_error: None,
        component: FRAME,
        hidden_in: 0,
        mass: None,
        collision: Default::default(),
        contact: None,
        closed: true,
    };
    structure.parts.insert(1, second);
    structure.parts[2].body = body("Needle tip", &solid);
    let usda = export(&model, Format::Usd, &options("design.usda")).unwrap().bytes;
    let [solids, meshes] = names_read(&usda);
    let text = String::from_utf8(usda).unwrap();
    assert_eq!(solids, ["Frame, left", "Frame, right", "Needle tip", "Needle tip"], "{text}");
    assert_eq!(meshes, ["Frame, left", "Frame, right", "Needle tip"], "{text}");
}

/// The prim name made from a name, as cadmpeg writes it.
#[test]
fn a_prim_name_is_letters_digits_and_underscores() {
    assert_eq!(["My Part", "2 (b)", "", "a_1"].map(crate::usd_names::prim_name), ["My_Part", "_2__b_", "_", "a_1"]);
}

/// A body exports to Rhino as an exact solid named after the body.
#[test]
fn a_box_exports_to_rhino_named_after_the_body() {
    let one = block(Vec3::ZERO);
    let exported = export(&flat("Block", vec![shown(body("Body1", &one))]), Format::Rhino, &options("block.3dm")).unwrap();
    assert!(exported.bytes.starts_with(b"3D Geometry File Format "), "{:?}", exported.bytes.get(..32));
    assert!(exported.warnings.is_empty(), "{:?}", exported.warnings);
    let ir = rhino_model(&exported.bytes);
    let names: Vec<_> = ir.geometry.bodies.iter().filter_map(|b| b.name.clone()).collect();
    assert_eq!(names, vec!["Body1".to_string()]);
}

/// A 12 × 12 × 6 mm block at x = 74 mm whose far side bulges as a cubic: that side is scx's
/// extrusion of a spline, which scx writes as CADIR's procedural linear sweep with no solved
/// cache, and cadmpeg's Rhino writer builds no NURBS form for such a surface ("its surface has
/// no solved form", cadmpeg-codec-rhino 0.7.3 writer/convert.rs `face_surface`), so Rhino cannot
/// take its exact shape. (A sphere is no longer such a body: cadmpeg 0.7.3 writes a sphere's
/// faces as NURBS patches wherever their pcurves span their parameters, as scx's do.)
fn swept_spline() -> solidcraft_kernel::Body {
    use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};
    let v = Vec2::new;
    let region = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line { a: v(74.0, -6.0), b: v(86.0, -6.0) },
                Seg2::Cubic { p0: v(86.0, -6.0), p1: v(90.0, -2.0), p2: v(82.0, 2.0), p3: v(86.0, 6.0) },
                Seg2::Line { a: v(86.0, 6.0), b: v(74.0, 6.0) },
                Seg2::Line { a: v(74.0, 6.0), b: v(74.0, -6.0) },
            ],
        },
        holes: vec![],
    };
    solidcraft_kernel::extrude_planar_regions(&Plane::XY, &[region], -3.0, 3.0).unwrap()
}

/// A body's look is its colour in the Rhino file, sRGB as SolidCraft keeps it (a Rhino colour is
/// the bytes themselves). A cylinder is written exactly (cadmpeg 0.7.1 writes cylinder faces to
/// Rhino), with its colour; a body Rhino cannot take exactly ([`swept_spline`]) is written as its
/// mesh, and that mesh spans the body: its exact box, within the mesh's chord.
#[test]
fn rhino_export_keeps_colours_and_writes_a_sphere_as_its_mesh() {
    let one = block(Vec3::ZERO);
    let cylinder = solidcraft_kernel::cylinder(Vec3::new(40.0, 0.0, 0.0), Vec3::Z, 6.0, 15.0).unwrap();
    let swept = swept_spline();
    let bbox = solidcraft_kernel::measure(&swept).unwrap().bbox;
    let look = |rgb| Some(Look::custom(rgb, 1.0));
    let (mut a, mut b, mut c) = (body("Body1", &one), body("Body2", &swept), body("Body3", &cylinder));
    (a.look, b.look, c.look) = (look([255, 128, 0]), look([0, 64, 255]), look([0, 255, 0]));
    let exported = export(&flat("Parts", vec![shown(a), shown(b), shown(c)]), Format::Rhino, &options("parts.3dm")).unwrap();
    let ir = rhino_model(&exported.bytes);
    let colour = |name: &str| {
        let body = ir.geometry.bodies.iter().find(|b| b.name.as_deref() == Some(name)).unwrap_or_else(|| panic!("{name} is exact"));
        let c = body.color.unwrap();
        [c.r(), c.g(), c.b(), c.a()]
    };
    assert_eq!(colour("Body1"), [1.0, 128.0 / 255.0, 0.0, 1.0]);
    assert_eq!(colour("Body3"), [0.0, 1.0, 0.0, 1.0]);
    let [mesh] = ir.model.tessellations.as_slice() else { panic!("one mesh: {}", ir.model.tessellations.len()) };
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in mesh.vertices() {
        let p = p.get();
        for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    for (got, want) in lo.iter().chain(&hi).zip([bbox.min.x, bbox.min.y, bbox.min.z, bbox.max.x, bbox.max.y, bbox.max.z]) {
        // Within the mesh's chord tolerance (2e-4 of the body's diagonal, under 20 mm).
        assert!((got - want).abs() < 0.01, "{lo:?} {hi:?}");
    }
}

/// A hidden body Rhino writes as its exact shape is hidden in the file; a hidden body Rhino cannot
/// take exactly ([`swept_spline`]), which cadmpeg's Rhino writer writes as a mesh with no
/// visibility, is said to be written shown.
#[test]
fn a_hidden_body_rhino_writes_as_a_mesh_is_said_to_be_shown() {
    let one = block(Vec3::ZERO);
    let swept = swept_spline();
    let hidden = |name, b| ShownBody { hidden: true, ..shown(body(name, b)) };
    let model = flat("Parts", vec![hidden("Body1", &one), hidden("Body2", &swept)]);
    let exported = export(&model, Format::Rhino, &options("parts.3dm")).unwrap();
    let said = |name: &str| exported.warnings.iter().any(|w| w.starts_with(&format!("{name}: hidden, but written shown")));
    assert!(said("Body2"), "{:?}", exported.warnings);
    assert!(!said("Body1"), "{:?}", exported.warnings);
    let ir = rhino_model(&exported.bytes);
    let block = ir.geometry.bodies.iter().find(|b| b.name.as_deref() == Some("Body1")).unwrap();
    assert_eq!(block.visible, Some(false));
}

/// The names of the meshes that are geometry of their own (of a definition, not of a body).
fn mesh_names(ir: &cadmpeg_ir::document::CadIr) -> Vec<String> {
    use cadmpeg_ir::tessellation::Meshed;
    let name = |of: &Meshed| match of {
        Meshed::Definition { name, .. } => name.as_ref().map(|n| n.as_str().to_string()),
        _ => None,
    };
    ir.model.tessellations.iter().filter_map(|t| name(&t.of)).collect()
}

/// A meshes-only OpenUSD file holds every body's mesh, with its name and its look: cadmpeg's
/// writer writes a mesh bound to a body only beside the body's exact shape, so each is a mesh of
/// its component. The needle, placed twice, is written once and referenced.
#[test]
fn a_meshes_only_export_writes_every_body_with_its_look() {
    let (frame, needle) = (block(Vec3::ZERO), block(Vec3::new(5.0, 0.0, 0.0)));
    let mut model = galvanometer(&frame, &needle, &[], 0);
    let mut red = Look::custom([255, 0, 0], 1.0);
    red.name = "Red".into();
    model.structure.as_mut().unwrap().parts[1].body.look = Some(red);
    let options = ExportOptions { meshes_only: true, ..options("design.usda") };
    let built = export_build::design_for(&model, &options, &[], &[], "design", Writes::USD).unwrap();
    assert_eq!(mesh_names(&built.ir), ["frame", "needle"]);
    assert!(built.ir.geometry.bodies.is_empty(), "no body record without an exact shape");
    let written = export(&model, Format::Usd, &options).unwrap();
    let usda = String::from_utf8(written.bytes).unwrap();
    assert!(written.warnings.is_empty(), "{:?}", written.warnings);
    assert_eq!(usda.matches("def Mesh \"").count(), 2, "{usda}");
    assert!(usda.contains("def Mesh \"frame\"") && usda.contains("def Mesh \"needle\""), "{usda}");
    let needle = usda.split("def Mesh \"needle\"").nth(1).unwrap();
    assert!(needle.contains("rel material:binding = ") && needle.contains("/Looks/Red>"), "{usda}");
}

/// A body hidden in every shown placement stays hidden in a meshes-only file, also when it is named
/// as its placement, where cadmpeg's writer writes the two as one mesh.
#[test]
fn a_hidden_body_of_a_meshes_only_export_stays_hidden() {
    let (frame, needle) = (block(Vec3::ZERO), block(Vec3::new(5.0, 0.0, 0.0)));
    for name in ["frame", "Frame:1"] {
        let mut model = galvanometer(&frame, &needle, &[], 0);
        let structure = model.structure.as_mut().unwrap();
        structure.placements.retain(|p| p.component == FRAME);
        structure.walked = [vec![], vec![FRAME_AT]].into_iter().collect();
        structure.parts.truncate(1);
        structure.parts[0].body.definition = name.into();
        structure.parts[0].hidden_in = 1;
        let options = ExportOptions { meshes_only: true, ..options("design.usda") };
        let usda = String::from_utf8(export(&model, Format::Usd, &options).unwrap().bytes).unwrap();
        assert_eq!(usda.matches("def Mesh \"").count(), 1, "{usda}");
        assert!(usda.contains("token visibility = \"invisible\""), "{name}: {usda}");
    }
}

/// In a meshes-only physics file each collider is on its body's mesh, as beside an exact shape:
/// the frame's hull and the needle's box, the needle's once for its two placements; a body that
/// collides as nothing has none.
#[test]
fn a_meshes_only_export_keeps_its_colliders_on_the_meshes() {
    let (frame, needle) = (block(Vec3::ZERO), block(Vec3::new(5.0, 0.0, 0.0)));
    let mut model = galvanometer(&frame, &needle, &[], 0);
    model.structure.as_mut().unwrap().parts[1].collision = solidcraft_doc::CollisionShape::Box;
    model.physics = Some(ExportPhysics { joints: Vec::new(), links: Vec::new() });
    let options = ExportOptions { physics: true, meshes_only: true, ..options("design.usda") };
    let written = |model: &ExportModel| {
        let out = export(model, Format::Usd, &options).unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        String::from_utf8(out.bytes).unwrap()
    };
    let usda = written(&model);
    let mesh = |name: &str| {
        let at = usda.find(&format!("def Mesh \"{name}\"")).unwrap_or_else(|| panic!("{name}: {usda}"));
        usda[at..].split("def ").nth(1).unwrap().to_string()
    };
    for (name, shape) in [("frame", "convexHull"), ("needle", "boundingCube")] {
        let mesh = mesh(name);
        assert!(mesh.contains("\"PhysicsCollisionAPI\"") && mesh.contains("\"PhysicsMeshCollisionAPI\""), "{usda}");
        assert!(mesh.contains(&format!("physics:approximation = \"{shape}\"")), "{usda}");
    }
    assert_eq!(usda.matches("\"PhysicsCollisionAPI\"").count(), 2, "{usda}");
    model.structure.as_mut().unwrap().parts[1].collision = solidcraft_doc::CollisionShape::None;
    assert_eq!(written(&model).matches("\"PhysicsCollisionAPI\"").count(), 1);
}

/// An open surface that no shape was chosen for has no collider, with a warning saying so: its
/// hull would fill the space it stands around. A box chosen for it stays.
#[test]
fn an_open_surface_collides_only_as_a_shape_chosen_for_it() {
    use solidcraft_doc::CollisionShape as Shape;
    let (frame, needle) = (block(Vec3::ZERO), block(Vec3::new(5.0, 0.0, 0.0)));
    let mut model = galvanometer(&frame, &needle, &[], 0);
    model.physics = Some(ExportPhysics { joints: Vec::new(), links: Vec::new() });
    let options = ExportOptions { physics: true, ..options("design.usda") };
    for (shape, colliders) in [(Shape::Auto, 1), (Shape::Mesh, 1), (Shape::Box, 2), (Shape::Sphere, 2), (Shape::Cylinder, 2), (Shape::None, 1)] {
        let part = &mut model.structure.as_mut().unwrap().parts[1];
        (part.collision, part.closed) = (shape, false);
        let out = export(&model, Format::Usd, &options).unwrap();
        let usda = String::from_utf8(out.bytes).unwrap();
        assert_eq!(usda.matches("\"PhysicsCollisionAPI\"").count(), colliders, "{shape:?}: {usda}");
        let said = out.warnings.iter().any(|w| w.starts_with("needle: not a closed solid: it has no collision"));
        assert_eq!(said, matches!(shape, Shape::Auto | Shape::Mesh), "{shape:?}: {:?}", out.warnings);
    }
}

/// A body with an exact B-rep whose display mesh cannot be made is written as its B-rep alone,
/// with a warning naming it; the meshes' size cap stays fatal, and so does a failed mesh of a body
/// with no exact shape, which has nothing else to be written as.
#[test]
fn a_failed_display_mesh_keeps_the_exact_body() {
    use export_build::{Unmeshed, kept_without_mesh};
    let mut warnings = Vec::new();
    let failed = || Err(Unmeshed::Failed("could not be meshed: no face meshed".into()));
    assert!(matches!(kept_without_mesh(failed(), true, "Body1", &mut warnings), Ok(None)));
    assert_eq!(warnings, vec!["Body1: its mesh was not written (could not be meshed: no face meshed), so the file's writer meshes it".to_string()]);
    let e = kept_without_mesh(failed(), false, "Body1", &mut warnings).err();
    assert_eq!(e.as_deref(), Some("Body1: could not be meshed: no face meshed"));
    let large = Err(Unmeshed::TooLarge("Body1: the meshes are too large for the file".into()));
    let e = kept_without_mesh(large, true, "Body1", &mut warnings).err();
    assert_eq!(e.as_deref(), Some("Body1: the meshes are too large for the file"));
    assert_eq!(warnings.len(), 1);
    assert!(kept_without_mesh(Ok(solidcraft_geom::Mesh::default()), false, "Body1", &mut warnings).unwrap().is_some());
}

/// In a meshes-only export, a body whose mesh fails is written as its exact shape, when it has
/// one; a mesh body has none, a mesh that passes the size cap stays fatal, and an export with exact
/// shapes keeps its own rule.
#[test]
fn a_meshes_only_export_falls_back_to_the_exact_shape() {
    use export_build::{Unmeshed, shape_instead};
    let failed = Err(Unmeshed::Failed("no face meshed".into()));
    let large = Err(Unmeshed::TooLarge("too large".into()));
    assert!(shape_instead(&failed, true, false));
    assert!(!shape_instead(&failed, true, true));
    assert!(!shape_instead(&failed, false, false));
    assert!(!shape_instead(&large, true, false));
    assert!(!shape_instead(&Ok(solidcraft_geom::Mesh::default()), true, false));
}

/// cadmpeg's single-precision loss is kept quiet for a mesh beside an exact B-rep, and for a mesh
/// alone whose rounding is within the weld distance; it is said for a mesh alone so far from the
/// origin for its size that its points round past it. A 1 mm triangle at x = 1e9 mm: single
/// precision rounds there to within 1e9 · 2⁻²⁴ ≈ 60 mm, past its weld distance of 1e-6 mm.
#[test]
fn single_precision_is_said_for_a_mesh_alone_that_it_moves() {
    use cadmpeg_ir::ids::BodyId;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationId, TessellationMesh};
    use cadmpeg_ir::topology::{Body, BodyKind, Region};
    let triangle = |at: f64, body: Option<&str>| {
        let positions = vec![Point3::new(at, 0.0, 0.0), Point3::new(at + 1.0, 0.0, 0.0), Point3::new(at, 1.0, 0.0)];
        let lanes = TessellationMesh::from_list_lanes(positions, vec![[0, 1, 2]], None).unwrap();
        let id = TessellationId::try_from("test:model:tessellation#0".to_string()).unwrap();
        let mesh = Tessellation::new(id, lanes, Vec::new()).unwrap();
        match body {
            Some(b) => mesh.with_of(Meshed::Body { body: BodyId::try_from(b.to_string()).unwrap(), faces: Vec::new() }),
            None => mesh,
        }
    };
    // A body with an exact region (a region record naming it), or with none.
    let body = |id: &str, regions: Vec<cadmpeg_ir::ids::RegionId>| {
        let id = BodyId::try_from(id.to_string()).unwrap();
        let regions: Vec<Region> = regions.into_iter().map(|r| Region::new(r, id.clone(), Vec::new())).collect();
        (Body { id, kind: BodyKind::General, transform: None, name: None, color: None, visible: None, unstated: None }, regions)
    };
    let with = |t: Tessellation, b: Option<(Body, Vec<Region>)>| {
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        ir.model.tessellations.push(t);
        if let Some((b, regions)) = b {
            ir.geometry.bodies.push(b);
            ir.geometry.regions.extend(regions);
        }
        ir
    };
    let region = cadmpeg_ir::ids::RegionId::try_from("test:model:region#0".to_string()).unwrap();
    let rounds = |ir| export_write::mesh_only_rounds(&ir);
    // Alone, near the origin and far from it.
    assert!(!rounds(with(triangle(10.0, None), None)));
    assert!(rounds(with(triangle(1e9, None), None)));
    // A bound mesh of a body with no regions is the body's only geometry too.
    assert!(rounds(with(triangle(1e9, Some("test:model:body#0")), Some(body("test:model:body#0", Vec::new())))));
    // Beside an exact B-rep, the B-rep keeps double precision.
    assert!(!rounds(with(triangle(1e9, Some("test:model:body#0")), Some(body("test:model:body#0", vec![region])))));
}

/// A file name picks OpenUSD's encoding: `.usda` text, `.usdc` and `.usd` binary, `.usdz` a package.
#[test]
fn a_usd_file_name_picks_its_encoding() {
    let target = export_write::usd_target;
    assert_eq!([target("x.usda"), target("x.usdc"), target("x.usd"), target("x.usdz")], [Some("usda"), Some("usdc"), Some("usdc"), Some("usdz")]);
}

/// A shape the writer writes (a box or a cylinder to Rhino) is exported with no mesh given, and one
/// it cannot write ([`swept_spline`] to Rhino) asks for its mesh, listed with every other such body, and
/// is then written as its mesh.
#[test]
fn a_mesh_is_asked_for_only_where_the_shape_cannot_be_written() {
    let one = block(Vec3::ZERO);
    let round = solidcraft_kernel::cylinder(Vec3::new(40.0, 0.0, 0.0), Vec3::Z, 6.0, 15.0).unwrap();
    let swept = swept_spline();
    let meshless = |name: &str, b: &solidcraft_kernel::Body| {
        let mut e = body(name, b);
        e.mesh = None;
        shown(e)
    };
    let written = export(&flat("Block", vec![meshless("Body1", &one), meshless("Body2", &round)]), Format::Rhino, &options("block.3dm")).unwrap();
    assert!(written.warnings.is_empty(), "{:?}", written.warnings);
    let mut model = flat("Parts", vec![meshless("Body1", &swept)]);
    assert!(matches!(export(&model, Format::Rhino, &options("parts.3dm")), Err(ExchangeError::MeshesWanted(w)) if w == [0]));
    model.shown.as_mut().unwrap()[0].body.mesh = Some(mesh_of(&swept));
    let exported = export(&model, Format::Rhino, &options("parts.3dm")).unwrap();
    assert!(exported.warnings.iter().any(|w| w.starts_with("Body1: written as its mesh only")), "{:?}", exported.warnings);
    let many = flat("Parts", vec![meshless("Body1", &one), meshless("Body2", &swept), meshless("Body3", &swept)]);
    assert!(matches!(export(&many, Format::Rhino, &options("parts.3dm")), Err(ExchangeError::MeshesWanted(w)) if w == [1, 2]));
}

/// A grounded part placed off the origin is fixed where it is: the fixed joint's world side is the
/// part's world placement (here 100 mm along x), so its two frames coincide at the joint's zero.
#[test]
fn a_grounded_part_is_fixed_where_it_is_placed() {
    let (frame, needle) = (block(Vec3::ZERO), block(Vec3::new(5.0, 0.0, 0.0)));
    let mut model = galvanometer(&frame, &needle, &[], 0);
    let structure = model.structure.as_mut().unwrap();
    for p in structure.placements.iter_mut().filter(|p| p.component == FRAME) {
        // Column-major: the fourth column is the move.
        let along_x = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
        p.transform = solidcraft_doc::mat_mul(&along_x, &p.transform);
        p.grounded = true;
    }
    let mass = BodyMass { mass: 1.0, centre: Vec3::ZERO, inertia: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };
    structure.parts.iter_mut().for_each(|p| p.mass = Some(Ok(Some(mass))));
    model.physics = Some(ExportPhysics { joints: Vec::new(), links: Vec::new() });
    let options = ExportOptions { physics: true, ..options("design.usda") };
    let built = export_build::design_for(&model, &options, &[], &[], "design", Writes::USD).unwrap();
    let joint = built.ir.design.features.iter().find(|j| j.name.as_deref().is_some_and(|r| r.ends_with(" grounded"))).unwrap();
    let cadmpeg_ir::design::feature::FeatureOperation::Joint(j) = &joint.definition.operation else { panic!("not a joint") };
    let cadmpeg_ir::design::ops::shared::JointConnector::Frame(world) = &j.connectors[1] else { panic!("not a frame") };
    let origin = world.resolved.as_ref().unwrap().origin.get();
    assert!((origin.x - 100.0).abs() < 1e-9 && origin.y.abs() < 1e-9 && origin.z.abs() < 1e-9, "{origin:?}");
}

/// A subassembly placed on two paths, one of them past the design's walk: the written placements
/// are the walked paths alone. Each frame placement places its own needles, so the deep frame,
/// left out, takes none of the shallow frame's into the file.
#[test]
fn a_cut_off_placement_shares_none_of_its_children() {
    let (frame, needle) = (block(Vec3::ZERO), block(Vec3::new(5.0, 0.0, 0.0)));
    let mut model = galvanometer(&frame, &needle, &[], 0);
    let structure = model.structure.as_mut().unwrap();
    // A second frame placement whose needles the walk does not reach.
    structure.placements.push(placement(13, FRAME, 0, "Frame:2"));
    structure.walked.insert(vec![13]);
    structure.complete = false;
    let built = cadir(&model);
    let occurrences = &built.ir.model.occurrences;
    let by_id: HashMap<&str, &cadmpeg_ir::products::Occurrence> = occurrences.iter().map(|o| (o.id.as_str(), o)).collect();
    let defs: HashMap<&str, &cadmpeg_ir::products::ProductDefinition> =
        built.ir.model.product_definitions.iter().map(|d| (d.id.as_str(), d)).collect();
    // Every path of written occurrence names, from the root.
    let mut paths = Vec::new();
    let root = built.ir.model.product_definitions.iter().find(|d| d.is_root()).unwrap();
    let mut stack: Vec<(&cadmpeg_ir::products::ProductDefinition, Vec<String>)> = vec![(root, Vec::new())];
    while let Some((d, at)) = stack.pop() {
        for o in d.occurrences.iter().filter_map(|o| by_id.get(o.as_str())) {
            let mut here = at.clone();
            here.push(o.name.clone().unwrap_or_default());
            paths.push(here.join("/"));
            if let Some(next) = defs.get(o.prototype.as_str()) {
                stack.push((next, here));
            }
        }
    }
    paths.sort();
    let needles: Vec<&String> = paths.iter().filter(|p| p.contains("Needle")).collect();
    assert_eq!(needles, ["Frame:1/Needle:1", "Frame:1/Needle:2"], "{paths:?}");
    assert!(paths.contains(&"Frame:2".to_string()), "{paths:?}");
}

/// A needle hidden in one frame placement only stays shown in the other: each frame placement
/// places its own needles.
#[test]
fn a_placement_hidden_on_one_path_only_is_hidden_there_alone() {
    let (frame, needle) = (block(Vec3::ZERO), block(Vec3::new(5.0, 0.0, 0.0)));
    let mut model = galvanometer(&frame, &needle, &[], 0);
    let structure = model.structure.as_mut().unwrap();
    structure.placements.push(placement(13, FRAME, 0, "Frame:2"));
    structure.walked.insert(vec![13]);
    for n in NEEDLE_AT {
        structure.walked.insert(vec![13, n]);
    }
    structure.hidden_placements.insert(vec![13, NEEDLE_AT[0]]);
    let built = cadir(&model);
    let needle_one: Vec<Option<bool>> =
        built.ir.model.occurrences.iter().filter(|o| o.name.as_deref() == Some("Needle:1")).map(|o| o.visible).collect();
    assert_eq!(needle_one.len(), 2, "{needle_one:?}");
    assert_eq!(needle_one.iter().filter(|v| **v == Some(false)).count(), 1, "{needle_one:?}");
    assert!(!built.warnings.iter().any(|w| w.contains("written shown")), "{:?}", built.warnings);
}

/// A mesh body (an imported STL) in a STEP file is AP242 tessellated geometry under its own name,
/// beside the exact shape of the body next to it.
#[test]
fn a_step_export_keeps_a_mesh_body() {
    let (one, two) = (block(Vec3::ZERO), block(Vec3::new(50.0, 0.0, 0.0)));
    let mut scan = body("Scan", &two);
    (scan.is_mesh, scan.record) = (true, Err("a mesh body".into()));
    let written = crate::staged::export_step(&flat("Mixed", vec![shown(body("Box", &one)), shown(scan)]), &options("mixed.step")).unwrap();
    let step = String::from_utf8(written.bytes).unwrap();
    assert!(!written.warnings.iter().any(|w| w.contains("body-link-unwritable")), "{:?}", written.warnings);
    assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), 1);
    assert!(step.contains("TESSELLATED_SHAPE_REPRESENTATION(") && step.contains("'Scan'"), "{:?}", written.warnings);
}
