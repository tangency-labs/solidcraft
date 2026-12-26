use super::*;
use crate::part_source::{build, check, read};

fn source(body: &str) -> PartSource {
    PartSource { root: format!("partdown 3\npart \"Test\" {{\n{body}\n}}\n"), ..Default::default() }
}
fn stock(ops: &str) -> PartSource {
    source(&format!(
        r#"sketch plate on xy {{ outline = rect(40 mm, 30 mm) }}
blank = extrude(plate, 10 mm)
{ops}"#
    ))
}

#[test]
fn native_quantities_and_reopen_after_edit() {
    let mut part = source(
        r##"material "Resin" (density: 1.4 g/cm3)
color "#804030"
param height = 5 mm in 4..10 mm
sketch outside on xy { shape = rect(30 mm, 20 mm) - circle(d: 6 mm) }
plate = extrude(outside, height)
check size.z == height
check mass < 5 g"##,
    );
    let bytes = build(&part).unwrap();
    assert_eq!(read(&bytes).unwrap(), part);
    let doc = crate::read_design(&bytes).unwrap();
    assert_eq!(doc.resolved_body_material("plate"), Some("Resin"));
    assert!(doc.appearances.bodies.contains_key("plate"));
    assert!(matches!(doc.features[0].kind, FeatureKind::Sketch { .. }));
    part.root = solidscript_lab::edit::set_literal(&part.root, &part.root, "Test.height", "8").unwrap();
    assert!(build(&part).unwrap_err().to_string().contains("mass"));
    part.root = part.root.replace("5 g", "8 g");
    assert_eq!(read(&build(&part).unwrap()).unwrap(), part);
}

#[test]
fn split_and_plane_cut_retain_the_intended_sides() {
    for (operation, z) in
        [("split(by: xy(3 mm), half: 0)", 3), ("split(by: xy(3 mm), half: 1)", 7), ("cut(above: xy(3 mm))", 3), ("cut(below: xy(3 mm))", 7)]
    {
        let p = stock(&format!("clip = {operation}\ncheck size.z == {z} mm"));
        check(&p, None).unwrap_or_else(|e| panic!("{operation}: {e}"));
    }
}
#[test]
fn named_supports_and_multiple_axes() {
    let p = stock(
        r#"frame origin_pin = place(blank.top, at: [1 mm, 2 mm])
bores = hole(blank.top, at: [[0, 0], [10 mm, 0]], d: 3 mm, depth: 6 mm, counterbore_d: 5 mm, counterbore_depth: 2 mm)
frame base = axis(bores, at: blank.bottom)
frame studs = spin(place(origin: [2 mm,0,0], z: [0,0,1]), about: z, count: 4)
notch = hole(blank.front, at: [0, 5 mm], d: 2 mm, depth: 4 mm)
check size.x == 40 mm"#,
    );
    let set = frames(&p).unwrap();
    assert_eq!(set["origin_pin"][0].0, [1., 2., 10.]);
    assert_eq!(set["base"][1].0, [10., 0., 0.]);
    assert_eq!(set["base"][1].1, [0., 0., -1.]);
    assert_eq!(set["studs"].len(), 4);
    check(&p, None).unwrap();
}

#[test]
fn through_cut_from_a_plane_reaches_both_sides() {
    let p = stock(
        r#"sketch slot_plan on xy(6 mm) { aperture = circle(d: 4 mm) }
notch = cut(slot_plan)
check volume > 11874 mm3
check volume < 11875 mm3"#,
    );
    check(&p, None).unwrap();
}

#[test]
fn revolve_loft_pipe_sweep() {
    for (name, program) in [
        (
            "revolve",
            r#"sketch section on xz { wall = rect(4 mm, 7 mm, center: [6 mm, 0]) }
ring = revolve(section, axis: y)
check size.z == 7 mm"#,
        ),
        (
            "loft",
            r#"sketch a on xy { base = circle(d: 24 mm) }
sketch b on xy(16 mm) { tip = circle(d: 16 mm) }
neck = loft([a, b])
check size.z == 16 mm"#,
        ),
        (
            "pipe",
            r#"rail = tube(along: [[0,0,0], [0,0,20 mm], [20 mm,0,20 mm]], d: 4 mm, bend: 6 mm)
check size.z > 21 mm"#,
        ),
        (
            "sweep",
            r#"sketch rail on xy { face = rect(4 mm, 3 mm) }
bar = sweep(rail, along: [[0,0,0], [0,0,32 mm]])
check volume > 383 mm3"#,
        ),
    ] {
        check(&source(program), None).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

#[test]
fn unsupported_geometry_and_bad_dimensions_are_errors() {
    for command in [
        "slot = cut(above: xy, below: xz)",
        "bore = hole(blank.top, d: 0, at: [0,0])",
        "extra = extrude(plate, 2 kg)",
        "ring = revolve(plate, axis: z)",
        "more = extrude(plate, 2 mm, magic: true)",
    ] {
        assert!(build(&stock(command)).is_err(), "{command}");
    }
}

#[test]
fn unsupported_cut_names_the_option_and_never_writes_stock_as_a_result() {
    let src = stock("voids = cut(where: [z > 3 mm], detail: 0.4 mm)");
    let err = build(&src).unwrap_err().to_string();
    assert!(err.contains("voids at byte") && err.contains("cut(where:"), "{err}");
}

#[test]
fn changing_a_parameter_regenerates_computed_history_without_losing_comments() {
    let source = source(
        r#"param height = 8 mm in 6..30 mm "Depth" // keep
sketch outline on xy { profile = circle(d: height * 2) }
hub = extrude(outline, height)
check size.z == height
check size.x == height * 2"#,
    );
    let initial = crate::part_source::pack(&source).unwrap();
    let mut doc = crate::read_design(&initial).unwrap();
    let old = doc.features.clone();
    doc.change_param("height", "12 mm", None, None).unwrap();
    crate::part_source::refresh_parameters(&mut doc).unwrap();
    assert_ne!(doc.features, old);
    let saved = crate::write_design_container(&doc).unwrap();
    let edited = read(&saved).unwrap();
    assert_eq!(edited.root, source.root.replace("8 mm", "12 mm"));
    check(&edited, None).unwrap();
    doc.change_param("height", "2 mm", None, None).unwrap();
    assert!(crate::part_source::refresh_parameters(&mut doc).is_err());
    doc.change_param("height", "9 mm", None, None).unwrap();
    doc.features.pop();
    assert!(crate::part_source::refresh_parameters(&mut doc).is_err());
}

#[test]
fn polygon_face_indices_retain_authored_order() {
    let source = source(
        r#"sketch profile on xz { ramp = polygon([[0,0],[40 mm,0],[40 mm,20 mm],[0,10 mm]]) }
block = extrude(profile, 30 mm, both: true)
frame seat = place(block.side(edge[2]), at: [20 mm,0,15 mm])
frame base = place(block.bottom, at: [10 mm,0])"#,
    );
    let set = frames(&source).unwrap();
    assert_eq!(set["base"][0].1, [0., 0., -1.]);
    let (o, z, _) = set["seat"][0];
    assert!((o[0] - 20.).abs() < 1e-8 && (o[2] - 15.).abs() < 1e-8 && z[0] < 0. && z[2] > 0.9);
}

#[test]
fn helix_retains_the_axis_and_section_sketch() {
    let src = source("spring = tube(along: helix(d: 12 mm, pitch: 4 mm, turns: 2, about: x), d: 2 mm)");
    let doc = document(&src).unwrap();
    assert!(matches!(&doc.features[1].kind, FeatureKind::Coil { sketch: Some(_), .. }));
    check(&src, None).unwrap();
}

#[test]
fn wrap_remembers_its_support_when_regenerated() {
    let part = source(
        "sketch disc on xy { rim = circle(d: 30 mm) }
roller = extrude(disc, 18 mm)
sketch mark on xz(15 mm) { slot = rect(3 mm, 4 mm, center: [0, 8 mm]) }
imprint = cut(mark, depth: 0.5 mm, wrap: roller.sides)",
    );
    let doc = document(&part).unwrap();
    let feature = doc.features.last().unwrap();
    assert!(matches!(feature.kind, FeatureKind::Emboss { deboss: true, .. }));
    assert_eq!(feature.face_names.len(), 1);
    assert!(!feature.face_names[0].is_empty());
    assert_eq!(read(&build(&part).unwrap()).unwrap(), part);
}
