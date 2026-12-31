use crate::services::tess::EvaluateMesh as _;
use cad_geom::det::DetMath;
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use super::*;
use crate::{BoolOp, boolean, box_solid, cylinder, extrude, fillet, measure, revolve, sphere, step_export, torus};

/// An opening design may hold five or more STEP imports. A four-item strong cache cap
/// must not evict the weak lookup for an import still owned by that opening (#18814).
#[test]
fn recent_step_lookups_survive_more_than_four_live_imports() {
    let empty = || {
        Arc::new(StepImport {
            bodies: Vec::new(),
            tree: Vec::new(),
            warnings: Vec::new(),
            report: ImportReport::default(),
            step_tasks: Vec::new(),
            representations: Vec::new(),
            schema: String::new(),
            system: String::new(),
            preprocessor: String::new(),
            description: String::new(),
            author: String::new(),
            organization: String::new(),
            authors: Vec::new(),
            organizations: Vec::new(),
            file_name: String::new(),
            time_stamp: String::new(),
            authorization: String::new(),
        })
    };
    let mut cache = Vec::new();
    let mut held = Vec::new();
    for i in 0..6 {
        let imp = empty();
        remember_in(&mut cache, (i, 200, None), false, &imp, false);
        held.push(imp);
    }
    assert_eq!(cache.len(), 6, "all six externally owned imports remain findable");
    for (i, imp) in held.iter().enumerate() {
        assert!(cache.iter().any(|r| r.key.0 == i as u64 && r.import.upgrade().is_some_and(|found| Arc::ptr_eq(&found, imp))));
    }
    drop(held);
    let next = empty();
    remember_in(&mut cache, (6, 200, None), false, &next, false);
    assert_eq!(cache.len(), 1, "dead weak entries are removed on the next import");

    let mut held = Vec::new();
    let mut small_cache = Vec::new();
    for i in 0..6 {
        let imp = empty();
        remember_in(&mut small_cache, (i, 100, None), false, &imp, true);
        held.push(imp);
    }
    assert_eq!(small_cache.len(), 6, "small imports still owned externally retain their lookups");
    assert_eq!(small_cache.iter().filter(|r| r._small.is_some()).count(), 4, "only four small imports are retained by the cache itself");
    drop(held);
    assert!(small_cache[..2].iter().all(|r| r.import.upgrade().is_none()), "the oldest small imports are released");
    assert!(small_cache[2..].iter().all(|r| r.import.upgrade().is_some()), "the four newest small imports remain cached");
    let seventh = empty();
    remember_in(&mut small_cache, (6, 100, None), false, &seventh, true);
    assert_eq!(small_cache.len(), 4, "a new import prunes dead lookups and caps the retained small imports");
    assert_eq!(small_cache.iter().filter(|r| r._small.is_some()).count(), 4);
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-9)
}

/// A single spherical face bounded by one meridian edge used in both directions.
/// `end_angle` is measured from the north pole toward the seam; PI is the south pole.
fn seam_sphere_step(center: Vec3, radius: f64, axis: Vec3, reference: Vec3, azimuth: f64, reverse_edge: bool, end_angle: f64) -> String {
    let seam = reference * azimuth.det_cos() + axis.cross(reference) * azimuth.det_sin();
    let end = center + (axis * end_angle.det_cos() + seam * end_angle.det_sin()) * radius;
    let north = center + axis * radius;
    let circle_axis = axis.cross(seam);
    let point = |p: Vec3| format!("({:.16},{:.16},{:.16})", p.x, p.y, p.z);
    let (start, finish, sense, first, second) = if reverse_edge { (9, 7, "F", 15, 14) } else { (7, 9, "T", 14, 15) };
    format!(
        "{HEAD}#1=CARTESIAN_POINT('',{});\n#2=DIRECTION('',{});\n#3=DIRECTION('',{});\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n#5=SPHERICAL_SURFACE('',#4,{radius:.16});\n#6=CARTESIAN_POINT('',{});\n#7=VERTEX_POINT('',#6);\n#8=CARTESIAN_POINT('',{});\n#9=VERTEX_POINT('',#8);\n#10=DIRECTION('',{});\n#11=AXIS2_PLACEMENT_3D('',#1,#10,#12);\n#12=DIRECTION('',{});\n#13=CIRCLE('',#11,{radius:.16});\n#16=EDGE_CURVE('',#{start},#{finish},#13,.{sense}.);\n#14=ORIENTED_EDGE('',*,*,#16,.T.);\n#15=ORIENTED_EDGE('',*,*,#16,.F.);\n#17=EDGE_LOOP('',(#{first},#{second}));\n#18=FACE_OUTER_BOUND('',#17,.T.);\n#19=ADVANCED_FACE('',(#18),#5,.T.);\n#20=CLOSED_SHELL('',(#19));\n#21=MANIFOLD_SOLID_BREP('Ball',#20);\n#22=SHAPE_REPRESENTATION('',(#21),$);\n{TAIL}",
        point(center),
        point(axis),
        point(reference),
        point(north),
        point(end),
        point(circle_axis),
        point(seam),
    )
}

fn assert_seam_sphere(text: &str, radius: f64) {
    let imp = step_import(text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    let body = &imp.bodies[0];
    assert!(body.closed);
    let m = measure(&body.body).unwrap();
    let want_volume = 4.0 / 3.0 * std::f64::consts::PI * radius.det_powi(3);
    let want_area = 4.0 * std::f64::consts::PI * radius.det_powi(2);
    assert!(rel(m.volume, want_volume) < 1e-3, "volume {} vs {want_volume}", m.volume);
    assert!(rel(m.area, want_area) < 1e-3, "area {} vs {want_area}", m.area);
    let mesh = body.body.mesh(&crate::MeshTolerance::chord(radius * 1e-3)).unwrap();
    assert!(!mesh.positions.is_empty() && !mesh.triangles.is_empty());
}

#[test]
fn seam_only_sphere_imports_as_a_whole_ball() {
    let text = seam_sphere_step(Vec3::ZERO, 2.0, Vec3::Z, Vec3::X, 0.0, false, std::f64::consts::PI);
    assert_seam_sphere(&text, 2.0);
}

#[test]
fn tilted_seam_only_sphere_imports_as_a_whole_ball() {
    let axis = Vec3::new(0.0, std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2);
    let text = seam_sphere_step(Vec3::new(30.0, -12.0, 7.0), 1.9845, axis, Vec3::X, 0.7, false, std::f64::consts::PI);
    assert_seam_sphere(&text, 1.9845);
}

#[test]
fn reversed_seam_only_sphere_imports_as_a_whole_ball() {
    let text = seam_sphere_step(Vec3::ZERO, 2.0, Vec3::Z, Vec3::X, 0.0, true, std::f64::consts::PI);
    assert_seam_sphere(&text, 2.0);
}

#[test]
fn spherical_band_with_a_placement_pole_on_its_inner_rim_stays_closed() {
    // A radius-5 ball sliced at z=3 and z=4. Its arbitrary placement puts the south
    // parameter pole on the upper rim, although the face is a regular spherical band.
    let text = format!(
        "{HEAD}
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(-0.6,0.,-0.8));
#3=DIRECTION('',(0.,-1.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=SPHERICAL_SURFACE('',#4,5.);
#6=DIRECTION('',(0.,0.,1.));
#7=DIRECTION('',(1.,0.,0.));
#8=CARTESIAN_POINT('',(0.,0.,3.));
#9=CARTESIAN_POINT('',(0.,0.,4.));
#10=AXIS2_PLACEMENT_3D('',#8,#6,#7);
#11=AXIS2_PLACEMENT_3D('',#9,#6,#7);
#12=CIRCLE('',#10,4.);
#13=CIRCLE('',#11,3.);
#14=CARTESIAN_POINT('',(0.,4.,3.));
#15=CARTESIAN_POINT('',(0.,-4.,3.));
#16=CARTESIAN_POINT('',(3.,0.,4.));
#17=CARTESIAN_POINT('',(-3.,0.,4.));
#18=VERTEX_POINT('',#14);
#19=VERTEX_POINT('',#15);
#20=VERTEX_POINT('',#16);
#21=VERTEX_POINT('',#17);
#22=EDGE_CURVE('',#18,#19,#12,.T.);
#23=EDGE_CURVE('',#19,#18,#12,.T.);
#24=EDGE_CURVE('',#20,#21,#13,.T.);
#25=EDGE_CURVE('',#21,#20,#13,.T.);
#26=ORIENTED_EDGE('',*,*,#22,.T.);
#27=ORIENTED_EDGE('',*,*,#23,.T.);
#28=ORIENTED_EDGE('',*,*,#24,.F.);
#29=ORIENTED_EDGE('',*,*,#25,.F.);
#30=EDGE_LOOP('',(#26,#27));
#31=EDGE_LOOP('',(#29,#28));
#32=FACE_OUTER_BOUND('',#30,.T.);
#33=FACE_BOUND('',#31,.T.);
#34=ADVANCED_FACE('',(#32,#33),#5,.T.);
#35=FACE_OUTER_BOUND('',#30,.F.);
#36=FACE_OUTER_BOUND('',#31,.F.);
#37=PLANE('',#10);
#38=PLANE('',#11);
#39=ADVANCED_FACE('',(#35),#37,.F.);
#40=ADVANCED_FACE('',(#36),#38,.T.);
#41=CLOSED_SHELL('',(#34,#39,#40));
#42=MANIFOLD_SOLID_BREP('Spherical slice',#41);
#43=SHAPE_REPRESENTATION('',(#42),$);
{TAIL}"
    );
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let body = &imp.bodies[0];
    assert!(body.closed && !body.body.is_surface(), "{:?}", imp.warnings);
    assert_eq!(body.file_faces, 3);
    let m = measure(&body.body).unwrap();
    let pi = std::f64::consts::PI;
    assert!(rel(m.volume, 38.0 * pi / 3.0) < 1e-6, "{}", m.volume);
    assert!(rel(m.area, 35.0 * pi) < 1e-6, "{}", m.area);
}

#[test]
fn seam_only_sphere_whose_placement_axis_misses_its_poles_imports_as_a_whole_ball() {
    // The seam runs between poles on the X axis, while the surface's placement points along Z.
    let text = seam_sphere_step(Vec3::new(5.0, 6.0, 7.0), 3.0, Vec3::X, Vec3::Y, 0.4, false, std::f64::consts::PI);
    let placement = |axis: &str, reference: &str| format!("#2=DIRECTION('',{axis});\n#3=DIRECTION('',{reference});\n");
    let (one, zero) = ("1.0000000000000000", "0.0000000000000000");
    let (x, y, z) = (format!("({one},{zero},{zero})"), format!("({zero},{one},{zero})"), format!("({zero},{zero},{one})"));
    let text = text.replacen(&placement(&x, &y), &placement(&z, &x), 1);
    assert!(text.contains(&placement(&z, &x)), "the placement was not replaced");
    assert_seam_sphere(&text, 3.0);
}

#[test]
fn seam_only_sphere_void_is_turned_inside_out() {
    // A 5 mm ball with a 2 mm ball-shaped void, written as voids are: the void's closed shell
    // (faces facing out of it) used through an ORIENTED_CLOSED_SHELL with orientation .F.
    let renumber = |text: &str, by: u64| {
        let mut out = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            out.push(c);
            if c == '#' {
                let mut n = String::new();
                while let Some(d) = chars.next_if(char::is_ascii_digit) {
                    n.push(d);
                }
                out += &(n.parse::<u64>().unwrap() + by).to_string();
            }
        }
        out
    };
    let inner = seam_sphere_step(Vec3::ZERO, 2.0, Vec3::Z, Vec3::X, 0.0, false, std::f64::consts::PI);
    let inner = &inner[inner.find("#1=").unwrap()..inner.find("#21=").unwrap()];
    let outer = seam_sphere_step(Vec3::ZERO, 5.0, Vec3::Z, Vec3::X, 1.0, false, std::f64::consts::PI);
    let brep = "#21=MANIFOLD_SOLID_BREP('Ball',#20);\n";
    assert!(outer.contains(brep));
    let void = format!("{}#200=ORIENTED_CLOSED_SHELL('',*,#120,.F.);\n#21=BREP_WITH_VOIDS('Hollow',#20,(#200));\n", renumber(inner, 100));
    let text = outer.replacen(brep, &void, 1);
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed);
    let m = measure(&imp.bodies[0].body).unwrap();
    let want = 4.0 / 3.0 * std::f64::consts::PI * (125.0 - 8.0);
    assert!(rel(m.volume, want) < 1e-3, "volume {} vs {want}", m.volume);
    let area = 4.0 * std::f64::consts::PI * (25.0 + 4.0);
    assert!(rel(m.area, area) < 1e-3, "area {} vs {area}", m.area);
}

/// A block with a closed cavity, written as BREP_WITH_VOIDS. SolidCraft writes the void's
/// shell facing into the cavity with ORIENTED_CLOSED_SHELL `.T.`; some exporters write the
/// same faces with `.F.` (#3730), which turned the void inside out and added its volume. Either
/// way the cavity is taken out.
#[test]
fn a_void_reads_as_a_cavity_whichever_way_its_shell_flag_points() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 12.5)).unwrap();
    let cavity = box_solid(Vec3::new(10.0, 12.0, 4.0), Vec3::new(30.0, 18.0, 9.0)).unwrap();
    let Ok(Some(hollow)) = boolean(&block, &cavity, BoolOp::Cut) else { panic!("cut") };
    let want = 40.0 * 30.0 * 12.5 - 20.0 * 6.0 * 5.0;
    assert!(rel(measure(&hollow).unwrap().volume, want) < 1e-9);
    let text = step_export(&[&hollow], "void").unwrap();
    let flag = |t: &str| t.lines().filter(|l| l.contains("ORIENTED_CLOSED_SHELL")).map(str::to_owned).collect::<Vec<_>>();
    let written = flag(&text);
    assert!(written.len() == 1 && written[0].ends_with(".T.);"), "{written:?}");
    let flipped = text.replace(&written[0], &written[0].replace(".T.);", ".F.);"));
    for t in [text, flipped] {
        let imp = step_import(&t).unwrap();
        assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap();
        assert!(rel(m.volume, want) < 1e-6, "{:?}: volume {} vs {want}", flag(&t), m.volume);
    }
}

/// A ball whose one face is bounded by a meridian edge from the north pole that stops short of
/// the south pole (at 2.5 rad), run out and back: the face is the whole sphere less a slit of no
/// area, so it is the same 2 mm ball as when the seam runs pole to pole.
#[test]
fn non_antipodal_seam_sphere_imports_as_a_whole_ball() {
    let text = seam_sphere_step(Vec3::ZERO, 2.0, Vec3::Z, Vec3::X, 0.0, false, 2.5);
    assert_seam_sphere(&text, 2.0);
}

/// A whole ring torus (major radius 10, minor 3, about Z) written as one face bounded only by
/// seams: its tube circle at u = 0 and its ring circle at v = 0, each run out and back, in
/// either order round the loop; or only a slit along the tube circle, from the outer equator 2.5
/// rad towards the top and back, the torus less a slit of no area. Each is the whole torus,
/// volume 2π²Rr² and area 4π²Rr.
#[test]
fn seam_only_torus_imports_as_a_whole_ring() {
    use std::f64::consts::PI;
    let (major, minor) = (10.0_f64, 3.0_f64);
    let outer = major + minor;
    let (end_x, end_z) = (major + minor * 2.5_f64.det_cos(), minor * 2.5_f64.det_sin());
    let tube = format!(
        "#14=CARTESIAN_POINT('',({major:.16},0.,0.));\n#15=DIRECTION('',(0.,-1.,0.));\n#16=AXIS2_PLACEMENT_3D('',#14,#15,#3);\n#17=CIRCLE('',#16,{minor:.16});\n"
    );
    let ring = format!("#18=CIRCLE('',#4,{outer:.16});\n#19=EDGE_CURVE('',#11,#11,#18,.T.);\n");
    let cases = [
        ("tube then ring", format!("{tube}#20=EDGE_CURVE('',#11,#11,#17,.T.);\n{ring}#30=EDGE_LOOP('',(#21,#22,#23,#24));\n")),
        ("ring then tube", format!("{tube}#20=EDGE_CURVE('',#11,#11,#17,.T.);\n{ring}#30=EDGE_LOOP('',(#22,#21,#24,#23));\n")),
        (
            "a slit along the tube",
            format!(
                "#12=CARTESIAN_POINT('',({end_x:.16},0.,{end_z:.16}));\n#13=VERTEX_POINT('',#12);\n{tube}#20=EDGE_CURVE('',#11,#13,#17,.T.);\n#30=EDGE_LOOP('',(#21,#23));\n"
            ),
        ),
    ];
    for (what, edges) in cases {
        let mut t = String::from(HEAD);
        t += "#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',(0.,0.,1.));\n#3=DIRECTION('',(1.,0.,0.));\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n";
        t += &format!(
            "#5=TOROIDAL_SURFACE('',#4,{major:.16},{minor:.16});\n#10=CARTESIAN_POINT('',({outer:.16},0.,0.));\n#11=VERTEX_POINT('',#10);\n"
        );
        t += &edges;
        t += "#21=ORIENTED_EDGE('',*,*,#20,.T.);\n#22=ORIENTED_EDGE('',*,*,#19,.T.);\n#23=ORIENTED_EDGE('',*,*,#20,.F.);\n#24=ORIENTED_EDGE('',*,*,#19,.F.);\n";
        t += "#31=FACE_OUTER_BOUND('',#30,.T.);\n#32=ADVANCED_FACE('',(#31),#5,.T.);\n#33=CLOSED_SHELL('',(#32));\n#34=MANIFOLD_SOLID_BREP('Ring',#33);\n";
        t += "#35=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#34),#70);\n";
        t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        t += TAIL;
        let imp = step_import(&t).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(imp.warnings.is_empty(), "{what}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{what}");
        let m = measure(&imp.bodies[0].body).unwrap();
        let (volume, area) = (2.0 * PI * PI * major * minor * minor, 4.0 * PI * PI * major * minor);
        assert!(rel(m.volume, volume) < 1e-3, "{what}: volume {} vs {volume}", m.volume);
        assert!(rel(m.area, area) < 1e-3, "{what}: area {} vs {area}", m.area);
    }
}

/// A whole ring torus (major radius 5, minor 2, about Z) whose one face is bounded by its two
/// seams, each a SEAM_CURVE with a pcurve on either side, used out and back in one loop as
/// SEAM_EDGEs (ISO 10303-42: an oriented edge that names the pcurve of its use), the way AP214
/// and AP242 writers write a closed face. Read like ORIENTED_EDGEs, in either order round the
/// loop or with one use of each seam written as an ORIENTED_EDGE: one closed body, volume 2π²Rr²
/// (394.784 mm³) and area 4π²Rr.
#[test]
fn a_torus_bounded_by_seam_edges_imports_as_a_whole_ring() {
    use std::f64::consts::PI;
    let (major, minor) = (5.0_f64, 2.0_f64);
    let outer = major + minor;
    let tau = 2.0 * PI;
    // Geometry: the torus, its tube circle at u = 0 and its ring circle at v = 0, each the 3D
    // curve of a SEAM_CURVE with its two pcurves, lines in (u, v) at u = 0, 2π and v = 0, 2π.
    let mut geometry = String::from(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',(0.,0.,1.));\n#3=DIRECTION('',(1.,0.,0.));\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n",
    );
    geometry +=
        &format!("#5=TOROIDAL_SURFACE('',#4,{major:.16},{minor:.16});\n#10=CARTESIAN_POINT('',({outer:.16},0.,0.));\n#11=VERTEX_POINT('',#10);\n");
    geometry += &format!(
        "#14=CARTESIAN_POINT('',({major:.16},0.,0.));\n#15=DIRECTION('',(0.,-1.,0.));\n#16=AXIS2_PLACEMENT_3D('',#14,#15,#3);\n#17=CIRCLE('',#16,{minor:.16});\n#18=CIRCLE('',#4,{outer:.16});\n"
    );
    geometry += "#40=(GEOMETRIC_REPRESENTATION_CONTEXT(2)PARAMETRIC_REPRESENTATION_CONTEXT()REPRESENTATION_CONTEXT('2D SPACE',''));\n";
    geometry += "#41=DIRECTION('',(0.,1.));\n#42=VECTOR('',#41,1.);\n#43=DIRECTION('',(1.,0.));\n#44=VECTOR('',#43,1.);\n";
    // (id of the pcurve, its line's origin in (u, v), the vector along it)
    for (pc, (u, v), along) in [(50, (0.0, 0.0), 42), (51, (tau, 0.0), 42), (52, (0.0, 0.0), 44), (53, (0.0, tau), 44)] {
        let (pt, line, rep) = (pc + 10, pc + 20, pc + 30);
        geometry += &format!(
            "#{pt}=CARTESIAN_POINT('',({u:.16},{v:.16}));\n#{line}=LINE('',#{pt},#{along});\n#{rep}=DEFINITIONAL_REPRESENTATION('',(#{line}),#40);\n#{pc}=PCURVE('',#5,#{rep});\n"
        );
    }
    geometry += "#24=SEAM_CURVE('',#17,(#50,#51),.PCURVE_S1.);\n#25=SEAM_CURVE('',#18,(#52,#53),.PCURVE_S1.);\n";
    geometry += "#20=EDGE_CURVE('',#11,#11,#24,.T.);\n#19=EDGE_CURVE('',#11,#11,#25,.T.);\n";
    // Each use of a seam names the pcurve on its side of the face.
    let seam =
        |id: u64, edge: u64, along: bool, pcurve: u64| format!("#{id}=SEAM_EDGE('',*,*,#{edge},{},#{pcurve});\n", if along { ".T." } else { ".F." });
    let all_seams = format!("{}{}{}{}", seam(21, 20, true, 50), seam(22, 19, true, 52), seam(23, 20, false, 51), seam(26, 19, false, 53));
    let mixed =
        format!("{}{}#23=ORIENTED_EDGE('',*,*,#20,.F.);\n#26=ORIENTED_EDGE('',*,*,#19,.F.);\n", seam(21, 20, true, 50), seam(22, 19, true, 52));
    let cases = [
        ("tube then ring", all_seams.clone(), "#30=EDGE_LOOP('',(#21,#22,#23,#26));\n"),
        ("ring then tube", all_seams, "#30=EDGE_LOOP('',(#22,#21,#26,#23));\n"),
        ("seam and oriented edges", mixed, "#30=EDGE_LOOP('',(#21,#22,#23,#26));\n"),
    ];
    for (what, uses, edge_loop) in cases {
        let mut t = String::from(HEAD);
        t += &geometry;
        t += &uses;
        t += edge_loop;
        t += "#31=FACE_OUTER_BOUND('',#30,.T.);\n#32=ADVANCED_FACE('',(#31),#5,.T.);\n#33=CLOSED_SHELL('',(#32));\n#34=MANIFOLD_SOLID_BREP('Ring',#33);\n";
        t += "#35=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#34),#170);\n";
        t += &context(170, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        t += TAIL;
        let imp = step_import(&t).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(imp.warnings.is_empty(), "{what}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{what}");
        let m = measure(&imp.bodies[0].body).unwrap();
        let (volume, area) = (2.0 * PI * PI * major * minor * minor, 4.0 * PI * PI * major * minor);
        assert!((volume - 394.784).abs() < 1e-3, "analytic volume {volume}");
        assert!(rel(m.volume, volume) < 1e-3, "{what}: volume {} vs {volume}", m.volume);
        assert!(rel(m.area, area) < 1e-3, "{what}: area {} vs {area}", m.area);
    }
}

/// A torus (R 12, r 2) as SolidCraft 0.30.1 wrote it (#17930): two faces sharing one loop, a
/// patch a third of the way round and half way round the tube, and the rest of the torus round
/// it, each on its own TOROIDAL_SURFACE, both as written. The rest runs clockwise round the
/// patch: it is the outside of its loop, and was read as the patch turned over, both faces on
/// the patch and no volume. The same torus written again by 0.30.1 has its faces on
/// SURFACE_OF_REVOLUTIONs of a rational circle (#17929), and the rest face got no pcurves. Both
/// read as the closed torus: volume 2π²Rr², area 4π²Rr.
#[test]
fn a_torus_written_as_a_patch_and_the_rest_round_it_imports_whole() {
    use std::f64::consts::PI;
    let (major, minor) = (12.0_f64, 2.0_f64);
    let (volume, area) = (2.0 * PI * PI * major * minor * minor, 4.0 * PI * PI * major * minor);
    for (what, text) in [
        ("toroidal", include_str!("../../../../tests/step-regressions/torus_patch_and_rest.step")),
        ("revolved", include_str!("../../../../tests/step-regressions/torus_patch_and_rest_revolved.step")),
    ] {
        let imp = step_import(text).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(
            !imp.warnings.iter().any(|w| w.contains("turned over") || w.contains("left out") || w.contains("surfaces")),
            "{what}: {:?}",
            imp.warnings
        );
        assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap();
        assert!(rel(m.volume, volume) < 1e-6, "{what}: volume {} vs {volume}", m.volume);
        assert!(rel(m.area, area) < 1e-6, "{what}: area {} vs {area}", m.area);
    }
}

/// A 5 mm ball written as two faces on its sphere that share one loop off the sphere's axis
/// (#15046): a cap beyond the circle x = 3 (radius 4 about +x) and the rest of the sphere round
/// it, as some exporters write a ball (SolidCraft 0.30.1 re-exporting an inserted one among
/// them). The rest runs clockwise round the cap: it is the outside of its loop, and was read as
/// the cap turned over, both faces on the cap, no mass, and the cap drawn twice. Also with the
/// loop's senses the other way round (the face named Cap is then the outside), and with the rest
/// on a sphere of its own about +y. Each reads as the closed ball: two faces; the loop's circle
/// and the rest's seam from it to the pole the rest covers as its edges; the circle's vertex and
/// that pole; one shell.
/// Its area is 4πr² and its volume 4πr³/3, and each face's display mesh covers its own zone of
/// the ball: inscribed within a chord deviation δ, a zone's mesh area is short of its exact
/// area by at most a factor (1 − δ/r)².
#[test]
fn a_ball_written_as_a_cap_and_the_rest_round_it_imports_whole() {
    use std::f64::consts::PI;
    let r = 5.0_f64;
    let (area, volume) = (4.0 * PI * r * r, 4.0 / 3.0 * PI * r * r * r);
    let own =
        "#24=DIRECTION('',(0.,1.,0.));\n#25=DIRECTION('',(0.,0.,1.));\n#26=AXIS2_PLACEMENT_3D('',#1,#24,#25);\n#27=SPHERICAL_SURFACE('',#26,5.);\n";
    for (what, cap, rest, rest_on, extra) in [
        ("as the issue writes it", ".T.", ".F.", "#5", ""),
        ("the loop's senses the other way round", ".F.", ".T.", "#5", ""),
        ("the rest on its own sphere about +y", ".T.", ".F.", "#27", own),
    ] {
        let mut t = String::from(HEAD);
        t += "#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',(0.,0.,1.));\n#3=DIRECTION('',(1.,0.,0.));\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n#5=SPHERICAL_SURFACE('',#4,5.);\n";
        t += "#6=CARTESIAN_POINT('',(3.,0.,0.));\n#7=DIRECTION('',(0.,1.,0.));\n#8=AXIS2_PLACEMENT_3D('',#6,#3,#7);\n#9=CIRCLE('',#8,4.);\n";
        t += "#10=CARTESIAN_POINT('',(3.,4.,0.));\n#11=VERTEX_POINT('',#10);\n#12=EDGE_CURVE('',#11,#11,#9,.T.);\n";
        t += &format!(
            "#13=ORIENTED_EDGE('',*,*,#12,{cap});\n#14=EDGE_LOOP('',(#13));\n#15=FACE_OUTER_BOUND('',#14,.T.);\n#16=ADVANCED_FACE('Cap',(#15),#5,.T.);\n"
        );
        t += &format!(
            "#17=ORIENTED_EDGE('',*,*,#12,{rest});\n#18=EDGE_LOOP('',(#17));\n#19=FACE_OUTER_BOUND('',#18,.T.);\n#20=ADVANCED_FACE('Rest',(#19),{rest_on},.T.);\n"
        );
        t += extra;
        t += "#21=CLOSED_SHELL('',(#16,#20));\n#22=MANIFOLD_SOLID_BREP('Ball',#21);\n#23=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#22),#70);\n";
        t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        t += TAIL;
        let imp = step_import(&t).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(
            !imp.warnings.iter().any(|w| w.contains("turned over") || w.contains("left out") || w.contains("surfaces")),
            "{what}: {:?}",
            imp.warnings
        );
        assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!((m.faces, m.edges, m.vertices, m.shells), (2, 2, 2, 1), "{what}");
        assert!(rel(m.area, area) < 1e-6, "{what}: area {} vs {area}", m.area);
        assert!(rel(m.volume, volume) < 1e-6, "{what}: volume {} vs {volume}", m.volume);
        // Each face's own triangles: the cap's zone of height r − 3 has area 2πr·2, the rest the
        // other 2πr·8 (whichever face the file names Cap).
        let chord = 0.01;
        let mesh = imp.bodies[0].body.mesh(&crate::MeshTolerance::chord(chord)).unwrap();
        let mut shown = [0.0_f64; 2];
        for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
            let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
            shown[*f as usize] += 0.5 * (b - a).cross(c - a).len();
        }
        shown.sort_by(f64::total_cmp);
        for (s, exact) in shown.into_iter().zip([2.0 * PI * r * 2.0, 2.0 * PI * r * 8.0]) {
            let floor = exact * (1.0 - chord / r).det_powi(2);
            assert!(s >= floor && s <= exact * (1.0 + 1e-9), "{what}: a face's display mesh area {s}, its zone's {exact}");
        }
    }
}

/// The ball of radius 5 about the origin with a round opening of radius 1.5 facing each of
/// `openings` (unit axis directions), each closed by a flat disc √22.75 from the centre. The
/// sphere is one face with a bound for each rim and no seam, its placement's axis along `axis`
/// and its reference along `reference`.
fn ball_with_openings(openings: &[[f64; 3]], axis: [f64; 3], reference: [f64; 3]) -> String {
    let at = 22.75_f64.sqrt();
    let point = |p: [f64; 3]| format!("({:.15},{:.15},{:.15})", p[0], p[1], p[2]);
    let mut t = format!(
        "{HEAD}#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',{});\n#3=DIRECTION('',{});\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n#5=SPHERICAL_SURFACE('',#4,5.);\n",
        point(axis),
        point(reference)
    );
    let (mut bounds, mut faces) = (Vec::new(), Vec::new());
    for (k, &d) in openings.iter().enumerate() {
        // Square to the opening's axis: the next coordinate axis round.
        let x = [d[2].abs(), d[0].abs(), d[1].abs()];
        let centre = d.map(|c| c * at);
        let start: [f64; 3] = std::array::from_fn(|i| centre[i] + 1.5 * x[i]);
        let n = 100 + 20 * k;
        let id = |i: usize| n + i;
        t += &format!("#{}=CARTESIAN_POINT('',{});\n#{}=VERTEX_POINT('',#{});\n", id(0), point(start), id(1), id(0));
        t += &format!(
            "#{}=CARTESIAN_POINT('',{});\n#{}=DIRECTION('',{});\n#{}=DIRECTION('',{});\n",
            id(2),
            point(centre),
            id(3),
            point(d),
            id(4),
            point(x)
        );
        t += &format!("#{}=AXIS2_PLACEMENT_3D('',#{},#{},#{});\n#{}=CIRCLE('',#{},1.5);\n", id(5), id(2), id(3), id(4), id(6), id(5));
        t += &format!("#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n", id(7), id(1), id(1), id(6));
        t += &format!(
            "#{}=ORIENTED_EDGE('',*,*,#{},.F.);\n#{}=EDGE_LOOP('',(#{}));\n#{}=FACE_BOUND('',#{},.T.);\n",
            id(8),
            id(7),
            id(9),
            id(8),
            id(10),
            id(9)
        );
        t += &format!(
            "#{}=ORIENTED_EDGE('',*,*,#{},.T.);\n#{}=EDGE_LOOP('',(#{}));\n#{}=FACE_OUTER_BOUND('',#{},.T.);\n",
            id(11),
            id(7),
            id(12),
            id(11),
            id(13),
            id(12)
        );
        t += &format!("#{}=PLANE('',#{});\n#{}=ADVANCED_FACE('',(#{}),#{},.T.);\n", id(14), id(5), id(15), id(13), id(14));
        bounds.push(format!("#{}", id(10)));
        faces.push(format!("#{}", id(15)));
    }
    t += &format!("#6=ADVANCED_FACE('',({}),#5,.T.);\n", bounds.join(","));
    t += &format!("#7=CLOSED_SHELL('',(#6,{}));\n", faces.join(","));
    t += "#8=MANIFOLD_SOLID_BREP('Ball',#7);\n#9=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#8),#70);\n";
    t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    t
}

/// A ball with round openings, its face bounded by their rims alone, imports as the sphere less
/// the caps the discs cut off, whichever way the sphere's own axis points. Two openings facing
/// each other made the face be taken for the small caps: every axis through a point of one rim
/// ends on the other. By hand: each cap is h = 5 − √22.75 high and holds πh²(15 − h)/3, so the
/// volume is 4π·5³/3 less that for each opening; the area is 4π·5² less 2π·5·h and plus the
/// disc's 2.25π for each.
#[test]
fn a_ball_with_several_openings_imports_as_the_sphere_less_their_caps() {
    use std::f64::consts::PI;
    let h = 5.0 - 22.75_f64.sqrt();
    let (x, back, z) = ([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    for (what, openings) in [
        ("three, two facing each other", vec![z, x, back]),
        ("two facing each other", vec![x, back]),
        ("two at 90 degrees", vec![z, x]),
        ("one", vec![z]),
    ] {
        let n = openings.len() as f64;
        let volume = 4.0 / 3.0 * PI * 125.0 - n * PI * h * h * (15.0 - h) / 3.0;
        let area = 100.0 * PI - n * (10.0 * PI * h - 2.25 * PI);
        for (along, axis) in [("y", [0.0, 1.0, 0.0]), ("z", z)] {
            let what = format!("{what}, the sphere's axis along {along}");
            let imp = step_import(&ball_with_openings(&openings, axis, x)).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
            assert!(
                !imp.warnings.iter().any(|w| w.contains("turned") || w.contains("left out") || w.contains("surfaces")),
                "{what}: {:?}",
                imp.warnings
            );
            assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
            let m = measure(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(rel(m.volume, volume) < 1e-6, "{what}: volume {} vs {volume}", m.volume);
            assert!(rel(m.area, area) < 1e-6, "{what}: area {} vs {area}", m.area);
        }
    }
}

/// A ring, a torus of radii 20 and 5 about z cut flat by the plane x = 23 (#25090): two faces
/// sharing one closed spline edge, the flat inside it and the rest of the torus outside it. The
/// torus face's one loop runs clockwise about the torus, so it bounds all of the torus but the
/// cap the flat cuts off; beside a plane rather than a torus, it was read as that cap turned
/// over and the solid came in with no volume. It reads as one closed body of two faces; the
/// spline edge and the torus face's two seams (round the axis and round the tube, through one
/// new vertex) as its edges; that vertex and the spline's. Its volume is the torus's,
/// 2π²·20·5², less the cap's, ∫ from ρ = 23 to 25 of the tube's height 2·√(25 − (ρ − 20)²) times
/// the arc ρ·2·acos(23/ρ) of the circle of radius ρ past the plane: with ρ = 24 − cos θ, which
/// takes away the square roots at both ends, Gauss–Legendre quadrature gives 131.0363616589 at
/// 50 to 400 points alike. The file's spline lies within 1.26e-4 mm of the torus along its
/// 45.69 mm, so the body differs from the exact ring only in a strip that narrow along the flat's
/// edge; allowing that strip right through the tube, 45.69 × 1.26e-4 × 10 < 0.06 mm³. That gap
/// is more than the 1e-5 mm the file states, so the body is still noted as needing repair, as
/// the same ring written with the torus's seams as an extra bound is.
#[test]
fn a_ring_cut_flat_imports_as_the_torus_less_the_cap_its_one_loop_bounds() {
    use std::f64::consts::PI;
    let imp = step_import(include_str!("../../../../tests/step-regressions/torus_ring_flat_one_loop.step")).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("turned over") || w.contains("left out")), "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!((m.faces, m.edges, m.vertices, m.shells), (2, 3, 2, 1));
    let volume = 2.0 * PI * PI * 20.0 * 25.0 - 131.036_361_658_9;
    assert!((m.volume - volume).abs() < 0.06, "volume {} vs {volume}", m.volume);
}

/// The same ring with its flat's plane a hair off the edge round it (#39138), further than the
/// 1e-5 mm the file states allows an exact pcurve: moved along x either way, or turned about y.
/// The flat's loop still runs the way it did, so the ring is still the rest of the torus; from
/// 5e-6 mm on it came in as the piece ground off, 131.04 mm³. The flat lies in a box of 19.6 × 8
/// mm, so moving it by `off` changes the volume by less than 160 × `off`, on top of the 0.06 mm³
/// the file's spline is off by.
///
/// Written with the torus's loop the other way round, the faces disagree about the edge they
/// share, and the ring is still read as the piece.
#[test]
fn a_ring_whose_flat_lies_a_hair_off_its_edge_is_still_the_ring() {
    use std::f64::consts::PI;
    let file = include_str!("../../../../tests/step-regressions/torus_ring_flat_one_loop.step");
    let piece = 131.036_361_658_9;
    let ring = 2.0 * PI * PI * 20.0 * 25.0 - piece;
    let volume = |what: &str, text: &str| {
        let imp = step_import(text).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
        let turned = imp.warnings.iter().any(|w| w.contains("turned over"));
        (measure(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{what}: {e}")).volume, turned)
    };
    let (at, along) = ("#138=CARTESIAN_POINT('',(23.0,0.0,0.0));", "#139=DIRECTION('',(1.0,0.0,0.0));");
    let backwards = ("#144=ORIENTED_EDGE('',*,*,#134,.F.);", "#144=ORIENTED_EDGE('',*,*,#134,.T.);");
    assert!([at, along, backwards.0].iter().all(|line| file.contains(line)));
    for off in [1e-6, 5e-6, 1e-5, 1e-4, 1e-3, 3e-3] {
        for x in [23.0 - off, 23.0 + off] {
            let moved = file.replace(at, &format!("#138=CARTESIAN_POINT('',({x:?},0.0,0.0));"));
            let near = 0.06 + 160.0 * off;
            let (got, turned) = volume(&format!("flat at {x}"), &moved);
            assert!((got - ring).abs() < near && !turned, "flat at {x}: {got} for {ring}");
            let (got, _) = volume(&format!("flat at {x}, backwards"), &moved.replace(backwards.0, backwards.1));
            assert!((got - piece).abs() < near, "flat at {x}, its loop backwards on the ring: {got} for {piece}");
        }
    }
    for lean in [1e-5, 1e-4] {
        let leaning = file.replace(along, &format!("#139=DIRECTION('',(1.0,0.0,{lean:?}));"));
        let (got, turned) = volume(&format!("flat leaning {lean}"), &leaning);
        assert!((got - ring).abs() < 0.06 + 160.0 * 4.0 * lean && !turned, "flat leaning {lean}: {got} for {ring}");
    }
}

/// So is a ball's flat (#39138): the ball of radius 5 cut at z = 3 with its axis along x or y,
/// where only the flat tells which side of the circle the ball is on, its plane up to 3e-3 mm off
/// the circle. It came in as the cap, 52π/3 mm³, for 448π/3. Moving the flat by `off` changes the
/// volume by its area times that, 16π × `off`.
#[test]
fn a_ball_whose_flat_lies_a_hair_off_its_edge_is_still_the_ball() {
    use std::f64::consts::PI;
    let ball = 448.0 * PI / 3.0;
    for (what, axis, reference) in [("x", "1.,0.,0.", "0.,0.,1."), ("y", "0.,1.,0.", "1.,0.,0."), ("z", "0.,0.,1.", "1.,0.,0.")] {
        let text = ball_cut_flat("0.,0.,1.", ".T.", ".F.", axis, reference);
        let plane = "#5=PLANE('',#4);";
        assert!(text.contains(plane));
        for off in [-3e-3_f64, -1e-4, -1e-5, 1e-5, 1e-4, 3e-3] {
            let moved = text.replace(
                plane,
                &format!("#90=CARTESIAN_POINT('',(0.,0.,{:?}));\n#91=AXIS2_PLACEMENT_3D('',#90,#2,#3);\n#5=PLANE('',#91);", 3.0 + off),
            );
            let imp = step_import(&moved).unwrap_or_else(|e| panic!("{what}, {off}: {e}"));
            assert!(imp.bodies.len() == 1 && imp.bodies[0].closed, "{what}, {off}: {:?}", imp.warnings);
            let got = measure(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{what}, {off}: {e}")).volume;
            assert!((got - ball).abs() < 1e-3 + 16.0 * PI * off.abs() * 1.01, "{what}, {off}: {got} for {ball}");
        }
    }
}

/// The same on a sphere (#25090): a ball of radius 5 cut flat by the plane z = 3, written as the
/// flat disc of radius 4 and the rest of the sphere sharing the disc's circle. With the sphere's
/// axis along x or y the circle winds round neither its axis nor a pole, so the sphere face is
/// the outside of its one loop beside a plane; along z the circle is a latitude, read so before.
/// Each reads as one closed body of two faces; the circle and the rest's seam from it to the pole
/// the rest covers as its edges; the circle's vertex and that pole. Volume 4/3·π·5³ less the
/// cap's π·2²·(3·5 − 2)/3, so 448π/3; area 4π·5² less the cap's 2π·5·2 plus the disc's 16π, so
/// 96π.
#[test]
fn a_ball_cut_flat_imports_as_the_sphere_less_the_cap_its_one_loop_bounds() {
    use std::f64::consts::PI;
    let (volume, area) = (448.0 * PI / 3.0, 96.0 * PI);
    for (what, axis, reference) in [("x", "1.,0.,0.", "0.,0.,1."), ("y", "0.,1.,0.", "1.,0.,0."), ("z", "0.,0.,1.", "1.,0.,0.")] {
        let t = ball_cut_flat("0.,0.,1.", ".T.", ".F.", axis, reference);
        let imp = step_import(&t).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(
            !imp.warnings.iter().any(|w| w.contains("turned over") || w.contains("left out") || w.contains("needs repair")),
            "{what}: {:?}",
            imp.warnings
        );
        assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!((m.faces, m.edges, m.vertices, m.shells), (2, 2, 2, 1), "{what}");
        assert!(rel(m.volume, volume) < 1e-6, "{what}: volume {} vs {volume}", m.volume);
        assert!(rel(m.area, area) < 1e-6, "{what}: area {} vs {area}", m.area);
    }
}

/// The ball of radius 5 about the origin cut flat by the plane x = 3, its sphere face bounded by
/// the cut's circle and by a slit: an edge for each step of `angles` along the circle of radius 5
/// in the plane y = 0 (the angle runs from +x towards -z), out and back. From π/2 to 3π/2 that is
/// the sphere's seam, from pole to pole through -x. `bounds` names the sphere face's bounds in
/// order: the slit (`S`) and the circle (`C`), in capitals where it is marked the outer one. The
/// circle runs as the rim of a hole, or with `cap` as the edge of the cap past the cut.
fn cut_ball_with_slit(angles: &[f64], bounds: &str, cap: bool) -> String {
    let (rim, flat, side) = if cap { (".T.", ".F.", ".F.") } else { (".F.", ".T.", ".T.") };
    let mut t = format!(
        "{HEAD}#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=SPHERICAL_SURFACE('',#4,5.);
#6=DIRECTION('',(0.,1.,0.));
#7=AXIS2_PLACEMENT_3D('',#1,#6,#3);
#8=CIRCLE('',#7,5.);
#9=CARTESIAN_POINT('',(3.,0.,0.));
#10=AXIS2_PLACEMENT_3D('',#9,#3,#6);
#11=CIRCLE('',#10,4.);
#12=CARTESIAN_POINT('',(3.,4.,0.));
#13=VERTEX_POINT('',#12);
#14=EDGE_CURVE('',#13,#13,#11,.T.);
#15=ORIENTED_EDGE('',*,*,#14,{rim});
#16=EDGE_LOOP('',(#15));
#17=ORIENTED_EDGE('',*,*,#14,{flat});
#18=EDGE_LOOP('',(#17));
#19=FACE_OUTER_BOUND('',#18,.T.);
#20=PLANE('',#10);
#21=ADVANCED_FACE('',(#19),#20,{side});
"
    );
    for (k, a) in angles.iter().enumerate() {
        let v = 100 + 10 * k;
        t += &format!("#{v}=CARTESIAN_POINT('',({:.15},0.,{:.15}));\n#{}=VERTEX_POINT('',#{v});\n", 5.0 * a.det_cos(), -5.0 * a.det_sin(), v + 1);
        if k > 0 {
            t += &format!("#{}=EDGE_CURVE('',#{},#{},#8,.T.);\n", v + 2, v - 9, v + 1);
            t += &format!("#{}=ORIENTED_EDGE('',*,*,#{},.T.);\n#{}=ORIENTED_EDGE('',*,*,#{},.F.);\n", v + 3, v + 2, v + 4, v + 2);
        }
    }
    let steps = 1..angles.len();
    let uses: Vec<String> = steps.clone().map(|k| format!("#{}", 103 + 10 * k)).chain(steps.rev().map(|k| format!("#{}", 104 + 10 * k))).collect();
    t += &format!("#30=EDGE_LOOP('',({}));\n", uses.join(","));
    for (k, b) in bounds.chars().enumerate() {
        let (name, on) = (if b.is_uppercase() { "FACE_OUTER_BOUND" } else { "FACE_BOUND" }, if b.eq_ignore_ascii_case(&'s') { 30 } else { 16 });
        t += &format!("#{}={name}('',#{on},.T.);\n", 31 + k);
    }
    t += "#33=ADVANCED_FACE('',(#31,#32),#5,.T.);\n#34=CLOSED_SHELL('',(#33,#21));\n#35=MANIFOLD_SOLID_BREP('Ball',#34);\n#36=SHAPE_REPRESENTATION('',(#35),$);\n";
    t + TAIL
}

/// A sphere face that has a slit beside the rim of a cut (#34295): a ball of radius 5 cut flat by
/// the plane x = 3, with the sphere's seam written as a bound of its own, came in as the cap past
/// the cut, 52π/3, the seam taken for a slit of no area and left out. The seam is the face's outer
/// bound whichever bound comes first or is marked outer, and whether it is one edge or two. A slit
/// that is only a part of the seam is left out, but it lies on the face, so the face is still the
/// ball's side of the rim. Volume 4/3·π·5³ less the cap's π·2²·(3·5 − 2)/3, so 448π/3; area
/// 2π·5·8 plus the disc's 16π, so 96π. With the seam the body has its edge and the rim, the two
/// poles and the rim's vertex; without it, the rim, a seam from it to the pole the face covers,
/// the rim's vertex and that pole. A slit in the cap itself leaves the cap: 52π/3, area
/// 2π·5·2 + 16π = 36π, the rim alone its edge.
#[test]
fn a_cut_ball_whose_sphere_face_has_a_slit_imports_on_the_slits_side() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let seam = [FRAC_PI_2, 3.0 * FRAC_PI_2];
    let (ball, cap) = ((448.0 * PI / 3.0, 96.0 * PI), (52.0 * PI / 3.0, 36.0 * PI));
    for (what, angles, bounds, is_cap, (volume, area), counts) in [
        ("the seam, as the issue writes it", &seam[..], "sc", false, ball, (2, 2, 3, 1)),
        ("the rim first", &seam, "cs", false, ball, (2, 2, 3, 1)),
        ("the rim marked outer", &seam, "sC", false, ball, (2, 2, 3, 1)),
        ("the seam marked outer", &seam, "Sc", false, ball, (2, 2, 3, 1)),
        ("the seam in two edges", &[FRAC_PI_2, 3.0, 3.0 * FRAC_PI_2], "sc", false, ball, (2, 3, 4, 1)),
        ("a part of the seam", &[2.5, 4.0], "sc", false, ball, (2, 2, 2, 1)),
        ("a part of the seam, marked outer", &[2.5, 4.0], "Sc", false, ball, (2, 2, 2, 1)),
        ("a part of the seam from a pole", &[FRAC_PI_2, 4.0], "cs", false, ball, (2, 2, 2, 1)),
        ("a slit in the cap", &[-0.3, 0.4], "sc", true, cap, (2, 1, 1, 1)),
    ] {
        let imp = step_import(&cut_ball_with_slit(angles, bounds, is_cap)).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("turned over") || w.contains("needs repair")), "{what}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(rel(m.volume, volume) < 1e-6, "{what}: volume {} vs {volume}", m.volume);
        assert!(rel(m.area, area) < 1e-5, "{what}: area {} vs {area}", m.area);
        assert_eq!((m.faces, m.edges, m.vertices, m.shells), counts, "{what}");
    }
}

/// The same ball with a blind hole of radius 3 bored along x from x = 4 down to x = 0 (#34295):
/// no flat face lies beside the sphere's, so only the slit says which side of the rim the face is.
/// With the seam or a part of it the ball is left: 4/3·π·5³ less the cap past x = 4,
/// π·1²·(3·5 − 1)/3, and less the bore, 36π, so 126π; area 2π·5·9 + 2π·3·4 + 9π = 123π.
/// And an ellipsoid, the ball of the issue squashed to 3/5 along z, a revolved ellipse with its
/// seam as a bound of its own: 3/5 of 448π/3.
#[test]
fn a_bored_ball_and_a_cut_ellipsoid_with_their_seam_as_a_bound_import_whole() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let whole = [FRAC_PI_2, 3.0 * FRAC_PI_2];
    let bore = "#40=CARTESIAN_POINT('',(0.,3.,0.));
#41=VERTEX_POINT('',#40);
#42=AXIS2_PLACEMENT_3D('',#1,#3,#6);
#43=CIRCLE('',#42,3.);
#44=EDGE_CURVE('',#41,#41,#43,.T.);
#45=VECTOR('',#3,1.);
#46=LINE('',#40,#45);
#47=EDGE_CURVE('',#41,#13,#46,.T.);
#48=ORIENTED_EDGE('',*,*,#44,.F.);
#49=ORIENTED_EDGE('',*,*,#47,.T.);
#50=ORIENTED_EDGE('',*,*,#47,.F.);
#51=EDGE_LOOP('',(#48,#49,#17,#50));
#52=FACE_OUTER_BOUND('',#51,.T.);
#53=CYLINDRICAL_SURFACE('',#42,3.);
#54=ADVANCED_FACE('',(#52),#53,.F.);
#55=ORIENTED_EDGE('',*,*,#44,.T.);
#56=EDGE_LOOP('',(#55));
#57=FACE_OUTER_BOUND('',#56,.T.);
#58=PLANE('',#42);
#59=ADVANCED_FACE('',(#57),#58,.T.);
#34=CLOSED_SHELL('',(#33,#54,#59));
";
    let bored = |angles: &[f64]| {
        let t = cut_ball_with_slit(angles, "sc", false);
        t.replace("(3.,0.,0.)", "(4.,0.,0.)")
            .replace("#11=CIRCLE('',#10,4.)", "#11=CIRCLE('',#10,3.)")
            .replace("(3.,4.,0.)", "(4.,3.,0.)")
            .replace("#34=CLOSED_SHELL('',(#33,#21));\n", bore)
    };
    let ellipsoid = cut_ball_with_slit(&whole, "sc", false)
        .replace("#5=SPHERICAL_SURFACE('',#4,5.)", "#60=AXIS1_PLACEMENT('',#1,#2);\n#5=SURFACE_OF_REVOLUTION('',#8,#60)")
        .replace("#8=CIRCLE('',#7,5.)", "#8=ELLIPSE('',#7,5.,3.)")
        .replace("#11=CIRCLE('',#10,4.)", "#11=ELLIPSE('',#10,4.,2.4)")
        .replace("5.000000000000000));", "3.));");
    for (what, text, volume, area) in [
        ("bored, its seam a bound", bored(&whole), 126.0 * PI, Some(123.0 * PI)),
        ("bored, a part of the seam", bored(&[2.5, 4.0]), 126.0 * PI, Some(123.0 * PI)),
        ("an ellipsoid, its seam a bound", ellipsoid, 0.6 * 448.0 * PI / 3.0, None),
    ] {
        let imp = step_import(&text).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("turned over") || w.contains("needs repair")), "{what}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(rel(m.volume, volume) < 1e-6, "{what}: volume {} vs {volume}", m.volume);
        assert!(area.is_none_or(|a| rel(m.area, a) < 1e-5), "{what}: area {} vs {area:?}", m.area);
    }
}

/// A tube of radii 10 and 8, 10 high about z, with two windows through its wall (#25089): one from
/// −100° to 100° at z 2 to 4, one from 80° to 280° at z 6 to 8, their sides in planes through the
/// axis. Each wall is one cylinder face bounded by its two rims and the two windows, with no seam.
/// The windows overlap in angle, so no ruling from rim to rim misses both; the walls were left
/// out ("a band whose other loops leave its seam no angle") and the solid came in open. It reads
/// as one closed body of the file's 12 faces. Its edges are the file's 28 (four rims, and twelve
/// of each window: four on each wall, four along its sides) and, on each wall, a seam through one
/// window: the rims and the window's two arcs there split, and two seam edges, so 28 + 2·6 = 40;
/// its vertices the file's 20 and the four splits on each wall, 28. Its volume is the tube's, π·(10² − 8²)·10 = 360π,
/// less each window's, a 200° sector of the ring 2 high, (200/360)·36π·2 = 40π: 280π.
#[test]
fn a_tube_whose_windows_together_cover_every_angle_imports_closed() {
    use std::f64::consts::PI;
    let imp = step_import(include_str!("../../../../tests/step-regressions/tube_windows_covering_every_angle.step")).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("surfaces")), "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!((m.faces, m.edges, m.vertices, m.shells), (12, 40, 28, 1));
    assert!(rel(m.volume, 280.0 * PI) < 1e-6, "volume {} vs {}", m.volume, 280.0 * PI);
}

/// A shaft of radius 10 and length 20 (z = 0..20) with a central groove of radius 6 and width 4
/// (z = 8..12) whose two outer cylindrical lands are written as one `ADVANCED_FACE` bounded by
/// four full-turn circle loops with no seam edges (#25900). The outer face splits into one face
/// per band, each gets a ruling seam, and the shaft imports as one closed solid of 7 faces, 9
/// edges and 6 vertices, with volume π·10²·16 + π·6²·4 = 1744π and area 696π.
#[test]
fn a_grooved_shaft_with_two_lands_in_one_cylinder_face_imports_closed() {
    use std::f64::consts::PI;
    let imp = step_import(include_str!("../../../../tests/step-regressions/grooved_shaft_one_cylinder_face.step")).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("surfaces")), "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!((m.faces, m.edges, m.vertices, m.shells), (7, 9, 6, 1));
    assert!(rel(m.volume, 1744.0 * PI) < 1e-6, "volume {} vs {}", m.volume, 1744.0 * PI);
    assert!(rel(m.area, 696.0 * PI) < 1e-6, "area {} vs {}", m.area, 696.0 * PI);
}

/// Both lands share one cylindrical STEP face with four interleaved full-circle bounds. All
/// four use FACE_BOUND, so the reader has no outer-bound hint. The waist and the two lands give
/// volume π·(8²·6 + 5²·3) = 459π. The three walls, two end disks and two shoulders give area 332π.
#[test]
fn a_multi_band_cylinder_face_without_an_outer_bound_imports_closed() {
    use std::f64::consts::PI;

    let imp = step_import(include_str!("../../../../tests/step-regressions/grooved_shaft_without_outer_bound.step")).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|warning| warning.contains("left out")), "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed, "{:?}", imp.warnings);

    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!((m.faces, m.shells), (7, 1));
    assert!(rel(m.volume, 459.0 * PI) < 1e-6, "volume {}", m.volume);
    assert!(rel(m.area, 332.0 * PI) < 1e-6, "area {}", m.area);
}

/// A capped cone band from r = 3 to r = 5 with height 2 has two +u rims in each STEP face.
/// The upper rim is either one whole circle or two half-circles. With either winding sign,
/// repair must enclose one frustum of volume 98π/3 and area (34 + 16√2)π.
#[test]
fn a_cone_band_with_two_rims_winding_alike_imports_closed() {
    use std::f64::consts::{PI, SQRT_2};

    for positive in [
        include_str!("../../../../tests/step-regressions/cone_band_rims_same_winding.step"),
        include_str!("../../../../tests/step-regressions/cone_band_split_rim_same_winding.step"),
    ] {
        // The conical band owns the first two bounds. Reverse both so the rims now wind in −u.
        let bounds: Vec<_> = positive.lines().filter(|line| line.contains("=FACE_BOUND(")).take(2).collect();
        assert_eq!(bounds.len(), 2);
        let mut negative = positive.to_owned();
        for bound in bounds {
            assert!(bound.ends_with(",.T.);"), "{bound}");
            negative = negative.replace(bound, &bound.replace(",.T.);", ",.F.);"));
        }
        for text in [positive, &negative] {
            let imp = step_import(text).unwrap();
            assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
            assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
            assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("imported as surfaces")), "{:?}", imp.warnings);

            let m = measure(&imp.bodies[0].body).unwrap();
            assert_eq!((m.faces, m.shells), (3, 1));
            assert!(rel(m.volume, 98.0 * PI / 3.0) < 1e-6, "volume {}", m.volume);
            assert!(rel(m.area, (34.0 + 16.0 * SQRT_2) * PI) < 1e-6, "area {}", m.area);
        }
    }
}

/// A ball of radius 5 and the plane z = 3 written as two faces sharing the plane's circle of
/// radius 4 about +z (run counter-clockwise about +z): the flat, on the plane with normal
/// `normal`, its loop the circle run `flat`; the sphere about `axis` (x axis `reference`), its
/// loop the circle run `rest`.
fn ball_cut_flat(normal: &str, flat: &str, rest: &str, axis: &str, reference: &str) -> String {
    let mut t = String::from(HEAD);
    t += &format!(
        "#1=CARTESIAN_POINT('',(0.,0.,3.));
#2=DIRECTION('',({normal}));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=PLANE('',#4);
"
    );
    t += "#26=DIRECTION('',(0.,0.,1.));
#27=AXIS2_PLACEMENT_3D('',#1,#26,#3);
#6=CIRCLE('',#27,4.);
";
    t += "#7=CARTESIAN_POINT('',(4.,0.,3.));
#8=VERTEX_POINT('',#7);
#9=EDGE_CURVE('',#8,#8,#6,.T.);
";
    t += &format!(
        "#10=ORIENTED_EDGE('',*,*,#9,{flat});
#11=EDGE_LOOP('',(#10));
#12=FACE_OUTER_BOUND('',#11,.T.);
#13=ADVANCED_FACE('Flat',(#12),#5,.T.);
"
    );
    t += &format!(
        "#14=CARTESIAN_POINT('',(0.,0.,0.));
#15=DIRECTION('',({axis}));
#16=DIRECTION('',({reference}));
#17=AXIS2_PLACEMENT_3D('',#14,#15,#16);
#18=SPHERICAL_SURFACE('',#17,5.);
"
    );
    t += &format!(
        "#19=ORIENTED_EDGE('',*,*,#9,{rest});
#20=EDGE_LOOP('',(#19));
#21=FACE_OUTER_BOUND('',#20,.T.);
#22=ADVANCED_FACE('Rest',(#21),#18,.T.);
"
    );
    t += "#23=CLOSED_SHELL('',(#13,#22));
#24=MANIFOLD_SOLID_BREP('Ball',#23);
#25=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#24),#70);
";
    t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    t
}

/// A plane beside a sphere face whose one loop runs clockwise settles nothing where it does not
/// confirm the loop's way round (#25090), and the sphere face stays the patch its loop encloses:
/// a dome, the sphere above z = 3 (axis along x, so the circle winds round neither its axis nor
/// a pole), with the flat facing −z and the dome's loop run the same way as the flat's (the
/// file's loop the wrong way round); and the flat facing −z with its loop run clockwise about its
/// normal (the flat the wrong way round), the sphere's loop the other way from it, clockwise
/// round the dome. Neither is completed into the rest of the sphere: the sphere face stays the
/// patch above the plane its loop encloses, which with the disc bounds the dome whichever way
/// the reader turns the two, 52π/3, the cap of height 2 of a sphere of radius 5,
/// π·2²·(3·5 − 2)/3.
#[test]
fn a_plane_that_does_not_confirm_a_sphere_faces_loop_leaves_it_the_patch() {
    use std::f64::consts::PI;
    let volume = 52.0 * PI / 3.0;
    for (what, normal, flat, rest) in
        [("the dome's loop run like the flat's", "0.,0.,-1.", ".F.", ".F."), ("the flat clockwise", "0.,0.,-1.", ".T.", ".F.")]
    {
        let t = ball_cut_flat(normal, flat, rest, "1.,0.,0.", "0.,0.,1.");
        let imp = step_import(&t).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(!imp.warnings.iter().any(|w| w.contains("outside of their loops")), "{what}: {:?}", imp.warnings);
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(rel(m.volume, volume) < 1e-6, "{what}: volume {} vs {volume}: {:?}", m.volume, imp.warnings);
    }
}

/// Two rings (tori about z: R 20 at the origin and R 30 at x = 52, both r 5) written as one
/// body or as their overlap, each of the two faces a torus less or within a disc cut out of it
/// by the curve the surfaces meet in: two cubic B-spline edges between (21, 0, ±4.899), built
/// here as chains of Hermite pieces from the exact intersection. No seam edges are written.
/// `lens` writes the loops the way the overlap needs them (the faces are the two discs);
/// otherwise each loop runs the other way and each face is its torus less its disc.
fn two_rings_step(lens: bool) -> String {
    use std::f64::consts::{FRAC_PI_2, PI};
    let (ra, rb, r, cb) = (20.0_f64, 30.0_f64, 5.0_f64, 52.0_f64);
    // On torus A at longitude u and tube angle v.
    let on_a = |u: f64, v: f64| [(ra + r * v.det_cos()) * u.det_cos(), (ra + r * v.det_cos()) * u.det_sin(), r * v.det_sin()];
    // Negative inside torus B.
    let in_b = |p: [f64; 3]| ((p[0] - cb).det_hypot(p[1]) - rb).det_powi(2) + p[2] * p[2] - r * r;
    // The tubes' surfaces meet in the plane y = 0 where cos v = (cb - ra - rb) / (2 r).
    let v0 = ((cb - ra - rb) / (2.0 * r)).det_acos();
    // The longitude along torus A, beyond the plane, at which the tube angle `v` meets torus B.
    let longitude = |v: f64| {
        let (mut lo, mut hi) = (0.0_f64, FRAC_PI_2);
        for _ in 0..100 {
            let mid = 0.5 * (lo + hi);
            if in_b(on_a(mid, v)) < 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };
    // The curve as a function of t: t in [-pi/2, 3pi/2] goes once round, through y > 0 first.
    // The tube angle follows v0 sin t, so the curve is smooth where it turns at its two ends.
    let curve = |t: f64| {
        let u = if t.det_cos().abs() < 1e-12 {
            0.0
        } else if t.det_cos() > 0.0 {
            longitude(v0 * t.det_sin())
        } else {
            -longitude(v0 * t.det_sin())
        };
        on_a(u, v0 * t.det_sin())
    };
    let slope = |t: f64| {
        let h = 1e-4;
        let (p, q) = (curve(t - h), curve(t + h));
        [(q[0] - p[0]) / (2.0 * h), (q[1] - p[1]) / (2.0 * h), (q[2] - p[2]) / (2.0 * h)]
    };
    let mut lines: Vec<String> = Vec::new();
    fn add(lines: &mut Vec<String>, body: String) -> usize {
        lines.push(format!("#{}={body};\n", lines.len() + 1));
        lines.len()
    }
    fn point(lines: &mut Vec<String>, p: [f64; 3]) -> usize {
        add(lines, format!("CARTESIAN_POINT('',({:.16},{:.16},{:.16}))", p[0], p[1], p[2]))
    }
    fn direction(lines: &mut Vec<String>, d: [f64; 3]) -> usize {
        add(lines, format!("DIRECTION('',({:.1},{:.1},{:.1}))", d[0], d[1], d[2]))
    }
    // One edge: the curve over `[t0, t0 + pi]` in `pieces` Hermite pieces, between two vertices.
    let pieces: usize = 24;
    let edge = |lines: &mut Vec<String>, t0: f64| {
        let step = PI / pieces as f64;
        let mut ids = Vec::new();
        for i in 0..pieces {
            let (ta, tb) = (t0 + step * i as f64, t0 + step * (i + 1) as f64);
            let (pa, pb, da, db) = (curve(ta), curve(tb), slope(ta), slope(tb));
            let third = step / 3.0;
            let mut four = vec![pa, [pa[0] + da[0] * third, pa[1] + da[1] * third, pa[2] + da[2] * third]];
            four.push([pb[0] - db[0] * third, pb[1] - db[1] * third, pb[2] - db[2] * third]);
            four.push(pb);
            // The piece's first point is the one before's last.
            for (k, q) in four.into_iter().enumerate() {
                if i > 0 && k == 0 {
                    continue;
                }
                ids.push(point(lines, q));
            }
        }
        let mut multiplicities = vec!["4".to_string()];
        multiplicities.extend((1..pieces).map(|_| "3".to_string()));
        multiplicities.push("4".to_string());
        let knots: Vec<String> = (0..=pieces).map(|k| format!("{k}.0")).collect();
        let refs: Vec<String> = ids.iter().map(|i| format!("#{i}")).collect();
        let spline = add(
            lines,
            format!(
                "B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.)",
                refs.join(","),
                multiplicities.join(","),
                knots.join(",")
            ),
        );
        (spline, curve(t0), curve(t0 + PI))
    };
    // Bottom to top through y > 0, then top to bottom through y < 0.
    let (c1, bottom, top) = edge(&mut lines, -FRAC_PI_2);
    let (c2, _, _) = edge(&mut lines, FRAC_PI_2);
    let vb = point(&mut lines, bottom);
    let vb = add(&mut lines, format!("VERTEX_POINT('',#{vb})"));
    let vt = point(&mut lines, top);
    let vt = add(&mut lines, format!("VERTEX_POINT('',#{vt})"));
    let e1 = add(&mut lines, format!("EDGE_CURVE('',#{vb},#{vt},#{c1},.T.)"));
    let e2 = add(&mut lines, format!("EDGE_CURVE('',#{vt},#{vb},#{c2},.T.)"));
    let torus = |lines: &mut Vec<String>, centre: [f64; 3], major: f64| {
        let (c, z, x) = (point(lines, centre), direction(lines, [0.0, 0.0, 1.0]), direction(lines, [1.0, 0.0, 0.0]));
        let frame = add(lines, format!("AXIS2_PLACEMENT_3D('',#{c},#{z},#{x})"));
        add(lines, format!("TOROIDAL_SURFACE('',#{frame},{major:.1},{r:.1})"))
    };
    let (ta, tb) = (torus(&mut lines, [0.0, 0.0, 0.0], ra), torus(&mut lines, [cb, 0.0, 0.0], rb));
    // Torus A's loop goes top to bottom through y > 0 and back through y < 0, the face on its
    // left seen from outside: the edges backwards. Torus B's loop is that one reversed. The
    // overlap has each loop the other way.
    let (a_uses, b_uses) = if lens { ([(e1, 'T'), (e2, 'T')], [(e2, 'F'), (e1, 'F')]) } else { ([(e1, 'F'), (e2, 'F')], [(e2, 'T'), (e1, 'T')]) };
    let face = |lines: &mut Vec<String>, uses: [(usize, char); 2], surface: usize| {
        let oriented: Vec<String> = uses.iter().map(|&(e, s)| format!("#{}", add(lines, format!("ORIENTED_EDGE('',*,*,#{e},.{s}.)")))).collect();
        let lp = add(lines, format!("EDGE_LOOP('',({}))", oriented.join(",")));
        let bound = add(lines, format!("FACE_BOUND('',#{lp},.T.)"));
        add(lines, format!("ADVANCED_FACE('',(#{bound}),#{surface},.T.)"))
    };
    let (fa, fb) = (face(&mut lines, a_uses, ta), face(&mut lines, b_uses, tb));
    let shell = add(&mut lines, format!("CLOSED_SHELL('',(#{fa},#{fb}))"));
    let solid = add(&mut lines, format!("MANIFOLD_SOLID_BREP('rings',#{shell})"));
    let ctx = lines.len() as u64 + 2;
    add(&mut lines, format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{solid}),#{ctx})"));
    let mut t = String::from(HEAD);
    t += &lines.concat();
    t += &context(ctx, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    t
}

/// Two rings joined into one body, written as two faces that each have one loop and no seam edge
/// (#20550): torus A less the disc of it inside torus B, and torus B less the disc of it inside
/// torus A. Each loop runs clockwise about its face's normal round the disc, so the face is the
/// rest of its torus; it was read as the disc turned over, both faces on discs and no volume.
/// The rings' volume is 2π²r²(R₁ + R₂) = 2500π² less the overlap's 1051.39224 (worked out by
/// integrating over z the overlap of the two cross-section annuli), the area 1000π² less the
/// overlap's 635.62684. Written the other way round, the same faces are the two discs, the
/// overlap itself, and stay so.
#[test]
fn two_rings_written_as_a_torus_less_a_disc_each_import_whole() {
    use std::f64::consts::PI;
    let (lens_volume, lens_area) = (1051.39223963_f64, 635.62684119_f64);
    for (what, lens, volume, area) in
        [("the rings joined", false, 2500.0 * PI * PI - lens_volume, 1000.0 * PI * PI - lens_area), ("their overlap", true, lens_volume, lens_area)]
    {
        let imp = step_import(&two_rings_step(lens)).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(
            !imp.warnings.iter().any(|w| w.contains("turned over") || w.contains("left out") || w.contains("repair")),
            "{what}: {:?}",
            imp.warnings
        );
        assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!((m.faces, m.shells), (2, 1), "{what}");
        assert!(rel(m.volume, volume) < 1e-5, "{what}: volume {} vs {volume}", m.volume);
        assert!(rel(m.area, area) < 1e-5, "{what}: area {} vs {area}", m.area);
    }
}

/// A tube bent through the angles `bends` in turn (#34575): its centre line is the circle of
/// radius 30 about the z axis through (0, −30, 0), from (0, 0, 0) on it clockwise about +z (two
/// quarter bends: round through (30, −30, 0) to (0, −60, 0)). Its walls have the radii `walls`,
/// the outer one first; with one, it is a solid rod. Its ends are flat, across the tube. Each
/// wall of each bend is one face on its own torus about that axis, bounded by the two circles at
/// its ends and one seam edge round the axis, at tube angle `seam` (0 on the outer equator,
/// rising towards +z). The inner walls face into the tube (`same_sense` false). The innermost
/// wall of bend `j`, where `against[j]`, has its loop listed the way round that disagrees with
/// its `same_sense`: clockwise about its surface's normal on the outer wall, counter-clockwise
/// on an inner one.
fn bent_tube_step(walls: &[f64], bends: &[f64], against: &[bool], seam: f64) -> String {
    use std::f64::consts::FRAC_PI_2;
    let (bend, centre) = (30.0_f64, [0.0, -30.0, 0.0]);
    let longitudes: Vec<f64> = std::iter::once(FRAC_PI_2)
        .chain(bends.iter().scan(FRAC_PI_2, |u, b| {
            *u -= b;
            Some(*u)
        }))
        .collect();
    let mut lines: Vec<String> = Vec::new();
    fn add(lines: &mut Vec<String>, body: String) -> usize {
        lines.push(format!("#{}={body};\n", lines.len() + 1));
        lines.len()
    }
    fn point(lines: &mut Vec<String>, p: [f64; 3]) -> usize {
        add(lines, format!("CARTESIAN_POINT('',({:.16},{:.16},{:.16}))", p[0], p[1], p[2]))
    }
    fn frame(lines: &mut Vec<String>, origin: [f64; 3], axis: [f64; 3], x: [f64; 3]) -> usize {
        let o = point(lines, origin);
        let a = add(lines, format!("DIRECTION('',({:.16},{:.16},{:.16}))", axis[0], axis[1], axis[2]));
        let x = add(lines, format!("DIRECTION('',({:.16},{:.16},{:.16}))", x[0], x[1], x[2]));
        add(lines, format!("AXIS2_PLACEMENT_3D('',#{o},#{a},#{x})"))
    }
    let at = |p: [f64; 3], d: [f64; 3], s: f64| [p[0] + d[0] * s, p[1] + d[1] * s, p[2] + d[2] * s];
    let z = [0.0, 0.0, 1.0];
    // Out from the axis at a longitude, and the way the tube runs there as the longitude grows.
    let radial = |u: f64| [u.det_cos(), u.det_sin(), 0.0];
    let along = |u: f64| [-u.det_sin(), u.det_cos(), 0.0];
    let back = |d: [f64; 3]| [-d[0], -d[1], -d[2]];
    // Each wall: the circles at the three longitudes, round the tube the way its tube angle
    // grows (about the tube's way back), each from its one vertex at the seam's tube angle; and
    // each bend's seam, round the axis the way the longitude grows, from the bend's far end.
    let mut circles = vec![vec![0_usize; longitudes.len()]; walls.len()];
    let mut seams = vec![vec![0_usize; bends.len()]; walls.len()];
    for (w, &radius) in walls.iter().enumerate() {
        let mut vertices = vec![0_usize; longitudes.len()];
        for (k, &u) in longitudes.iter().enumerate() {
            let middle = at(centre, radial(u), bend);
            let out = at(at([0.0; 3], radial(u), seam.det_cos()), z, seam.det_sin());
            let p = point(&mut lines, at(middle, out, radius));
            vertices[k] = add(&mut lines, format!("VERTEX_POINT('',#{p})"));
            let f = frame(&mut lines, middle, back(along(u)), out);
            let c = add(&mut lines, format!("CIRCLE('',#{f},{radius:.1})"));
            circles[w][k] = add(&mut lines, format!("EDGE_CURVE('',#{},#{},#{c},.T.)", vertices[k], vertices[k]));
        }
        for j in 0..bends.len() {
            let f = frame(&mut lines, at(centre, z, radius * seam.det_sin()), z, [1.0, 0.0, 0.0]);
            let c = add(&mut lines, format!("CIRCLE('',#{f},{:.16})", bend + radius * seam.det_cos()));
            seams[w][j] = add(&mut lines, format!("EDGE_CURVE('',#{},#{},#{c},.T.)", vertices[j + 1], vertices[j]));
        }
    }
    let face = |lines: &mut Vec<String>, bounds: &[(&str, Vec<(usize, bool)>)], surface: usize, sense: bool| {
        let mut ids = Vec::new();
        for (kind, uses) in bounds {
            let oriented: Vec<String> = uses
                .iter()
                .map(|&(e, s)| format!("#{}", add(lines, format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if s { 'T' } else { 'F' }))))
                .collect();
            let l = add(lines, format!("EDGE_LOOP('',({}))", oriented.join(",")));
            ids.push(format!("#{}", add(lines, format!("{kind}('',#{l},.T.)"))));
        }
        add(lines, format!("ADVANCED_FACE('',({}),#{surface},.{}.)", ids.join(","), if sense { 'T' } else { 'F' }))
    };
    let mut faces = Vec::new();
    for (w, &radius) in walls.iter().enumerate() {
        let outer = w == 0;
        for j in 0..bends.len() {
            let f = frame(&mut lines, centre, z, [1.0, 0.0, 0.0]);
            let torus = add(&mut lines, format!("TOROIDAL_SURFACE('',#{f},{bend:.1},{radius:.1})"));
            // Counter-clockwise about the torus's normal (out of the tube) round the bend's
            // (longitude, tube angle) box: along the seam, up the near circle, back along the
            // seam, down the far circle.
            let (s, near, far) = (seams[w][j], circles[w][j], circles[w][j + 1]);
            let mut uses = vec![(s, true), (near, true), (s, false), (far, false)];
            if outer == (w + 1 == walls.len() && against.get(j) == Some(&true)) {
                uses.reverse();
                uses.iter_mut().for_each(|u| u.1 = !u.1);
            }
            faces.push(face(&mut lines, &[("FACE_BOUND", uses)], torus, outer));
        }
    }
    // The first end faces back the way the longitude grows, the last on along it. The circles
    // round the tube run counter-clockwise about that way back, so clockwise about the first
    // end's normal and counter-clockwise about the last's.
    let last = longitudes.len() - 1;
    for (k, first) in [(0, true), (last, false)] {
        let u = longitudes[k];
        let normal = if first { along(u) } else { back(along(u)) };
        let f = frame(&mut lines, at(centre, radial(u), bend), normal, z);
        let plane = add(&mut lines, format!("PLANE('',#{f})"));
        let mut bounds = vec![("FACE_OUTER_BOUND", vec![(circles[0][k], !first)])];
        bounds.extend(circles.iter().skip(1).map(|c| ("FACE_BOUND", vec![(c[k], first)])));
        faces.push(face(&mut lines, &bounds, plane, true));
    }
    let list: Vec<String> = faces.iter().map(|f| format!("#{f}")).collect();
    let shell = add(&mut lines, format!("CLOSED_SHELL('',({}))", list.join(",")));
    let solid = add(&mut lines, format!("MANIFOLD_SOLID_BREP('tube',#{shell})"));
    let ctx = lines.len() as u64 + 2;
    add(&mut lines, format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{solid}),#{ctx})"));
    let mut t = String::from(HEAD);
    t += &lines.concat();
    t += &context(ctx, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    t
}

/// The bent tube of [`bent_tube_step`] imports whole whichever inner wall's loop disagrees with
/// its `same_sense`. One that did, beside the other bend's inner wall, was read as the rest of
/// its torus round its loop: the tube came in closed, reaching x = −35, with 2.3 times its
/// volume and no error (#34575). By Pappus the tube's volume is its ring's area π(8² − 5²) times
/// its centre line's length 30π, and its area is the two walls' 2π(8 + 5) times 30π and the two
/// rings.
#[test]
fn a_tube_bent_through_two_torus_faces_imports_whole_whichever_loop_disagrees() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let volume = PI * (64.0 - 25.0) * 30.0 * PI;
    let area = 2.0 * PI * 13.0 * 30.0 * PI + 2.0 * PI * (64.0 - 25.0);
    let mut failed = Vec::new();
    for against in [[false, false], [true, false], [false, true], [true, true]] {
        for seam in [0.0, FRAC_PI_2, PI] {
            let what = format!("inner loops against same_sense {against:?}, seam at tube angle {seam:.3}");
            let imp = match step_import(&bent_tube_step(&[8.0, 5.0], &[FRAC_PI_2, FRAC_PI_2], &against, seam)) {
                Ok(imp) => imp,
                Err(e) => {
                    failed.push(format!("{what}: {e}"));
                    continue;
                }
            };
            let body = imp.bodies.first().filter(|b| imp.bodies.len() == 1 && b.closed && b.refused.is_none() && !b.body.is_surface());
            let m = body.and_then(|b| measure(&b.body).ok());
            let fits = m.as_ref().is_some_and(|m| {
                let (lo, hi) = (m.bbox.min, m.bbox.max);
                let corners = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z];
                rel(m.volume, volume) < 1e-6
                    && rel(m.area, area) < 1e-6
                    && corners.iter().zip([0.0, -68.0, -8.0, 38.0, 8.0, 8.0]).all(|(a, b)| (a - b).abs() < 1e-4)
            });
            if !fits {
                failed.push(format!(
                    "{what}: {:?} against volume {volume}, area {area}: {:?}",
                    m.map(|m| (m.faces, m.volume, m.area, m.bbox)),
                    imp.warnings
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A rod of radius 8 bent through three, four and five bends ([`bent_tube_step`] with one wall)
/// imports whole whichever bends have their loops the wrong way round. With the bends of 30°,
/// 90° and 30° all three the wrong way round, the middle one was read as the rest of its torus:
/// it has only bends beside it, and with their loops as wrong as its own each confirmed it. The
/// rod came in closed with 22205.355 mm³ (#34575). By Pappus its volume is its section π 8²
/// times its centre line's length, 30 times the bends' angle, and its area is the section's
/// perimeter 2π 8 times that length and the two discs.
#[test]
fn a_rod_bent_through_three_to_five_torus_faces_imports_whole_whichever_loops_disagree() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let mut failed = Vec::new();
    for degrees in [&[30.0, 90.0, 30.0][..], &[30.0, 40.0, 50.0, 30.0], &[30.0; 5]] {
        let bends: Vec<f64> = degrees.iter().map(|d| d * PI / 180.0).collect();
        let length = 30.0 * bends.iter().sum::<f64>();
        let (volume, area) = (PI * 64.0 * length, 2.0 * PI * 8.0 * length + 2.0 * PI * 64.0);
        for wrong in 0..1_u32 << bends.len() {
            let against: Vec<bool> = (0..bends.len()).map(|j| wrong >> j & 1 == 1).collect();
            for seam in [0.0, FRAC_PI_2] {
                let what = format!("bends {degrees:?}, loops against same_sense {against:?}, seam at tube angle {seam:.3}");
                let imp = match step_import(&bent_tube_step(&[8.0], &bends, &against, seam)) {
                    Ok(imp) => imp,
                    Err(e) => {
                        failed.push(format!("{what}: {e}"));
                        continue;
                    }
                };
                let body = imp.bodies.first().filter(|b| imp.bodies.len() == 1 && b.closed && b.refused.is_none() && !b.body.is_surface());
                let m = body.and_then(|b| measure(&b.body).ok());
                if !m.as_ref().is_some_and(|m| rel(m.volume, volume) < 1e-6 && rel(m.area, area) < 1e-6) {
                    failed.push(format!(
                        "{what}: {:?} against volume {volume}, area {area}: {:?}",
                        m.map(|m| (m.faces, m.volume, m.area)),
                        imp.warnings
                    ));
                }
            }
        }
    }
    let volume = PI * 64.0 * 30.0 * (150.0 * PI / 180.0);
    assert!((volume - 15791.367).abs() < 1e-3, "{volume}");
    assert!(failed.is_empty(), "{} of 112 imports: {failed:#?}", failed.len());
}

/// The lens of #22669 on the sphere of radius 100 about the origin, bounded by two circle arcs
/// that meet at A = (60, 69.28, −40) and B = (60, 69.28, 40): the sphere's circle in the plane
/// x = 60 (radius 80 about +x) from A to B through (60, 80, 0), and its circle through B,
/// (`x1`, y, 0) and A back to A. The sphere's frame has its axis along `pole` and its reference
/// direction +z. Written as an open shell, or `closed` by the two planes of the circles, which
/// meet along AB. Returns the file and, in closed form, the lens's area, the closed wedge's area
/// and its volume.
fn sphere_lens_step(x1: f64, pole: [f64; 3], closed: bool) -> (String, f64, f64, f64) {
    use std::f64::consts::PI;
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let unit = |a: [f64; 3]| {
        let l = dot(a, a).sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    };
    let (radius, x0) = (100.0_f64, 60.0_f64);
    let r1 = (radius * radius - x0 * x0).sqrt();
    let (a, b) = ([x0, r1 * 0.75_f64.sqrt(), -0.5 * r1], [x0, r1 * 0.75_f64.sqrt(), 0.5 * r1]);
    // The second circle: in the plane through A, B and P, about the axis it runs round from B
    // through P to A; its centre c2 at the signed distance d along that axis.
    let p = [x1, (radius * radius - x1 * x1).sqrt(), 0.0];
    let n = unit(cross(sub(a, p), sub(b, p)));
    let d = dot(n, p);
    let c2 = [n[0] * d, n[1] * d, n[2] * d];
    let r2 = (radius * radius - d * d).sqrt();
    // By Gauss-Bonnet the lens's area over R² is 2π less its two corners' turns (π less the
    // angle α between the arcs at A, the same at B) less each arc's geodesic curvature: the lens
    // lies inside the cap of the circle at x = 60 (cos ρ = 60 / R, over its 60° arc) and outside
    // the other's (cos ρ = |d| / R, over its arc's angle φ2).
    let t1 = unit(cross([1.0, 0.0, 0.0], sub(a, [x0, 0.0, 0.0])));
    let t2 = unit(cross(sub(a, c2), n));
    let alpha = dot(t1, t2).det_acos();
    let phi1 = PI / 3.0;
    let phi2 = dot(unit(sub(b, c2)), unit(sub(a, c2))).det_acos();
    let lens = radius * radius * (2.0 * alpha - x0 / radius * phi1 + d.abs() / radius * phi2);
    // The planes' faces: each the circular segment between its arc and the chord AB. The volume
    // is a third of the integral of p · n over the boundary: R on the sphere, the plane's
    // signed distance from the centre on each plane (−60 facing −x, |d| facing towards c2).
    let segment = |r: f64, phi: f64| 0.5 * r * r * (phi - phi.det_sin());
    let (s1, s2) = (segment(r1, phi1), segment(r2, phi2));
    let area = lens + s1 + s2;
    let volume = (radius * lens - x0 * s1 + d.abs() * s2) / 3.0;

    let mut lines: Vec<String> = Vec::new();
    fn add(lines: &mut Vec<String>, body: String) -> usize {
        lines.push(format!("#{}={body};\n", lines.len() + 1));
        lines.len()
    }
    let xyz = |q: [f64; 3]| format!("({:.17E},{:.17E},{:.17E})", q[0], q[1], q[2]);
    let frame = |lines: &mut Vec<String>, o: [f64; 3], z: [f64; 3], x: [f64; 3]| {
        let (o, z, x) = (
            add(lines, format!("CARTESIAN_POINT('',{})", xyz(o))),
            add(lines, format!("DIRECTION('',{})", xyz(z))),
            add(lines, format!("DIRECTION('',{})", xyz(x))),
        );
        add(lines, format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"))
    };
    let vertex = |lines: &mut Vec<String>, q: [f64; 3]| {
        let q = add(lines, format!("CARTESIAN_POINT('',{})", xyz(q)));
        add(lines, format!("VERTEX_POINT('',#{q})"))
    };
    let (va, vb) = (vertex(&mut lines, a), vertex(&mut lines, b));
    let f1 = frame(&mut lines, [x0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let k1 = add(&mut lines, format!("CIRCLE('',#{f1},{r1:.17E})"));
    let arc1 = add(&mut lines, format!("EDGE_CURVE('',#{va},#{vb},#{k1},.T.)"));
    let f2 = frame(&mut lines, c2, n, unit(sub(b, c2)));
    let k2 = add(&mut lines, format!("CIRCLE('',#{f2},{r2:.17E})"));
    let arc2 = add(&mut lines, format!("EDGE_CURVE('',#{vb},#{va},#{k2},.T.)"));
    let face = |lines: &mut Vec<String>, uses: &[(usize, bool)], surface: usize| {
        let oriented: Vec<String> =
            uses.iter().map(|&(e, s)| format!("#{}", add(lines, format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if s { 'T' } else { 'F' })))).collect();
        let lp = add(lines, format!("EDGE_LOOP('',({}))", oriented.join(",")));
        let bound = add(lines, format!("FACE_BOUND('',#{lp},.T.)"));
        add(lines, format!("ADVANCED_FACE('',(#{bound}),#{surface},.T.)"))
    };
    let fs = frame(&mut lines, [0.0; 3], unit(pole), [0.0, 0.0, 1.0]);
    let sphere = add(&mut lines, format!("SPHERICAL_SURFACE('',#{fs},{radius:.1})"));
    let lens_face = face(&mut lines, &[(arc1, true), (arc2, true)], sphere);
    let (item, representation) = if closed {
        // Each plane faces out of the wedge: −x, and towards c2 (the lens lies outside the
        // second circle's cap).
        let o = add(&mut lines, format!("CARTESIAN_POINT('',{})", xyz(a)));
        let dir = add(&mut lines, format!("DIRECTION('',{})", xyz(unit(sub(b, a)))));
        let v = add(&mut lines, format!("VECTOR('',#{dir},{:.17E})", 2.0 * a[2].abs()));
        let line = add(&mut lines, format!("LINE('',#{o},#{v})"));
        let chord = add(&mut lines, format!("EDGE_CURVE('',#{va},#{vb},#{line},.T.)"));
        let fp1 = frame(&mut lines, [x0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let plane1 = add(&mut lines, format!("PLANE('',#{fp1})"));
        let fp2 = frame(&mut lines, c2, unit(c2), unit(sub(b, c2)));
        let plane2 = add(&mut lines, format!("PLANE('',#{fp2})"));
        let side1 = face(&mut lines, &[(arc1, false), (chord, true)], plane1);
        let side2 = face(&mut lines, &[(arc2, false), (chord, false)], plane2);
        let shell = add(&mut lines, format!("CLOSED_SHELL('',(#{lens_face},#{side1},#{side2}))"));
        (add(&mut lines, format!("MANIFOLD_SOLID_BREP('wedge',#{shell})")), "ADVANCED_BREP_SHAPE_REPRESENTATION")
    } else {
        let shell = add(&mut lines, format!("OPEN_SHELL('',(#{lens_face}))"));
        (add(&mut lines, format!("SHELL_BASED_SURFACE_MODEL('lens',(#{shell}))")), "MANIFOLD_SURFACE_SHAPE_REPRESENTATION")
    };
    let ctx = lines.len() as u64 + 2;
    add(&mut lines, format!("{representation}('',(#{item}),#{ctx})"));
    let mut t = String::from(HEAD);
    t += &lines.concat();
    t += &context(ctx, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    (t, lens, area, volume)
}

/// A sphere face whose sphere's frame holds its pole inside the face reads as the same face as
/// with the pole outside (#22669; a dished face of a part from another CAD program has it so):
/// the issue's lens with the pole at (100, 0, 0), outside it, then with the pole inside, on the
/// lens up to x = 62 and on the thinner one up to x = 61, each as a sheet and closed. With the
/// pole inside, the face gets a seam from its loop to the pole.
/// The seam's meridian frame missed the curve record's unit-and-square check on the first
/// ("the frame's axes are not unit and square"), and on the thinner one, whose arcs pass 0.6 mm
/// from the pole, the loop was not found to cross the seam's angle ("a loop round a pole that
/// misses its seam's angle"): the sheet was refused, the closed wedge came in open without it.
#[test]
fn a_sphere_face_that_holds_its_frames_pole_reads_as_with_the_pole_outside() {
    for (x1, pole) in [(62.0, [1.0, 0.0, 0.0]), (62.0, [61.0, 79.6806, 0.0]), (61.0, [60.5, 79.6225, 0.0])] {
        let inside = pole[1] != 0.0;
        for closed in [false, true] {
            let case = format!("x1 {x1}, pole {pole:?}, closed {closed}");
            let (text, lens, area, volume) = sphere_lens_step(x1, pole, closed);
            let imp = step_import(&text).unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(imp.bodies.len(), 1, "{case}: {:?}", imp.warnings);
            let body = &imp.bodies[0];
            assert!(body.refused.is_none(), "{case}: {:?}", imp.warnings);
            assert_eq!((body.closed, body.body.is_surface()), (closed, !closed), "{case}: {:?}", imp.warnings);
            let m = measure(&body.body).unwrap_or_else(|e| panic!("{case}: {e}"));
            // The arcs (and the chord) between A and B. With the pole inside, the seam to it and
            // the arc it starts on split in two: A and B lie at angles about the axis that the
            // arcs' pieces passing near the pole also reach (their control hulls fan out round
            // it), so the seam starts in the middle of the widest range of angles the loop passes
            // once, on a new vertex.
            let (faces, edges) = if closed { (3, 3) } else { (1, 2) };
            let seam = 2 * usize::from(inside);
            assert_eq!((m.faces, m.edges, m.vertices, m.shells), (faces, edges + seam, 2 + seam, 1), "{case}: {:?}", imp.warnings);
            assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("refused")), "{case}: {:?}", imp.warnings);
            if inside {
                // The seam ends on the pole, at R along the sphere's axis, and the sphere's face
                // uses it twice, once each way.
                let record = body.body.record();
                let l = pole.iter().map(|c| c * c).sum::<f64>().sqrt();
                let at = pole.map(|c| 100.0 * c / l);
                let on_pole = |v: u32| {
                    let p = record.vertices[v as usize].point;
                    (0..3).map(|i| (p[i] - at[i]).det_powi(2)).sum::<f64>().sqrt() < 1e-9 * 100.0
                };
                let seams: Vec<usize> = (0..record.edges.len()).filter(|&e| record.edges[e].vertices.iter().any(|&v| on_pole(v))).collect();
                assert_eq!(seams.len(), 1, "{case}: one edge to the pole");
                let mut ways = Vec::new();
                for face in &record.faces {
                    for l in &face.loops {
                        if let solidcore_record::brep::Loop::Edges { edges } = l {
                            ways.extend(edges.iter().filter(|u| u.edge as usize == seams[0]).map(|u| u.forward));
                        }
                    }
                }
                ways.sort_unstable();
                assert_eq!(ways, [false, true], "{case}: the seam's uses");
            }
            if closed {
                assert!(rel(m.area, area) < 1e-6, "{case}: area {} vs {area}", m.area);
                assert!(rel(m.volume, volume) < 1e-6, "{case}: volume {} vs {volume}", m.volume);
            } else {
                assert!(rel(m.area, lens) < 1e-6, "{case}: area {} vs {lens}", m.area);
            }
        }
    }
}

/// Builds the files of [`a_ball_with_holes_clear_of_its_seam_written_with_a_pole_vertex_loop_imports_whole`]:
/// a ball about `centre` whose sphere (axis +z, reference +x) is one face bounded by a
/// `VERTEX_LOOP` at its north pole and one loop for each rim of a hole, with no seam edge, as
/// OpenCASCADE writes a sphere whose holes all miss its seam.
struct PoleLoopBall {
    w: Entities,
    centre: [f64; 3],
    radius: f64,
    /// The sphere face's bounds, the pole's vertex loop first.
    bounds: Vec<usize>,
    faces: Vec<usize>,
}

impl PoleLoopBall {
    fn new(centre: [f64; 3], radius: f64) -> Self {
        let mut w = Entities::default();
        let pole = w.vertex([centre[0], centre[1], centre[2] + radius]);
        let l = w.add(format!("VERTEX_LOOP('',#{pole})"));
        let bound = w.add(format!("FACE_BOUND('',#{l},.T.)"));
        Self { w, centre, radius, bounds: vec![bound], faces: Vec::new() }
    }
    /// A closed circle of `r` about `o`, round `z` from `x`, on one vertex.
    fn circle(&mut self, o: [f64; 3], z: [f64; 3], x: [f64; 3], r: f64) -> (usize, usize) {
        let v = self.w.vertex([o[0] + r * x[0], o[1] + r * x[1], o[2] + r * x[2]]);
        let a = self.w.axis(o, z, x);
        let c = self.w.add(format!("CIRCLE('',#{a},{r:?})"));
        (self.w.add(format!("EDGE_CURVE('',#{v},#{v},#{c},.T.)")), v)
    }
    fn bound(&mut self, uses: &[(usize, bool)], forward: bool) -> usize {
        let oes: Vec<String> =
            uses.iter().map(|&(e, o)| format!("#{}", self.w.add(format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if o { "T" } else { "F" })))).collect();
        let l = self.w.add(format!("EDGE_LOOP('',({}))", oes.join(",")));
        self.w.add(format!("FACE_BOUND('',#{l},.{}.)", if forward { "T" } else { "F" }))
    }
    /// A round hole of radius `r` along the unit `d` (`x` a unit direction square to it), from
    /// the sphere at +`d` down to the sphere at −`d` (`floor` `None`), or to a flat floor at
    /// `floor` along `d` from the centre. The rims are full circles on one vertex each and the
    /// wall one cylinder face with one seam line, facing its axis.
    fn bore(&mut self, d: [f64; 3], x: [f64; 3], r: f64, floor: Option<f64>) {
        let h = (self.radius * self.radius - r * r).sqrt();
        let low = floor.unwrap_or(-h);
        let c = self.centre;
        let at = |s: f64| [c[0] + s * d[0], c[1] + s * d[1], c[2] + s * d[2]];
        let (top, v_top) = self.circle(at(h), d, x, r);
        let (bottom, v_bottom) = self.circle(at(low), d, x, r);
        let foot = at(low);
        let from = self.w.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", foot[0] + r * x[0], foot[1] + r * x[1], foot[2] + r * x[2]));
        let along = self.w.add(format!("DIRECTION('',({:?},{:?},{:?}))", d[0], d[1], d[2]));
        let vector = self.w.add(format!("VECTOR('',#{along},1.)"));
        let line = self.w.add(format!("LINE('',#{from},#{vector})"));
        let seam = self.w.add(format!("EDGE_CURVE('',#{v_bottom},#{v_top},#{line},.T.)"));
        // A hole's rim runs clockwise about the sphere's outward normal: against the circle at
        // +d, and with it at −d.
        let rim = self.bound(&[(top, false)], true);
        self.bounds.push(rim);
        let a = self.w.axis(at(low), d, x);
        let cylinder = self.w.add(format!("CYLINDRICAL_SURFACE('',#{a},{r:?})"));
        let wall = self.bound(&[(top, false), (seam, false), (bottom, true), (seam, true)], false);
        let wall = self.w.add(format!("ADVANCED_FACE('',(#{wall}),#{cylinder},.F.)"));
        self.faces.push(wall);
        match floor {
            None => {
                let rim = self.bound(&[(bottom, true)], true);
                self.bounds.push(rim);
            }
            Some(_) => {
                let plane = self.w.add(format!("PLANE('',#{a})"));
                let disc = self.bound(&[(bottom, true)], true);
                let disc = self.w.add(format!("ADVANCED_FACE('',(#{disc}),#{plane},.T.)"));
                self.faces.push(disc);
            }
        }
    }
    /// The same ball with no vertex loop at its pole: the sphere's face is bounded by rims alone.
    fn bounded_by_rims(centre: [f64; 3], radius: f64) -> Self {
        Self { bounds: Vec::new(), ..Self::new(centre, radius) }
    }
    /// A flat cut across the unit `d` (`x` a unit direction square to it) at `h` from the centre.
    fn cut(&mut self, d: [f64; 3], x: [f64; 3], h: f64) {
        let c = self.centre;
        let at = [c[0] + h * d[0], c[1] + h * d[1], c[2] + h * d[2]];
        let (rim, _) = self.circle(at, d, x, (self.radius * self.radius - h * h).sqrt());
        let hole = self.bound(&[(rim, false)], true);
        self.bounds.push(hole);
        let a = self.w.axis(at, d, x);
        let plane = self.w.add(format!("PLANE('',#{a})"));
        let disc = self.bound(&[(rim, true)], true);
        let disc = self.w.add(format!("ADVANCED_FACE('',(#{disc}),#{plane},.T.)"));
        self.faces.push(disc);
    }
    /// A round hole along the unit `d` that narrows from radius `r` at the sphere to `foot` at a
    /// flat floor, at `floor` along `d` from the centre: its wall one cone face (a cylinder's
    /// where the two are the same) between its two rims, written without a seam line.
    fn tapered(&mut self, d: [f64; 3], x: [f64; 3], [r, foot]: [f64; 2], floor: f64) {
        let h = (self.radius * self.radius - r * r).sqrt();
        let c = self.centre;
        let at = |s: f64| [c[0] + s * d[0], c[1] + s * d[1], c[2] + s * d[2]];
        let (top, _) = self.circle(at(h), d, x, r);
        let (bottom, _) = self.circle(at(floor), d, x, foot);
        let hole = self.bound(&[(top, false)], true);
        self.bounds.push(hole);
        let a = self.w.axis(at(floor), d, x);
        // A cone is placed at its smaller end, its axis the way it widens.
        let wall = if r == foot {
            self.w.add(format!("CYLINDRICAL_SURFACE('',#{a},{r:?})"))
        } else if r > foot {
            self.w.add(format!("CONICAL_SURFACE('',#{a},{foot:?},{:?})", (r - foot).det_atan2(h - floor)))
        } else {
            let a = self.w.axis(at(h), d.map(|c| -c), x);
            self.w.add(format!("CONICAL_SURFACE('',#{a},{r:?},{:?})", (foot - r).det_atan2(h - floor)))
        };
        let (upper, lower) = (self.bound(&[(top, true)], true), self.bound(&[(bottom, false)], true));
        let wall = self.w.add(format!("ADVANCED_FACE('',(#{upper},#{lower}),#{wall},.F.)"));
        let plane = self.w.add(format!("PLANE('',#{a})"));
        let disc = self.bound(&[(bottom, true)], true);
        let disc = self.w.add(format!("ADVANCED_FACE('',(#{disc}),#{plane},.T.)"));
        self.faces.extend([wall, disc]);
    }
    /// On a ball about the origin, a square pocket 2 `half` wide about the −y axis, from the sphere in to a flat floor at
    /// y = −`floor`: its rim four arcs of the sphere's circles in the planes x = ±`half` and
    /// z = ±`half`, its walls and floor planes. Each face's loop is put counter-clockwise about
    /// the normal out of the solid (the rim's, on the sphere, about +y: clockwise about the
    /// sphere's outward normal there).
    fn square_pocket(&mut self, half: f64, floor: f64) {
        let s = (self.radius * self.radius - 2.0 * half * half).sqrt();
        let corners = [[1.0, 1.0], [1.0, -1.0], [-1.0, -1.0], [-1.0, 1.0]];
        let points: Vec<[f64; 3]> =
            corners.iter().map(|c| [half * c[0], -s, half * c[1]]).chain(corners.iter().map(|c| [half * c[0], -floor, half * c[1]])).collect();
        let vertices: Vec<usize> = points.iter().map(|p| self.w.vertex(*p)).collect();
        let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let unit = |a: [f64; 3]| {
            let l = dot(a, a).sqrt();
            [a[0] / l, a[1] / l, a[2] / l]
        };
        // The edges, each between two corners: a rim arc runs the short way round its circle,
        // whose centre is the sphere's centre dropped on the arc's plane.
        let mut edges: Vec<(usize, usize, usize)> = Vec::new();
        for k in 0..4 {
            let (i, j) = (k, (k + 1) % 4);
            let (p, q) = (points[i], points[j]);
            let centre = if p[0] == q[0] { [p[0], 0.0, 0.0] } else { [0.0, 0.0, p[2]] };
            let (rp, rq) = (sub(p, centre), sub(q, centre));
            let a = self.w.axis(centre, unit(cross(rp, rq)), unit(rp));
            let c = self.w.add(format!("CIRCLE('',#{a},{:?})", dot(rp, rp).sqrt()));
            edges.push((i, j, self.w.add(format!("EDGE_CURVE('',#{},#{},#{c},.T.)", vertices[i], vertices[j]))));
        }
        for (i, j) in [(4, 5), (5, 6), (6, 7), (7, 4), (0, 4), (1, 5), (2, 6), (3, 7)] {
            let (p, q) = (points[i], points[j]);
            let d = unit(sub(q, p));
            let from = self.w.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2]));
            let along = self.w.add(format!("DIRECTION('',({:?},{:?},{:?}))", d[0], d[1], d[2]));
            let vector = self.w.add(format!("VECTOR('',#{along},1.)"));
            let line = self.w.add(format!("LINE('',#{from},#{vector})"));
            edges.push((i, j, self.w.add(format!("EDGE_CURVE('',#{},#{},#{line},.T.)", vertices[i], vertices[j]))));
        }
        // The corners' cycle run counter-clockwise about `normal`, as edge uses.
        let cycle = |around: [usize; 4], normal: [f64; 3]| -> Vec<(usize, bool)> {
            let turn = cross(sub(points[around[1]], points[around[0]]), sub(points[around[2]], points[around[1]]));
            let mut around = around.to_vec();
            if dot(turn, normal) < 0.0 {
                around.reverse();
            }
            (0..4)
                .map(|k| {
                    let (a, b) = (around[k], around[(k + 1) % 4]);
                    edges
                        .iter()
                        .find_map(|&(i, j, e)| {
                            if (i, j) == (a, b) {
                                Some((e, true))
                            } else if (i, j) == (b, a) {
                                Some((e, false))
                            } else {
                                None
                            }
                        })
                        .unwrap()
                })
                .collect()
        };
        let rim = cycle([0, 1, 2, 3], [0.0, 1.0, 0.0]);
        let rim = self.bound(&rim, true);
        self.bounds.push(rim);
        // The floor faces the opening, and each wall the pocket's axis.
        let plane_face = |ball: &mut Self, around: [usize; 4], normal: [f64; 3], x: [f64; 3]| {
            let uses = cycle(around, normal);
            let b = ball.bound(&uses, true);
            let a = ball.w.axis(points[around[0]], normal, x);
            let plane = ball.w.add(format!("PLANE('',#{a})"));
            let face = ball.w.add(format!("ADVANCED_FACE('',(#{b}),#{plane},.T.)"));
            ball.faces.push(face);
        };
        plane_face(self, [4, 5, 6, 7], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
        for k in 0..4 {
            let j = (k + 1) % 4;
            let middle = [0.5 * (points[k][0] + points[j][0]), 0.0, 0.5 * (points[k][2] + points[j][2])];
            plane_face(self, [k, j, j + 4, k + 4], unit([-middle[0], 0.0, -middle[2]]), [0.0, 1.0, 0.0]);
        }
    }
    /// The file: the sphere's face with its bounds, then the holes' faces, one closed solid.
    fn file(mut self) -> String {
        let a = self.w.axis(self.centre, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let sphere = self.w.add(format!("SPHERICAL_SURFACE('',#{a},{:?})", self.radius));
        let bounds: Vec<String> = self.bounds.iter().map(|b| format!("#{b}")).collect();
        let face = self.w.add(format!("ADVANCED_FACE('',({}),#{sphere},.T.)", bounds.join(",")));
        let mut faces = vec![face];
        faces.extend(&self.faces);
        self.w.solid(&faces).replace("LENGTH_MEASURE(1.E-3)", "LENGTH_MEASURE(1.E-7)")
    }
}

/// #7075: a ball with holes that all miss its sphere's seam, as FreeCAD 26.3 (OpenCASCADE)
/// writes it: the sphere one face bounded by a `VERTEX_LOOP` at the north pole and one loop for
/// each hole's rim, with no seam edge. No loop goes round the axis, so the face got no seam, and
/// one hole's rim was taken for its outer loop: the solid was refused ("a shell with
/// contradictory edge orientations"), or, with one pocket whose rim is no full circle, came in
/// as the patch inside the pocket (volume 70 for 4779). The face is the sphere less its holes,
/// bounded outside by the sphere's own seam.
///
/// A hole of radius r right through a ball of radius R leaves 4/3·π·h³ with h = √(R² − r²) (the
/// napkin ring), under the sphere's zone 4πRh and the wall 4πrh. A blind one, to a flat floor
/// at a from the centre, takes the cylinder πr²(h − a) and the cap π(R − h)²(2R + h)/3 from the
/// ball, and for the cap's 2πR(R − h) of sphere leaves the wall 2πr(h − a) and the floor πr².
/// The square pocket (4 × 4, its floor 6 from the centre, its rim's corners at s = √(R² − 8)
/// and its rim reaching R) takes between 16(s − 6) and 16(R − 6) from the ball; for a patch of
/// sphere between 16 and 16·R/s (its 16 seen along the pocket, tilted at most as at a corner)
/// it leaves walls between 16(s − 6) and 16(R − 6) and the floor's 16.
#[test]
fn a_ball_with_holes_clear_of_its_seam_written_with_a_pole_vertex_loop_imports_whole() {
    use std::f64::consts::PI;
    let (radius, r) = (10.5_f64, 3.0_f64);
    let h = (radius * radius - r * r).sqrt();
    let ball = (4.0 / 3.0 * PI * radius.det_powi(3), 4.0 * PI * radius * radius);
    let through = (4.0 / 3.0 * PI * h.det_powi(3), 4.0 * PI * h * (radius + r));
    let blind = |a: f64| {
        let cap = radius - h;
        (
            ball.0 - PI * r * r * (h - a) - PI * cap * cap * (2.0 * radius + h) / 3.0,
            ball.1 - 2.0 * PI * radius * cap + 2.0 * PI * r * (h - a) + PI * r * r,
        )
    };
    let unit = |a: [f64; 3]| {
        let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    };
    let tilted = unit([-0.2, 1.0, 0.3]);
    let across = unit([tilted[1], -tilted[0], 0.0]);
    let slanted = unit([-1.0, 0.3, 0.4]);
    let beside = unit([slanted[1], -slanted[0], 0.0]);
    // Each case: its holes as (direction, a direction square to it, the floor), what the file
    // has, the faces it reads as, and its volume and area as (least, most).
    type Bore = ([f64; 3], [f64; 3], Option<f64>);
    let (origin, far) = ([0.0; 3], [3000.0, -2000.0, 1000.0]);
    let exact = |(v, a): (f64, f64)| ((v * (1.0 - 1e-6), v * (1.0 + 1e-6)), (a * (1.0 - 1e-6), a * (1.0 + 1e-6)));
    let y = [0.0, 1.0, 0.0];
    let z = [0.0, 0.0, 1.0];
    let both = (blind(6.0).0 + blind(5.0).0 - ball.0, blind(6.0).1 + blind(5.0).1 - ball.1);
    let cases: Vec<(&str, [f64; 3], Vec<Bore>, usize, _)> = vec![
        // The issue's `equator_far.step`: both rims a quarter turn from the seam.
        ("a hole through along +y", origin, vec![(y, z, None)], 2, exact(through)),
        ("a hole through, tilted", origin, vec![(tilted, across, None)], 2, exact(through)),
        ("a hole through, tilted, far from the origin", far, vec![(tilted, across, None)], 2, exact(through)),
        ("a hole through along +x, far from the origin", far, vec![([1.0, 0.0, 0.0], z, None)], 2, exact(through)),
        // Written the same way with the rims across the file's seam: the seam goes clear of them.
        ("a hole through along +x", origin, vec![([1.0, 0.0, 0.0], z, None)], 2, exact(through)),
        ("two blind holes", origin, vec![(y, z, Some(6.0)), (slanted, beside, Some(5.0))], 5, exact(both)),
        // One round rim alone turns the sphere's axis into the hole, as before: the pole's
        // vertex is then off the poles, and the loop goes round the axis.
        ("one blind hole along +y", origin, vec![(y, z, Some(6.0))], 3, exact(blind(6.0))),
        ("one blind hole along -z", origin, vec![([0.0, 0.0, -1.0], [1.0, 0.0, 0.0], Some(6.0))], 3, exact(blind(6.0))),
    ];
    let mut failed = Vec::new();
    let mut check = |case: &str, text: String, faces: usize, completed: bool, ((v0, v1), (a0, a1)): ((f64, f64), (f64, f64))| match step_import(&text)
    {
        Err(e) => failed.push(format!("{case}: {e}")),
        Ok(imp) => {
            let body = imp.bodies.first();
            let closed = imp.bodies.len() == 1 && body.is_some_and(|b| b.closed && b.refused.is_none());
            let m = body.and_then(|b| measure(&b.body).ok());
            let fits = m.as_ref().is_some_and(|m| m.faces == faces && v0 < m.volume && m.volume < v1 && a0 < m.area && m.area < a1);
            // The sphere's face is given its seam where its bounds are the pole and patches, and
            // nothing is left for a repair.
            let noted = imp.warnings.iter().any(|w| w.contains("the outside of their loops given the surface's seams"));
            let sound = !imp.warnings.iter().any(|w| w.contains("needs repair") || w.contains("left out") || w.contains("turned"));
            if !closed || !fits || noted != completed || !sound {
                failed.push(format!(
                    "{case}: closed {closed}, completed {noted} for {completed}, {:?} against {faces} faces, volume {v0}..{v1}, area {a0}..{a1}: {:?}",
                    m.map(|m| (m.faces, m.volume, m.area)),
                    imp.warnings
                ));
            }
        }
    };
    for (case, centre, bores, faces, bounds) in cases {
        let mut file = PoleLoopBall::new(centre, radius);
        for (d, x, floor) in bores {
            file.bore(d, x, r, floor);
        }
        check(case, file.file(), faces, !case.starts_with("one blind"), bounds);
    }
    let s = (radius * radius - 8.0).sqrt();
    let mut file = PoleLoopBall::new(origin, radius);
    file.square_pocket(2.0, 6.0);
    let volume = (ball.0 - 16.0 * (radius - 6.0), ball.0 - 16.0 * (s - 6.0));
    let area = (ball.1 - 16.0 * radius / s + 16.0 * (s - 6.0) + 16.0, ball.1 - 16.0 + 16.0 * (radius - 6.0) + 16.0);
    check("a square pocket along -y", file.file(), 6, true, (volume, area));
    assert!(failed.is_empty(), "{failed:#?}");
}

/// #38243: a whole ball of radius 6 joined from two parts, its wide face bounded by a loop through
/// both poles of its sphere and by a `VERTEX_LOOP` at a point that is no pole of it (the pole of
/// the sphere of the face beside it, whose axis is x). The point has no extent and takes nothing
/// from the face, but the face was read as the rest of the ball, and the body had no volume.
///
/// The wide face runs from the meridian at longitude 0, through (6, 0, 0), to the one at 210° or
/// 225°; the rest of the ball is one face, or two that meet along the great circle through
/// (6, 0, 0) square to (0, −√3/2, 1/2). That circle's plane is z = √3·y, and the meridian at 225°
/// has x = y, so they cross at (−a, −a, −√3·a) with 5a² = 36: a = 6/√5. Whatever the cuts, the
/// ball is 4/3·π·6³ = 288π and its surface 4π·6² = 144π. Longitudes 90° and 180° are both on the
/// wide face, so the point may be at either; without it the file reads the same.
///
/// The area is held to the file's precision, 1e-3 mm. Every edge is a meridian of its faces'
/// spheres, whose trim is exact, but for the far one on the sphere beside, whose axis x it does not
/// meet. Its trim there is fitted to within that precision, so along its length, 6π, it can give or
/// take 1e-3·6π = 0.0188 mm² of the surface, 4.2e-5 of it.
#[test]
fn a_ball_whose_face_has_a_point_off_its_poles_for_a_bound_imports_whole() {
    use std::f64::consts::{FRAC_1_SQRT_2, PI};
    let (r, half, root) = (6.0_f64, 0.5_f64, 3.0_f64.sqrt() / 2.0);
    let a = r / 5.0_f64.sqrt();
    let file = |split: bool, point: Option<[f64; 3]>| {
        let mut w = Entities::default();
        let (north, south, east) = (w.vertex([0.0, 0.0, r]), w.vertex([0.0, 0.0, -r]), w.vertex([r, 0.0, 0.0]));
        let circle = |w: &mut Entities, z: [f64; 3], x: [f64; 3]| {
            let at = w.axis([0.0; 3], z, x);
            w.add(format!("CIRCLE('',#{at},{r:?})"))
        };
        let edge = |w: &mut Entities, from: usize, to: usize, c: usize| w.add(format!("EDGE_CURVE('',#{from},#{to},#{c},.T.)"));
        // The meridian at longitude 0, up from the south pole.
        let near = circle(&mut w, [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
        let (low, high) = (edge(&mut w, south, east, near), edge(&mut w, east, north, near));
        // The far one, down from the north pole: placed from the longitude across from it.
        let (c, s) = if split { (FRAC_1_SQRT_2, FRAC_1_SQRT_2) } else { (root, half) };
        let far = circle(&mut w, [s, -c, 0.0], [c, s, 0.0]);
        let at = w.axis([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let beside = w.add(format!("SPHERICAL_SURFACE('',#{at},{r:?})"));
        let at = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let sphere = w.add(format!("SPHERICAL_SURFACE('',#{at},{r:?})"));
        let (mut faces, wide) = if split {
            let corner = w.vertex([-a, -a, -2.0 * root * a]);
            let across = circle(&mut w, [0.0, -root, half], [0.0, -half, -root]);
            let cut = edge(&mut w, corner, east, across);
            let (upper, lower) = (edge(&mut w, north, corner, far), edge(&mut w, corner, south, far));
            let faces =
                vec![w.face(&[(upper, true), (cut, true), (high, true)], beside), w.face(&[(lower, true), (low, true), (cut, false)], beside)];
            (faces, vec![(lower, false), (upper, false), (high, false), (low, false)])
        } else {
            let down = edge(&mut w, north, south, far);
            (vec![w.face(&[(down, true), (low, true), (high, true)], beside)], vec![(low, false), (down, false), (high, false)])
        };
        let uses: Vec<String> =
            wide.iter().map(|&(e, o)| format!("#{}", w.add(format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if o { "T" } else { "F" })))).collect();
        let l = w.add(format!("EDGE_LOOP('',({}))", uses.join(",")));
        let mut bounds = format!("#{}", w.add(format!("FACE_OUTER_BOUND('',#{l},.T.)")));
        if let Some(p) = point {
            let v = w.vertex(p);
            let l = w.add(format!("VERTEX_LOOP('',#{v})"));
            bounds = format!("{bounds},#{}", w.add(format!("FACE_BOUND('',#{l},.T.)")));
        }
        faces.push(w.add(format!("ADVANCED_FACE('',({bounds}),#{sphere},.T.)")));
        (w.solid(&faces), faces.len())
    };
    for split in [false, true] {
        for point in [None, Some([-r, 0.0, 0.0]), Some([0.0, r, 0.0])] {
            let (text, faces) = file(split, point);
            assert_closed_solid(&text, faces, 288.0 * PI);
            let area = measure(&step_import(&text).unwrap().bodies[0].body).unwrap().area;
            assert!((area - 144.0 * PI).abs() < 1e-3 * PI * r, "in two: {split}, the point {point:?}: area {area}");
        }
    }
}

/// #34324: the same ball with neither a seam nor a vertex loop, its sphere's face bounded by the
/// rims of its holes alone, each run clockwise about the outward normal. Such a face was taken for
/// what one rim encloses, and the solid came in as the pieces cut out of the ball. One rim bounds
/// the sphere's two sides alike, so the wall beside it has to say that it runs the right way
/// round: a cylinder's or a cone's, with a seam line or between its two rims alone. Two rims or
/// more bound one face only, the sphere less what they enclose.
///
/// The ball of radius R loses, for a hole of radius r from the sphere at h = √(R² − r²) to a floor
/// of radius f at a from the centre, the cap π(R − h)²(2R + h)/3 and the cone's frustum
/// π(h − a)(r² + rf + f²)/3 (a cylinder for f = r); its surface loses the cap's 2πR(R − h) for
/// the wall's π(r + f)√((h − a)² + (r − f)²) and the floor's πf². A flat cut is the hole whose
/// floor is its rim's plane.
#[test]
fn a_ball_with_holes_written_without_a_seam_imports_whole() {
    use std::f64::consts::PI;
    let (radius, r) = (10.5_f64, 3.0_f64);
    // What a hole takes from the ball's volume, and what it adds to its area.
    let hole = |r: f64, foot: f64, floor: f64| {
        let h = (radius * radius - r * r).sqrt();
        let cap = radius - h;
        (
            PI * cap * cap * (2.0 * radius + h) / 3.0 + PI * (h - floor) * (r * r + r * foot + foot * foot) / 3.0,
            PI * (r + foot) * (h - floor).det_hypot(r - foot) + PI * foot * foot - 2.0 * PI * radius * cap,
        )
    };
    let flat = |at: f64| hole((radius * radius - at * at).sqrt(), (radius * radius - at * at).sqrt(), at);
    let unit = |a: [f64; 3]| {
        let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    };
    let tilted = unit([-0.2, 1.0, 0.3]);
    let across = unit([tilted[1], -tilted[0], 0.0]);
    let slanted = unit([-1.0, 0.3, 0.4]);
    let beside = unit([slanted[1], -slanted[0], 0.0]);
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let minus = |a: [f64; 3]| a.map(|c| -c);
    let ball = |centre: [f64; 3], holes: &dyn Fn(&mut PoleLoopBall)| {
        let mut file = PoleLoopBall::bounded_by_rims(centre, radius);
        holes(&mut file);
        file.file()
    };
    let (origin, far) = ([0.0; 3], [3000.0, -2000.0, 1000.0]);
    type Holes<'a> = &'a dyn Fn(&mut PoleLoopBall);
    let cases: [(&str, [f64; 3], Holes, usize, Vec<(f64, f64)>); 13] = [
        ("a blind hole", origin, &|b| b.bore(y, z, r, Some(6.0)), 3, vec![hole(r, r, 6.0)]),
        ("a blind hole, tilted, far from the origin", far, &|b| b.bore(tilted, across, r, Some(6.0)), 3, vec![hole(r, r, 6.0)]),
        ("its wall without a seam", origin, &|b| b.tapered(y, z, [r, r], 6.0), 3, vec![hole(r, r, 6.0)]),
        ("a hole that narrows", origin, &|b| b.tapered(slanted, beside, [r, 1.0], 6.0), 3, vec![hole(r, 1.0, 6.0)]),
        ("a hole that widens", origin, &|b| b.tapered(slanted, beside, [r, 4.0], 6.0), 3, vec![hole(r, 4.0, 6.0)]),
        (
            "two flat cuts",
            origin,
            &|b| {
                b.cut(x, y, 8.0);
                b.cut(y, z, 8.0);
            },
            3,
            vec![flat(8.0), flat(8.0)],
        ),
        (
            "two blind holes",
            origin,
            &|b| {
                b.bore(y, z, r, Some(6.0));
                b.bore(slanted, beside, r, Some(5.0));
            },
            5,
            vec![hole(r, r, 6.0), hole(r, r, 5.0)],
        ),
        (
            "a narrowing hole and a cut far larger",
            origin,
            &|b| {
                b.tapered(tilted, across, [r, 1.0], 6.0);
                b.cut(minus(slanted), beside, 1.0);
            },
            4,
            vec![hole(r, 1.0, 6.0), flat(1.0)],
        ),
        ("a cut on each of four sides", origin, &|b| [x, y, minus(x), minus(y)].into_iter().for_each(|d| b.cut(d, z, 8.0)), 5, vec![flat(8.0); 4]),
        (
            "a blind hole on each of six sides, off the sphere's axis",
            origin,
            &|b| {
                let third = unit([
                    tilted[1] * across[2] - tilted[2] * across[1],
                    tilted[2] * across[0] - tilted[0] * across[2],
                    tilted[0] * across[1] - tilted[1] * across[0],
                ]);
                for (d, e) in [(tilted, across), (across, third), (third, tilted)] {
                    b.tapered(d, e, [r, r], 8.0);
                    b.tapered(minus(d), e, [r, r], 8.0);
                }
            },
            13,
            vec![hole(r, r, 8.0); 6],
        ),
        // About the first cut, along +x, the others together reach every angle: four of them 30° from
        // the plane square to +x on its side, each 25° from centre to rim, and four 30° from it on the
        // other side, in between. So the seam starts from another cut.
        (
            "nine cuts",
            origin,
            &|b| {
                b.cut(x, y, radius * 20.0_f64.to_radians().det_cos());
                for k in 0..8 {
                    let (up, (s, c)) = (if k % 2 == 0 { 0.5 } else { -0.5 }, (22.5 + 45.0 * f64::from(k)).to_radians().det_sin_cos());
                    let level = 0.75_f64.sqrt();
                    b.cut([up, level * s, level * c], [0.0, c, -s], radius * 25.0_f64.to_radians().det_cos());
                }
            },
            10,
            std::iter::once(flat(radius * 20.0_f64.to_radians().det_cos())).chain(vec![flat(radius * 25.0_f64.to_radians().det_cos()); 8]).collect(),
        ),
        ("a cut flat", origin, &|b| b.cut(y, z, 8.0), 2, vec![flat(8.0)]),
        ("a square pocket", origin, &|b| b.square_pocket(2.0, 6.0), 6, Vec::new()),
    ];
    let mut failed = Vec::new();
    for (case, centre, holes, faces, taken) in cases {
        let imp = match step_import(&ball(centre, holes)) {
            Ok(imp) => imp,
            Err(e) => {
                failed.push(format!("{case}: {e}"));
                continue;
            }
        };
        let body = imp.bodies.first();
        let closed = imp.bodies.len() == 1 && body.is_some_and(|b| b.closed && b.refused.is_none());
        let m = body.and_then(|b| measure(&b.body).ok());
        let volume = 4.0 / 3.0 * PI * radius.det_powi(3) - taken.iter().map(|t| t.0).sum::<f64>();
        let area = 4.0 * PI * radius * radius + taken.iter().map(|t| t.1).sum::<f64>();
        // The pocket's walls are cut by the sphere: its volume lies between its prism's to the
        // rim's corners, at √(R² − 8), and to the sphere's top.
        let fits = m.as_ref().is_some_and(|m| {
            m.faces == faces
                && if taken.is_empty() {
                    volume - 16.0 * (radius - 6.0) < m.volume && m.volume < volume - 16.0 * ((radius * radius - 8.0).sqrt() - 6.0)
                } else {
                    rel(m.volume, volume) < 1e-6 && rel(m.area, area) < 1e-6
                }
        });
        let sound = !imp.warnings.iter().any(|w| w.contains("needs repair") || w.contains("left out") || w.contains("turned"));
        if !closed || !fits || !sound {
            failed.push(format!(
                "{case}: closed {closed}, {:?} against {faces} faces, volume {volume}, area {area}: {:?}",
                m.map(|m| (m.faces, m.volume, m.area)),
                imp.warnings
            ));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The ball written as a half circle turned about the line through its ends, with two flat cuts at
/// a right angle to each other beside that line and no seam: it is the sphere less a cap at each
/// cut, 4/3 π 6.5³ − 2 π 1.3² (3 · 6.5 − 1.3) / 3, whether the half circle starts at +x (the
/// surface's normal then points into the ball, so its face is written `.F.`) or at −x. Read as the
/// inside of its cuts, it had no volume.
#[test]
fn a_ball_written_as_a_turned_half_circle_with_two_cuts_at_a_right_angle_imports_whole() {
    use std::f64::consts::PI;
    for (start, sense) in [("1.,0.,0.", "F"), ("-1.,0.,0.", "T")] {
        let mut file = PoleLoopBall::bounded_by_rims([0.0; 3], 6.5);
        file.cut([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.2);
        file.cut([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 5.2);
        let text = file.file();
        let line = text.lines().find(|l| l.contains("=SPHERICAL_SURFACE(")).unwrap();
        let ball = line.split_once('=').unwrap().0;
        let turned = format!(
            "#9001=CARTESIAN_POINT('',(0.,0.,0.));\n\
             #9002=DIRECTION('',(0.,1.,0.));\n\
             #9003=DIRECTION('',({start}));\n\
             #9004=AXIS2_PLACEMENT_3D('',#9001,#9002,#9003);\n\
             #9005=CIRCLE('',#9004,6.5);\n\
             #9006=TRIMMED_CURVE('',#9005,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE({PI:?})),.T.,.PARAMETER.);\n\
             #9007=DIRECTION('',(1.,0.,0.));\n\
             #9008=AXIS1_PLACEMENT('',#9001,#9007);\n\
             {ball}=SURFACE_OF_REVOLUTION('',#9006,#9008);"
        );
        let text = text.replace(line, &turned).replace(&format!(",{ball},.T.)"), &format!(",{ball},.{sense}.)"));
        assert!(text.contains(&format!(",{ball},.{sense}.)")), "from {start}: the ball's face");
        let imp = step_import(&text).unwrap();
        assert!(imp.bodies.len() == 1 && imp.bodies[0].closed, "from {start}: {:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("turned") || w.contains("left out")), "from {start}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap();
        let volume = 4.0 / 3.0 * PI * 274.625 - 2.0 * PI * 1.69 * 18.2 / 3.0;
        assert_eq!(m.faces, 3, "from {start}: {:?}", imp.warnings);
        assert!(rel(m.volume, volume) < 1e-6, "from {start}: volume {} against {volume}", m.volume);
    }
}

/// #38757: a ball of radius 10 with a hole of radius 2.5 whose edge runs 0.00003 to 0.001 mm past its
/// sphere's pole, so the pole is just inside the hole: straight down, past both poles, and at a slant,
/// past one. The edge's angle about the axis turns by nearly half a turn within that distance, and the
/// ball came back from its file open, or closed with a part of its volume. The hole takes 2√(R² − ρ²)
/// at each distance ρ from the parallel through the ball's centre: the volumes are the ball's less
/// that, integrated over the hole's disc.
#[test]
fn a_ball_with_a_hole_edge_just_past_its_pole_reads_back_whole() {
    let ball = sphere(Vec3::ZERO, 10.0).unwrap();
    for (tilt, past, volume) in [
        (0.0, 0.00003, 3815.196994),
        (0.0, 0.0001, 3815.196258),
        (0.0, 0.001, 3815.186796),
        (0.3, 0.00003, 3833.022445),
        (0.3, 0.0001, 3833.021669),
        (0.3, 0.001, 3833.011691),
    ] {
        let along = Vec3::new(tilt, 0.0, 1.0).normalized().unwrap();
        let axis_at = Vec3::new(0.0, 2.5 - past, 10.0);
        let hole = cylinder(axis_at - along * 40.0, along, 2.5, 60.0).unwrap();
        let body = boolean(&ball, &hole, BoolOp::Cut).unwrap().unwrap();
        let text = step_export(&[&body], "test").unwrap();
        assert!(!text.contains("VERTEX_LOOP("), "{tilt} {past}: the face is bounded by its seam and the hole's edges");
        let imp = step_import(&text).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{tilt} {past}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed && !imp.warnings.iter().any(|w| w.contains("repair")), "{tilt} {past}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap();
        assert!(rel(m.volume, volume) < 1e-6, "{tilt} {past}: {} vs {volume}", m.volume);
        assert_eq!(m.faces, 2, "{tilt} {past}");
    }
}

/// #37949: a ball cut flat and with a hole right through it, its sphere's own axes turned away from
/// the hole. A seam joins the hole's two rims into one loop, and which side of it the face is on
/// was not found: the solid came in closed as the rest of the ball, 24,086 of 41,364 mm³ where the
/// flat just clips one end of the hole and 0.147 of 2.936 mm³ where it misses it. It is the ball
/// less the hole through its middle, (4/3) π (R² − r²)^(3/2), less the flat's cap, π h² (3R − h) / 3,
/// whichever way the axes are turned (the 0.2 mm³ where the hole and the first flat overlap are
/// within the tolerance here).
#[test]
fn a_ball_with_a_through_hole_and_a_flat_whose_axes_are_turned_imports_whole() {
    use std::f64::consts::PI;
    let whole = |ball: f64, hole: f64, flat: f64| {
        let (inner, h) = (ball * ball - hole * hole, ball - flat);
        4.0 / 3.0 * PI * inner * inner.sqrt() - PI * h * h * (3.0 * ball - h) / 3.0
    };
    let read = |text: &str, whole: f64, what: &str| {
        let imp = step_import(text).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("turned")), "{what}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap();
        assert!(imp.bodies[0].closed && rel(m.volume, whole) < 1e-4, "{what}: {} vs {whole}", m.volume);
    };
    let clipped = include_str!("../../../../tests/step-regressions/ball_through_hole_and_flat_axes_turned.step");
    read(clipped, whole(25.0, 7.5, 9.214), "the flat clips the hole");
    let beside = include_str!("../../../../tests/step-regressions/ball_through_hole_beside_flat_axes_turned.step");
    let volume = whole(1.0, 0.3, 0.481);
    read(beside, volume, "the flat misses the hole");
    let (axis, x_axis) = (
        "#115=DIRECTION('',(-0.5790056249621937,-0.22803613785108062,-0.7827847763568876));",
        "#116=DIRECTION('',(0.26209627724066037,-0.9611894115803594,0.08614207173262904));",
    );
    assert!(beside.contains(axis) && beside.contains(x_axis));
    for k in 0..24 {
        // Axes all round the ball, each with an x axis square to it.
        let (s, c) = (0.13 + 0.117 * f64::from(k)).det_sin_cos();
        let (t, u) = (2.4 * f64::from(k)).det_sin_cos();
        let turned = beside
            .replace(axis, &format!("#115=DIRECTION('',({:?},{:?},{c:?}));", s * u, s * t))
            .replace(x_axis, &format!("#116=DIRECTION('',({:?},{:?},{:?}));", c * u, c * t, -s));
        read(&turned, volume, &format!("axes {k}"));
    }
}

/// #39255: a ball of radius 10 with two holes of radius 2 side by side, one touching the sphere's
/// seam and one across it. The seam runs from pole to pole, so it is the sphere's own; taken for a
/// seam between rims, it was left out, and the ball came in as the two hole walls alone. A hole
/// whose axis lies w from the centre takes 2√(R² − ρ²) at each distance ρ from the parallel through
/// it, integrated over its disc: w = √20 and w = 4.
#[test]
fn a_ball_with_one_hole_touching_its_seam_and_one_across_it_imports_whole() {
    let imp = step_import(include_str!("../../../../tests/step-regressions/ball_two_holes_one_touching_the_seam.step")).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed && imp.warnings.is_empty(), "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, 3739.897664) < 1e-6, "{}", m.volume);
    assert_eq!(m.faces, 3);
}

/// #39482: the same ball with its sphere's axis written 40 ways all round it. The axis says nothing
/// about the ball, whose seam still runs between the two points where it was.
#[test]
fn a_ball_whose_own_seam_is_not_along_its_axis_imports_whole() {
    let text = include_str!("../../../../tests/step-regressions/ball_two_holes_one_touching_the_seam.step");
    let (axis, x_axis) = ("#449=DIRECTION('',(0.0,-0.0,1.0));", "#448=DIRECTION('',(1.0,6.129543372433333E-16,0.0));");
    assert!(text.contains(axis) && text.contains(x_axis));
    let mut wrong = Vec::new();
    for k in 0..40 {
        // Axes all round the ball, each with an x axis square to it.
        let (s, c) = (0.13 + 0.07 * f64::from(k)).det_sin_cos();
        let (t, u) = (2.4 * f64::from(k)).det_sin_cos();
        let turned = text
            .replace(axis, &format!("#449=DIRECTION('',({:?},{:?},{c:?}));", s * u, s * t))
            .replace(x_axis, &format!("#448=DIRECTION('',({:?},{:?},{:?}));", c * u, c * t, -s));
        let imp = step_import(&turned).unwrap();
        let [body] = imp.bodies.as_slice() else { panic!("axes {k}: {:?}", imp.warnings) };
        let m = measure(&body.body).unwrap();
        if !(body.closed && imp.warnings.is_empty() && m.faces == 3 && rel(m.volume, 3_739.897_664) < 1e-6) {
            wrong.push((k, body.closed, m.volume, m.faces, imp.warnings));
        }
    }
    assert!(wrong.is_empty(), "{} of 40: {wrong:?}", wrong.len());
}

/// The same for a ball of radius 27.054 with two holes at a right angle, its sphere's axis passing
/// 0.27 mm inside the edge of the smaller one: it came in as the walls of its holes. Each hole takes
/// 2√(R² − ρ²) at each distance ρ from the parallel through the ball's centre, integrated over its
/// disc; the two do not meet.
#[test]
fn a_ball_whose_axis_passes_just_inside_a_hole_beside_its_own_seam_imports_whole() {
    let imp = step_import(include_str!("../../tests/fixtures/ball_two_holes_axis_inside_a_rim.step")).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed && imp.warnings.is_empty(), "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, 76_969.100_380) < 1e-6, "{}", m.volume);
    assert_eq!(m.faces, 3);
}

/// Balls whose seams between rims are more than one edge each: one seam in two edges end to end and
/// one in three (a hole of radius 8.863 through a ball of radius 12.5, cut flat too), and one running on
/// from the second rim to a dead end at the pole the sphere was drawn about (two flats facing each
/// other). Both came in closed as the wrong side of the ball. By hand: the ball less the hole,
/// (4/3) π (R² − r²)^(3/2), or the whole ball, less π h² (3R − h) / 3 for each flat, h = R −
/// √(R² − r²) for a flat with a rim of radius r. The same wherever the file starts the loop.
#[test]
fn a_ball_whose_rims_are_joined_by_seams_of_several_edges_imports_whole() {
    use std::f64::consts::PI;
    let cap = |ball: f64, rim: f64| {
        let h = ball - (ball * ball - rim * rim).sqrt();
        PI * h * h * (3.0 * ball - h) / 3.0
    };
    let inner: f64 = 12.5 * 12.5 - 8.863207988483653 * 8.863207988483653;
    let hole = 4.0 / 3.0 * PI * inner * inner.sqrt() - cap(12.5, 3.8318898139938735);
    let flats = 4.0 / 3.0 * PI - cap(1.0, 0.5540088262701404) - cap(1.0, 0.8279239644406157);
    for (what, text, whole) in [
        (
            "seams in two and three edges",
            include_str!("../../../../tests/step-regressions/ball_through_hole_seams_in_two_and_three_edges.step"),
            hole,
        ),
        ("a seam that runs on to a pole", include_str!("../../../../tests/step-regressions/ball_two_flats_seam_runs_on_to_a_pole.step"), flats),
    ] {
        // The sphere's loop is the longest.
        let list = text.split("EDGE_LOOP('',(").skip(1).filter_map(|l| l.split(')').next()).max_by_key(|l| l.len()).unwrap();
        let mut edges: Vec<&str> = list.split(',').collect();
        for start in 0..edges.len() {
            let imp = step_import(&text.replace(list, &edges.join(","))).unwrap();
            assert_eq!(imp.bodies.len(), 1, "{what} from {start}: {:?}", imp.warnings);
            assert!(!imp.warnings.iter().any(|w| w.contains("turned")), "{what} from {start}: {:?}", imp.warnings);
            let m = measure(&imp.bodies[0].body).unwrap();
            assert!(imp.bodies[0].closed && rel(m.volume, whole) < 1e-6, "{what} from {start}: {} vs {whole}", m.volume);
            edges.rotate_left(1);
        }
    }
}

/// A ball of radius 5 squashed to 3/5 along its axis, a revolved ellipse, cut flat by planes
/// parallel to the axis and written with no seam (#34324). The seam it gets lies on a quarter line
/// of the revolution, the first that the cuts leave clear: they are put across the first, the
/// second and the third, and across two at once. Squashing scales every volume by 3/5: the ball
/// less the cap past a plane at 3 from the centre is 448π/3, and less those past two planes at 4,
/// 472π/3.
#[test]
fn a_revolved_ellipse_cut_flat_and_written_without_a_seam_imports_whole() {
    use std::f64::consts::PI;
    let (whole, two) = (0.6 * 448.0 * PI / 3.0, 0.6 * 472.0 * PI / 3.0);
    for (what, cuts, volume) in [
        ("across the profile", &[(0.0_f64, 3.0_f64)][..], whole),
        ("a quarter turn on", &[(90.0, 3.0)], whole),
        ("half a turn on", &[(180.0, 3.0)], whole),
        ("across two quarter lines", &[(45.0, 3.0)], whole),
        ("two cuts", &[(0.0, 4.0), (90.0, 4.0)], two),
    ] {
        let mut w = Entities::default();
        let a = w.axis([0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
        let profile = w.add(format!("ELLIPSE('',#{a},5.,3.)"));
        let (o, z) = (w.add("CARTESIAN_POINT('',(0.,0.,0.))"), w.add("DIRECTION('',(0.,0.,1.))"));
        let axis = w.add(format!("AXIS1_PLACEMENT('',#{o},#{z})"));
        let surface = w.add(format!("SURFACE_OF_REVOLUTION('',#{profile},#{axis})"));
        let (mut bounds, mut faces) = (Vec::new(), Vec::new());
        for &(angle, h) in cuts {
            let (s, c) = angle.to_radians().det_sin_cos();
            let (d, along) = ([c, s, 0.0], [-s, c, 0.0]);
            let r = (25.0 - h * h).sqrt();
            let at = [h * c, h * s, 0.0];
            let a = w.axis(at, d, along);
            let rim = w.add(format!("ELLIPSE('',#{a},{r:?},{:?})", 0.6 * r));
            let v = w.vertex([at[0] + r * along[0], at[1] + r * along[1], 0.0]);
            let rim = w.add(format!("EDGE_CURVE('',#{v},#{v},#{rim},.T.)"));
            let plane = w.add(format!("PLANE('',#{a})"));
            faces.push(w.face(&[(rim, true)], plane));
            let e = w.add(format!("ORIENTED_EDGE('',*,*,#{rim},.F.)"));
            let l = w.add(format!("EDGE_LOOP('',(#{e}))"));
            bounds.push(format!("#{}", w.add(format!("FACE_BOUND('',#{l},.T.)"))));
        }
        faces.push(w.add(format!("ADVANCED_FACE('',({}),#{surface},.T.)", bounds.join(","))));
        let imp = step_import(&w.solid(&faces)).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("turned over") || w.contains("needs repair")), "{what}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(rel(m.volume, volume) < 1e-6, "{what}: volume {} vs {volume}", m.volume);
    }
}

/// A rim that a file writes the wrong way round is still repaired beside a round wall (#34324): a
/// peg of radius 3 and height 4 with a dome of a sphere of radius 5, the sphere's axis across the
/// peg. Its sphere's rim runs counter-clockwise about the outward normal round the dome, or is
/// written clockwise, as the rest of the sphere's would be. The wall is the right way round and
/// runs the rim the same way as the sphere's face there, so the dome stays: the cylinder's 36π and
/// the cap's π·1²·(3·5 − 1)/3, so 122π/3.
#[test]
fn a_domed_peg_whose_domes_rim_is_written_the_wrong_way_keeps_its_dome() {
    use std::f64::consts::PI;
    for (what, way) in [("the right way round", true), ("the wrong way round", false)] {
        let mut b = PoleLoopBall::bounded_by_rims([0.0; 3], 5.0);
        let (d, x) = ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let (top, _) = b.circle([0.0, 4.0, 0.0], d, x, 3.0);
        let (bottom, _) = b.circle([0.0; 3], d, x, 3.0);
        let rim = b.bound(&[(top, way)], true);
        b.bounds.push(rim);
        let a = b.w.axis([0.0; 3], d, x);
        let (cylinder, plane) = (b.w.add(format!("CYLINDRICAL_SURFACE('',#{a},3.)")), b.w.add(format!("PLANE('',#{a})")));
        let (upper, lower) = (b.bound(&[(top, false)], true), b.bound(&[(bottom, true)], true));
        let base = b.bound(&[(bottom, false)], true);
        let wall = b.w.add(format!("ADVANCED_FACE('',(#{upper},#{lower}),#{cylinder},.T.)"));
        let base = b.w.add(format!("ADVANCED_FACE('',(#{base}),#{plane},.F.)"));
        b.faces.extend([wall, base]);
        let imp = step_import(&b.file()).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
        assert_eq!(imp.warnings.iter().any(|w| w.contains("1 faces turned over")), !way, "{what}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(rel(m.volume, 122.0 * PI / 3.0) < 1e-6, "{what}: volume {}", m.volume);
    }
}

/// A 30 × 30 × 10 block with a Ø14 hole through it, its top edge rounded at 1 mm, as SolidCraft
/// 0.30.1 wrote it after reading its own file (#17929): the round on a SURFACE_OF_REVOLUTION of
/// a rational circle, which got no pcurves, so the block came in open. The round reads as a
/// torus and the block is closed: the box less the hole, 9000 − 490π, less the round's corner,
/// the area 1 − π/4 outside a quarter circle of radius 1, turned about the axis at its
/// centroid's radius 7 + (10 − 3π)/(12 − 3π) (Pappus).
#[test]
fn a_round_on_a_revolved_rational_circle_imports_as_a_torus() {
    use std::f64::consts::PI;
    let imp = step_import(include_str!("../../../../tests/step-regressions/hole_round_revolved.step")).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
    let corner = 1.0 - PI / 4.0;
    let centroid = 7.0 + (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
    let volume = 9000.0 - 490.0 * PI - 2.0 * PI * centroid * corner;
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, volume) < 1e-6, "volume {} vs {volume}", m.volume);
}

/// SolidCraft's export of a valid bent strip whose cuts leave edges 6.955e-5 mm long (#22579). The
/// file states the strip's largest tolerance, 9.17e-5 mm, so the part is read again at a quarter
/// of its shortest edge, 1.739e-5 mm. One vertex lies 1.427e-5 mm off its line edge's end. The
/// kernel keeps half of a record's tolerance as the vertex's zone, and SMLib's check passes a
/// vertex only when its gap to an edge's end is at most half that zone, so the read must give it
/// at least four times its gap. Then the strip comes in closed, with its 9 faces, and passes the
/// full check, as it does where it was built.
#[test]
fn a_part_read_finer_than_its_file_states_keeps_its_vertices_within_their_tolerances() {
    let imp = step_import(include_str!("../../../../tests/step-regressions/bent_strip_micrometre_cuts.step")).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let body = &imp.bodies[0];
    assert!(body.closed, "{:?}", imp.warnings);
    assert_eq!(body.body.face_count(), 9);
    assert!(imp.warnings.iter().any(|w| w.ends_with("read at 1.739e-5 mm")), "{:?}", imp.warnings);
    assert_eq!(crate::validation::failing_check(&body.body).unwrap(), crate::validation::Checked::Passed, "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("needs repair")), "{:?}", imp.warnings);
}

/// Whether every side of every triangle is run the other way by another one, corners at one place
/// taken as one.
fn mesh_closes(mesh: &solidcraft_geom::Mesh) -> bool {
    let key = |i: u32| {
        let p = mesh.positions[i as usize];
        [p.x, p.y, p.z].map(|c| (c * 1e6).round() as i64)
    };
    let mut open = std::collections::HashMap::new();
    for t in &mesh.triangles {
        let [a, b, c] = t.map(key);
        for (from, to) in [(a, b), (b, c), (c, a)] {
            if from != to {
                *open.entry((from.min(to), from.max(to))).or_insert(0_i32) += if from < to { 1 } else { -1 };
            }
        }
    }
    !mesh.triangles.is_empty() && open.values().all(|&n| n == 0)
}

/// A 12 × 8 × 6 box whose one top edge is a cubic B-spline ending at x = 11.74, 0.26 mm short of
/// its vertex at x = 12, in a file stating 0.01 mm. The curve is carried on straight to the
/// vertex, so the box is the whole one, 12 × 8 × 6 = 576 mm3 and 2 (96 + 72 + 48) = 432 mm2, and
/// meshes closed. The same box with the curve reaching the vertex reads as written. A curve
/// ending at x = 11.5 misses more than 1/32 of its 12 mm edge (0.375 mm) and is left as written,
/// with the warning.
#[test]
fn a_spline_edge_that_stops_short_of_its_vertex_is_carried_on_to_it() {
    let short = include_str!("../../../../tests/step-regressions/box_edge_short_of_its_vertex.step");
    let ending = |second: &str, third: &str, last: &str| {
        short.replace("(3.9133333333333336,", second).replace("(7.826666666666667,", third).replace("(11.74,", last)
    };
    let closed = ending("(4.0,", "(8.0,", "(12.0,");
    for (text, carried) in [(short, true), (closed.as_str(), false)] {
        let imp = step_import(text).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        let body = &imp.bodies[0];
        assert!(body.closed, "{:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("needs repair")), "{:?}", imp.warnings);
        let note = "1 B-spline edges that stop short of a vertex carried on straight to it (up to 2.600e-1 mm)";
        assert_eq!(imp.warnings.iter().any(|w| w.contains(note)), carried, "{:?}", imp.warnings);
        let m = measure(&body.body).unwrap();
        assert_eq!(m.faces, 6);
        assert!(rel(m.volume, 576.0) < 1e-9, "volume {}", m.volume);
        assert!(rel(m.area, 432.0) < 1e-9, "area {}", m.area);
        assert!(mesh_closes(&body.body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap()));
    }
    let far = ending("(3.8333333333333335,", "(7.666666666666667,", "(11.5,");
    let imp = step_import(&far).unwrap();
    assert!(imp.warnings.iter().any(|w| w.contains("needs repair")), "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("carried on")), "{:?}", imp.warnings);
}

/// The box of `a_spline_edge_that_stops_short_of_its_vertex_is_carried_on_to_it` read face by
/// face, as a refused solid is recovered: the short edge bounds two of the six faces, so both say
/// they carried it, and the note for the faces together counts it once.
#[test]
fn faces_read_one_by_one_report_the_splines_they_carried_on() {
    let text = include_str!("../../../../tests/step-regressions/box_edge_short_of_its_vertex.step");
    let ex = solidcore_step::p21::parse(text).unwrap();
    let units = solidcore_step::units::context(&ex, 9);
    let faces = solidcore_step::topology::read_faces_with(&ex, 212, units, &solidcraft_smlib::pcurves::SmlibImportTrims).unwrap();
    assert_eq!(faces.len(), 6);
    let carried: Vec<(u64, f64)> = faces.iter().flat_map(|f| f.carried.iter().copied()).collect();
    assert_eq!(carried.len(), 2, "{carried:?}");
    let note = solidcore_step::topology::carried_note(&carried).unwrap();
    assert_eq!(note, "1 B-spline edges that stop short of a vertex carried on straight to it (up to 2.600e-1 mm)");
}

/// Two cylinders of radius 17.65 and height 10, one on the other, whose axes are 1 um apart, in a
/// file stating 0.01 mm (#25974). At the step their circles cross and leave two strips, each
/// between two arcs of one circle and two of the other, at most 1 um wide, like the plane strip in
/// the reported part. Read at the stated tolerance, each strip's sides lay within it of each other,
/// and SMLib's check failed the part and every cut through the step (SmFace test 34, partially
/// coincident edges), so the part needed Repair Part first. A strip is a feature as narrow as its
/// circles are apart, so the part is read at a quarter of that and passes the full check, with the
/// two cylinders' volume (the strips have none). A hole of radius 1.5 cut through the step passes
/// it too.
#[test]
fn a_strip_between_two_circles_a_micrometre_apart_reads_finer_and_passes_the_check() {
    use std::f64::consts::PI;
    let imp = step_import(include_str!("../../../../tests/step-regressions/cylinders_offset_by_a_strip.step")).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let body = &imp.bodies[0];
    assert!(body.closed, "{:?}", imp.warnings);
    assert_eq!(body.body.face_count(), 6);
    assert_eq!(crate::validation::failing_check(&body.body).unwrap(), crate::validation::Checked::Passed, "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("needs repair")), "{:?}", imp.warnings);
    let (r, h) = (17.65, 10.0);
    assert!(rel(measure(&body.body).unwrap().volume, 2.0 * PI * r * r * h) < 1e-6);
    // A hole of radius 1.5 about x = -r, from z = 5 to 15, through the wall of both cylinders and
    // the strip between them.
    let cut = cylinder(Vec3::new(-r, 0.0, 5.0), Vec3::Z, 1.5, 10.0).unwrap();
    let holed = boolean(&body.body, &cut, BoolOp::Cut).unwrap().unwrap();
    assert_eq!(crate::validation::failing_check(&holed).unwrap(), crate::validation::Checked::Passed);
    // Each half takes the overlap of the hole's disc with its cylinder's disc (radius r, centres
    // `d` apart: r below, r + 1e-3 above) over a height of 5.
    let overlap = |d: f64| {
        let (a, b) = (1.5_f64, r);
        let s = ((-d + a + b) * (d + a - b) * (d - a + b) * (d + a + b)).sqrt();
        a * a * ((d * d + a * a - b * b) / (2.0 * d * a)).det_acos() + b * b * ((d * d + b * b - a * a) / (2.0 * d * b)).det_acos() - 0.5 * s
    };
    let volume = 2.0 * PI * r * r * h - 5.0 * (overlap(r) + overlap(r + 1e-3));
    let got = measure(&holed).unwrap().volume;
    assert!(rel(got, volume) < 1e-6, "{got} vs {volume}");
}

/// The midpoint rule over n even steps of [a, b].
fn midpoint(f: impl Fn(f64) -> f64, a: f64, b: f64, n: usize) -> f64 {
    let h = (b - a) / n as f64;
    (0..n).map(|i| f(a + (i as f64 + 0.5) * h)).sum::<f64>() * h
}

/// Two solids that 0.45.0 read as one closed body with the wrong volume, its only sign a "needs
/// repair ... Edge endpoints within face domain" warning (#20551). Each has an edge on a closed
/// C1 cubic B-spline through the exact intersection of two of its surfaces.
/// The rod: r 15, z −50 to 50, a through hole r 10 along x. The hole's exit rim is one closed
/// edge whose vertex is half a turn round the rim while its curve starts 1 rad round: it read
/// 875.18 mm³. The rod less the hole, πR²·2L − 4∫ a² cos²t √(R² − a² sin²t) dt over t from
/// −π/2 to π/2 (y = a sin t).
/// The disc: r 10, height 3, its top edge rounded r 3 (a torus R 7, r 3 about z = 3), cut off
/// at x = 8.5; the cut meets the round in a closed oval whose edge has its two vertices 1e-7 mm
/// off it: it read 1164.29 mm³. The disc to z = 3 and the round above it, each height's circle
/// of radius q less its segment beyond x = 8.5, with q = 7 + 3 cos φ at z = 3 + 3 sin φ.
/// Each reads as one closed body of its volume, without that check's failure.
#[test]
fn a_closed_edge_off_its_curves_start_keeps_the_solids_volume() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let (r, a, l) = (15.0_f64, 10.0_f64, 50.0_f64);
    let hole = 4.0 * midpoint(|t| a * a * t.det_cos().det_powi(2) * (r * r - a * a * t.det_sin().det_powi(2)).sqrt(), -FRAC_PI_2, FRAC_PI_2, 2000);
    let rod = PI * r * r * 2.0 * l - hole;
    let (d, rt, rr, h) = (8.5_f64, 7.0_f64, 3.0_f64, 3.0_f64);
    let segment = |q: f64| if q > d { q * q * (d / q).det_acos() - d * (q * q - d * d).sqrt() } else { 0.0 };
    let slice = |phi: f64| {
        let q = rt + rr * phi.det_cos();
        (PI * q * q - segment(q)) * rr * phi.det_cos()
    };
    // The segment ends where q = d: the integral is split there.
    let ends = ((d - rt) / rr).det_acos();
    let disc = (PI * (rt + rr).det_powi(2) - segment(rt + rr)) * h + midpoint(slice, 0.0, ends, 20000) + midpoint(slice, ends, FRAC_PI_2, 20000);
    for (what, text, volume) in [
        ("rod", include_str!("../../../../tests/step-regressions/rod_cross_hole_rim_off_curve_start.step"), rod),
        ("disc", include_str!("../../../../tests/step-regressions/rounded_disc_cut_vertices_off.step"), disc),
    ] {
        let imp = step_import(text).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("Edge endpoints within face domain")), "{what}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(rel(m.volume, volume) < 1e-8, "{what}: volume {} vs {volume}", m.volume);
    }
}

#[test]
#[ignore = "manual STEP import timing; run without concurrent builds"]
fn benchmark_independent_step_solids() {
    let count = solidcraft_geom::env::var("STEP_BENCH_COUNT").map(|s| s.parse::<usize>().unwrap().clamp(1, 512)).unwrap_or(48);
    let kind = solidcraft_geom::env::var("STEP_BENCH_KIND").unwrap_or_else(|| "cylinder".into());
    let bodies: Vec<_> = (0..count)
        .map(|i| {
            let at = Vec3::new((i % 8) as f64 * 60.0, (i / 8) as f64 * 60.0, 0.0);
            match kind.as_str() {
                "torus" => torus(at, 20.0, 4.0).unwrap(),
                "box" => box_solid(at, at + Vec3::new(10.0, 15.0, 12.0)).unwrap(),
                _ => cylinder(at, Vec3::Z, 5.0, 12.0).unwrap(),
            }
        })
        .collect();
    let text = step_export(&bodies.iter().collect::<Vec<_>>(), "independent bodies").unwrap();
    if let Ok(path) = solidcraft_geom::env::var("STEP_BENCH_FIXTURE").ok_or(()) {
        std::fs::write(path, &text).unwrap();
    }
    let start = std::time::Instant::now();
    let ex = p21::parse(&text).unwrap();
    let parse = start.elapsed();
    let mut items: Vec<_> = ex.entities.iter().filter(|(_, e)| e.name() == "MANIFOLD_SOLID_BREP").map(|(id, _)| *id).collect();
    items.sort();
    let start = std::time::Instant::now();
    let solids: Vec<_> = items.iter().map(|id| solidcore_step::topology::read_solid(&ex, *id, Units::default()).unwrap()).collect();
    let read = start.elapsed();
    let start = std::time::Instant::now();
    for solid in solids {
        std::hint::black_box(Body::from_record(solid.brep).unwrap().unmeshed_faces());
    }
    println!(
        "STEP_PHASE parse_ms={:.3} brep_ms={:.3} body_ms={:.3}",
        parse.as_secs_f64() * 1000.0,
        read.as_secs_f64() * 1000.0,
        start.elapsed().as_secs_f64() * 1000.0
    );
    for run in 0..5 {
        for workers in if run % 2 == 0 { [1, 8] } else { [8, 1] } {
            let start = std::time::Instant::now();
            let imported = step_import_with_workers(&text, workers).unwrap();
            let elapsed = start.elapsed();
            assert_eq!(imported.bodies.len(), count);
            assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
            println!(
                "STEP_BENCH kind={kind} run={run} workers={workers} bodies={count} bytes={} ms={:.3}",
                text.len(),
                elapsed.as_secs_f64() * 1000.0
            );
            std::hint::black_box(imported);
        }
    }
}

fn assert_same_import(serial: &StepImport, parallel: &StepImport) {
    assert_eq!(serial.report.current(), parallel.report.current());
    assert_eq!(serial.tree, parallel.tree);
    assert_eq!(serial.warnings, parallel.warnings);
    assert_eq!((&serial.schema, &serial.system), (&parallel.schema, &parallel.system));
    assert_eq!(serial.bodies.len(), parallel.bodies.len());
    assert_eq!(
        step_export(&serial.bodies.iter().map(|b| &b.body).collect::<Vec<_>>(), "equivalence").unwrap(),
        step_export(&parallel.bodies.iter().map(|b| &b.body).collect::<Vec<_>>(), "equivalence").unwrap()
    );
    for (a, b) in serial.bodies.iter().zip(&parallel.bodies) {
        assert_eq!(
            (&a.name, &a.path, a.source_item, &a.face_origin, a.closed, a.file_faces, a.color),
            (&b.name, &b.path, b.source_item, &b.face_origin, b.closed, b.file_faces, b.color)
        );
        assert_eq!(a.body.paint(), b.body.paint());
        assert_eq!(a.body.face_sources, b.body.face_sources);
        assert_same_measure(&measure(&a.body).unwrap(), &measure(&b.body).unwrap());
        let (a, b) = (a.body.mesh(&crate::MeshTolerance::chord(0.05)).unwrap(), b.body.mesh(&crate::MeshTolerance::chord(0.05)).unwrap());
        assert_eq!(a.positions, b.positions);
        assert_eq!(a.normals, b.normals);
        assert_eq!(a.triangles, b.triangles);
        assert_eq!(a.tri_face, b.tri_face);
        assert_eq!(a.edges, b.edges);
        assert_eq!(a.seams, b.seams);
        assert_eq!(a.smooth_edges, b.smooth_edges);
        assert_eq!(a.sharp_edges, b.sharp_edges);
        assert_eq!(a.edge_faces, b.edge_faces);
    }
}

fn assert_same_measure(a: &crate::BodyMeasure, b: &crate::BodyMeasure) {
    assert_eq!((a.volume, a.area, a.centroid, a.bbox.min, a.bbox.max), (b.volume, b.area, b.centroid, b.bbox.min, b.bbox.max));
    assert_eq!((a.faces, a.edges, a.vertices, a.shells, &a.merged), (b.faces, b.edges, b.vertices, b.shells, &b.merged));
}

#[test]
fn parallel_import_retains_units_order_sources_and_partial_failure_across_batches() {
    let mut text = String::from(HEAD);
    text += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
    text += &cube_entities();
    text += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.))");
    text += &product(50, "Batch");
    let mut refs = Vec::new();
    for i in 0..70 {
        let id = 2000 + i;
        text += &format!("#{id}=MANIFOLD_SOLID_BREP('Cube{i}',#100);\n");
        refs.push(format!("#{id}"));
    }
    refs.insert(3, "#3000".into());
    refs.insert(8, "#2000".into());
    text += "#3000=MANIFOLD_SOLID_BREP('Broken',#999999);\n";
    text += &format!("#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',({}),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n", refs.join(","));
    text += TAIL;
    let serial = step_import_with_workers(&text, 1).unwrap();
    assert_eq!(serial.bodies.len(), 70);
    assert!(serial.warnings.iter().any(|warning| warning.contains("Broken")));
    assert_eq!(serial.bodies.first().unwrap().name, "Cube0");
    assert_eq!(serial.bodies.last().unwrap().name, "Cube69");
    assert!((measure(&serial.bodies[0].body).unwrap().volume - 1000.0).abs() < 1e-9);
    for workers in [2, 3, 8, usize::MAX] {
        assert_same_import(&serial, &step_import_with_workers(&text, workers).unwrap());
    }
}

#[test]
fn parallel_body_preparation_reports_errors_in_place_and_preserves_placement() {
    let body = cylinder(Vec3::new(2.0, 2.0, 0.0), Vec3::Z, 2.0, 4.0).unwrap();
    let ex = p21::parse(&step_export(&[&body], "test").unwrap()).unwrap();
    let solid = *ex.entities.iter().find(|(_, e)| e.name() == "MANIFOLD_SOLID_BREP").map(|(id, _)| id).unwrap();
    let units = Units::default();
    let placement = translation([10.0, 20.0, 30.0]);
    // The second item is not in the file.
    let jobs: Vec<_> = [solid, 999_999_999, solid, solid]
        .into_iter()
        .map(|item| parallel::Job { source: parallel::Source::Item { item, units }, placement, check_mesh: true, alone: false })
        .collect();
    let serial = parallel::bodies(&ex, &jobs, 1);
    let threaded = parallel::bodies(&ex, &jobs, 4);
    assert_eq!(serial.len(), 4);
    assert_eq!(threaded.len(), 4);
    for (index, (a, b)) in serial.iter().zip(&threaded).enumerate() {
        if index == 1 {
            let (Err(a), Err(b)) = (a, b) else { panic!("job 1 has no item") };
            assert!(a.read && b.read);
            assert_eq!(a.msg, b.msg);
        } else {
            let (Ok(a), Ok(b)) = (a, b) else { panic!("job {index} failed") };
            assert_eq!(a.missing, b.missing);
            assert!(a.read.is_some() && b.read.is_some(), "each job read its item");
            let a = measure(&a.body).unwrap();
            let b = measure(&b.body).unwrap();
            assert_same_measure(&a, &b);
            // Curved bounds come from the measurement tessellation, not analytic extrema.
            assert!(a.bbox.min.dist(Vec3::new(10.0, 20.0, 30.0)) < 1e-3);
        }
    }
}

#[test]
fn parallel_curved_import_keeps_face_colours_and_exact_display_meshes() {
    let bodies: Vec<_> = (0..8)
        .map(|i| {
            let body = cylinder(Vec3::new(i as f64 * 20.0, 0.0, 0.0), Vec3::Z, 5.0, 12.0).unwrap();
            body.with_color(Some([0.2, 0.4, 0.6])).with_paint(Some(crate::Paint {
                opacity: 0.7,
                faces: vec![crate::FacePaint { face: 0, color: [0.8, 0.1, 0.3], opacity: 0.5, name: None }],
                name: None,
                layer: None,
            }))
        })
        .collect();
    let text = step_export(&bodies.iter().collect::<Vec<_>>(), "coloured cylinders").unwrap();
    let serial = step_import_with_workers(&text, 1).unwrap();
    assert_eq!(serial.bodies.len(), 8);
    assert!(serial.bodies.iter().all(|b| b.color == Some([0.2, 0.4, 0.6])));
    assert!(serial.bodies.iter().all(|b| b.body.paint().is_some_and(|p| !p.faces.is_empty())));
    for workers in [2, 3, 8] {
        assert_same_import(&serial, &step_import_with_workers(&text, workers).unwrap());
    }
}

/// An import reads and orients its solids on every hardware thread up to
/// [`parallel::MOST_WORKERS`], not at most eight, and a window shared out between more than eight
/// workers imports exactly as one thread does.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_import_reads_its_solids_on_up_to_32_threads() {
    let hardware = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    assert_eq!(parallel::workers(), hardware.min(parallel::MOST_WORKERS));
    let bodies: Vec<_> = (0..20)
        .map(|i| {
            let at = Vec3::new(i as f64 * 20.0, 0.0, 0.0);
            if i % 2 == 0 { cylinder(at, Vec3::Z, 2.0 + 0.25 * i as f64, 12.0).unwrap() } else { rounded_box(1 + i % 3) }
        })
        .collect();
    let text = step_export(&bodies.iter().collect::<Vec<_>>(), "twenty solids").unwrap();
    let serial = step_import_with_workers(&text, 1).unwrap();
    assert_eq!(serial.bodies.len(), 20);
    assert!(serial.warnings.is_empty(), "{:?}", serial.warnings);
    for workers in [12, 16, 20] {
        assert_same_import(&serial, &step_import_with_workers(&text, workers).unwrap());
    }
}

/// An imported part's check plans it at display tolerance and keeps that plan, so its display
/// mesh (and the viewport's plan at Normal quality) take it rather than planning the part twice
/// more: a 50 000-face plate planned for 5 s each time. The mesh is the one a fresh plan gives.
#[test]
fn an_imported_part_is_planned_once_for_its_check_and_its_display() {
    let b = fillet(&box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0)).unwrap(), &[Vec3::new(15.0, 0.0, 10.0)], 3.0).unwrap();
    let text = step_export(&[&b], "rounded block").unwrap();
    let imp = step_import(&text).unwrap();
    let part = &imp.bodies[0].body;
    let kept = |b: &Body| b.memo().and_then(|m| m.plans.as_ref()).map(|p| p.lock().unwrap().len());
    assert_eq!(kept(part), Some(1), "the check's plan is kept");
    let t = crate::display_tolerance(part.size());
    let plan = part.mesh_plan_shared(&t).unwrap();
    assert!(std::sync::Arc::ptr_eq(&plan, &part.clone().mesh_plan_shared(&t).unwrap()), "clones share it");
    assert_eq!(kept(part), Some(1), "and nothing was planned again");
    let fresh = Body::from_record(part.record().clone()).unwrap();
    assert_eq!(kept(&fresh), None);
    let (a, b) = (part.mesh(&t).unwrap(), fresh.mesh(&t).unwrap());
    assert_eq!(a.positions, b.positions);
    assert_eq!(a.triangles, b.triangles);
    assert_eq!(part.unmeshed_display_faces(), 0);
    // A plan at any other tolerance (another quality, the coarse check's) is not kept.
    part.mesh_plan_shared(&crate::MeshTolerance::chord(t.chord * 3.0)).unwrap();
    part.unmeshed_faces();
    assert_eq!(kept(part), Some(1), "only the display plan is kept");
}

/// A part an assembly moves away from the origin is planned once as well, for its check, its
/// display mesh and its display plan, however often it is placed (#2814). Each was planned at a
/// coarse tolerance for the check, whose plan was thrown away, and again for its display. What is
/// drawn is to the bit what a plan made afresh of the first instance gives.
#[test]
fn a_part_moved_by_its_assembly_is_planned_once_however_often_it_is_placed() {
    use crate::step_out::{ExportBody, ExportProduct, StepHeader, step_export_products};
    let block = |x: f64| fillet(&box_solid(Vec3::ZERO, Vec3::new(x, 20.0, 10.0)).unwrap(), &[Vec3::new(x / 2.0, 0.0, 10.0)], 3.0).unwrap();
    let (often, moved, still) = (block(30.0), block(40.0), block(50.0));
    let product = |name: &str, body, children| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: Option::<&Body>::into_iter(body).map(|body| ExportBody { name: name.into(), body, color: None }).collect(),
        children,
    };
    let at = |x: f64| [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 7.0, 3.0, 1.0]];
    let places = vec![
        (1, at(100.0), "Often:1".into()),
        (1, at(200.0), "Often:2".into()),
        (1, at(300.0), "Often:3".into()),
        (2, at(400.0), "Moved:1".into()),
        (3, IDENTITY, "Still:1".into()),
    ];
    let products = [
        product("Assembly", None, places),
        product("Often", Some(&often), vec![]),
        product("Moved", Some(&moved), vec![]),
        product("Still", Some(&still), vec![]),
    ];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    // The window asks for a part's plan before its mesh, the command line the other way round.
    for mesh_first in [false, true] {
        // On one thread, whose plans are counted.
        let (imp, checked) = crate::body::plans_made(|| step_import_with_workers(&text, 1).unwrap());
        assert_eq!(imp.bodies.len(), 5, "{:?}", imp.warnings);
        assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
        assert_eq!(checked, 3, "one plan for the check of each part");
        let (meshes, again) = crate::body::plans_made(|| {
            let shown = imp.bodies.iter().map(|b| {
                let t = crate::display_tolerance(b.body.size());
                let mesh = mesh_first.then(|| b.body.mesh(&t).unwrap());
                b.body.mesh_plan_shared(&t).unwrap();
                mesh.unwrap_or_else(|| b.body.mesh(&t).unwrap())
            });
            shown.collect::<Vec<_>>()
        });
        assert_eq!(again, 0, "the display takes the check's plans");
        for i in [0, 3, 4] {
            let (body, mesh) = (&imp.bodies[i].body, &meshes[i]);
            let fresh = Body::from_record(body.record().clone()).unwrap().mesh(&crate::display_tolerance(body.size())).unwrap();
            assert_eq!((&mesh.positions, &mesh.normals, &mesh.edges), (&fresh.positions, &fresh.normals, &fresh.edges), "instance {i}");
            assert_eq!((&mesh.triangles, &mesh.tri_face), (&fresh.triangles, &fresh.tri_face), "instance {i}");
        }
        assert!(meshes[1..3].iter().all(|m| m.triangles == meshes[0].triangles), "later instances show the first one's");
    }
}

#[test]
fn parallel_import_does_not_prepare_past_body_budget_with_duplicates_or_mapped_items() {
    let text = format!(
        "{HEAD}{}#2000=MANIFOLD_SOLID_BREP('Duplicate',#100);\n#2001=MANIFOLD_SOLID_BREP('First',#100);\n#2002=MANIFOLD_SOLID_BREP('Second',#100);\n#2003=MANIFOLD_SOLID_BREP('Beyond budget',#999999);\n#3000=MAPPED_ITEM('',#999998,#999997);\n#60=SHAPE_REPRESENTATION('',(#2000,#2000,#2001,#3000,#2002,#2003),$);\n{TAIL}",
        cube_entities()
    );
    let ex = std::sync::Arc::new(p21::parse(&text).unwrap());
    let seed =
        step_import_with_workers(&format!("{HEAD}{}#60=SHAPE_REPRESENTATION('',(#101),$);\n{TAIL}", cube_entities()), 1).unwrap().bodies.remove(0);
    for workers in [1, 8] {
        let mut reader = Reader::new(ex.clone(), workers);
        reader.index();
        reader.bodies = vec![seed.clone(); MAX_BODIES - 2];
        reader.node_items.insert(2000);
        let mut out = Vec::new();
        reader.rep_bodies(60, &IDENTITY, &[], "Budget", None, &mut out, 0);
        assert!(reader.oriented.is_empty() && reader.unreadable.is_empty(), "the walk only plans the solids");
        while reader.convert_next(workers == 1) {}
        let (out, _, left_out) = reader.remap(&out);
        assert_eq!(reader.bodies.len(), MAX_BODIES);
        assert_eq!(out, vec![MAX_BODIES - 2, MAX_BODIES - 1]);
        assert!(left_out.is_empty(), "{left_out:?}");
        assert_eq!(reader.bodies.last().unwrap().name, "Second");
        assert_eq!(reader.oriented.len(), 2);
        assert!(!reader.oriented.contains_key(&2003) && !reader.unreadable.contains_key(&2003));
        assert!(!reader.used_items.contains(&3000));
        assert_eq!(reader.warnings.len(), 1);
        assert!(reader.warnings.keys().next().unwrap().contains("more than"));
    }
}

/// Export → import → same volume, area and face count.
fn round_trip(b: &Body) -> StepImport {
    let text = step_export(&[b], "test").unwrap();
    step_validate(&text).unwrap();
    assert_eq!(crate::step_orientation_errors(&text).unwrap(), Vec::<String>::new());
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    let (m0, m1) = (measure(b).unwrap(), measure(&imp.bodies[0].body).unwrap());
    assert!(rel(m1.volume, m0.volume) < 1e-3, "volume {} vs {}", m1.volume, m0.volume);
    assert!(rel(m1.area, m0.area) < 1e-3, "area {} vs {}", m1.area, m0.area);
    // The file has no more faces than the body (volume and area above check that nothing was
    // lost).
    assert!(imp.bodies[0].file_faces <= b.face_count());
    assert!(imp.bodies[0].closed);
    imp
}

#[test]
fn round_trip_primitives() {
    round_trip(&box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap());
    round_trip(&cylinder(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 1.0, 1.0), 5.0, 12.0).unwrap());
    round_trip(&sphere(Vec3::new(1.0, 2.0, 3.0), 10.0).unwrap());
    round_trip(&torus(Vec3::ZERO, 20.0, 4.0).unwrap());
}

#[test]
fn round_trip_features() {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap();
    let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
    round_trip(&holed);
    let edge = Vec3::new(20.0, 0.0, 10.0);
    round_trip(&fillet(&plate, &[edge], 3.0).unwrap());
    let ring = Region2 { outer: Loop2::circle(Vec2::new(10.0, 0.0), 3.0), holes: vec![] };
    let donut = revolve(&Plane::XZ, &[ring], Vec2::ZERO, Vec2::Y, 1.5).unwrap();
    round_trip(&donut[0]);
}

/// A sphere whose face has other faces cut or joined into it keeps that face through a STEP
/// round trip (#16872): its seam loop, a meridian up to the pole and back down, is no sliver of
/// no area, and a bore across the seam does not turn the face over. Each came back an open sheet,
/// or no body at all, or short of volume.
#[test]
fn round_trip_spheres_with_faces_cut_or_joined_into_them() {
    let ball = || sphere(Vec3::ZERO, 5.0).unwrap();
    // A bore beside the seam, from the centre's plane out.
    let off = cylinder(Vec3::new(0.0, 2.0, 0.0), Vec3::X, 1.0, 10.0).unwrap();
    let bored = boolean(&ball(), &off, BoolOp::Cut).unwrap().unwrap();
    assert!(rel(measure(&bored).unwrap().volume, 509.392) < 1e-4);
    round_trip(&bored);
    // A bore through the centre, across the seam.
    let through = cylinder(Vec3::ZERO, Vec3::X, 3.0, 10.0).unwrap();
    round_trip(&boolean(&ball(), &through, BoolOp::Cut).unwrap().unwrap());
    // A rod with a ball on its end.
    let rod = cylinder(Vec3::new(-20.0, 0.0, 0.0), Vec3::X, 3.0, 20.0).unwrap();
    round_trip(&boolean(&rod, &ball(), BoolOp::Union).unwrap().unwrap());
    // A ring with a ball on it.
    let ring = torus(Vec3::ZERO, 20.0, 3.0).unwrap();
    let knob = sphere(Vec3::new(20.0, 0.0, 0.0), 5.0).unwrap();
    let joined = boolean(&ring, &knob, BoolOp::Union).unwrap().unwrap();
    assert!(rel(measure(&joined).unwrap().volume, 3820.759) < 1e-4);
    round_trip(&joined);
}

/// A ball joined to a block with its centre on one of the block's edges keeps the part of it that
/// stands out through a STEP round trip (#31934): three quarters of the ball, or five eighths on
/// the lower edge of a 45 degree chamfer. One or both poles of its sphere lie on the block's faces
/// there, so the ball's face is bounded through a pole, and it came back as the other part of the
/// sphere, the one inside the block: a dent, the volume short by the whole ball.
#[test]
fn round_trip_balls_joined_on_an_edge_of_a_block() {
    let block = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
    let chamfered = crate::chamfer(&block, &[Vec3::new(10.0, 0.0, 20.0)], 3.0).unwrap();
    let narrow = crate::chamfer(&block, &[Vec3::new(10.0, 0.0, 20.0)], 2.0).unwrap();
    let [half, one, more] = [0.5, 1.0, 1.5].map(|wall| crate::shell(&chamfered, &[], wall).unwrap());
    let ball = 4.0 / 3.0 * std::f64::consts::PI * 8.0;
    for (body, centre, volume) in [
        (&block, Vec3::new(10.0, 0.0, 0.0), 8000.0 + 0.75 * ball),
        (&block, Vec3::new(10.0, 0.0, 20.0), 8000.0 + 0.75 * ball),
        (&block, Vec3::new(0.0, 0.0, 10.0), 8000.0 + 0.75 * ball),
        (&block, Vec3::new(20.0, 20.0, 10.0), 8000.0 + 0.75 * ball),
        (&chamfered, Vec3::new(10.0, 0.0, 17.0), 7910.0 + 0.625 * ball),
        (&narrow, Vec3::new(10.0, 0.0, 18.0), 7960.0 + 0.625 * ball),
        // hollowed first: the ball reaches through the wall into the cavity
        (&half, Vec3::new(10.0, 0.0, 17.0), 1148.385),
        (&one, Vec3::new(10.0, 0.0, 17.0), 2153.989),
        (&more, Vec3::new(10.0, 0.0, 17.0), 3056.545),
    ] {
        let joined = boolean(body, &sphere(centre, 2.0).unwrap(), BoolOp::Union).unwrap().unwrap();
        // The reader says where it gave the ball's face its seam, so [`round_trip`], which takes no
        // notes, is not for it.
        let imp = step_import(&step_export(&[&joined], "test").unwrap()).unwrap();
        assert_eq!(imp.bodies.len(), 1, "at {centre:?}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "at {centre:?}: {:?}", imp.warnings);
        let (read, made) = (measure(&imp.bodies[0].body).unwrap(), measure(&joined).unwrap());
        assert!(rel(read.volume, volume) < 1e-6, "at {centre:?}: {}, {volume} expected", read.volume);
        assert!(rel(read.area, made.area) < 1e-6, "at {centre:?}: {}, {} expected", read.area, made.area);
    }
}

/// Robustness seed 17: a thin three-quarter tube shelled with its bottom open reads back whole
/// (an export once wrote a 270° wall on a quarter of its surface, and the part read back about
/// 7% short with no warning).
#[test]
fn shelled_three_quarter_tube_round_trips() {
    let rect =
        Region2 { outer: Loop2::polygon(&[Vec2::new(10.0, 0.0), Vec2::new(12.5, 0.0), Vec2::new(12.5, 27.5), Vec2::new(10.0, 27.5)]), holes: vec![] };
    let tube = revolve(&Plane::XZ, &[rect], Vec2::ZERO, Vec2::Y, 1.5 * std::f64::consts::PI).unwrap().pop().unwrap();
    let b = crate::shell(&tube, &[Vec3::new(-7.182422893157272, 7.182422893245109, 0.0)], 1.0).unwrap();
    round_trip(&b);
}

/// A half tube (half a torus's tube, half way round, closed by a flat annulus and
/// two flat ends) whose torus the file places 5 nm off the rest, well within the file's
/// accuracy: the torus face's boundary then projects a hair past both ends of its half of the
/// tube, and its NURBS form once took the quarter past each end too, going round the whole tube,
/// which SMLib does not take for a torus: the part came in as a mesh of its faces.
#[test]
fn half_tube_a_hair_off_its_torus_imports_as_a_solid() {
    use solidcore_record::Seg2;
    use std::f64::consts::PI;
    let (major, minor) = (10.75, 1.25);
    let d = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::new(major, 0.0), radius: minor, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(major - minor, 0.0), b: Vec2::new(major + minor, 0.0) },
        ],
    };
    let tube = revolve(&Plane::XZ, &[Region2 { outer: d, holes: vec![] }], Vec2::ZERO, Vec2::Y, PI).unwrap().pop().unwrap();
    let text = step_export(&[&tube], "test").unwrap();
    // The torus's placement moved to a point of its own, 5 nm along the axis, off the face's side.
    let torus = text.lines().find_map(|l| l.split_once("=TOROIDAL_SURFACE('',#")).unwrap().1.split(',').next().unwrap().to_string();
    let place = text.lines().find(|l| l.starts_with(&format!("#{torus}=AXIS2_PLACEMENT_3D('',#"))).unwrap();
    let (_, axes) = place.split_once("('',#").unwrap().1.split_once(',').unwrap();
    let mut low = text.replace(place, &format!("#{torus}=AXIS2_PLACEMENT_3D('',#900000,{axes}"));
    let data_end = low.rfind("ENDSEC;").unwrap();
    low.insert_str(data_end, "#900000=CARTESIAN_POINT('',(0.0,0.0,-5.E-6));\n");
    let imp = step_import(&low).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let b = &imp.bodies[0];
    assert!(b.refused.is_none() && b.closed && !b.body.is_mesh() && !b.body.is_surface(), "{:?} {:?}", b.refused, imp.warnings);
    assert!(rel(measure(&b.body).unwrap().volume, measure(&tube).unwrap().volume) < 1e-3);
}

#[test]
fn several_bodies_and_names() {
    let a = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let b = box_solid(Vec3::new(20.0, 0.0, 0.0), Vec3::new(30.0, 10.0, 10.0)).unwrap();
    let text = step_export(&[&a, &b], "test").unwrap();
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 2);
    assert!(imp.bodies.iter().all(|b| !b.name.is_empty()));
    let vol: f64 = imp.bodies.iter().map(|b| measure(&b.body).unwrap().volume).sum();
    assert!(rel(vol, 2000.0) < 1e-6);
}

#[test]
fn imported_bodies_take_features() {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let imp = step_import(&step_export(&[&plate], "t").unwrap()).unwrap();
    let body = &imp.bodies[0].body;
    // Fillet an edge, cut a hole through it.
    let rounded = fillet(body, &[Vec3::new(20.0, 0.0, 10.0)], 2.0).unwrap();
    let v_fillet = 40.0 * (4.0 - std::f64::consts::PI);
    assert!(rel(measure(&rounded).unwrap().volume, 12000.0 - v_fillet) < 1e-3);
    let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap();
    let holed = boolean(&rounded, &pin, BoolOp::Cut).unwrap().unwrap();
    let want = 12000.0 - v_fillet - std::f64::consts::PI * 25.0 * 10.0;
    assert!(rel(measure(&holed).unwrap().volume, want) < 1e-3);
}

const HEAD: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','hand','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n";
const TAIL: &str = "ENDSEC;\nEND-ISO-10303-21;\n";

#[test]
fn offset_surface_cube_import_is_closed_and_editable() {
    // Move each basis plane half a file unit inward; nested quarter-unit offsets
    // bring its supporting surface back to the original unit cube boundary.
    let mut entities = cube_entities();
    let origins = [(0.0, 0.0, 0.5), (0.0, 0.0, 0.5), (0.0, 0.5, 0.0), (0.5, 0.0, 0.0), (1.0, 0.5, 0.0), (0.5, 1.0, 0.0)];
    for (f, (x, y, z)) in origins.into_iter().enumerate() {
        let base = 400 + f * 20;
        let extra = 1000 + f * 10;
        entities = entities
            .replace(&format!("#{}=PLANE('',#{});", base + 10, base + 9), &format!("#{}=OFFSET_SURFACE('',#{},0.25,.F.);", base + 10, extra + 3));
        entities += &format!(
            "#{extra}=CARTESIAN_POINT('',({x},{y},{z}));\n#{}=AXIS2_PLACEMENT_3D('',#{extra},#{},$);\n#{}=PLANE('',#{});\n#{}=OFFSET_SURFACE('',#{},0.25,.F.);\n",
            extra + 1,
            base + 8,
            extra + 2,
            extra + 1,
            extra + 3,
            extra + 2
        );
    }
    entities += &context(10, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.))");
    entities += "#9=ADVANCED_BREP_SHAPE_REPRESENTATION('Offsets',(#101),#10);\n";
    let import = step_import(&format!("{HEAD}{entities}{TAIL}")).unwrap();
    assert!(import.warnings.is_empty(), "{:?}", import.warnings);
    assert!(import.bodies[0].closed);
    assert_eq!(import.bodies[0].file_faces, 6);
    let body = &import.bodies[0].body;
    assert!(rel(measure(body).unwrap().volume, 1000.0) < 1e-6);
    let cut = cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::Z, 2.0, 12.0).unwrap();
    let result = boolean(body, &cut, BoolOp::Cut).unwrap().unwrap();
    assert!(rel(measure(&result).unwrap().volume, 1000.0 - 40.0 * std::f64::consts::PI) < 1e-3);
}

/// The unit cube (1 mm) with each of its six planes written as a degree 1 x 1 B-spline patch 4 mm
/// wide, as some programs write flat faces: every face comes in as a plane facing out of the
/// cube, in the file's order. Its volume is 1 mm³ and its area 6 mm².
#[test]
fn flat_faces_written_as_bsplines_import_as_planes() {
    let mut entities = cube_entities();
    // Each face's plane as `cube_entities` places it: a point and the outward normal.
    let planes: [([i32; 3], [i32; 3]); 6] = [
        ([0, 0, 0], [0, 0, -1]),
        ([0, 0, 1], [0, 0, 1]),
        ([0, 0, 0], [0, -1, 0]),
        ([1, 0, 0], [1, 0, 0]),
        ([1, 1, 0], [0, 1, 0]),
        ([0, 1, 0], [-1, 0, 0]),
    ];
    for (f, (o, n)) in planes.into_iter().enumerate() {
        let (base, first) = (400 + f * 20, 1000 + f * 10);
        // u is the normal's coordinates moved round by one, v = n x u: u x v is the normal.
        let u = [n[1], n[2], n[0]];
        let v = [n[1] * u[2] - n[2] * u[1], n[2] * u[0] - n[0] * u[2], n[0] * u[1] - n[1] * u[0]];
        for (k, (a, b)) in [(-2, -2), (-2, 2), (2, -2), (2, 2)].into_iter().enumerate() {
            let p: [i32; 3] = std::array::from_fn(|c| o[c] + a * u[c] + b * v[c]);
            entities += &format!("#{}=CARTESIAN_POINT('',({}.,{}.,{}.));\n", first + k, p[0], p[1], p[2]);
        }
        let plane = format!("#{}=PLANE('',#{});", base + 10, base + 9);
        assert!(entities.contains(&plane), "{plane}");
        entities = entities.replace(
            &plane,
            &format!(
                "#{}=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#{},#{}),(#{},#{})),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);",
                base + 10,
                first,
                first + 1,
                first + 2,
                first + 3
            ),
        );
    }
    entities += &context(10, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    entities += "#9=ADVANCED_BREP_SHAPE_REPRESENTATION('Flat',(#101),#10);\n";
    let import = step_import(&format!("{HEAD}{entities}{TAIL}")).unwrap();
    assert_eq!(import.bodies.len(), 1, "{:?}", import.warnings);
    assert!(import.bodies[0].closed, "{:?}", import.warnings);
    let body = &import.bodies[0].body;
    assert_eq!(body.face_count(), 6);
    for (f, (o, n)) in planes.into_iter().enumerate() {
        let Some(crate::FaceSurface::Plane { normal, point }) = crate::face_surface(body, f) else {
            panic!("face {f}: {:?}", body.record().faces[f].surface)
        };
        let [o, n] = [o, n].map(|p| Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2])));
        assert!(normal.vec().dot(n) > 1.0 - 1e-12, "face {f}: {normal:?}");
        assert!((point - o).dot(n).abs() < 1e-9, "face {f}: {point:?}");
    }
    let m = measure(body).unwrap();
    assert!(rel(m.volume, 1.0) < 1e-6 && rel(m.area, 6.0) < 1e-6, "{} {}", m.volume, m.area);
}

/// Only a net that is flat and nowhere folded over is a plane: not one with a corner lifted by
/// 0.001 mm, nor a flat one whose last corner is drawn in past the diagonal, where the patch turns
/// over (its steps there, (3, -7) along u and (-7, 3) along v, turn clockwise: 3 * 3 - 7 * 7 < 0).
#[test]
fn a_bent_or_folded_bspline_net_is_no_plane() {
    use solidcore_record::brep::Surface;
    let patch = |last: [f64; 3]| Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![vec![[0.0, 0.0, 5.0], [0.0, 10.0, 5.0]], vec![[10.0, 0.0, 5.0], last]],
    };
    let square = super::flat::plane_of(&patch([10.0, 10.0, 5.0]));
    let Some(Surface::Plane { u_axis, v_axis, .. }) = square else { panic!("a flat square is a plane") };
    assert_eq!((u_axis, v_axis), ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
    assert!(super::flat::plane_of(&patch([10.0, 10.0, 5.001])).is_none(), "a lifted corner");
    assert!(super::flat::plane_of(&patch([3.0, 3.0, 5.0])).is_none(), "a folded patch");
}

/// The unit cube whose top face has a second bound: one edge along the face run out and back (a
/// slit of no area), written `.F.` then `.T.` or the other way round. The face is still the whole
/// top: the solid is closed, six faces, one cubic millimetre.
#[test]
fn a_planar_face_with_a_slit_for_an_inner_bound_keeps_the_solid_closed() {
    for (what, first, second) in [("out then back", ".F.", ".T."), ("back then out", ".T.", ".F.")] {
        let mut entities = cube_entities();
        // The top face is #431: its outer bound #426 on the plane #430. The slit lies on it at z = 1.
        entities = entities.replace("#431=ADVANCED_FACE('',(#426),#430,.T.);", "#431=ADVANCED_FACE('',(#426,#2005),#430,.T.);");
        entities += "#2000=CARTESIAN_POINT('',(0.3,0.5,1.));\n#2001=VERTEX_POINT('',#2000);\n#2002=CARTESIAN_POINT('',(0.7,0.5,1.));\n#2003=VERTEX_POINT('',#2002);\n";
        entities +=
            "#2010=DIRECTION('',(1.,0.,0.));\n#2011=VECTOR('',#2010,1.);\n#2012=LINE('',#2000,#2011);\n#2013=EDGE_CURVE('',#2001,#2003,#2012,.T.);\n";
        entities += &format!(
            "#2020=ORIENTED_EDGE('',*,*,#2013,{first});\n#2021=ORIENTED_EDGE('',*,*,#2013,{second});\n#2004=EDGE_LOOP('',(#2020,#2021));\n#2005=FACE_BOUND('',#2004,.T.);\n"
        );
        entities += &context(10, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        entities += "#9=ADVANCED_BREP_SHAPE_REPRESENTATION('Slit',(#101),#10);\n";
        let import = step_import(&format!("{HEAD}{entities}{TAIL}")).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(import.bodies.len(), 1, "{what}: {:?}", import.warnings);
        assert!(import.bodies[0].closed, "{what}: {:?}", import.warnings);
        assert_eq!(import.bodies[0].file_faces, 6, "{what}");
        let m = measure(&import.bodies[0].body).unwrap();
        assert!(rel(m.volume, 1.0) < 1e-6, "{what}: volume {}", m.volume);
        assert!(rel(m.area, 6.0) < 1e-6, "{what}: area {}", m.area);
    }
}

/// A hand-written unit cube brep (`#100`…) in a representation with the given unit and items.
fn cube_entities() -> String {
    let mut s = String::new();
    let pts = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0), (0, 0, 1), (1, 0, 1), (1, 1, 1), (0, 1, 1)];
    for (i, (x, y, z)) in pts.iter().enumerate() {
        s += &format!("#{}=CARTESIAN_POINT('',({x}.,{y}.,{z}.));\n#{}=VERTEX_POINT('',#{});\n", 200 + i, 210 + i, 200 + i);
    }
    // 12 edges, each on the line through its two vertices (trimmed by them). Their directions
    // and vectors are #340 to #363, clear of the ids the assembly fixtures add (#600 on).
    let edges = [(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (5, 6), (6, 7), (7, 4), (0, 4), (1, 5), (2, 6), (3, 7)];
    for (k, (a, b)) in edges.iter().enumerate() {
        let (p, q) = (pts[*a], pts[*b]);
        let d = (q.0 - p.0, q.1 - p.1, q.2 - p.2);
        s += &format!("#{}=DIRECTION('',({}.,{}.,{}.));\n#{}=VECTOR('',#{},1.);\n", 340 + 2 * k, d.0, d.1, d.2, 341 + 2 * k, 340 + 2 * k);
        s += &format!(
            "#{}=LINE('',#{},#{});\n#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n",
            300 + k,
            200 + a,
            341 + 2 * k,
            320 + k,
            210 + a,
            210 + b,
            300 + k
        );
    }
    // Faces: (edge, forward?) loops counter-clockwise seen from outside, and plane frames.
    let faces: [(&[(usize, bool)], (i32, i32, i32), (i32, i32, i32)); 6] = [
        (&[(3, false), (2, false), (1, false), (0, false)], (0, 0, 0), (0, 0, -1)),
        (&[(4, true), (5, true), (6, true), (7, true)], (0, 0, 1), (0, 0, 1)),
        (&[(0, true), (9, true), (4, false), (8, false)], (0, 0, 0), (0, -1, 0)),
        (&[(1, true), (10, true), (5, false), (9, false)], (1, 0, 0), (1, 0, 0)),
        (&[(2, true), (11, true), (6, false), (10, false)], (1, 1, 0), (0, 1, 0)),
        (&[(3, true), (8, true), (7, false), (11, false)], (0, 1, 0), (-1, 0, 0)),
    ];
    let mut face_ids = Vec::new();
    for (f, (lp, o, n)) in faces.iter().enumerate() {
        let base = 400 + f * 20;
        let oes: Vec<String> = lp
            .iter()
            .enumerate()
            .map(|(j, (e, fwd))| {
                s += &format!("#{}=ORIENTED_EDGE('',*,*,#{},{});\n", base + j, 320 + e, if *fwd { ".T." } else { ".F." });
                format!("#{}", base + j)
            })
            .collect();
        s += &format!("#{}=EDGE_LOOP('',({}));\n#{}=FACE_OUTER_BOUND('',#{},.T.);\n", base + 5, oes.join(","), base + 6, base + 5);
        s += &format!("#{}=CARTESIAN_POINT('',({}.,{}.,{}.));\n#{}=DIRECTION('',({}.,{}.,{}.));\n", base + 7, o.0, o.1, o.2, base + 8, n.0, n.1, n.2);
        s += &format!("#{}=AXIS2_PLACEMENT_3D('',#{},#{},$);\n#{}=PLANE('',#{});\n", base + 9, base + 7, base + 8, base + 10, base + 9);
        s += &format!("#{}=ADVANCED_FACE('',(#{}),#{},.T.);\n", base + 11, base + 6, base + 10);
        face_ids.push(format!("#{}", base + 11));
    }
    s += &format!("#100=CLOSED_SHELL('',({}));\n#101=MANIFOLD_SOLID_BREP('Cube',#100);\n", face_ids.join(","));
    s
}

/// A planar lens: the line from (0, 0, 0) to (`len`, 0, 0) and the arc back through
/// (`len` / 2, `width`, 0), as a sliver a part writes where two of its faces nearly meet,
/// on the plane z = 0 with its x axis across the lens (along y), in a file stating 1e-6 mm.
fn planar_lens(len: f64, width: f64) -> String {
    let r = (len * len / 4.0 + width * width) / (2.0 * width);
    let f = |x: f64| format!("{x:.17E}");
    let mut t = String::from(HEAD);
    t += "#10=CARTESIAN_POINT('',(0.,0.,0.));\n#11=DIRECTION('',(0.,0.,1.));\n#12=DIRECTION('',(0.,1.,0.));\n";
    t += "#13=AXIS2_PLACEMENT_3D('',#10,#11,#12);\n#14=PLANE('',#13);\n";
    t += &format!("#20=CARTESIAN_POINT('',({},0.,0.));\n#21=VERTEX_POINT('',#10);\n#22=VERTEX_POINT('',#20);\n", f(len));
    t += "#30=DIRECTION('',(1.,0.,0.));\n#31=VECTOR('',#30,1.);\n#32=LINE('',#10,#31);\n#33=EDGE_CURVE('',#21,#22,#32,.T.);\n";
    // The arc from the line's end back to its start, centred below the line.
    t += &format!("#40=CARTESIAN_POINT('',({},{},0.));\n", f(len / 2.0), f(width - r));
    t += "#41=AXIS2_PLACEMENT_3D('',#40,#11,#30);\n";
    t += &format!("#42=CIRCLE('',#41,{});\n#43=EDGE_CURVE('',#22,#21,#42,.T.);\n", f(r));
    t += "#50=ORIENTED_EDGE('',*,*,#33,.T.);\n#51=ORIENTED_EDGE('',*,*,#43,.T.);\n#52=EDGE_LOOP('',(#50,#51));\n";
    t += "#53=FACE_OUTER_BOUND('',#52,.T.);\n#54=ADVANCED_FACE('',(#53),#14,.T.);\n";
    t += "#60=OPEN_SHELL('',(#54));\n#61=SHELL_BASED_SURFACE_MODEL('Lens',(#60));\n#62=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#61),#70);\n";
    t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    t
}

#[test]
fn a_sliver_planar_face_passes_smlibs_check() {
    // A lens 0.77 mm long and 1e-5 mm wide (#12757: such a face on an imported part). A plane
    // is unbounded, so the face's parameter box is the reader's to choose: kept to its pcurves,
    // padded 1e-6, its two sides across the lens lay within SMLib's tolerance of each other,
    // and SMLib refused the body ("Bad Surf Coincidence at Seam: Open surface has partially
    // coincident boundaries").
    let imp = step_import(&planar_lens(0.77, 1e-5)).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    crate::validation::check_kept(&imp.bodies[0].body).unwrap_or_else(|e| panic!("{e}"));
}

/// A 20 × 30 × 10 mm block (in mm) whose 12 edges are straight cubic Béziers with the knots
/// (0, `span`), as Siemens NX writes them (`span` 1.020781457822E-07), and whose edge from
/// (0, 0, 0) to (20, 0, 0) is split at `split` mm from its start: a micro edge and the rest,
/// both on that edge's curve, used in its place by both its faces' loops.
fn bezier_block(span: &str, split: f64) -> String {
    let mut s = String::from(HEAD);
    let size = [20.0, 30.0, 10.0];
    let corners = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0), (0, 0, 1), (1, 0, 1), (1, 1, 1), (0, 1, 1)];
    let pts: Vec<[f64; 3]> = corners.iter().map(|&(x, y, z)| [x as f64 * size[0], y as f64 * size[1], z as f64 * size[2]]).collect();
    let xyz = |p: [f64; 3]| format!("({:.17E},{:.17E},{:.17E})", p[0], p[1], p[2]);
    let mut vertices: Vec<[f64; 3]> = pts.clone();
    vertices.push([split, 0.0, 0.0]);
    for (i, p) in vertices.iter().enumerate() {
        s += &format!("#{}=CARTESIAN_POINT('',{});\n#{}=VERTEX_POINT('',#{});\n", 200 + i, xyz(*p), 220 + i, 200 + i);
    }
    let edges = [(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (5, 6), (6, 7), (7, 4), (0, 4), (1, 5), (2, 6), (3, 7)];
    for (k, &(a, b)) in edges.iter().enumerate() {
        let (p, q) = (pts[a], pts[b]);
        let base = 1000 + 10 * k;
        let cps: Vec<String> = (0..4)
            .map(|j| {
                let t = j as f64 / 3.0;
                let c = [p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1]), p[2] + t * (q[2] - p[2])];
                s += &format!("#{}=CARTESIAN_POINT('',{});\n", base + j, xyz(c));
                format!("#{}", base + j)
            })
            .collect();
        s += &format!(
            "#{}=B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,{span}),.PIECEWISE_BEZIER_KNOTS.);\n",
            300 + k,
            cps.join(",")
        );
        if k == 0 {
            // The micro edge from the start vertex to the split vertex, then the rest (#332).
            s += "#320=EDGE_CURVE('',#220,#228,#300,.T.);\n#332=EDGE_CURVE('',#228,#221,#300,.T.);\n";
        } else {
            s += &format!("#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n", 320 + k, 220 + a, 220 + b, 300 + k);
        }
    }
    // Edge 12 is the rest of edge 0; loops run counter-clockwise seen from outside.
    let faces: [(&[(usize, bool)], (i32, i32, i32), (i32, i32, i32)); 6] = [
        (&[(3, false), (2, false), (1, false), (12, false), (0, false)], (0, 0, 0), (0, 0, -1)),
        (&[(4, true), (5, true), (6, true), (7, true)], (0, 0, 1), (0, 0, 1)),
        (&[(0, true), (12, true), (9, true), (4, false), (8, false)], (0, 0, 0), (0, -1, 0)),
        (&[(1, true), (10, true), (5, false), (9, false)], (1, 0, 0), (1, 0, 0)),
        (&[(2, true), (11, true), (6, false), (10, false)], (1, 1, 0), (0, 1, 0)),
        (&[(3, true), (8, true), (7, false), (11, false)], (0, 1, 0), (-1, 0, 0)),
    ];
    let mut face_ids = Vec::new();
    for (fi, (lp, o, n)) in faces.iter().enumerate() {
        let base = 400 + fi * 20;
        let oes: Vec<String> = lp
            .iter()
            .enumerate()
            .map(|(j, (e, fwd))| {
                s += &format!("#{}=ORIENTED_EDGE('',*,*,#{},{});\n", base + j, 320 + e, if *fwd { ".T." } else { ".F." });
                format!("#{}", base + j)
            })
            .collect();
        s += &format!("#{}=EDGE_LOOP('',({}));\n#{}=FACE_OUTER_BOUND('',#{},.T.);\n", base + 5, oes.join(","), base + 6, base + 5);
        let o = [o.0 as f64 * size[0], o.1 as f64 * size[1], o.2 as f64 * size[2]];
        s += &format!("#{}=CARTESIAN_POINT('',{});\n#{}=DIRECTION('',({}.,{}.,{}.));\n", base + 7, xyz(o), base + 8, n.0, n.1, n.2);
        s += &format!("#{}=AXIS2_PLACEMENT_3D('',#{},#{},$);\n#{}=PLANE('',#{});\n", base + 9, base + 7, base + 8, base + 10, base + 9);
        s += &format!("#{}=ADVANCED_FACE('',(#{}),#{},.T.);\n", base + 11, base + 6, base + 10);
        face_ids.push(format!("#{}", base + 11));
    }
    s += &format!("#100=CLOSED_SHELL('',({}));\n#101=MANIFOLD_SOLID_BREP('Bloco',#100);\n", face_ids.join(","));
    s += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n";
    s += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    s += TAIL;
    s
}

/// A 1.26 µm edge cut from the start of a straight cubic Bézier whose knots span 1.02e-7 (two
/// things Siemens NX writes, here together on one edge of a 20 × 30 × 10 mm block): the micro
/// edge lies on [0, 6.4e-12] of the curve's parameter, and the block came in as no body (its
/// trim's knots snapped onto one end, an empty domain). It imports as the closed 6000 mm³
/// block it is, as it does with the knots (0, 20).
#[test]
fn a_micro_edge_on_a_bezier_with_a_tiny_knot_span_keeps_the_block() {
    // At 1.283 nm on the knots (0, 1.02e-7) the micro edge lies on [0, 6.549e-15] of the file's
    // parameter, below SMLib's knot resolution (1e-12); the reader rescales such a curve's
    // parameter exactly (#16441), so that block too is the closed 20 × 30 × 10 = 6000 mm³ block.
    for span in ["20.", "1.020781457822E-07"] {
        for split in [1.26e-3, 1.283e-6] {
            let case = format!("knots (0, {span}), micro edge {split} mm");
            let imp = step_import(&bezier_block(span, split)).unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(imp.bodies.len(), 1, "{case}: {:?}", imp.warnings);
            let b = &imp.bodies[0];
            assert!(b.closed, "{case}: open");
            crate::validation::check_kept(&b.body).unwrap_or_else(|e| panic!("{case}: {e}"));
            let m = measure(&b.body).unwrap();
            assert!(rel(m.volume, 6000.0) < 1e-9, "{case}: volume {}", m.volume);
            assert_eq!(m.faces, 6, "{case}");
        }
    }
}

/// [`bezier_block`] (split at 1 µm) with its first edge's curve, which the micro edge and the
/// rest of that edge share, lifted `lift` mm off the bottom face's plane: the reader gives both
/// edges the gap as their tolerance, which SMLib takes as a part, but its check refuses those
/// tolerances against the body's.
pub(super) fn lifted_bezier_block(lift: f64) -> String {
    bezier_block("20.", 1e-3)
        .lines()
        .map(|l| match l.rsplit_once(',') {
            Some((head, _)) if ["#1000=", "#1001=", "#1002=", "#1003="].iter().any(|p| l.starts_with(p)) => format!("{head},{lift:.17E}));\n"),
            _ => format!("{l}\n"),
        })
        .collect()
}

/// A cylinder of radius 5 mm, 10 mm high, in a file accurate to 1e-6 mm, whose wall is `off` mm
/// wider than its two rims.
fn cylinder_wider_than_its_rims(off: f64) -> String {
    let mut s = String::from(HEAD);
    s += "#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=CARTESIAN_POINT('',(0.,0.,10.));\n#3=DIRECTION('',(0.,0.,1.));\n#4=DIRECTION('',(1.,0.,0.));\n";
    s += "#5=DIRECTION('',(0.,0.,-1.));\n#6=AXIS2_PLACEMENT_3D('',#1,#3,#4);\n#7=AXIS2_PLACEMENT_3D('',#2,#3,#4);\n";
    s += "#8=AXIS2_PLACEMENT_3D('',#1,#5,#4);\n#9=CIRCLE('',#6,5.);\n#10=CIRCLE('',#7,5.);\n#11=CARTESIAN_POINT('',(5.,0.,0.));\n";
    s += "#12=CARTESIAN_POINT('',(5.,0.,10.));\n#13=VERTEX_POINT('',#11);\n#14=VERTEX_POINT('',#12);\n#15=EDGE_CURVE('',#13,#13,#9,.T.);\n";
    s += "#16=EDGE_CURVE('',#14,#14,#10,.T.);\n#17=VECTOR('',#3,1.);\n#18=LINE('',#11,#17);\n#19=EDGE_CURVE('',#13,#14,#18,.T.);\n";
    // The wall, round the bottom rim, up the seam, back round the top rim and down the seam.
    s += "#30=ORIENTED_EDGE('',*,*,#15,.T.);\n#31=ORIENTED_EDGE('',*,*,#19,.T.);\n#32=ORIENTED_EDGE('',*,*,#16,.F.);\n";
    s += "#33=ORIENTED_EDGE('',*,*,#19,.F.);\n#34=EDGE_LOOP('',(#30,#31,#32,#33));\n#35=FACE_OUTER_BOUND('',#34,.T.);\n";
    s += &format!("#36=CYLINDRICAL_SURFACE('',#6,{:.17E});\n#37=ADVANCED_FACE('',(#35),#36,.T.);\n", 5.0 + off);
    // The bottom and the top.
    for (k, edge, sense, axes) in [(40, 15, ".F.", 8), (50, 16, ".T.", 7)] {
        s += &format!("#{k}=ORIENTED_EDGE('',*,*,#{edge},{sense});\n#{}=EDGE_LOOP('',(#{k}));\n", k + 1);
        s += &format!("#{}=FACE_OUTER_BOUND('',#{},.T.);\n#{}=PLANE('',#{axes});\n", k + 2, k + 1, k + 3);
        s += &format!("#{}=ADVANCED_FACE('',(#{}),#{},.T.);\n", k + 4, k + 2, k + 3);
    }
    s += "#60=CLOSED_SHELL('',(#37,#44,#54));\n#61=MANIFOLD_SOLID_BREP('part',#60);\n#62=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#61),#100);\n";
    s += &context(100, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    s += TAIL;
    s
}

/// [`bezier_block`] (split at 1 µm) with the top's edge from (0, 0, 10) to (20, 0, 10) bowed `off`
/// mm above the flat top at its middle, its ends on it: a cubic whose control points stand
/// (0, h, h, 0) above it is 3/4 h above it at its middle. The wall y = 0 holds the bowed edge.
fn block_with_an_edge_bowed_off_its_top(off: f64) -> String {
    let z = 10.0 + off * 4.0 / 3.0;
    bezier_block("20.", 1e-3)
        .lines()
        .map(|l| match l.rsplit_once(',') {
            Some((head, _)) if ["#1041=", "#1042="].iter().any(|p| l.starts_with(p)) => format!("{head},{z:.17E}));\n"),
            _ => format!("{l}\n"),
        })
        .collect()
}

/// The one body of the STEP file `text`, which the import's check passes.
fn accepted_part(text: &str) -> Body {
    let mut imp = step_import(text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.report.issues.iter().all(|i| i.kind != IssueKind::NeedsRepair), "{:?}", imp.warnings);
    imp.bodies.remove(0).body
}

/// #39712: a fillet or chamfer that fails on an edge the file leaves off its faces names that
/// edge, how far apart it may be, and what to change. The import takes these parts, so nothing
/// else said that the file is the reason.
#[test]
fn a_blend_that_fails_on_a_loose_imported_edge_names_the_edge_and_the_file() {
    let rim = [Vec3::new(-5.0, 0.0, 0.0)];
    let off = 2e-4;
    let loose = accepted_part(&cylinder_wider_than_its_rims(off));
    let start = "the edge at (-5.000, 0.000, 0.000) meets its faces only to within ";
    for (what, made) in [("fillet", fillet(&loose, &rim, 0.5)), ("chamfer", crate::chamfer(&loose, &rim, 0.5))] {
        let said = made.unwrap_err().to_string();
        assert_eq!(said.matches("meets its faces only to within").count(), 1, "{what}: {said}");
        let (_, rest) = said.split_once(start).unwrap_or_else(|| panic!("{what}: {said}"));
        // The edge's tolerance holds the whole gap, and stays under the 1000 times 1e-6 mm the import's check takes.
        let (within, rest) = rest.split_once(" mm, in a part accurate to 0.000001 mm").unwrap_or_else(|| panic!("{what}: {said}"));
        let within: f64 = within.parse().unwrap();
        assert!(within >= off && within < 1e-3, "{what}: {within}");
        assert!(rest.contains("rebuild the faces at that edge in the program that made the file"), "{what}: {said}");
    }
    // A gap of ten times the file's accuracy stops neither.
    let near = accepted_part(&cylinder_wider_than_its_rims(1e-5));
    assert!(fillet(&near, &rim, 0.5).is_ok() && crate::chamfer(&near, &rim, 0.5).is_ok());
    // Faces not known to come from a file are not put down to one.
    let said = fillet(&loose.with_face_sources(None), &rim, 0.5).unwrap_err().to_string();
    assert!(!said.contains("meets its faces"), "{said}");
}

/// #39712: a fillet on an exact edge that ends where a loose one does names the loose one.
#[test]
fn a_blend_that_fails_beside_a_loose_imported_edge_names_that_edge() {
    let part = accepted_part(&block_with_an_edge_bowed_off_its_top(2e-4));
    let said = fillet(&part, &[Vec3::new(0.0, 0.0, 5.0)], 1.0).unwrap_err().to_string();
    assert!(said.contains("the edge at (10.000, 0.000, 10.000) meets its faces only to within "), "{said}");
    // An edge that meets no loose one is rounded: 20 mm along, less the corner's 1 - pi/4 mm² outside the round.
    let rounded = fillet(&part, &[Vec3::new(10.0, 30.0, 0.0)], 1.0).unwrap();
    let want = 6000.0 - 20.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    // The bow adds at most its height over the 20 × 30 mm top.
    assert!((measure(&rounded).unwrap().volume - want).abs() < 600.0 * 2e-4, "{want}");
}

/// #39712: the fillet of an edge 300 times the file's accuracy off its face is built, and the
/// check of the feature's result refuses it for the edges' tolerances: that refusal names the edge
/// too, whether the check runs at the feature's end or with the step. The part is as an import first
/// shows it: once its own check has healed it, the fillet fails before there is a result to check.
#[test]
fn a_blend_refused_for_a_loose_edges_tolerance_names_the_edge() {
    use crate::validation::{Validation, check_kept, validating};
    let part = step_import_unchecked(&block_with_an_edge_bowed_off_its_top(3e-4)).unwrap().bodies.remove(0).body;
    let edge = [Vec3::new(10.0, 0.0, 10.0)];
    let (kept, deferred) = validating(Validation::EachFeature, || fillet(&part, &edge, 1.0));
    assert!(deferred);
    let at_the_end = check_kept(&kept.unwrap()).unwrap_err().to_string();
    let with_the_step = validating(Validation::EachStep, || fillet(&part, &edge, 1.0)).0.unwrap_err().to_string();
    for said in [at_the_end, with_the_step] {
        assert!(said.contains("SmBrep::Test #59 Tolerance"), "{said}");
        assert_eq!(said.matches("the edge at (10.000, 0.000, 10.000) meets its faces only to within ").count(), 1, "{said}");
    }
    // Faces not known to come from a file are not put down to one.
    let made_here = part.with_face_sources(None);
    let (kept, _) = validating(Validation::EachFeature, || fillet(&made_here, &edge, 1.0));
    let said = check_kept(&kept.unwrap()).unwrap_err().to_string();
    assert!(said.contains("SmBrep::Test #59 Tolerance") && !said.contains("meets its faces"), "{said}");
}

/// A tetrahedron whose spline face's control net steps back 0.5 µm along each of its sides
/// (tests/step-regressions/net_steps_back_within_tolerance.step): the steps are taken out when it
/// is read, so SMLib's check takes the part. As written the check failed it on "Bad NonMonotonic
/// CPts", and every cut, join or fillet on it was refused (a Fusion 360 export's surface and edge
/// curve did the same, by 0.4 to 0.9 µm).
#[test]
fn a_spline_face_whose_control_net_steps_back_within_the_tolerance_imports_checked() {
    let text = include_str!("../../../../tests/step-regressions/net_steps_back_within_tolerance.step");
    let imp = step_import(text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(
        imp.warnings.iter().any(|w| w.contains("2 control points of spline curves and surfaces whose polygon turned back")),
        "{:?}",
        imp.warnings
    );
    assert!(!imp.warnings.iter().any(|w| w.contains("needs repair")), "{:?}", imp.warnings);
    let body = &imp.bodies[0].body;
    assert!(imp.bodies[0].closed);
    assert_eq!(crate::validation::failing_check(body).unwrap(), crate::validation::Checked::Passed);
    let m = measure(body).unwrap();
    assert!(rel(m.volume, 1000.0 / 6.0) < 1e-6, "volume {}", m.volume);
}

#[test]
fn a_part_smlibs_check_fails_is_reported_at_import_by_name() {
    // #17689: a part SMLib takes but its check fails came in silently, and every boolean on it
    // was refused later. The import now runs the check and says so, naming the part.
    let text = lifted_bezier_block(2e-3);
    // The engine's tests read the same block from the regression file.
    assert_eq!(text, include_str!("../../../../tests/step-regressions/block_edge_off_its_face.step"));
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let body = &imp.bodies[0].body;
    assert!(body.smlib_refusal().is_none(), "SMLib takes the part");
    assert_eq!((body.face_count(), body.edge_count(), body.vertex_count()), (6, 13, 9), "the block's topology as the file writes it");
    let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(!check.is_valid(), "the check fails it");
    let summary = crate::validation::check_failure_of(&check).unwrap().to_string();
    let issue = imp.report.issues.iter().find(|i| i.kind == IssueKind::NeedsRepair).unwrap_or_else(|| panic!("{:?}", imp.warnings));
    assert_eq!(issue.detail, format!("solid 'Bloco': needs repair before it can be modelled: SMLib's check fails it: {summary}{REBUILD_FACES}"));
    assert!(imp.warnings.contains(&issue.detail), "{:?}", imp.warnings);
    assert!(summary.starts_with(&format!("{} failed test", check.failures)), "{summary}");
    assert!(summary.contains(" on edge"), "the summary names the edges: {summary}");
    // Each test the check failed is named once, with how many times it failed.
    for line in check.text.lines().filter(|l| l.contains("Test #")) {
        let name = &line[..line.find(" (").unwrap()];
        assert_eq!(summary.matches(name).count(), 1, "{name} in {summary}");
    }
    // The block as written (its edge on the plane) passes the check, and no warning says otherwise.
    let clean = step_import(&lifted_bezier_block(0.0)).unwrap();
    assert_eq!(clean.bodies.len(), 1, "{:?}", clean.warnings);
    let b = &clean.bodies[0].body;
    assert_eq!((b.face_count(), b.edge_count(), b.vertex_count()), (6, 13, 9), "the same topology with the edge on its face");
    assert!(clean.bodies[0].body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid());
    assert!(clean.report.issues.iter().all(|i| i.kind != IssueKind::NeedsRepair), "{:?}", clean.warnings);
}

/// What the import's warning ends with for a part refused for its edges' tolerances.
const REBUILD_FACES: &str =
    "; its edges lie too far off their faces: in the program that made the file, rebuild the faces there so that they meet, then export it again";

/// [`bezier_block`] (split at 1 µm) with the top's edge from (0, 0, 10) to (20, 0, 10) bowed `bow`
/// mm above the flat top at its middle, its ends on it: a cubic with control heights (0, h, h, 0)
/// is 3/4 h high there, so h = 4/3 `bow`. The wall y = 0 holds the bowed edge exactly.
fn block_with_a_bowed_rim(bow: f64) -> String {
    let z = 10.0 + bow * 4.0 / 3.0;
    bezier_block("20.", 1e-3)
        .lines()
        .map(|l| match l.rsplit_once(',') {
            Some((head, _)) if ["#1041=", "#1042="].iter().any(|p| l.starts_with(p)) => format!("{head},{z:.17E}));\n"),
            _ => format!("{l}\n"),
        })
        .collect()
}

/// A cylinder of radius 5 mm, 8 mm high, whose wall's surface has a radius `wall` mm larger than
/// its two rims, and whose top plane stands `top` mm above its rim.
fn cylinder_off_its_rims(wall: f64, top: f64) -> String {
    let mut t = String::from(HEAD);
    t += "#10=CARTESIAN_POINT('',(0.,0.,0.));\n#11=CARTESIAN_POINT('',(0.,0.,8.));\n#12=DIRECTION('',(0.,0.,1.));\n#13=DIRECTION('',(1.,0.,0.));\n";
    t += "#14=AXIS2_PLACEMENT_3D('',#10,#12,#13);\n#15=AXIS2_PLACEMENT_3D('',#11,#12,#13);\n";
    t += &format!("#16=CARTESIAN_POINT('',(0.,0.,{:.17E}));\n#17=AXIS2_PLACEMENT_3D('',#16,#12,#13);\n", 8.0 + top);
    t += &format!("#18=CYLINDRICAL_SURFACE('',#14,{:.17E});\n#19=PLANE('',#14);\n#20=PLANE('',#17);\n", 5.0 + wall);
    // The bottom rim (#25) and the top rim (#35), each a whole circle.
    for (k, z, axes) in [(20, "0.", 14), (30, "8.", 15)] {
        t += &format!("#{}=CARTESIAN_POINT('',(5.,0.,{z}));\n#{}=VERTEX_POINT('',#{});\n", k + 1, k + 2, k + 1);
        t += &format!("#{}=CIRCLE('',#{axes},5.);\n#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n", k + 3, k + 5, k + 2, k + 2, k + 3);
    }
    // The wall's two loops, the top's and the bottom's.
    for (k, edge, sense) in [(40, 25, ".T."), (50, 35, ".F."), (60, 35, ".T."), (70, 25, ".F.")] {
        t += &format!("#{}=ORIENTED_EDGE('',*,*,#{edge},{sense});\n#{}=EDGE_LOOP('',(#{}));\n", k, k + 1, k);
        t += &format!("#{}=FACE_OUTER_BOUND('',#{},.T.);\n", k + 2, k + 1);
    }
    t += "#80=ADVANCED_FACE('',(#42,#52),#18,.T.);\n#81=ADVANCED_FACE('',(#62),#20,.T.);\n#82=ADVANCED_FACE('',(#72),#19,.F.);\n";
    t += "#83=CLOSED_SHELL('',(#80,#81,#82));\n#84=MANIFOLD_SOLID_BREP('Cyl',#83);\n#85=SHAPE_REPRESENTATION('',(#84),#100);\n";
    t += &context(100, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    t
}

/// #37379: the advice for edges too far off their faces comes with the refusal, and only with it.
/// The check takes edge tolerances under 1000 times the part's accuracy (1e-6 mm here), and what
/// an edge has for its gap depends on the edge and its face:
/// - a straight edge or a circle off a plane four times, once it is trimmed: from 1000 / 4 on,
///   2.5e-4 mm, the part is given the coarser accuracy that takes (#38418), up to 1000 / 3, 3.33e-4 mm;
/// - a circle off a cylinder's wall three times: 1000 / 3, 3.33e-4 mm;
/// - a spline bowed off a plane twice: 1000 / 2, 5e-4 mm (a fillet or shell trims this edge and is
///   refused from 2.5e-4 mm, which the import's check doesn't see).
///
/// The gap in the reader's note is no measure of it: it is an upper bound on a bowed spline (up to
/// 1.2 times the gap), so advice given from it named parts that are fine.
#[test]
fn a_part_refused_for_its_gaps_says_what_to_change_in_the_file() {
    let flat = |gap: f64| ("a spline edge off a plane", gap, lifted_bezier_block(gap));
    let wall = |gap: f64| ("a cylinder's wall", gap, cylinder_off_its_rims(gap, 0.0));
    let top = |gap: f64| ("a cylinder's top", gap, cylinder_off_its_rims(0.0, gap));
    let bowed = |gap: f64| ("a bowed spline rim", gap, block_with_a_bowed_rim(gap));
    let parts = [
        (flat(2.4e-4), false),
        (flat(2.49e-4), false),
        (flat(2.51e-4), false),
        (flat(3.2e-4), false),
        (flat(3.4e-4), true),
        (wall(1.75e-4), false),
        (wall(2.51e-4), false),
        (wall(3.32e-4), false),
        (wall(3.34e-4), true),
        (top(2e-4), false),
        (top(2.49e-4), false),
        (top(2.51e-4), false),
        (top(3.2e-4), false),
        (top(3.4e-4), true),
        (bowed(2.4e-4), false),
        (bowed(5.2e-4), true),
    ];
    for ((what, gap, text), refused) in parts {
        let imp = step_import(&text).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{what}, {gap}: {:?}", imp.warnings);
        assert!(imp.warnings.iter().any(|w| w.contains("lie off their faces' surfaces")), "{what}, {gap}: {:?}", imp.warnings);
        let needs_repair: Vec<&str> = imp.report.issues.iter().filter(|i| i.kind == IssueKind::NeedsRepair).map(|i| i.detail.as_str()).collect();
        assert_eq!(needs_repair.len(), usize::from(refused), "{what}, {gap}: {:?}", imp.warnings);
        assert!(needs_repair.iter().all(|d| d.ends_with(REBUILD_FACES)), "{what}, {gap}: {:?}", imp.warnings);
        // Said once, and never of a part that is not refused.
        let advised = imp.warnings.iter().filter(|w| w.contains("then export it again")).count();
        assert_eq!(advised, usize::from(refused), "{what}, {gap}: {:?}", imp.warnings);
    }
}

/// The pocket rim lies 0.3 mm from the floor, inside its 0.45 mm edge zone.
#[test]
fn an_imported_pocket_within_its_edge_tolerance_can_be_measured() {
    let text = include_str!("../../../../tests/step-regressions/cr_edgetol_0001.step");
    let import = step_import(text).unwrap();
    assert_eq!(import.bodies.len(), 1, "{:?}", import.warnings);
    let part = &import.bodies[0];
    assert!(part.closed, "{:?}", import.warnings);
    assert_eq!(part.body.face_count(), 7);

    let measured = measure(&part.body).unwrap_or_else(|err| panic!("{err}; {:?}", import.warnings));
    // Integrate z * n_z. The four omitted vertical walls contribute zero.
    let expected_volume = 40.0 * 30.0 * 10.0 - 20.0 * 10.0 * 0.3;
    assert!((measured.volume - expected_volume).abs() < 1e-6, "volume {}", measured.volume);
    assert!((measured.area - 3800.0).abs() < 1e-6, "area {}", measured.area);
    let rim_edges = part.body.record().edges.iter().filter(|edge| (edge.tolerance - 0.9).abs() < 1e-9).count();
    assert_eq!(rim_edges, 4, "the four rim edges keep their imported tolerance");
}

/// A read for a caller that only meshes what it reads ([`step_import_unchecked`]) runs no check:
/// the part SMLib's check fails comes in as the file writes it, with no repair asked for.
#[test]
fn a_read_without_the_check_keeps_the_part_its_check_fails_as_read() {
    let imp = step_import_unchecked(&lifted_bezier_block(2e-3)).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let body = &imp.bodies[0].body;
    assert_eq!((body.face_count(), body.edge_count(), body.vertex_count()), (6, 13, 9));
    assert!(imp.report.checks.is_empty(), "no check ran");
    assert!(imp.report.issues.iter().all(|i| i.kind != IssueKind::NeedsRepair), "{:?}", imp.warnings);
}

/// `block` (one solid `#101` in representation `#60`, as [`bezier_block`] writes it) as a part
/// placed twice in an assembly: once where the file defines it, and once 100 mm along x by a
/// CARTESIAN_TRANSFORMATION_OPERATOR_3D that scales it by `(sx, sy, sz)` (non-uniform when they
/// differ).
fn with_scaled_instance(block: &str, (sx, sy, sz): (f64, f64, f64)) -> String {
    let rep = "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n";
    assert!(block.contains(rep));
    let mut t = block.replace(rep, "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101,#65),#20);\n").replace(TAIL, "");
    t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
    t += &product(50, "Block");
    t += &product(70, "Assembly");
    t += "#61=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n#65=AXIS2_PLACEMENT_3D('',#66,$,$);\n#66=CARTESIAN_POINT('',(0.,0.,0.));\n";
    t += "#80=SHAPE_REPRESENTATION('',(#81),#20);\n#81=AXIS2_PLACEMENT_3D('',#82,$,$);\n#82=CARTESIAN_POINT('',(0.,0.,0.));\n";
    t += "#88=SHAPE_DEFINITION_REPRESENTATION(#74,#80);\n#67=CARTESIAN_POINT('',(100.,0.,0.));\n";
    let scaled = if sx == sy && sy == sz {
        format!("CARTESIAN_TRANSFORMATION_OPERATOR_3D('','',$,$,#67,{sx:.17E},$)")
    } else {
        format!("CARTESIAN_TRANSFORMATION_OPERATOR_3D_NON_UNIFORM('','',$,$,#67,{sx:.17E},$,{sy:.17E},{sz:.17E})")
    };
    for (k, placement) in [(0u64, "ITEM_DEFINED_TRANSFORMATION('','',#65,#81)".to_string()), (1, scaled)] {
        let n = 600 + k * 10;
        t += &format!("#{n}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('{k}','Block:{k}','',#70,#50,$);\n");
        t += &format!("#{}=PRODUCT_DEFINITION_SHAPE('','',#{n});\n#{}={placement};\n", n + 1, n + 2);
        t += &format!(
            "#{}=(REPRESENTATION_RELATIONSHIP('','',#60,#80)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{})SHAPE_REPRESENTATION_RELATIONSHIP());\n",
            n + 3,
            n + 2
        );
        t += &format!("#{}=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{},#{});\n", n + 4, n + 3, n + 1);
    }
    t += TAIL;
    t
}

/// #17689 review: the check at import is of each part as placed, as operations take it. A
/// placement that scales the part maps its geometry without its tolerances, so the part's own
/// check does not speak for it: the block with its edge lifted 0.2 µm passes SMLib's check as
/// the file defines it, and fails it stretched 100 times along z. The import says so for the
/// stretched instance. A rigid placement is one class with the part (checked once); a uniform
/// scale is a class of its own.
#[test]
fn a_placement_that_scales_a_part_is_checked_as_placed() {
    let z_extent = |b: &Body| {
        let m = measure(b).unwrap();
        m.bbox.max.z - m.bbox.min.z
    };
    let label = "solid 'Bloco' as its placement scales, shears or mirrors it: needs repair before it can be modelled: SMLib's check fails it: ";
    let imp = step_import(&with_scaled_instance(&lifted_bezier_block(2e-4), (1.0, 1.0, 100.0))).unwrap();
    assert_eq!(imp.bodies.len(), 2, "{:?}", imp.warnings);
    let (part, stretched) = (&imp.bodies[0].body, &imp.bodies[1].body);
    for b in [part, stretched] {
        assert_eq!((b.face_count(), b.edge_count(), b.vertex_count()), (6, 13, 9), "the block's topology");
    }
    assert!((z_extent(part) - 10.0).abs() < 1e-9 && (z_extent(stretched) - 1000.0).abs() < 1e-6, "the second instance is the stretched one");
    assert_eq!(
        crate::validation::failing_check(part).unwrap(),
        crate::validation::Checked::Passed,
        "the part as the file defines it passes the check"
    );
    let failure = crate::validation::failing_check(stretched).unwrap().into_failure().expect("stretched, it fails the check");
    let checked = |w: &[String]| -> Vec<String> {
        let mut c: Vec<String> = w.iter().filter(|w| w.contains("SMLib's check")).cloned().collect();
        c.sort();
        c
    };
    // (The import's other notes, such as the gaps the stretched edges have, are not the check's.)
    assert_eq!(checked(&imp.warnings), [format!("{label}{failure}")]);
    // The block lifted 2 µm fails as the file defines it: placed again rigidly (a translation),
    // the same check speaks for that instance, once; placed again scaled 10 times, that instance
    // is checked too, and says so.
    let fails = lifted_bezier_block(2e-3);
    let rigid = step_import(&with_scaled_instance(&fails, (1.0, 1.0, 1.0))).unwrap();
    assert_eq!(rigid.bodies.len(), 2, "{:?}", rigid.warnings);
    let own = crate::validation::failing_check(&rigid.bodies[0].body).unwrap().into_failure().expect("the lifted block fails the check");
    assert_eq!(crate::validation::failing_check(&rigid.bodies[1].body).unwrap().failure(), Some(&own), "moved, it fails the same tests");
    assert_eq!(
        checked(&rigid.warnings),
        [format!("solid 'Bloco': needs repair before it can be modelled: SMLib's check fails it: {own}{REBUILD_FACES} (×2)")]
    );
    let scaled = step_import(&with_scaled_instance(&fails, (10.0, 10.0, 10.0))).unwrap();
    assert_eq!(scaled.bodies.len(), 2, "{:?}", scaled.warnings);
    assert!((z_extent(&scaled.bodies[1].body) - 100.0).abs() < 1e-9);
    let large = crate::validation::failing_check(&scaled.bodies[1].body).unwrap().into_failure().expect("scaled, it still fails");
    let mut want = vec![
        format!("solid 'Bloco': needs repair before it can be modelled: SMLib's check fails it: {own}{REBUILD_FACES}"),
        format!("{label}{large}{REBUILD_FACES}"),
    ];
    want.sort();
    assert_eq!(checked(&scaled.warnings), want);
}

/// A check job for `body`, as the reader makes one (part `name`, `times` instances).
fn check_job(body: &Body, name: &str, times: usize) -> checks::Job {
    let n = body.face_count();
    let source = Arc::new(parallel::Part {
        body: body.clone(),
        closed: true,
        file_faces: n,
        face_origin: (0..n as u64).collect(),
        face_numbers: None,
        refused: None,
        split_edges: 0,
    });
    checks::Job {
        item: 101,
        part: name.into(),
        what: format!("solid '{name}'"),
        body: body.clone(),
        times,
        label: format!("solid '{name}'"),
        m: IDENTITY,
        source,
    }
}

/// The check jobs and heal input the reader makes of one part (item 7, `Hair`, its faces file
/// faces 0, 1, …) placed at each of `placements` in turn: one job per class of placement, at its
/// first instance.
fn part_jobs(body: &Body, placements: &[M4]) -> (Vec<checks::Job>, checks::Heals) {
    let n = body.face_count();
    let part = Arc::new(parallel::Part {
        body: body.clone(),
        closed: true,
        file_faces: n,
        face_origin: (0..n as u64).collect(),
        face_numbers: None,
        refused: None,
        split_edges: 0,
    });
    let mut jobs: Vec<checks::Job> = Vec::new();
    let mut of: HashMap<Option<[u64; 16]>, usize> = HashMap::new();
    for m in placements {
        let class = check_class(m);
        if let Some(job) = of.get(&class).and_then(|k| jobs.get_mut(*k)) {
            job.times += 1;
            continue;
        }
        of.insert(class, jobs.len());
        let body = parallel::placed(&part.body, m).expect("placed");
        let what = if class.is_some() { "solid 'Hair' as its placement scales, shears or mirrors it" } else { "solid 'Hair'" };
        jobs.push(checks::Job {
            item: 7,
            part: "Hair".into(),
            what: what.into(),
            body,
            times: 1,
            label: "solid 'Hair'".into(),
            m: *m,
            source: part.clone(),
        });
    }
    let heals = checks::Heals {
        as_read: false,
        instances: placements.iter().map(|m| (7, *m)).collect(),
        paints: checks::Paints::default(),
        uses: [(7, placements.len())].into_iter().collect(),
    };
    (jobs, heals)
}

/// The checks and heal of one part placed at `placements` ([`part_jobs`]) on `workers`
/// threads, waited for: what they found and what they healed.
fn heal_run(body: &Body, placements: &[M4], workers: usize) -> (Vec<ImportIssue>, Option<Arc<ImportHeals>>) {
    let (jobs, heals) = part_jobs(body, placements);
    let checks = ImportChecks::start(jobs, heals, workers, None);
    let issues = checks.wait().expect("not stopped");
    ((*issues).clone(), checks.heals())
}

/// A check outcome's failure standing in for SMLib's check of a part as read (one failed test,
/// named `as read`), for tests that give the import's heal the checks' outcomes.
fn failed_as_read() -> crate::CheckFailure {
    crate::CheckFailure {
        failures: 1,
        tests: vec![crate::validation::FailedTest { name: "as read".into(), number: None, owners: Vec::new(), edges: Vec::new(), times: 1 }],
    }
}

/// The one body of the lifted block (failing SMLib's check when `fails`) and of the block as
/// written (passing it).
fn checked_blocks() -> (Body, Body) {
    let fails = step_import(&lifted_bezier_block(2e-3)).unwrap().bodies.remove(0).body;
    let passes = step_import(&lifted_bezier_block(0.0)).unwrap().bodies.remove(0).body;
    (fails, passes)
}

/// #17689 review: the check at import runs on a copy it owns, so the token over the import's
/// work stops it, and the import says it was stopped (the import then fails as cancelled).
#[test]
fn a_stopped_import_stops_in_the_check() {
    let (fails, _) = checked_blocks();
    let jobs = || vec![check_job(&fails, "Bloco", 1), check_job(&fails, "Bloco", 1)];
    let stop = solidcraft_smlib::stop::Stop::new();
    stop.stop();
    assert!(stop.within(|| jobs().iter().all(|j| matches!(checks::check(j), checks::Outcome::Stopped))), "the check stops with the work");
    assert_eq!(ImportChecks::start(jobs(), checks::Heals::default(), 2, Some(stop)).wait(), None, "checks stopped by the caller's token say so");
    assert!(jobs().iter().all(|j| matches!(checks::check(j), checks::Outcome::NeedsRepair(_))), "unstopped, the lifted block fails the check");
    let found = ImportChecks::start(jobs(), checks::Heals::default(), 2, None).wait().expect("unstopped, they end");
    assert_eq!(found.len(), 2);
}

/// A window asks for no frames while a check runs (#20633): the end of the run wakes it once, and
/// a run that ended already wakes a window that asks later. Asking again while the same run is in
/// flight is not kept twice, so the end still wakes once.
#[test]
fn the_end_of_an_imports_check_wakes_once_and_not_before() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let waker = |woke: &Arc<AtomicUsize>| -> Arc<dyn Fn() + Send + Sync> {
        let w = woke.clone();
        Arc::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        })
    };
    let (checks, end) = ImportChecks::running_for_tests();
    let woke = Arc::new(AtomicUsize::new(0));
    checks.on_end(waker(&woke));
    checks.on_end(waker(&woke));
    assert_eq!(woke.load(Ordering::SeqCst), 0, "nothing is asked of the window while the check runs");
    end(Vec::new());
    assert_eq!(woke.load(Ordering::SeqCst), 1, "the end of the check wakes it, once");
    checks.on_end(waker(&woke));
    assert_eq!(woke.load(Ordering::SeqCst), 2, "a window that asks after the end is woken at once");
}

/// A report with no run (nothing to check, or one read from a saved design) wakes nothing.
#[test]
fn an_import_with_no_check_wakes_nothing() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let woke = Arc::new(AtomicUsize::new(0));
    let w = woke.clone();
    ImportChecks::default().on_end(Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    }));
    assert_eq!(woke.load(Ordering::SeqCst), 0, "no run ends, so nothing is woken");
}

/// #17697 review: a part is checked once however often it is placed rigidly, and the warning
/// counts every placement of it.
#[test]
fn a_part_placed_twice_rigidly_is_checked_once_and_counted_twice() {
    let text = with_scaled_instance(&lifted_bezier_block(2e-3), (1.0, 1.0, 1.0));
    for workers in [1, 4] {
        let mut reading = StepReading::with_workers(&text, workers).unwrap();
        while reading.rd.convert_next(reading.single) {}
        assert_eq!(reading.rd.check_jobs.len(), 1, "one check for the part's two rigid placements");
        assert_eq!(reading.rd.check_jobs[0].times, 2);
        let imp = reading.finish().unwrap();
        assert_eq!(imp.bodies.len(), 2, "{:?}", imp.warnings);
        let repair: Vec<_> = imp.report.issues.iter().filter(|i| i.kind == IssueKind::NeedsRepair).collect();
        assert_eq!(repair.len(), 1, "{:?}", imp.warnings);
        assert_eq!(repair[0].times, 2, "both placements are flagged");
        assert!(repair[0].detail.ends_with(" (×2)"), "{}", repair[0].detail);
        assert!(imp.warnings.contains(&repair[0].detail));
    }
}

/// #17697 review: the import returns before SMLib's check of its parts ends; what the check
/// finds is in the report once every check has ended, the same as a waiting import says.
#[test]
fn the_check_runs_after_a_shared_import_returns_and_reports_when_done() {
    let text = lifted_bezier_block(2.2e-3);
    let imp = step_import_shared(&text).unwrap();
    assert!(!imp.report.checks.is_empty(), "the part is still to check");
    assert!(imp.warnings.iter().all(|w| !w.contains("SMLib's check")), "the import's own warnings come first, alone");
    let settled = imp.report.settled().expect("the checks end");
    let waited = step_import(&text).unwrap();
    assert_eq!(settled.issues, waited.report.issues, "the same issues as an import that waits");
    assert!(!imp.report.checking());
    assert_eq!(imp.report.current().issues, settled.issues, "settled, the report shows what the checks found");
    assert_eq!(imp.report.checks.issues().map(|i| i.len()), Some(1));
    assert!(!imp.report.checks.stopped());
}

/// #17697 review: what the checks find is in the order the parts were read, however the threads
/// finish.
#[test]
fn the_checks_report_in_read_order_whatever_the_threads() {
    let (fails, passes) = checked_blocks();
    let jobs = || -> Vec<checks::Job> {
        (0..12).map(|k| if k % 3 == 1 { check_job(&passes, &format!("p{k}"), 1) } else { check_job(&fails, &format!("p{k}"), 1 + k % 2) }).collect()
    };
    let want: Vec<String> = (0..12).filter(|k| k % 3 != 1).map(|k| format!("p{k}")).collect();
    for workers in [1, 2, 4, 8] {
        for _ in 0..3 {
            let found = ImportChecks::start(jobs(), checks::Heals::default(), workers, None).wait().unwrap();
            assert_eq!(found.iter().map(|i| i.part.clone()).collect::<Vec<_>>(), want, "{workers} workers");
        }
    }
}

/// A prism 4 mm high (in mm) whose section is bounded by the cubic Bézier through the control
/// points (0, 0), (6, 1), (6, 9), (0, 10) and by the line x = 0 back to its start: two planes at
/// z = 0 and z = 4, a flat wall on x = 0 and a curved wall, a B-spline of degree (3, 1). The
/// rims of the curved wall are that Bézier on the knots `knots`; each starts at the vertex at the
/// curve's parameter `knots[0] + lead`, not at its first knot.
fn bezier_prism(knots: [f64; 2], lead: f64) -> String {
    const H: f64 = 4.0;
    const P: [[f64; 2]; 4] = [[0.0, 0.0], [6.0, 1.0], [6.0, 9.0], [0.0, 10.0]];
    let [k0, k1] = knots;
    let bezier = |s: f64| {
        let t = (s - k0) / (k1 - k0);
        let b = [(1.0 - t).det_powi(3), 3.0 * t * (1.0 - t).det_powi(2), 3.0 * t * t * (1.0 - t), t.det_powi(3)];
        [0, 1].map(|c| (0..4).map(|i| b[i] * P[i][c]).sum::<f64>())
    };
    let f = |x: f64| format!("{x:.17E}");
    let xyz = |p: [f64; 3]| format!("({},{},{})", f(p[0]), f(p[1]), f(p[2]));
    let mut s = String::from(HEAD);
    let start = bezier(k0 + lead);
    // V0, V3 at z = 0, then V0, V3 at z = H.
    let vertices = [[start[0], start[1], 0.0], [0.0, 10.0, 0.0], [start[0], start[1], H], [0.0, 10.0, H]];
    for (i, p) in vertices.iter().enumerate() {
        s += &format!("#{}=CARTESIAN_POINT('',{});\n#{}=VERTEX_POINT('',#{});\n", 100 + i, xyz(*p), 110 + i, 100 + i);
    }
    // The rims (#300 at z = 0, #301 at z = H) and the curved wall (#330).
    let mut rows = Vec::new();
    for (k, z) in [0.0, H].into_iter().enumerate() {
        let cps: Vec<String> = (0..4)
            .map(|j| {
                s += &format!("#{}=CARTESIAN_POINT('',{});\n", 200 + 10 * k + j, xyz([P[j][0], P[j][1], z]));
                format!("#{}", 200 + 10 * k + j)
            })
            .collect();
        s += &format!(
            "#{}=B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),({},{}),.PIECEWISE_BEZIER_KNOTS.);\n",
            300 + k,
            cps.join(","),
            f(k0),
            f(k1)
        );
        rows.push(cps);
    }
    let rows: Vec<String> = (0..4).map(|j| format!("({},{})", rows[0][j], rows[1][j])).collect();
    s += &format!(
        "#330=B_SPLINE_SURFACE_WITH_KNOTS('',3,1,({}),.UNSPECIFIED.,.F.,.F.,.F.,(4,4),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);\n",
        rows.join(",")
    );
    // The straight edges' lines: V3 → V0 and V3' → V0' (on x = 0), then V0 → V0' and V3 → V3'.
    for (k, (a, b)) in [(1, 0), (3, 2), (0, 2), (1, 3)].into_iter().enumerate() {
        let (p, q) = (vertices[a], vertices[b]);
        let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
        let len = d.iter().map(|c| c * c).sum::<f64>().sqrt();
        let base = 340 + 10 * k;
        s += &format!(
            "#{base}=CARTESIAN_POINT('',{});\n#{}=DIRECTION('',{});\n#{}=VECTOR('',#{},{});\n#{}=LINE('',#{base},#{});\n",
            xyz(p),
            base + 1,
            xyz(d.map(|c| c / len)),
            base + 2,
            base + 1,
            f(len),
            base + 3,
            base + 2
        );
    }
    // The edges, #500 on: the rims, then the straight edges.
    let edges = [(0, 1, 300), (2, 3, 301), (1, 0, 343), (3, 2, 353), (0, 2, 363), (1, 3, 373)];
    for (e, (a, b, geometry)) in edges.into_iter().enumerate() {
        s += &format!("#{}=EDGE_CURVE('',#{},#{},#{geometry},.T.);\n", 500 + e, 110 + a, 110 + b);
    }
    // Each face's loop counter-clockwise seen from outside: the top, the bottom (its rim used
    // against the rim's direction), the curved wall, the flat wall.
    let planes = [([0.0, 0.0, H], [0.0, 0.0, 1.0]), ([0.0; 3], [0.0, 0.0, -1.0]), ([0.0; 3], [-1.0, 0.0, 0.0])];
    let faces: [(&[(usize, bool)], Option<usize>); 4] = [
        (&[(1, true), (3, true)], Some(0)),
        (&[(2, false), (0, false)], Some(1)),
        (&[(0, true), (5, true), (1, false), (4, false)], None),
        (&[(2, true), (4, true), (3, false), (5, false)], Some(2)),
    ];
    let mut face_ids = Vec::new();
    for (fi, (uses, plane)) in faces.iter().enumerate() {
        let base = 600 + 20 * fi;
        let oes: Vec<String> = uses
            .iter()
            .enumerate()
            .map(|(j, (e, forward))| {
                s += &format!("#{}=ORIENTED_EDGE('',*,*,#{},{});\n", base + j, 500 + e, if *forward { ".T." } else { ".F." });
                format!("#{}", base + j)
            })
            .collect();
        s += &format!("#{}=EDGE_LOOP('',({}));\n#{}=FACE_OUTER_BOUND('',#{},.T.);\n", base + 5, oes.join(","), base + 6, base + 5);
        let surface = match plane.and_then(|p| planes.get(p)) {
            Some((o, n)) => {
                s += &format!("#{}=CARTESIAN_POINT('',{});\n#{}=DIRECTION('',{});\n", base + 7, xyz(*o), base + 8, xyz(*n));
                s += &format!("#{}=AXIS2_PLACEMENT_3D('',#{},#{},$);\n#{}=PLANE('',#{});\n", base + 9, base + 7, base + 8, base + 10, base + 9);
                base + 10
            }
            None => 330,
        };
        s += &format!("#{}=ADVANCED_FACE('',(#{}),#{surface},.T.);\n", base + 11, base + 6);
        face_ids.push(format!("#{}", base + 11));
    }
    s += &format!("#80=CLOSED_SHELL('',({}));\n#81=MANIFOLD_SOLID_BREP('Prism',#80);\n", face_ids.join(","));
    s += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#81),#20);\n";
    s += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    s += TAIL;
    s
}

/// A spline edge whose knots run from 5e-12 to 2.5e-4 (a file may write knots in metres) and whose
/// start vertex lies 4e-12 past the first knot, 0.29 nm along the curve, between a plane that
/// uses it against its direction and a B-spline face. SMLib starts the plane's trim on the curve's
/// first knot; the trim, reversed onto the edge as t ↦ a + b − t, came back with its start
/// (a + b) − b rounded 2e-20 below that knot, off the curve, so it was not found at a point of the
/// edge and the solid came in as no body. It imports as the closed prism it is: section 171/5 mm²
/// (∫ x dy along the Bézier), 4 mm high.
#[test]
fn a_spline_edge_starting_just_past_its_first_knot_near_zero_keeps_the_solid() {
    let (k0, k1) = (5e-12, 2.5e-4);
    assert!((k0 + k1) - k1 < k0, "the rounding this case is about");
    let imp = step_import(&bezier_prism([k0, k1], 4e-12)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let b = &imp.bodies[0];
    assert!(b.closed && b.refused.is_none(), "{:?}", imp.warnings);
    crate::validation::check_kept(&b.body).unwrap_or_else(|e| panic!("{e}"));
    let m = measure(&b.body).unwrap();
    assert!(rel(m.volume, 4.0 * 171.0 / 5.0) < 1e-9, "volume {}", m.volume);
    assert_eq!(m.faces, 4);
}

/// A square prism (10 mm a side, 10 mm high) with one corner a strip: one rational Bezier patch
/// of degree (3, 2), written as a complex entity, bounded by a line, a long spline and two short
/// splines. The patch is stored from z = 0.75 only, while the face and its edges run from z = 0,
/// on the patch's polynomial continuation. With unit weights its section is the parabola from
/// (10, 8) to (8, 10) about (10, 10), which cuts c²/6 off the corner (c = 2: the control
/// triangle's c²/2 less the parabola's two thirds of it), so V = 10 (100 − 2/3).
fn short_patch_prism() -> String {
    let mut t = String::from(HEAD);
    let section = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (8.0, 10.0), (0.0, 10.0)];
    // Points and vertices: #100.. and #110.. at z = 0, five more of each at z = 10.
    for (level, z) in [0.0, 10.0].into_iter().enumerate() {
        for (i, (x, y)) in section.iter().enumerate() {
            let id = level * 5 + i;
            t += &format!("#{}=CARTESIAN_POINT('',({x:?},{y:?},{z:?}));\n#{}=VERTEX_POINT('',#{});\n", 100 + id, 110 + id, 100 + id);
        }
    }
    let line = |t: &mut String, edge: usize, a: usize, b: usize, d: (f64, f64, f64)| {
        let n = 1000 + 10 * edge;
        *t += &format!("#{}=DIRECTION('',({:?},{:?},{:?}));\n#{}=VECTOR('',#{},1.);\n", n, d.0, d.1, d.2, n + 1, n);
        *t += &format!("#{}=LINE('',#{},#{});\n#{edge}=EDGE_CURVE('',#{},#{},#{},.T.);\n", n + 2, 100 + a, n + 1, 110 + a, 110 + b, n + 2);
    };
    let spline = |t: &mut String, edge: usize, a: usize, b: usize, inner: [(f64, f64, f64); 2]| {
        let n = 1000 + 10 * edge;
        for (k, (x, y, z)) in inner.into_iter().enumerate() {
            *t += &format!("#{}=CARTESIAN_POINT('',({x:?},{y:?},{z:?}));\n", n + k);
        }
        *t += &format!(
            "#{}=B_SPLINE_CURVE_WITH_KNOTS('',3,(#{},#{},#{},#{}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);\n#{edge}=EDGE_CURVE('',#{},#{},#{},.T.);\n",
            n + 2,
            100 + a,
            n,
            n + 1,
            100 + b,
            110 + a,
            110 + b,
            n + 2
        );
    };
    // Edges #1 to #5 round the bottom, #6 to #10 round the top, #11 to #15 up the sides.
    for (level, z) in [0.0, 10.0].into_iter().enumerate() {
        let (e, p) = (level * 5 + 1, level * 5);
        line(&mut t, e, p, p + 1, (1.0, 0.0, 0.0));
        line(&mut t, e + 1, p + 1, p + 2, (0.0, 1.0, 0.0));
        // The strip's end: the parabola raised to a cubic.
        spline(&mut t, e + 2, p + 2, p + 3, [(10.0, 8.0 + 4.0 / 3.0, z), (8.0 + 4.0 / 3.0, 10.0, z)]);
        line(&mut t, e + 3, p + 3, p + 4, (-1.0, 0.0, 0.0));
        line(&mut t, e + 4, p + 4, p, (0.0, -1.0, 0.0));
    }
    for (e, p) in [(11, 0), (12, 1), (13, 2), (15, 4)] {
        line(&mut t, e, p, p + 5, (0.0, 0.0, 1.0));
    }
    spline(&mut t, 14, 3, 8, [(8.0, 10.0, 10.0 / 3.0), (8.0, 10.0, 20.0 / 3.0)]);
    // The strip's net: u up the prism from z = 0.75, v across the corner.
    let mut rows = Vec::new();
    for i in 0..4 {
        let z = 0.75 + 9.25 * f64::from(i) / 3.0;
        let mut row = Vec::new();
        for (j, (x, y)) in [(10.0, 8.0), (10.0, 10.0), (8.0, 10.0)].into_iter().enumerate() {
            let id = 500 + 3 * i as usize + j;
            t += &format!("#{id}=CARTESIAN_POINT('',({x:?},{y:?},{z:?}));\n");
            row.push(format!("#{id}"));
        }
        rows.push(format!("({})", row.join(",")));
    }
    t += &format!(
        "#600=(BOUNDED_SURFACE()B_SPLINE_SURFACE(3,2,({}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS((4,4),(3,3),(0.,1.),(0.,1.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(((1.,1.,1.),(1.,1.,1.),(1.,1.,1.),(1.,1.,1.)))REPRESENTATION_ITEM('')SURFACE());\n",
        rows.join(",")
    );
    // Planes #601 to #606: a point, the outward normal and a direction in the plane.
    let planes: [(usize, (f64, f64, f64), (f64, f64, f64)); 6] = [
        (0, (0.0, 0.0, -1.0), (1.0, 0.0, 0.0)),
        (5, (0.0, 0.0, 1.0), (1.0, 0.0, 0.0)),
        (0, (0.0, -1.0, 0.0), (1.0, 0.0, 0.0)),
        (1, (1.0, 0.0, 0.0), (0.0, 1.0, 0.0)),
        (3, (0.0, 1.0, 0.0), (1.0, 0.0, 0.0)),
        (0, (-1.0, 0.0, 0.0), (0.0, 1.0, 0.0)),
    ];
    for (k, (p, n, x)) in planes.iter().enumerate() {
        let id = 700 + 10 * k;
        t += &format!(
            "#{}=DIRECTION('',({:?},{:?},{:?}));\n#{}=DIRECTION('',({:?},{:?},{:?}));\n#{}=AXIS2_PLACEMENT_3D('',#{},#{id},#{});\n#{}=PLANE('',#{});\n",
            id,
            n.0,
            n.1,
            n.2,
            id + 1,
            x.0,
            x.1,
            x.2,
            id + 2,
            100 + p,
            id + 1,
            601 + k,
            id + 2
        );
    }
    // Faces: the surface, its same sense, and its loop (edge, forward). The strip's normal
    // (u cross v) points into the prism.
    let faces: [(usize, &str, &[(usize, bool)]); 7] = [
        (601, "T", &[(5, false), (4, false), (3, false), (2, false), (1, false)]),
        (602, "T", &[(6, true), (7, true), (8, true), (9, true), (10, true)]),
        (603, "T", &[(1, true), (12, true), (6, false), (11, false)]),
        (604, "T", &[(2, true), (13, true), (7, false), (12, false)]),
        (600, "F", &[(3, true), (14, true), (8, false), (13, false)]),
        (605, "T", &[(4, true), (15, true), (9, false), (14, false)]),
        (606, "T", &[(5, true), (11, true), (10, false), (15, false)]),
    ];
    let mut next = 2000;
    let mut shell = Vec::new();
    for (surface, sense, uses) in faces {
        let mut oriented = Vec::new();
        for (edge, forward) in uses {
            let sense = if *forward { "T" } else { "F" };
            t += &format!("#{next}=ORIENTED_EDGE('',*,*,#{edge},.{sense}.);\n");
            oriented.push(format!("#{next}"));
            next += 1;
        }
        t += &format!("#{next}=EDGE_LOOP('',({}));\n#{}=FACE_OUTER_BOUND('',#{next},.T.);\n", oriented.join(","), next + 1);
        t += &format!("#{}=ADVANCED_FACE('',(#{}),#{surface},.{sense}.);\n", next + 2, next + 1);
        shell.push(format!("#{}", next + 2));
        next += 3;
    }
    t += &format!("#800=CLOSED_SHELL('',({}));\n#801=MANIFOLD_SOLID_BREP('Strip',#800);\n#802=SHAPE_REPRESENTATION('',(#801),$);\n", shell.join(","));
    t + TAIL
}

#[test]
fn a_face_that_runs_past_its_spline_patch_imports_on_the_patch_continued() {
    let imp = step_import(&short_patch_prism()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let b = &imp.bodies[0];
    assert!(b.closed && b.refused.is_none(), "{:?}", imp.warnings);
    crate::validation::check_kept(&b.body).unwrap_or_else(|e| panic!("{e}"));
    let m = measure(&b.body).unwrap();
    assert!(rel(m.volume, 10.0 * (100.0 - 2.0 / 3.0)) < 1e-6, "volume {}", m.volume);
    assert_eq!(m.faces, 7);
}

fn context(id: u64, unit: &str) -> String {
    format!(
        "#{id}=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{},#{}))REPRESENTATION_CONTEXT('',''));\n#{}=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#{},'','');\n#{}={unit};\n#{}=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n",
        id + 1,
        id + 2,
        id + 3,
        id + 1,
        id + 2,
        id + 2,
        id + 3
    )
}

fn product(pd: u64, name: &str) -> String {
    format!(
        "#{}=PRODUCT('{name}','{name}','',(#{}));\n#{}=PRODUCT_CONTEXT('',#9,'mechanical');\n#{}=PRODUCT_DEFINITION_FORMATION('','',#{});\n#{pd}=PRODUCT_DEFINITION('design','',#{},#8);\n#{}=PRODUCT_DEFINITION_SHAPE('','',#{pd});\n",
        pd + 1,
        pd + 2,
        pd + 2,
        pd + 3,
        pd + 1,
        pd + 3,
        pd + 4
    )
}

fn solid_beside_sheet_step() -> String {
    let mut t = String::from(HEAD);
    t += &cube_entities();
    // A unit square sheet at z = 5.
    let corners = [(0, 0), (1, 0), (1, 1), (0, 1)];
    for (i, (x, y)) in corners.iter().enumerate() {
        t += &format!("#{}=CARTESIAN_POINT('',({x}.,{y}.,5.));\n#{}=VERTEX_POINT('',#{});\n", 800 + i, 810 + i, 800 + i);
    }
    let mut oes = Vec::new();
    for i in 0..4 {
        let (a, b) = (corners[i], corners[(i + 1) % 4]);
        t += &format!("#{}=DIRECTION('',({}.,{}.,0.));\n#{}=VECTOR('',#{},1.);\n", 820 + 2 * i, b.0 - a.0, b.1 - a.1, 821 + 2 * i, 820 + 2 * i);
        t += &format!("#{}=LINE('',#{},#{});\n", 830 + i, 800 + i, 821 + 2 * i);
        t += &format!("#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n", 840 + i, 810 + i, 810 + (i + 1) % 4, 830 + i);
        t += &format!("#{}=ORIENTED_EDGE('',*,*,#{},.T.);\n", 850 + i, 840 + i);
        oes.push(format!("#{}", 850 + i));
    }
    t += &format!("#860=EDGE_LOOP('',({}));\n#861=FACE_OUTER_BOUND('',#860,.T.);\n", oes.join(","));
    t += "#862=CARTESIAN_POINT('',(0.,0.,5.));\n#863=DIRECTION('',(0.,0.,1.));\n#864=AXIS2_PLACEMENT_3D('',#862,#863,$);\n#865=PLANE('',#864);\n";
    t += "#866=ADVANCED_FACE('',(#861),#865,.T.);\n#130=OPEN_SHELL('',(#866));\n#110=SHELL_BASED_SURFACE_MODEL('Thigh',(#100,#130));\n";
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += "#60=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#110),#20);\n";
    t += "#70=STYLED_ITEM('',(#71),#110);\n#71=PRESENTATION_STYLE_ASSIGNMENT((#72));\n#72=SURFACE_STYLE_USAGE(.BOTH.,#73);\n#73=SURFACE_SIDE_STYLE('',(#74));\n#74=SURFACE_STYLE_FILL_AREA(#75);\n#75=FILL_AREA_STYLE('',(#76));\n#76=FILL_AREA_STYLE_COLOUR('',#77);\n#77=COLOUR_RGB('',1.,0.5,0.);\n";
    t += TAIL;
    t
}

/// A surface model of a closed shell and an open one beside it (Poppy Humanoid's thighs: the
/// part, and a sheet of two faces on it) comes in as two bodies: the closed shell a solid of its
/// own, the open one a surface body, each in the model's colour. It once came in as one body,
/// open for its sheet's edges.
#[test]
fn a_surface_models_closed_shell_beside_a_sheet_is_a_solid_of_its_own() {
    let imp = step_import(&solid_beside_sheet_step()).unwrap();
    assert_eq!(imp.bodies.len(), 2, "{:?}", imp.warnings);
    let (solid, sheet) = (&imp.bodies[0], &imp.bodies[1]);
    assert!(solid.closed && solid.refused.is_none() && !solid.body.is_surface(), "{:?}", imp.warnings);
    assert_eq!((solid.source_item, solid.file_faces), (100, 6));
    assert!(rel(measure(&solid.body).unwrap().volume, 1.0) < 1e-9);
    assert!(!sheet.closed && sheet.body.is_surface() && sheet.body.face_count() == 1);
    assert_eq!((sheet.source_item, sheet.name.as_str()), (110, "Thigh"));
    assert!(imp.bodies.iter().all(|b| b.color == Some([1.0, 0.5, 0.0])));
}

#[test]
fn uncertainty_shared_by_a_solid_and_a_sheet_stays_on_the_file() {
    let text = solid_beside_sheet_step()
        .replace("AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }", &crate::Ap242Edition::Fourth.schema())
        .replace("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#21))", "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#21,#24))")
        .replace("DATA;", "DATA;\n#24=UNCERTAINTY_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.1),#23,'','');");
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.iter().map(|b| b.source_item).collect::<Vec<_>>(), [100, 110]);
    let finding = imp.report.issues.iter().find(|i| i.detail.contains("WR1 failed: context #20 gives measures #21 and #24")).unwrap();
    assert_eq!(finding.kind, IssueKind::File);
    assert_eq!(finding.item, None);
    assert!(finding.part.is_empty() && finding.paths.is_empty());
}

/// A part the file declares a surface (a surface model of open shells, as PCB exports write
/// silkscreen and soldermask: one open shell of one planar face) is open by definition: it comes
/// in as a surface body with no open-body note. The note is for a shell the file calls closed
/// whose faces do not close: the same face in a CLOSED_SHELL still gets it.
#[test]
fn a_declared_surface_model_is_no_open_body_defect() {
    // One 10 x 10 mm square face at z = 0 (#45), the shell `#46` lists it.
    let sheet = |shell: &str, rest: &str| {
        let mut t = String::from(HEAD);
        let corners = [(0, 0), (10, 0), (10, 10), (0, 10)];
        for (i, (x, y)) in corners.iter().enumerate() {
            t += &format!("#{}=CARTESIAN_POINT('',({x}.,{y}.,0.));\n#{}=VERTEX_POINT('',#{});\n", 1 + i, 5 + i, 1 + i);
        }
        let mut oes = Vec::new();
        for i in 0..4 {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            t += &format!(
                "#{}=DIRECTION('',({}.,{}.,0.));\n#{}=VECTOR('',#{},1.);\n",
                10 + 2 * i,
                (b.0 - a.0) / 10,
                (b.1 - a.1) / 10,
                11 + 2 * i,
                10 + 2 * i
            );
            t += &format!("#{}=LINE('',#{},#{});\n", 20 + i, 1 + i, 11 + 2 * i);
            t += &format!("#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n", 25 + i, 5 + i, 5 + (i + 1) % 4, 20 + i);
            t += &format!("#{}=ORIENTED_EDGE('',*,*,#{},.T.);\n", 30 + i, 25 + i);
            oes.push(format!("#{}", 30 + i));
        }
        t += &format!("#35=EDGE_LOOP('',({}));\n#36=FACE_OUTER_BOUND('',#35,.T.);\n", oes.join(","));
        t += "#40=DIRECTION('',(0.,0.,1.));\n#41=AXIS2_PLACEMENT_3D('',#1,#40,$);\n#42=PLANE('',#41);\n";
        t += &format!("#45=ADVANCED_FACE('',(#36),#42,.T.);\n#46={shell}('',(#45));\n{rest}");
        t += &context(60, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        t += TAIL;
        t
    };
    let model = "#47=SHELL_BASED_SURFACE_MODEL('Silk',(#46));\n#50=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#47),#60);\n";
    // (shell, what lists it, whether the file declares it a surface)
    let cases = [
        ("OPEN_SHELL", model, true),
        // A shell no representation lists: a surface on its own.
        ("OPEN_SHELL", "", true),
        // The file calls the one-face shell closed: a shell that fails to close.
        ("CLOSED_SHELL", model, false),
    ];
    for (shell, rest, surface) in cases {
        let imp = step_import(&sheet(shell, rest)).unwrap_or_else(|e| panic!("{shell}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{shell}: {:?}", imp.warnings);
        let b = &imp.bodies[0];
        assert!(!b.closed && b.refused.is_none() && b.body.is_surface() && b.body.face_count() == 1, "{shell}: {:?}", imp.warnings);
        assert!(rel(measure(&b.body).unwrap().area, 100.0) < 1e-9, "{shell}");
        let open: Vec<_> = imp.report.issues.iter().filter(|i| i.kind == IssueKind::OpenBody).collect();
        assert_eq!(open.len(), usize::from(!surface), "{shell} listed by {rest:?}: {:?}", imp.warnings);
        if surface {
            assert!(imp.warnings.is_empty(), "{shell} listed by {rest:?}: {:?}", imp.warnings);
        }
    }
}

/// A surface model whose shells are all OPEN_SHELLs, one of them closed all the same (a unit
/// cube) beside a sheet of two faces, the first used against its plane (as SolidWorks 2011 wrote
/// a vendor part): SMLib's export walks that face as its plane faces and numbers the edges and
/// vertices otherwise than the reader, its faces still in the reader's order. The model comes in
/// as one body of all its faces, each the file's face it was; it once came in as nothing ("SMLib
/// renumbered the solid's faces"), and the file with it.
#[test]
fn a_surface_model_of_open_shells_one_closed_beside_a_turned_sheet_imports() {
    let mut t = String::from(HEAD);
    t += &cube_entities().replace("#100=CLOSED_SHELL", "#100=OPEN_SHELL");
    // Two unit squares at z = 5 sharing the edge x = 1, both facing +z: the first on a plane
    // facing -z used against it, the second on a plane facing +z.
    let corners = [(0, 0), (1, 0), (2, 0), (2, 1), (1, 1), (0, 1)];
    for (i, (x, y)) in corners.iter().enumerate() {
        t += &format!("#{}=CARTESIAN_POINT('',({x}.,{y}.,5.));\n#{}=VERTEX_POINT('',#{});\n", 800 + i, 810 + i, 800 + i);
    }
    let edges = [(0, 1), (1, 4), (4, 5), (5, 0), (1, 2), (2, 3), (3, 4)];
    for (k, (a, b)) in edges.iter().enumerate() {
        let (p, q) = (corners[*a], corners[*b]);
        t += &format!("#{}=DIRECTION('',({}.,{}.,0.));\n#{}=VECTOR('',#{},1.);\n", 900 + 2 * k, q.0 - p.0, q.1 - p.1, 901 + 2 * k, 900 + 2 * k);
        t += &format!(
            "#{}=LINE('',#{},#{});\n#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n",
            820 + k,
            800 + a,
            901 + 2 * k,
            830 + k,
            810 + a,
            810 + b,
            820 + k
        );
    }
    let faces: [(&[(usize, bool)], i32, &str); 2] =
        [(&[(0, true), (1, true), (2, true), (3, true)], -1, ".F."), (&[(4, true), (5, true), (6, true), (1, false)], 1, ".T.")];
    for (f, (lp, nz, sense)) in faces.iter().enumerate() {
        let base = 940 + 20 * f;
        let oes: Vec<String> = lp
            .iter()
            .enumerate()
            .map(|(j, (e, fwd))| {
                t += &format!("#{}=ORIENTED_EDGE('',*,*,#{},{});\n", base + j, 830 + e, if *fwd { ".T." } else { ".F." });
                format!("#{}", base + j)
            })
            .collect();
        t += &format!("#{}=EDGE_LOOP('',({}));\n#{}=FACE_OUTER_BOUND('',#{},.T.);\n", base + 5, oes.join(","), base + 6, base + 5);
        t += &format!("#{}=CARTESIAN_POINT('',(0.,0.,5.));\n#{}=DIRECTION('',(0.,0.,{nz}.));\n", base + 7, base + 8);
        t += &format!("#{}=AXIS2_PLACEMENT_3D('',#{},#{},$);\n#{}=PLANE('',#{});\n", base + 9, base + 7, base + 8, base + 10, base + 9);
        t += &format!("#{}=ADVANCED_FACE('',(#{}),#{},{sense});\n", base + 11, base + 6, base + 10);
    }
    t += "#130=OPEN_SHELL('',(#951,#971));\n#110=SHELL_BASED_SURFACE_MODEL('Bracket',(#130,#100));\n";
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += "#60=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#110),#20);\n";
    t += TAIL;
    let imp = step_import(&t).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let b = &imp.bodies[0];
    assert_eq!((b.source_item, b.file_faces, b.body.face_count()), (110, 8, 8), "{:?}", imp.warnings);
    assert!(b.refused.is_none(), "{:?}", b.refused);
    // Each face is the file's face it was: the sheet's first, then the cube's.
    assert_eq!(b.face_origin, [951, 971, 411, 431, 451, 471, 491, 511]);
    let m = measure(&b.body).unwrap();
    assert!(rel(m.area, 8.0) < 1e-9, "area {}", m.area);
}

#[test]
fn hand_written_part_in_inches_with_colour() {
    let mut t = String::from(HEAD);
    t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
    t += &cube_entities();
    t += &context(
        20,
        "(CONVERSION_BASED_UNIT('INCH',#30)LENGTH_UNIT()NAMED_UNIT(*));\n#30=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#31);\n#31=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))",
    );
    t += &product(50, "Widget");
    t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#62);\n#62=SHAPE_REPRESENTATION('',(),#20);\n#63=SHAPE_REPRESENTATION_RELATIONSHIP('','',#62,#60);\n";
    t += "#70=STYLED_ITEM('',(#71),#101);\n#71=PRESENTATION_STYLE_ASSIGNMENT((#72));\n#72=SURFACE_STYLE_USAGE(.BOTH.,#73);\n#73=SURFACE_SIDE_STYLE('',(#74));\n#74=SURFACE_STYLE_FILL_AREA(#75);\n#75=FILL_AREA_STYLE('',(#76));\n#76=FILL_AREA_STYLE_COLOUR('',#77);\n#77=COLOUR_RGB('',1.,0.5,0.);\n";
    t += TAIL;
    let imp = step_import(&t).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    let b = &imp.bodies[0];
    assert_eq!(b.name, "Cube");
    assert_eq!(b.path, vec!["Widget".to_string()]);
    assert_eq!(b.instance, None, "a root part is no occurrence");
    assert_eq!(b.color, Some([1.0, 0.5, 0.0]));
    let m = measure(&b.body).unwrap();
    assert!(rel(m.volume, 25.4f64.det_powi(3)) < 1e-9, "{}", m.volume);
    assert_eq!(m.faces, 6);
    assert_eq!(imp.tree.len(), 1);
    assert_eq!(imp.tree[0].name, "Widget");
}

/// #33773: a cube of 1 file unit whose unit is the inch, its conversion factor written as a
/// complex instance in the alphabetical record order ISO 10303-21 gives, an empty
/// `LENGTH_MEASURE_WITH_UNIT()` before the `MEASURE_WITH_UNIT` that holds 25.4 mm. It comes in as
/// the same cube as with the factor written as a simple instance: 25.4 mm on a side, 25.4³ =
/// 16387.064 mm³. It once came in as a 1 mm cube, the inch read as 1 mm, with no warning.
#[test]
fn an_inch_written_as_a_complex_instance_reads_as_an_inch() {
    let old = StepReadMode { complex_unit_factors: false, ..Default::default() };
    let cube = |factor: &str, mode: StepReadMode| {
        let mut t = String::from(HEAD);
        t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
        t += &cube_entities();
        t += &context(
            20,
            &format!(
                "(CONVERSION_BASED_UNIT('INCH',#30)LENGTH_UNIT()NAMED_UNIT(*));\n#30={factor};\n#31=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))"
            ),
        );
        t += &product(50, "Widget");
        t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#62);\n#62=SHAPE_REPRESENTATION('',(),#20);\n#63=SHAPE_REPRESENTATION_RELATIONSHIP('','',#62,#60);\n";
        t += TAIL;
        let imp = step_import_selection_shared_mode(&t, None, mode).unwrap();
        assert!(imp.warnings.is_empty(), "{factor}: {:?}", imp.warnings);
        assert_eq!(imp.bodies.len(), 1, "{factor}");
        measure(&imp.bodies[0].body).unwrap()
    };
    let inch = 25.4f64;
    for factor in [
        "LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#31)",
        "(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#31))",
        "(LMWU()MSWTUN(LENGTH_MEASURE(25.4),#31))",
        "(length_measure_with_unit()measure_with_unit(length_measure(25.4),#31))",
    ] {
        let m = cube(factor, StepReadMode::default());
        assert_eq!(m.faces, 6, "{factor}");
        assert!(rel(m.volume, inch.det_powi(3)) < 1e-9, "{factor}: volume {}", m.volume);
        assert!(rel(m.area, 6.0 * inch * inch) < 1e-9, "{factor}: area {}", m.area);
        assert!(m.bbox.max.dist(Vec3::new(inch, inch, inch)) < 1e-9, "{factor}: {:?}", m.bbox);
        // An import of a design saved before #33773 keeps the size it had, in the same session: the
        // inch it could not read was 1 mm.
        let side = if factor.starts_with('(') { 1.0 } else { inch };
        let kept = cube(factor, old);
        assert!(rel(kept.volume, side.det_powi(3)) < 1e-9, "{factor}: kept volume {}", kept.volume);
    }
}

/// A part whose length unit the file leaves out, or writes so it cannot be sized, is read as it
/// always was (a millimetre, or the metre of an unknown prefix); the import's warnings now say so,
/// with the size it read. A unit that can be read says nothing.
#[test]
fn a_length_unit_the_file_cannot_state_is_named_in_the_warnings() {
    let part = |unit: &str| {
        let mut t = String::from(HEAD);
        t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
        t += &cube_entities();
        t += &context(20, unit);
        t += &product(50, "Widget");
        t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#62);\n#62=SHAPE_REPRESENTATION('',(),#20);\n#63=SHAPE_REPRESENTATION_RELATIONSHIP('','',#62,#60);\n";
        t += TAIL;
        step_import(&t).unwrap().warnings
    };
    assert!(part("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))").is_empty());
    let prefix = part("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.WIBBLE.,.METRE.))");
    assert_eq!(prefix.len(), 1, "{prefix:?}");
    assert!(
        prefix[0].contains("representation context #20") && prefix[0].contains(".WIBBLE.") && prefix[0].contains("1000 mm per unit"),
        "{prefix:?}"
    );
    let radian = part("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.RADIAN.))");
    assert!(radian.iter().any(|w| w.contains("length unit #22") && w.contains("1 mm per unit")), "{radian:?}");
    let none = part("(NAMED_UNIT(*)SOLID_ANGLE_UNIT()SI_UNIT($,.STERADIAN.))");
    assert!(none.iter().any(|w| w.contains("names no length unit") && w.contains("1 mm per unit")), "{none:?}");
}

/// A solid of one side face about z from radius 1 at z = 0 to radius `top` at z = 1, on the
/// surface `side`, and two flat ends (`#961`). Both rim circles are trimmed by parameters.
fn trimmed_rim_solid(top: f64, side: &str) -> String {
    let turn = std::f64::consts::TAU;
    let lean = top - 1.0;
    let trims = format!("(PARAMETER_VALUE(0.)),(PARAMETER_VALUE({turn:?})),.T.,.PARAMETER.");
    format!(
        "#900=CARTESIAN_POINT('',(1.,0.,0.));\n#901=CARTESIAN_POINT('',({top:?},0.,1.));\n#902=VERTEX_POINT('',#900);\n#903=VERTEX_POINT('',#901);\n\
         #904=DIRECTION('',(0.,0.,1.));\n#905=DIRECTION('',(1.,0.,0.));\n#906=CARTESIAN_POINT('',(0.,0.,0.));\n#907=CARTESIAN_POINT('',(0.,0.,1.));\n\
         #908=AXIS2_PLACEMENT_3D('',#906,#904,#905);\n#909=AXIS2_PLACEMENT_3D('',#907,#904,#905);\n\
         #910=CIRCLE('',#908,1.);\n#911=CIRCLE('',#909,{top:?});\n\
         #912=TRIMMED_CURVE('',#910,{trims});\n#913=TRIMMED_CURVE('',#911,{trims});\n\
         #914=DIRECTION('',({lean:?},0.,1.));\n#915=VECTOR('',#914,1.);\n#916=LINE('',#900,#915);\n\
         #920=EDGE_CURVE('',#902,#902,#912,.T.);\n#921=EDGE_CURVE('',#903,#903,#913,.T.);\n#922=EDGE_CURVE('',#902,#903,#916,.T.);\n\
         #923=ORIENTED_EDGE('',*,*,#920,.T.);\n#924=ORIENTED_EDGE('',*,*,#922,.T.);\n#925=ORIENTED_EDGE('',*,*,#921,.F.);\n#926=ORIENTED_EDGE('',*,*,#922,.F.);\n\
         #927=EDGE_LOOP('',(#923,#924,#925,#926));\n#928=FACE_OUTER_BOUND('',#927,.T.);\n#930={side};\n#931=ADVANCED_FACE('',(#928),#930,.T.);\n\
         #940=DIRECTION('',(0.,0.,-1.));\n#941=AXIS2_PLACEMENT_3D('',#906,#940,#905);\n#942=PLANE('',#941);\n\
         #943=ORIENTED_EDGE('',*,*,#920,.F.);\n#944=EDGE_LOOP('',(#943));\n#945=FACE_OUTER_BOUND('',#944,.T.);\n#946=ADVANCED_FACE('',(#945),#942,.T.);\n\
         #950=PLANE('',#909);\n#951=ORIENTED_EDGE('',*,*,#921,.T.);\n#952=EDGE_LOOP('',(#951));\n#953=FACE_OUTER_BOUND('',#952,.T.);\n#954=ADVANCED_FACE('',(#953),#950,.T.);\n\
         #960=CLOSED_SHELL('',(#931,#946,#954));\n#961=MANIFOLD_SOLID_BREP('Turned',#960);\n"
    )
}

/// An angle unit the file leaves out is named in the warnings only where an angle is read: a
/// cylinder has none, though its rims are trimmed circles (the edges' vertices bound them), a
/// cone's face has its semi angle.
#[test]
fn a_missing_angle_unit_is_named_only_where_an_angle_is_read() {
    let part = |angle: &str, top: f64, side: &str| {
        let mut t = String::from(HEAD);
        t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
        t += &trimmed_rim_solid(top, side);
        t += "#20=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#21,#22))REPRESENTATION_CONTEXT('',''));\n";
        t += &format!("#21=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n#22={angle};\n");
        t += &product(50, "Widget");
        t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#961),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#62);\n#62=SHAPE_REPRESENTATION('',(),#20);\n#63=SHAPE_REPRESENTATION_RELATIONSHIP('','',#62,#60);\n";
        t += TAIL;
        let import = step_import(&t).unwrap();
        assert!(import.bodies[0].closed, "{:?}", import.warnings);
        // A frustum of height 1 from radius 1 to `top`: pi (1 + top + top^2) / 3, the cylinder's
        // pi at top = 1.
        let want = std::f64::consts::PI * (1.0 + top + top * top) / 3.0;
        let volume = measure(&import.bodies[0].body).unwrap().volume;
        assert!(rel(volume, want) < 1e-6, "volume {volume}, want {want}");
        import.warnings.into_iter().filter(|w| w.contains("angle unit")).collect::<Vec<_>>()
    };
    let radian = "(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))";
    let none = "(NAMED_UNIT(*)SOLID_ANGLE_UNIT()SI_UNIT($,.STERADIAN.))";
    let cylinder = "CYLINDRICAL_SURFACE('',#908,1.)";
    // Semi angle atan(1/2): the radius grows by half over the height of 1.
    let cone = "CONICAL_SURFACE('',#908,1.,0.4636476090008061)";
    assert!(part(none, 1.0, cylinder).is_empty());
    assert!(part(radian, 1.5, cone).is_empty());
    let noted = part(none, 1.5, cone);
    assert_eq!(noted.len(), 1, "{noted:?}");
    assert!(noted[0].contains("representation context #20") && noted[0].ends_with("angles are read as radians"), "{noted:?}");
}

/// A cube part (in cm) placed twice in a millimetre assembly: the file asks one brep item for
/// two bodies.
fn two_instance_assembly() -> String {
    let mut t = String::from(HEAD);
    t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
    t += &cube_entities();
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.))");
    t += &context(30, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    // Part (cube, in cm) and assembly (mm) with two placed instances of it.
    t += &product(50, "Block");
    t += &product(70, "Assembly");
    t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101,#65),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n";
    t += "#65=AXIS2_PLACEMENT_3D('',#66,$,$);\n#66=CARTESIAN_POINT('',(0.,0.,0.));\n";
    t += "#80=SHAPE_REPRESENTATION('',(#81,#84),#30);\n#81=AXIS2_PLACEMENT_3D('',#82,$,$);\n#82=CARTESIAN_POINT('',(0.,0.,0.));\n";
    t += "#84=AXIS2_PLACEMENT_3D('',#85,#86,#87);\n#85=CARTESIAN_POINT('',(100.,0.,0.));\n#86=DIRECTION('',(0.,0.,1.));\n#87=DIRECTION('',(0.,1.,0.));\n";
    t += "#88=SHAPE_DEFINITION_REPRESENTATION(#74,#80);\n";
    for (k, item) in [(0u64, 81u64), (1, 84)] {
        let n = 600 + k * 10;
        t += &format!("#{n}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('{k}','Block:{k}','',#70,#50,$);\n");
        t += &format!("#{}=PRODUCT_DEFINITION_SHAPE('','',#{n});\n", n + 1);
        t += &format!("#{}=ITEM_DEFINED_TRANSFORMATION('','',#65,#{item});\n", n + 2);
        t += &format!(
            "#{}=(REPRESENTATION_RELATIONSHIP('','',#60,#80)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{})SHAPE_REPRESENTATION_RELATIONSHIP());\n",
            n + 3,
            n + 2
        );
        t += &format!("#{}=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{},#{});\n", n + 4, n + 3, n + 1);
    }
    t += TAIL;
    t
}

// A centimetre tetrahedron replaces the second block occurrence (rotated and moved 100 mm).
fn tessellated_assembly(item: &str) -> String {
    two_instance_assembly()
        .replace("AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }", "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }")
        .replace("'Block:1','',#70,#50", "'Block:1','',#70,#750")
        .replace("RELATIONSHIP('','',#60,#80)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#612)",
                 "RELATIONSHIP('','',#760,#80)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#612)")
        .replace(TAIL, &format!(
            "{}#760=TESSELLATED_SHAPE_REPRESENTATION('',(#770),#20);\n#761=SHAPE_DEFINITION_REPRESENTATION(#754,#760);\n#771=COORDINATES_LIST('',4,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.),(0.,0.,1.)));\n#770={item};\n{TAIL}",
            product(750, "Tetrahedron")))
}

const TETRAHEDRON: &str = "TRIANGULATED_SURFACE_SET('',#771,4,(),(),((1,3,2),(1,2,4),(2,3,4),(3,1,4)))";

/// An AP242 assembly placing `meshes` copies of a tessellated tetrahedron, then `solids` copies
/// of a B-rep cube, each copy its own NEXT_ASSEMBLY_USAGE_OCCURRENCE on a 20 mm grid.
fn many_placement_assembly(meshes: usize, solids: usize) -> String {
    let mut t =
        HEAD.replace("AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }", "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }");
    t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
    t += &cube_entities();
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += &product(50, "Block");
    t += &product(70, "Assembly");
    t += &product(750, "Tetrahedron");
    t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101,#65),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n";
    t += "#65=AXIS2_PLACEMENT_3D('',#66,$,$);\n#66=CARTESIAN_POINT('',(0.,0.,0.));\n";
    t += "#760=TESSELLATED_SHAPE_REPRESENTATION('',(#770,#765),#20);\n#761=SHAPE_DEFINITION_REPRESENTATION(#754,#760);\n";
    t += "#765=AXIS2_PLACEMENT_3D('',#766,$,$);\n#766=CARTESIAN_POINT('',(0.,0.,0.));\n";
    t += &format!("#771=COORDINATES_LIST('',4,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.),(0.,0.,1.)));\n#770={TETRAHEDRON};\n");
    let mut targets = Vec::new();
    for k in 0..meshes + solids {
        let n = 10_000 + k * 10;
        let (part, rep, origin) = if k < meshes { (750, 760, 765) } else { (50, 60, 65) };
        let (x, y) = ((k % 100) * 20, (k / 100) * 20);
        t += &format!("#{}=CARTESIAN_POINT('',({x}.,{y}.,0.));\n#{}=AXIS2_PLACEMENT_3D('',#{},$,$);\n", n + 5, n + 6, n + 5);
        targets.push(format!("#{}", n + 6));
        t += &format!("#{n}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('{k}','P:{k}','',#70,#{part},$);\n");
        t += &format!("#{}=PRODUCT_DEFINITION_SHAPE('','',#{n});\n", n + 1);
        t += &format!("#{}=ITEM_DEFINED_TRANSFORMATION('','',#{origin},#{});\n", n + 2, n + 6);
        t += &format!("#{}=(REPRESENTATION_RELATIONSHIP('','',#{rep},#80)", n + 3);
        t += &format!("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{})SHAPE_REPRESENTATION_RELATIONSHIP());\n", n + 2);
        t += &format!("#{}=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{},#{});\n", n + 4, n + 3, n + 1);
    }
    t += &format!("#80=SHAPE_REPRESENTATION('',({}),#20);\n#88=SHAPE_DEFINITION_REPRESENTATION(#74,#80);\n", targets.join(","));
    t += TAIL;
    t
}

/// #32276: a design places up to 100,000 parts, and an import reads as many. It once stopped at
/// 10,000 bodies, every placed copy counting and a mesh as much as a solid, so this file of 8,000
/// placed meshes and then 4,000 placed solids came in with only the first 2,000 of its solids.
#[test]
fn an_assembly_of_twelve_thousand_placed_meshes_and_solids_keeps_every_body() {
    let imp = step_import(&many_placement_assembly(8_000, 4_000)).unwrap();
    assert!(!imp.warnings.iter().any(|w| w.contains("left out")), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 12_000);
    assert_eq!(imp.bodies.iter().filter(|b| b.body.is_mesh()).count(), 8_000);
    assert_eq!(imp.bodies.iter().filter(|b| !b.body.is_mesh()).count(), 4_000);
    assert_eq!(imp.tree[0].children.len(), 12_000);
}

#[test]
fn ap242_tessellated_part_keeps_assembly_placement() {
    let imp = step_import(&tessellated_assembly(TETRAHEDRON)).unwrap();
    assert_eq!(imp.bodies.len(), 2, "{:?}", imp.warnings);
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert!(!imp.bodies[0].body.is_mesh());
    let mesh = &imp.bodies[1];
    assert_eq!(mesh.name, "Tetrahedron");
    assert!(mesh.body.is_mesh() && mesh.closed);
    let m = measure(&mesh.body).unwrap();
    assert_eq!(m.faces, 4);
    assert_eq!([m.bbox.min.x, m.bbox.min.y, m.bbox.min.z], [90., 0., 0.]);
    assert_eq!([m.bbox.max.x, m.bbox.max.y, m.bbox.max.z], [100., 10., 10.]);
    assert_eq!(imp.tree[0].children[1].bodies, vec![1]);
}

#[test]
fn ap242_tessellated_part_maps_coordinate_indices() {
    let item = TETRAHEDRON.replace("4,(),()", "4,(),(2,3,4,5)");
    let text = tessellated_assembly(&item).replace("COORDINATES_LIST('',4,(", "COORDINATES_LIST('',5,((50.,50.,50.),");
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 2, "{:?}", imp.warnings);
    let mesh = &imp.bodies[1].body;
    assert!(mesh.is_mesh());
    let m = measure(mesh).unwrap();
    assert_eq!(m.faces, 4);
    assert!(rel(m.volume, 1000. / 6.) < 1e-8);
    assert_eq!([m.bbox.min.x, m.bbox.min.y, m.bbox.min.z], [90., 0., 0.]);
    assert_eq!([m.bbox.max.x, m.bbox.max.y, m.bbox.max.z], [100., 10., 10.]);
}

#[test]
fn ap242_unreadable_tessellation_warns_with_product_name() {
    let text = tessellated_assembly(TETRAHEDRON);
    for text in [
        text.replace("(1,3,2)", "(0,3,2)"),
        text.replace("(1,3,2)", "(999999999999,3,2)"),
        text.replace("4,(),()", "1000001,(),()"),
        text.replace("4,(),()", "4,(),(1,2,3,9)"),
        text.replace("TRIANGULATED_SURFACE_SET", "COMPLEX_TRIANGULATED_SURFACE_SET"),
        text.replace("COORDINATES_LIST('',4", "COORDINATES_LIST('',1000001"),
        text.replace("(0.,0.,1.)));", "(0.,0.,1.E100)));"),
    ] {
        let imp = step_import(&text).unwrap();
        assert_eq!(imp.bodies.len(), 1);
        assert!(imp.warnings.iter().any(|w| w.contains("Tetrahedron") && w.contains("tessellat")), "{:?}", imp.warnings);
    }
}

/// A box of 1 × 2 × 3 file units given as triangles: its four sides as one strip that goes round
/// them (#781), its bottom as a strip (#782) and its top as a fan (#783), over one list of points.
/// Each side of a box is two triangles, so the box has 12.
const BOX_FACES: &str = "#780=COORDINATES_LIST('',8,((0.,0.,0.),(1.,0.,0.),(1.,2.,0.),(0.,2.,0.),(0.,0.,3.),(1.,0.,3.),(1.,2.,3.),(0.,2.,3.)));\n\
    #781=COMPLEX_TRIANGULATED_FACE('',#780,8,(),$,(),((5,1,6,2,7,3,8,4,5,1)),());\n\
    #782=COMPLEX_TRIANGULATED_FACE('',#780,4,((0.,0.,-1.)),$,(1,4,2,3),((1,2,3,4)),());\n\
    #783=COMPLEX_TRIANGULATED_FACE('',#780,8,(),$,(),(),((5,6,7,8)));\n";

/// An AP242 part 'Plate' in the length unit `unit` whose shape is tessellated item #770 (`item`).
fn tessellated_plate(unit: &str, item: &str) -> String {
    let mut t =
        HEAD.replace("AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }", "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }");
    t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
    t += &context(20, unit);
    t += &product(50, "Plate");
    t += "#760=TESSELLATED_SHAPE_REPRESENTATION('',(#770),#20);\n#761=SHAPE_DEFINITION_REPRESENTATION(#54,#760);\n";
    t += &format!("#770={item};\n{BOX_FACES}{TAIL}");
    t
}

const MILLIMETRES: &str = "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))";
const INCHES: &str = "(CONVERSION_BASED_UNIT('INCH',#30)LENGTH_UNIT()NAMED_UNIT(*));\n\
    #30=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#31);\n#31=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))";
const BOX_SOLID: &str = "TESSELLATED_SOLID('',(#781,#782,#783),$)";

/// #35861: a part given as a tessellated solid, its faces strips and fans of triangles, comes in
/// as a closed mesh body in the file's unit, with the part's name and its own colour.
#[test]
fn ap242_tessellated_solid_of_strips_and_fans_comes_in_as_a_closed_mesh() {
    let orange = "#71=PRESENTATION_STYLE_ASSIGNMENT((#72));\n#70=STYLED_ITEM('',(#71),#770);\n#72=SURFACE_STYLE_USAGE(.BOTH.,#73);\n\
        #73=SURFACE_SIDE_STYLE('',(#74));\n#74=SURFACE_STYLE_FILL_AREA(#75);\n#75=FILL_AREA_STYLE('',(#76));\n\
        #76=FILL_AREA_STYLE_COLOUR('',#77);\n#77=COLOUR_RGB('',1.,0.5,0.);\n";
    for (unit, mm) in [(MILLIMETRES, 1.0), (INCHES, 25.4)] {
        let imp = step_import(&tessellated_plate(unit, BOX_SOLID).replace(TAIL, &format!("{orange}{TAIL}"))).unwrap();
        assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
        assert_eq!(imp.bodies.len(), 1);
        let part = &imp.bodies[0];
        assert!(part.body.is_mesh() && part.closed);
        assert_eq!(part.name, "Plate");
        assert_eq!(part.color, Some([1.0, 0.5, 0.0]));
        let m = measure(&part.body).unwrap();
        assert_eq!(m.faces, 12);
        // 1 × 2 × 3 = 6 cubic units, in 2 (1·2 + 1·3 + 2·3) = 22 square units.
        assert!(rel(m.volume, 6.0 * mm * mm * mm) < 1e-12, "{}", m.volume);
        assert!(rel(m.area, 22.0 * mm * mm) < 1e-12, "{}", m.area);
        assert!(m.bbox.min.dist(Vec3::ZERO) < 1e-12 && m.bbox.max.dist(Vec3::new(mm, 2.0 * mm, 3.0 * mm)) < 1e-9, "{:?}", m.bbox);
    }
}

/// A tessellated solid of an assembly's part goes where the assembly puts the part, as a
/// triangulated surface set does: turned 90° about Z and moved 100 mm along X.
#[test]
fn ap242_tessellated_solid_keeps_assembly_placement() {
    let text = tessellated_assembly(BOX_SOLID).replace(TAIL, &format!("{BOX_FACES}{TAIL}"));
    let imp = step_import(&text).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 2);
    assert_eq!(imp.tree[0].children[1].bodies, vec![1]);
    let mesh = &imp.bodies[1];
    assert!(mesh.body.is_mesh() && mesh.closed);
    // In centimetres: 10 × 20 × 30 mm, and (x, y) goes to (100 − y, x).
    let m = measure(&mesh.body).unwrap();
    assert!(rel(m.volume, 6000.0) < 1e-12, "{}", m.volume);
    assert!(m.bbox.min.dist(Vec3::new(80.0, 0.0, 0.0)) < 1e-9 && m.bbox.max.dist(Vec3::new(100.0, 10.0, 30.0)) < 1e-9, "{:?}", m.bbox);
}

/// A tessellated shell is a surface of its faces: the box without its top is an open mesh of 10
/// triangles and 22 − 2 = 20 square units, which is no defect to warn about.
#[test]
fn ap242_tessellated_shell_comes_in_as_an_open_mesh() {
    let imp = step_import(&tessellated_plate(MILLIMETRES, "TESSELLATED_SHELL('Tray',(#781,#782),$)")).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    let part = &imp.bodies[0];
    assert!(part.body.is_mesh() && !part.closed);
    assert_eq!(part.name, "Tray");
    let m = measure(&part.body).unwrap();
    assert_eq!(m.faces, 10);
    assert!(rel(m.area, 20.0) < 1e-12, "{}", m.area);
}

/// A face that cannot be read is left out of a tessellated solid and named with the part; with
/// none left there is no body, and the error says why.
#[test]
fn ap242_tessellated_solid_leaves_out_a_broken_face_and_names_it() {
    let text = tessellated_plate(MILLIMETRES, BOX_SOLID);
    let imp = step_import(&text.replace("((5,6,7,8))", "((5,6,7,9))")).unwrap();
    assert_eq!(imp.bodies.len(), 1);
    assert!(imp.bodies[0].body.is_mesh() && !imp.bodies[0].closed);
    assert_eq!(measure(&imp.bodies[0].body).unwrap().faces, 10);
    let left_out = "product 'Plate', tessellated item #770: left out: face #783: tessellated index refers to a missing vertex";
    assert!(imp.warnings.iter().any(|w| w == left_out), "{:?}", imp.warnings);
    assert!(imp.report.issues.iter().any(|i| i.kind == IssueKind::FaceLeftOut && i.faces == 1), "{:?}", imp.report.issues);

    let refused = step_import(&text.replace("COORDINATES_LIST('',8", "COORDINATES_LIST('',9")).unwrap_err().to_string();
    assert!(refused.contains("no bodies") && refused.contains("Plate") && refused.contains("none of its 3 faces"), "{refused}");
}

/// A file may give a part's exact shape and a tessellation linked to it: the part comes in once,
/// as its exact solid. A tessellated solid with no such link is a body of its own.
#[test]
fn ap242_tessellation_of_an_exact_solid_is_not_imported_twice() {
    let exact = "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n";
    let both = |item: &str| {
        let text = tessellated_plate(MILLIMETRES, item).replace(TAIL, &format!("{}{exact}{TAIL}", cube_entities()));
        step_import(&text).unwrap()
    };
    let once = both("TESSELLATED_SOLID('',(#781,#782,#783),#101)");
    assert!(once.warnings.is_empty(), "{:?}", once.warnings);
    assert_eq!(once.bodies.len(), 1);
    assert!(!once.bodies[0].body.is_mesh());
    assert_eq!((once.report.parts, once.report.solids), (1, 1));
    let apart = both(BOX_SOLID);
    assert_eq!(apart.bodies.len(), 2);
    assert_eq!(apart.bodies.iter().filter(|b| b.body.is_mesh()).count(), 1);
    // Only one of the three faces is linked: the other two would be lost with the item.
    let text = tessellated_plate(MILLIMETRES, BOX_SOLID).replace(TAIL, &format!("{}{exact}{TAIL}", cube_entities()));
    let face =
        text.replace("#782=COMPLEX_TRIANGULATED_FACE('',#780,4,((0.,0.,-1.)),$", "#782=COMPLEX_TRIANGULATED_FACE('',#780,4,((0.,0.,-1.)),#411");
    assert_ne!(face, text);
    assert_eq!(step_import(&face).unwrap().bodies.len(), 2);
}

/// Where the exact solid a tessellation is linked to cannot be read, the triangles come in, in the
/// part's place and with the exact solid's warning. With one worker and with several.
#[test]
fn ap242_tessellation_stands_in_for_an_exact_solid_that_cannot_be_read() {
    let exact = "#101=MANIFOLD_SOLID_BREP('',#102);\n#102=CLOSED_SHELL('',());\n\
        #60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n";
    let text = tessellated_plate(MILLIMETRES, "TESSELLATED_SOLID('',(#781,#782,#783),#101)").replace(TAIL, &format!("{exact}{TAIL}"));
    for workers in [1, 8] {
        let imp = step_import_with_workers(&text, workers).unwrap();
        assert_eq!(imp.bodies.len(), 1);
        assert!(imp.bodies[0].body.is_mesh() && imp.bodies[0].closed);
        assert_eq!((imp.bodies[0].name.as_str(), imp.bodies[0].source_item), ("Plate", 770));
        assert!(rel(measure(&imp.bodies[0].body).unwrap().volume, 6.0) < 1e-12);
        assert_eq!(imp.tree[0].bodies, [0]);
        assert!(imp.warnings.iter().any(|w| w.contains("not imported")), "{:?}", imp.warnings);
    }
}

const CENTIMETRES: &str = "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.))";
/// The part's exact shape: the cube #101, given by #61.
const EXACT: &str = "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n";
/// The same part as triangles: the mesh `LOD_1` #770, given by #761, and `LOD_2` #790, given by #764.
const LOD_1: &str = "#760=TESSELLATED_SHAPE_REPRESENTATION('LOD_1',(#770),#20);\n#761=SHAPE_DEFINITION_REPRESENTATION(#54,#760);\n";
const LOD_2: &str = "#763=TESSELLATED_SHAPE_REPRESENTATION('LOD_2',(#790),#20);\n#764=SHAPE_DEFINITION_REPRESENTATION(#54,#763);\n";
const LOD_1_IS_ALTERNATIVE: &str = "#762=NAME_ATTRIBUTE('alternative shape representation',#761);\n";
const LOD_2_IS_ALTERNATIVE: &str = "#765=NAME_ATTRIBUTE('alternative shape representation',#764);\n";

/// An AP242 part 'Block', a cube of side 1 in `unit`, given by those of its `shapes` listed: an
/// exact solid, a mesh of 12 triangles and a coarser one (a tetrahedron, a sixth of the cube).
fn shaped_block(unit: &str, shapes: &[&str]) -> String {
    let mesh = BOX_FACES.replace(",2.,", ",1.,").replace(",3.)", ",1.)");
    tessellated_plate(unit, "TESSELLATED_SOLID('',(#781,#782,#783),$)")
        .replace("'Plate'", "'Block'")
        .replace("#760=TESSELLATED_SHAPE_REPRESENTATION('',(#770),#20);\n#761=SHAPE_DEFINITION_REPRESENTATION(#54,#760);\n", "")
        .replace(BOX_FACES, &mesh)
        .replace(
            TAIL,
            &format!(
                "{}#790={TETRAHEDRON};\n#771=COORDINATES_LIST('',4,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.),(0.,0.,1.)));\n{}{TAIL}",
                cube_entities(),
                shapes.concat()
            ),
        )
}

/// The two equal bores are 20 mm apart. Their occurrence records have the same kind
/// and diameter. Only the second is a target, by reference through its property.
#[test]
fn step_tasks_follow_only_the_second_hole_and_keep_the_inspection_return() {
    use crate::step_out::{Ap242Edition, ExportBody, StepHeader, step_export_bodies};
    let mut plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 5.0)).unwrap();
    for x in [10.0, 30.0] {
        let cutter = cylinder(Vec3::new(x, 10.0, -1.0), Vec3::Z, 2.0, 7.0).unwrap();
        plate = boolean(&plate, &cutter, BoolOp::Cut).unwrap().unwrap();
    }
    let header = StepHeader { edition: Ap242Edition::Fourth, ..Default::default() };
    let file = step_export_bodies(&[ExportBody { body: &plate, name: "Plate".into(), color: None }], &header).unwrap();
    let ex = p21::parse(&file).unwrap();
    let shape = ex.entities.iter().find(|(_, e)| e.name() == "PRODUCT_DEFINITION_SHAPE").unwrap().0;
    let context = ex.entities.iter().find(|(_, e)| e.has("GEOMETRIC_REPRESENTATION_CONTEXT")).unwrap().0;
    let records = format!(
        "#90000=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#90001=POSITIVE_LENGTH_MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE(4.),#90000);
#90002=CARTESIAN_POINT('',(10.,10.,5.));
#90003=CARTESIAN_POINT('',(30.,10.,5.));
#90004=AXIS2_PLACEMENT_3D('',#90002,$,$);
#90005=AXIS2_PLACEMENT_3D('',#90003,$,$);
#90006=SHAPE_REPRESENTATION('',(#90004),#{context});
#90007=SHAPE_REPRESENTATION('',(#90005),#{context});
#90008=BASIC_ROUND_HOLE('Bore',$,$,$,#90001,$,#90006,.T.);
#90009=BASIC_ROUND_HOLE('Bore',$,$,$,#90001,$,#90007,.T.);
#90010=BASIC_ROUND_HOLE_OCCURRENCE('H1',$,#{shape},.T.,#90008);
#90011=BASIC_ROUND_HOLE_OCCURRENCE('H2',$,#{shape},.T.,#90009);
#90012=PROPERTY_DEFINITION('hole',$,#90011);
#90013=ACTION_METHOD_ROLE('target',$);
#90014=APPLIED_ACTION_METHOD_ASSIGNMENT(#90101,#90013,(#90012));
{INSPECTION}"
    );
    let read = |s: &str| step_import(&file.replacen("DATA;", &format!("DATA;\n{s}\n"), 1)).unwrap();
    let imp = read(&records);
    let rows = &imp.step_tasks;
    let kept = super::store::encode(&imp).unwrap();
    assert_eq!(super::store::decode(&kept).unwrap().step_tasks, *rows);
    assert_eq!(super::store::decode_serial(&kept).unwrap().step_tasks, *rows);
    assert_eq!(rows.iter().filter(|r| r.kind == "TASK_STEP").count(), 4);
    assert_eq!(rows.iter().filter(|r| r.kind == "DECISION_POINT").count(), 1);
    assert!(rows.iter().all(|r| r.issues.is_empty()), "{rows:?}");
    let row = |id| rows.iter().find(|r| r.id == id).unwrap();
    assert_eq!(row(90014).references["assigned_action_method"], [90101]);
    assert_eq!(row(90014).references["items"], [90012]);
    assert_eq!(row(90012).references["definition"], [90011]);
    assert_eq!(row(90011).text["name"], "H2");
    assert!(!rows.iter().any(|r| r.id == 90010));
    assert_eq!(row(90120).references["applicable_relationships"], [90112]);
    assert_eq!(row(90121).references["applicable_relationships"], [90113]);
    assert_eq!(row(90120).text["condition_description"], "pass");
    assert_eq!(row(90121).text["condition_description"], "fail");
    assert_eq!(row(90115).cycle.as_deref(), Some("loop_return"));
    assert_eq!(rows.iter().filter(|r| r.cycle.is_some()).count(), 1);
    assert_eq!(row(90130).text["name"], "Rework B");
    assert_eq!(row(90132).references["relating_method"], [90104]);
    assert_eq!(row(90132).references["related_method"], [90130]);
    assert_eq!(row(90133).references["relating_method"], [90130]);
    assert_eq!(row(90133).references["related_method"], [90131]);
    assert_eq!(row(90131).kind, "PROCESS_OPERATION");
    assert_eq!(read(&records.lines().rev().collect::<Vec<_>>().join("\n")).step_tasks, *rows);
    let missing = read(&records.replace("#90012=PROPERTY_DEFINITION('hole',$,#90011)", "#90012=PROPERTY_DEFINITION('hole',$,#99999)"));
    assert_eq!(missing.bodies.len(), 1);
    assert!(missing.step_tasks.iter().any(|r| r.id == 90012 && r.issues.iter().any(|s| s.contains("#99999"))));
    assert!(!missing.step_tasks.iter().any(|r| r.id == 90010 || r.id == 90011));
}

// Four steps. The decision and the loop control are separate records, not extra operations.
const INSPECTION: &str = "#90101=TASK_STEP('Drill',$,'','');
#90102=TASK_STEP('Check',$,'','');
#90103=TASK_STEP('Finish',$,'','');
#90104=TASK_STEP('Rework',$,'','');
#90105=DECISION_POINT('Result',$,'',*,*);
#90106=LOOPING_ELEMENT('Repeat check',$,'','');
#90110=TASK_ELEMENT_RELATIONSHIP('next',$,#90101,#90102);
#90111=TASK_ELEMENT_RELATIONSHIP('next',$,#90102,#90105);
#90112=TASK_ELEMENT_RELATIONSHIP('outcome',$,#90105,#90103);
#90113=TASK_ELEMENT_RELATIONSHIP('outcome',$,#90105,#90104);
#90114=TASK_ELEMENT_RELATIONSHIP('repeat',$,#90104,#90106);
#90115=TASK_ELEMENT_RELATIONSHIP('next',$,#90106,#90102);
#90120=RELATIONSHIP_CONDITION('result',(#90112),'pass');
#90121=RELATIONSHIP_CONDITION('result',(#90113),'fail');
#90130=TASK_METHOD_VERSION('Rework B',$,'','');
#90131=PROCESS_OPERATION('Finishing stage',$,'','');
#90132=ACTION_METHOD_RELATIONSHIP('uses',$,#90104,#90130);
#90133=ACTION_METHOD_RELATIONSHIP('stage',$,#90130,#90131);";

fn task_file(records: &str) -> String {
    shaped_block(MILLIMETRES, &[EXACT, records]).replace("10303 442 1 1 4", "10303 442 7 1 4")
}

#[test]
fn step_tasks_report_cycles_broken_branches_and_older_editions_without_losing_the_part() {
    // A real loop does not excuse a different cycle sharing one of its steps.
    let mixed = task_file(&format!("{INSPECTION}\n#90140=TASK_ELEMENT_RELATIONSHIP('back',$,#90102,#90101);"));
    let imp = step_import(&mixed).unwrap();
    let cycles: Vec<_> = imp.step_tasks.iter().filter_map(|r| r.cycle.as_ref().map(|c| (r.id, c.as_str()))).collect();
    assert_eq!(cycles, [(90110, "unmarked"), (90115, "loop_return"), (90140, "unmarked")]);
    for (from, to, affected) in [
        ("#90105,#90103", "#90105,#99999", 90112),
        ("(#90113),'fail'", "(#90113),$", 90121),
        ("(#90113),'fail'", "(#90113),'  '", 90113),
        ("LOOPING_ELEMENT", "TASK_STEP", 90115),
    ] {
        let imp = step_import(&task_file(&INSPECTION.replace(from, to))).unwrap();
        assert_eq!(imp.bodies.len(), 1);
        assert!(imp.step_tasks.iter().any(|r| r.id == affected && !r.issues.is_empty()));
        assert!(imp.step_tasks.iter().any(|r| r.id == 90131 && r.kind == "PROCESS_OPERATION"));
        assert!(imp.warnings.iter().any(|w| w.contains("work instructions")));
    }
    let older = step_import(&mixed.replace("10303 442 7 1 4", "10303 442 4 1 4")).unwrap();
    assert_eq!(older.bodies.len(), 1);
    assert!(older.step_tasks.is_empty());
    assert!(older.warnings.iter().any(|w| w.contains("require AP242 Edition 4")));
}

#[test]
fn step_tasks_diagnose_a_task_after_the_first_record_of_a_complex_instance() {
    let records = "#90001=(ACTION_METHOD('Check',$,'','')TASK_ELEMENT()TASK_STEP());";
    let imp = step_import(&task_file(records)).unwrap();
    assert_eq!(imp.bodies.len(), 1);
    assert_eq!(imp.step_tasks.len(), 1);
    let task = &imp.step_tasks[0];
    assert_eq!((task.id, task.kind.as_str()), (90001, "TASK_STEP"));
    assert_eq!(task.issues, ["complex task record not interpreted"]);
    assert!(task.text.is_empty() && task.references.is_empty());
    assert!(imp.warnings.iter().any(|w| w.contains("work instructions")));

    // A reference can still identify the task without interpreting the instruction.
    let linked = format!("{records}\n#90002=ACTION_METHOD_ROLE('target',$);\n#90003=APPLIED_ACTION_METHOD_ASSIGNMENT(#90001,#90002,(#50));");
    let imp = step_import(&task_file(&linked)).unwrap();
    let assignment = imp.step_tasks.iter().find(|r| r.id == 90003).unwrap();
    assert_eq!(assignment.references["assigned_action_method"], [90001]);
    assert!(assignment.issues.is_empty());
}

#[test]
fn step_tasks_omit_an_ambiguous_or_excessive_graph_without_losing_geometry() {
    let repeated = format!("{INSPECTION}\n#90102=TASK_STEP('Other',$,'','');");
    let excessive = format!("#801=TASK_STEP('Check',$,'','{}');", "x".repeat((1 << 20) + 1));
    for (records, reason) in [(repeated, "duplicate entity"), (excessive, "report limit")] {
        let imp = step_import(&task_file(&records)).unwrap();
        assert_eq!(imp.bodies.len(), 1);
        assert!(imp.step_tasks.is_empty());
        assert!(imp.warnings.iter().any(|w| w.contains("work instructions") && w.contains(reason)));
    }
}

const PARALLEL_CHECKS: &str = "#801=TASK_STEP('Prepare',$,'','');
#802=TASK_STEP('Check A',$,'','');
#803=TASK_STEP('Check B',$,'','');
#804=TASK_STEP('Release',$,'','');
#805=CONCURRENT_TASK_ELEMENT('Checks',$,'','');
#806=TASK_ELEMENT_RELATIONSHIP('member',$,#805,#802);
#807=TASK_ELEMENT_RELATIONSHIP('member',$,#805,#803);
#811=SERIAL_ACTION_METHOD('before',$,#801,#802);
#812=SERIAL_ACTION_METHOD('before',$,#801,#803);
#813=SERIAL_ACTION_METHOD('before',$,#802,#804);
#814=SERIAL_ACTION_METHOD('before',$,#803,#804);
#820=DOCUMENT_TYPE('instruction');
#821=DOCUMENT('A-1','Check A',$,#820);
#822=DOCUMENT('B-1','Check B',$,#820);
#823=APPLIED_DOCUMENT_REFERENCE(#821,'supplier',(#802));
#824=APPLIED_DOCUMENT_REFERENCE(#822,'supplier',(#803));
#825=TASK_METHOD_VERSION('A revision 1',$,'','');
#826=TASK_METHOD_VERSION('B revision 3',$,'','');
#827=ACTION_METHOD_RELATIONSHIP('uses',$,#802,#825);
#828=ACTION_METHOD_RELATIONSHIP('uses',$,#803,#826);";

#[test]
fn step_tasks_keep_the_supplied_coordination_and_each_checks_own_document() {
    for kind in ["CONCURRENT_TASK_ELEMENT", "SIMULTANEOUS_TASK_ELEMENT"] {
        let input = PARALLEL_CHECKS.replace("CONCURRENT_TASK_ELEMENT", kind);
        let imp = step_import(&task_file(&input)).unwrap();
        assert!(imp.step_tasks.iter().any(|r| r.kind == kind));
        let row = |id| imp.step_tasks.iter().find(|r| r.id == id).unwrap();
        assert_eq!(row(827).references["relating_method"], [802]);
        assert_eq!(row(827).references["related_method"], [825]);
        assert_eq!(row(828).references["relating_method"], [803]);
        assert_eq!(row(828).references["related_method"], [826]);
        assert_eq!(row(824).references["items"], [803]);
        assert_eq!(row(824).references["assigned_document"], [822]);
        assert!(imp.step_tasks.iter().all(|r| r.issues.is_empty() && r.cycle.is_none()));
        assert_eq!(imp.step_tasks.iter().filter(|r| r.kind == "SERIAL_ACTION_METHOD").count(), 4);
        let reverse = input.lines().rev().collect::<Vec<_>>().join("\n");
        assert_eq!(imp.step_tasks, step_import(&task_file(&reverse)).unwrap().step_tasks);
        let changed = step_import(&task_file(&input.replace("B-1", "B-2"))).unwrap();
        let diff: Vec<_> = imp.step_tasks.iter().zip(&changed.step_tasks).filter(|(a, b)| a != b).map(|(a, _)| a.id).collect();
        assert_eq!(diff, [822]);
        assert!(changed.step_tasks.iter().any(|r| r.id == 821 && r.text["id"] == "A-1"));
    }
    let ordered = task_file(&format!("{PARALLEL_CHECKS}\n#815=SERIAL_ACTION_METHOD('before',$,#802,#803);"));
    let imp = step_import(&ordered).unwrap();
    let extra = imp.step_tasks.iter().find(|r| r.id == 815).unwrap();
    assert_eq!(extra.references["relating_method"], [802]);
    assert_eq!(extra.references["related_method"], [803]);
    let cycle = step_import(&task_file(&format!("{PARALLEL_CHECKS}\n#816=SERIAL_ACTION_METHOD('after',$,#804,#802);"))).unwrap();
    let flagged: Vec<_> = cycle.step_tasks.iter().filter(|r| r.cycle.as_deref() == Some("unmarked")).map(|r| r.id).collect();
    assert_eq!(flagged, [813, 816]);
    let broken = step_import(&ordered.replace("#824=APPLIED_DOCUMENT_REFERENCE(#822", "#824=APPLIED_DOCUMENT_REFERENCE(#999")).unwrap();
    assert!(broken.step_tasks.iter().any(|r| r.id == 824 && r.issues.iter().any(|s| s.contains("#999"))));
}

/// Each of the import's bodies: whether it is a mesh, and its volume.
fn kinds_and_volumes(imp: &StepImport) -> Vec<(bool, f64)> {
    imp.bodies.iter().map(|b| (b.body.is_mesh(), measure(&b.body).unwrap().volume)).collect()
}

/// Each shape the import lists: its name, whether it is a mesh, whether it came in.
fn listed(imp: &StepImport) -> Vec<(&str, bool, bool)> {
    assert!(imp.representations.iter().all(|s| s.part == "Block"), "{:?}", imp.representations);
    imp.representations.iter().map(|s| (s.name.as_str(), s.tessellated, s.used)).collect()
}

const BOTH_COUNT: &str =
    "part 'Block' came in as an exact body and a mesh body, and both count towards its mass; if they show the same shape, delete one of them";

/// #36644: a part the file gives as an exact solid and as a mesh it names an alternative comes in
/// once. Of meshes alone the main one does. A mesh and a solid with nothing to say that they are
/// the same shape both come in, and the import says that both count.
#[test]
fn a_part_with_alternative_shapes_comes_in_once() {
    let linked = LOD_1.replace("#770", "#772") + "#772=TESSELLATED_SOLID('',(#781,#782,#783),#101);\n";
    for (unit, side) in [(CENTIMETRES, 10.0_f64), (INCHES, 25.4)] {
        let (exact, mesh) = ((false, side.det_powi(3)), (true, side.det_powi(3)));
        let used = ("", false, true);
        let cases: [(&[&str], &[(bool, f64)], &[(&str, bool, bool)], &[&str]); 7] = [
            (&[EXACT], &[exact], &[], &[]),
            (&[EXACT, LOD_1, LOD_1_IS_ALTERNATIVE], &[exact], &[used, ("LOD_1", true, false)], &[]),
            (
                &[EXACT, LOD_1, LOD_2, LOD_1_IS_ALTERNATIVE, LOD_2_IS_ALTERNATIVE],
                &[exact],
                &[used, ("LOD_1", true, false), ("LOD_2", true, false)],
                &[],
            ),
            (&[EXACT, &linked], &[exact], &[], &[]),
            (&[LOD_1, LOD_2, LOD_2_IS_ALTERNATIVE], &[mesh], &[("LOD_1", true, true), ("LOD_2", true, false)], &[]),
            (&[EXACT, LOD_1], &[mesh, exact], &[], &[BOTH_COUNT]),
            // An attribute of no shape changes nothing.
            (&[EXACT, LOD_1, "#762=NAME_ATTRIBUTE('alternative shape representation',#999);\n"], &[mesh, exact], &[], &[BOTH_COUNT]),
        ];
        for (shapes, bodies, representations, warnings) in cases {
            let imp = step_import(&shaped_block(unit, shapes)).unwrap();
            let got = kinds_and_volumes(&imp);
            let mut want = bodies.to_vec();
            let mut sorted = got.clone();
            want.sort_by_key(|(mesh, _)| *mesh);
            sorted.sort_by_key(|(mesh, _)| *mesh);
            assert_eq!(sorted.len(), want.len(), "{shapes:?}: {:?}", imp.warnings);
            assert!(sorted.iter().zip(&want).all(|(a, b)| a.0 == b.0 && rel(a.1, b.1) < 1e-9), "{shapes:?}: {got:?}");
            assert_eq!(listed(&imp), representations, "{shapes:?}");
            assert_eq!(imp.warnings, warnings, "{shapes:?}");
            assert_eq!(imp.report.parts, bodies.len(), "a shape left out is no part that failed: {shapes:?}");
            assert!(imp.bodies.iter().all(|b| b.closed));
        }
    }
}

/// The exact shape comes in also where the file calls the mesh the main one, and the import says so.
#[test]
fn an_exact_alternative_comes_in_for_a_mesh_that_is_the_main_shape() {
    let exact_is_alternative = "#62=NAME_ATTRIBUTE('alternative shape representation',#61);\n";
    let imp = step_import(&shaped_block(CENTIMETRES, &[EXACT, exact_is_alternative, LOD_1])).unwrap();
    assert_eq!(kinds_and_volumes(&imp).iter().map(|(mesh, _)| *mesh).collect::<Vec<_>>(), [false]);
    assert_eq!(listed(&imp), [("", false, true), ("LOD_1", true, false)]);
    assert_eq!(
        imp.warnings,
        ["part 'Block': the file gives a mesh as its main shape and an exact shape as an alternative; the exact shape was imported"]
    );
    assert_eq!(imp.report.issues[0].kind, IssueKind::File);
}

/// Where the shape that stands for a part gives no body, the next best does, and only that one.
#[test]
fn the_next_shape_stands_in_for_one_that_cannot_be_read() {
    let all = [EXACT, LOD_1, LOD_2, LOD_1_IS_ALTERNATIVE, LOD_2_IS_ALTERNATIVE];
    let no_solid = shaped_block(CENTIMETRES, &all)
        .replace("(#101),#20", "(#102),#20")
        .replace(TAIL, &format!("#102=MANIFOLD_SOLID_BREP('',#103);\n#103=CLOSED_SHELL('',());\n{TAIL}"));
    let no_mesh = no_solid.replace("TESSELLATED_SOLID('',(#781,#782,#783),$)", "TESSELLATED_SOLID('',(),$)");
    for workers in [1, 8] {
        for (text, source, name) in [(&no_solid, 770, "LOD_1"), (&no_mesh, 790, "LOD_2")] {
            let imp = step_import_with_workers(text, workers).unwrap();
            assert_eq!(imp.bodies.iter().map(|b| b.source_item).collect::<Vec<_>>(), [source], "{:?}", imp.warnings);
            assert_eq!(imp.representations.iter().filter(|s| s.used).map(|s| s.name.as_str()).collect::<Vec<_>>(), [name]);
            assert!(imp.warnings.iter().any(|w| w.contains("not imported")), "{:?}", imp.warnings);
            assert!(!imp.warnings.iter().any(|w| w.contains("both count")), "{:?}", imp.warnings);
        }
    }
}

/// A part placed twice, each time once, at its two places; its own body numbers stay those of
/// the file's bodies, so one chosen by its number is read whichever shape it is of.
#[test]
fn a_part_with_alternative_shapes_is_placed_once_at_each_place() {
    let mesh = format!("{LOD_1}{LOD_1_IS_ALTERNATIVE}#770=TESSELLATED_SOLID('',(#781,#782,#783),$);\n");
    let text = two_instance_assembly().replace(TAIL, &format!("{BOX_FACES}{mesh}{TAIL}"));
    let imp = step_import(&text).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    let boxes: Vec<_> = imp.bodies.iter().map(|b| measure(&b.body).unwrap()).collect();
    assert_eq!(boxes.len(), 2);
    assert!(boxes.iter().all(|m| rel(m.volume, 1000.0) < 1e-9));
    assert!(boxes[0].bbox.min.dist(Vec3::ZERO) < 1e-9 && boxes[1].bbox.min.dist(Vec3::new(90.0, 0.0, 0.0)) < 1e-9);
    let places: Vec<_> = imp.tree[0].children.iter().map(|n| (n.bodies.as_slice(), n.items.as_slice(), n.left_out.len())).collect();
    assert_eq!(places, [(&[0][..], &[101][..], 1), (&[1][..], &[101][..], 1)]);
    assert_eq!(listed(&imp), [("", false, true), ("LOD_1", true, false)], "listed once for the part, not for each place");
    let mut read = Vec::new();
    for index in 0..4 {
        let one = step_import_selection_shared(&text, Some(index)).unwrap();
        assert_eq!(one.bodies.len(), 1);
        assert_eq!(one.representations.iter().filter(|s| s.used).count(), 1);
        read.push(one.bodies[0].source_item);
    }
    read.sort();
    assert_eq!(read, [101, 101, 770, 770]);
}

const NO_SOLID: &str = "#102=MANIFOLD_SOLID_BREP('',#103);\n#103=CLOSED_SHELL('',());\n";

/// The names of the import's root products, each with the STEP items of its bodies.
fn root_items(imp: &StepImport) -> Vec<(&str, &[u64])> {
    imp.tree.iter().map(|n| (n.name.as_str(), n.items.as_slice())).collect()
}

/// A mesh is an alternative of one part only: another part whose own shape it is keeps it, and a
/// part whose exact shape gives no body gets it, whatever came in of the first part. Files saved
/// from either are read again as they were.
#[test]
fn a_mesh_two_parts_share_is_left_out_of_each_for_itself() {
    let shared = format!("{}#961=SHAPE_DEFINITION_REPRESENTATION(#904,#760);\n", product(900, "Cover"));
    let named = "#962=NAME_ATTRIBUTE('alternative shape representation',#961);\n";
    let broken = format!(
        "{shared}{named}{NO_SOLID}#970=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#102),#20);\n#971=SHAPE_DEFINITION_REPRESENTATION(#904,#970);\n"
    );
    for (cover, warned) in [(&shared, 0), (&broken, 1)] {
        let text = shaped_block(CENTIMETRES, &[EXACT, LOD_1, LOD_1_IS_ALTERNATIVE, cover]);
        for workers in [1, 8] {
            let imp = step_import_with_workers(&text, workers).unwrap();
            assert_eq!(root_items(&imp), [("Block", &[101][..]), ("Cover", &[770])], "{:?}", imp.warnings);
            assert!(imp.bodies.iter().all(|b| rel(measure(&b.body).unwrap().volume, 1000.0) < 1e-9));
            assert_eq!(imp.warnings.len(), warned, "{:?}", imp.warnings);
            let used: Vec<_> = imp.representations.iter().filter(|s| s.used).map(|s| (s.part.as_str(), s.tessellated)).collect();
            assert_eq!(used[0], ("Block", false));
            assert!(used[1..].iter().all(|s| *s == ("Cover", true)) && used.len() == warned + 1, "{used:?}");
            assert_eq!(step_import_of_design(&text, None, None, StepReadMode::default(), &imp.tree).unwrap().tree, imp.tree);
        }
    }
}

/// A part 'Block' with a mesh as its alternative, whose exact shape a second part 'Holder' maps
/// 5 cm along X (and `more` of the block, if anything): the block is no part of its own.
fn mapped_block(shapes: &[&str], more: &str) -> String {
    let more_items = if more.is_empty() { "" } else { ",#980" };
    let holder = format!(
        "{}#960=SHAPE_REPRESENTATION('',(#963{more_items}),#20);\n#961=SHAPE_DEFINITION_REPRESENTATION(#904,#960);\n#963=MAPPED_ITEM('',#964,#966);\n\
         #964=REPRESENTATION_MAP(#965,#60);\n#965=AXIS2_PLACEMENT_3D('',#967,$,$);\n#966=AXIS2_PLACEMENT_3D('',#968,$,$);\n\
         #967=CARTESIAN_POINT('',(0.,0.,0.));\n#968=CARTESIAN_POINT('',(5.,0.,0.));\n{more}",
        product(900, "Holder")
    );
    shaped_block(CENTIMETRES, &[shapes, &[LOD_1, &holder]].concat())
}

/// A part that is only the mapped shape of another one comes in there, once: the mesh in its place
/// where the exact shape gives no body, and both where the file maps both. The shapes listed as used
/// are those that came in.
#[test]
fn the_next_shape_of_a_mapped_part_comes_in_where_it_is_mapped() {
    let no_solid = [&EXACT.replace("#101", "#102"), NO_SOLID, LOD_1_IS_ALTERNATIVE];
    let both = "#980=MAPPED_ITEM('',#981,#966);\n#981=REPRESENTATION_MAP(#965,#760);\n";
    for (text, items) in [
        (mapped_block(&[EXACT, LOD_1_IS_ALTERNATIVE], ""), &[101][..]),
        (mapped_block(&no_solid, ""), &[770]),
        (mapped_block(&[EXACT, LOD_1_IS_ALTERNATIVE], both), &[101, 770]),
        (mapped_block(&[EXACT, LOD_1_IS_ALTERNATIVE], both).replace("(#963,#980)", "(#980,#963)"), &[770, 101]),
    ] {
        for workers in [1, 8] {
            let imp = step_import_with_workers(&text, workers).unwrap();
            assert_eq!(root_items(&imp), [("Holder", items)], "{:?}", imp.warnings);
            assert_eq!(listed(&imp), [("", false, items.contains(&101)), ("LOD_1", true, items.contains(&770))]);
            for b in &imp.bodies {
                let m = measure(&b.body).unwrap();
                assert!(rel(m.volume, 1000.0) < 1e-9 && m.bbox.min.dist(Vec3::new(50.0, 0.0, 0.0)) < 1e-6, "{:?}", m.bbox);
            }
            assert_eq!(step_import_of_design(&text, None, None, StepReadMode::default(), &imp.tree).unwrap().tree, imp.tree);
        }
    }
}

/// A second main shape of the block, the exact solid #106: the part is made of both.
const MORE_EXACT: &str = "#106=MANIFOLD_SOLID_BREP('Other half',#100);\n#107=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#106),#20);\n\
    #108=SHAPE_DEFINITION_REPRESENTATION(#54,#107);\n";

/// A mapping places the shape it names. The part's other main shape is no stand-in for it: it stays
/// at the part's own place.
#[test]
fn a_mapping_brings_no_other_main_shape_with_it() {
    let text = mapped_block(&[EXACT, MORE_EXACT, LOD_1_IS_ALTERNATIVE], "");
    for workers in [1, 8] {
        let imp = step_import_with_workers(&text, workers).unwrap();
        assert_eq!(root_items(&imp), [("Block", &[106, 101][..]), ("Holder", &[101])], "{:?}", imp.warnings);
        assert_eq!(step_import_of_design(&text, None, None, StepReadMode::default(), &imp.tree).unwrap().tree, imp.tree);
    }
    // Nor does it come in there when the shape mapped gives no body. That place gets the mesh where
    // no main shape gives one.
    let unread = |shape: &str| shape.replace("',#100)", "',#109)").replace("(#101)", "(#105)");
    let none = "#105=MANIFOLD_SOLID_BREP('',#109);\n#109=CLOSED_SHELL('',());\n";
    let text = mapped_block(&[&unread(EXACT), &unread(MORE_EXACT), none, LOD_1_IS_ALTERNATIVE], "");
    assert_eq!(root_items(&step_import(&text).unwrap()), [("Block", &[770][..]), ("Holder", &[770])]);
    let text = mapped_block(&[&unread(EXACT), MORE_EXACT, none, LOD_1_IS_ALTERNATIVE], "");
    assert_eq!(root_items(&step_import(&text).unwrap()), [("Block", &[106][..]), ("Holder", &[])]);
}

/// A mesh `Holder LOD` of the holder of [`mapped_block`], an alternative of its main shape.
const HOLDER_MESH: &str = "#983=TESSELLATED_SHAPE_REPRESENTATION('Holder LOD',(#790),#20);\n#984=SHAPE_DEFINITION_REPRESENTATION(#904,#983);\n\
    #985=NAME_ATTRIBUTE('alternative shape representation',#984);\n";

/// A shape left out of a part stays out whole, also what it maps of another part: a block that a
/// second shape of the holder shows again, at another place or the same one, is there once.
#[test]
fn a_shape_left_out_brings_no_mapped_part_with_it() {
    let named = "#992=NAME_ATTRIBUTE('alternative shape representation',#991);\n";
    let second = "#990=SHAPE_REPRESENTATION('exploded',(#993),#20);\n#991=SHAPE_DEFINITION_REPRESENTATION(#904,#990);\n\
        #993=MAPPED_ITEM('',#964,#994);\n#994=AXIS2_PLACEMENT_3D('',#995,$,$);\n#995=CARTESIAN_POINT('',(9.,0.,0.));\n";
    let own = "#980=MANIFOLD_SOLID_BREP('Own',#100);\n";
    let exact = [EXACT, LOD_1_IS_ALTERNATIVE];
    let text = |more: &str, main: &str| mapped_block(&exact, &(second.to_string() + named + more)).replace("(#963,#980)", main);
    let moved = |text: &str, x: &str| text.replace("(9.,0.,0.)", x);
    // The holder's main shape maps the block too, or is a solid of its own.
    for (text, items) in [
        (text("", "(#963)"), vec![("Holder", &[101][..])]),
        (moved(&text("", "(#963)"), "(5.,0.,0.)"), vec![("Holder", &[101])]),
        (text(own, "(#980)"), vec![("Block", &[101]), ("Holder", &[980])]),
    ] {
        for workers in [1, 8] {
            let imp = step_import_with_workers(&text, workers).unwrap();
            assert_eq!(root_items(&imp), items, "{:?}", imp.warnings);
            assert!(rel(imp.bodies.iter().map(|b| measure(&b.body).unwrap().volume).sum(), 1000.0 * items.len() as f64) < 1e-9);
            let holder: Vec<_> = imp.representations.iter().filter(|s| s.part == "Holder").map(|s| (s.name.as_str(), s.used)).collect();
            assert_eq!(holder, [("", true), ("exploded", false)]);
            assert_eq!(step_import_of_design(&text, None, None, StepReadMode::default(), &imp.tree).unwrap().tree, imp.tree);
        }
        // A design from before the reader knew alternatives keeps what it has.
        for text in [&text, &text.replace(LOD_1, "").replace(LOD_1_IS_ALTERNATIVE, "")] {
            let then = step_import(&text.replace("NAME_ATTRIBUTE('alternative", "NAME_ATTRIBUTE('other")).unwrap();
            let kept = step_import_of_design(text, None, None, StepReadMode::default(), &then.tree).unwrap();
            assert_eq!(root_items(&kept), root_items(&then), "{:?}", kept.warnings);
        }
    }
    // The same for a holder that a third part maps.
    let top = "#950=PRODUCT_DEFINITION('design','',#951,#8);\n#951=PRODUCT_DEFINITION_FORMATION('','',#952);\n#952=PRODUCT('T','Top','',());\n\
        #953=PRODUCT_DEFINITION_SHAPE('','',#950);\n#954=SHAPE_REPRESENTATION('',(#956),#20);\n#955=SHAPE_DEFINITION_REPRESENTATION(#953,#954);\n\
        #956=MAPPED_ITEM('',#957,#966);\n#957=REPRESENTATION_MAP(#965,#960);\n";
    for (text, items) in
        [(text(top, "(#963)"), vec![("Top", &[101][..])]), (text(&format!("{own}{top}"), "(#980)"), vec![("Block", &[101]), ("Top", &[980])])]
    {
        let imp = step_import(&text).unwrap();
        assert_eq!(root_items(&imp), items, "{:?}", imp.warnings);
        assert_eq!(step_import_of_design(&text, None, None, StepReadMode::default(), &imp.tree).unwrap().tree, imp.tree);
    }
    // It comes in with the block where the holder's main shape gives no body.
    let imp = step_import(&text("#980=MANIFOLD_SOLID_BREP('Own',#982);\n#982=CLOSED_SHELL('',());\n", "(#980)")).unwrap();
    assert_eq!(root_items(&imp), [("Block", &[101][..]), ("Holder", &[101])], "{:?}", imp.warnings);
}

/// Where a mapped part cannot be read, one body stands in for it, not one for it and one more for
/// the part that maps it: its own next shape, and the holder's only where the block has none.
#[test]
fn one_shape_stands_in_for_a_part_within_a_part() {
    let text = |named: &str| mapped_block(&[&EXACT.replace("#101", "#102"), NO_SOLID, named, HOLDER_MESH], "");
    // The block's mesh cannot be read either.
    let unread = text(LOD_1_IS_ALTERNATIVE).replace("#770=TESSELLATED_SOLID('',(#781,#782,#783),$)", "#770=TESSELLATED_SOLID('',(),$)");
    for (text, item, holder) in [(text(LOD_1_IS_ALTERNATIVE), 770, false), (unread, 790, true)] {
        for workers in [1, 8] {
            let imp = step_import_with_workers(&text, workers).unwrap();
            assert_eq!(root_items(&imp), [("Holder", &[item][..])], "{:?}", imp.warnings);
            let used: Vec<_> = imp.representations.iter().filter(|s| s.used && s.tessellated).map(|s| s.part.as_str()).collect();
            assert_eq!(used, [if holder { "Holder" } else { "Block" }]);
            assert_eq!(step_import_of_design(&text, None, None, StepReadMode::default(), &imp.tree).unwrap().tree, imp.tree);
        }
    }
}

/// A mesh mapped for itself comes in where it is mapped, beside the exact shape at the part's own
/// place, and is listed as used. A design from before the reader knew alternatives, with the mesh at
/// the part's place too, keeps it.
#[test]
fn a_mesh_mapped_for_itself_is_listed_as_used() {
    let file = |named: &str| mapped_block(&[EXACT, named], "").replace("REPRESENTATION_MAP(#965,#60)", "REPRESENTATION_MAP(#965,#760)");
    let (then, now) = (step_import(&file("")).unwrap(), step_import(&file(LOD_1_IS_ALTERNATIVE)).unwrap());
    assert_eq!(root_items(&now), [("Block", &[101][..]), ("Holder", &[770])]);
    assert_eq!(listed(&now), [("", false, true), ("LOD_1", true, true)]);
    assert_eq!(then.tree[0].items.len(), 2);
    let kept = step_import_of_design(&file(LOD_1_IS_ALTERNATIVE), None, None, StepReadMode::default(), &then.tree).unwrap();
    assert_eq!(kept.tree, then.tree);
    // A link between the two shapes makes a mapping of either one of the block: it comes in once.
    let linked = LOD_1_IS_ALTERNATIVE.to_string() + "#986=SHAPE_REPRESENTATION_RELATIONSHIP('','',#60,#760);\n";
    for text in [file(&linked), mapped_block(&[EXACT, &linked], "")] {
        assert_eq!(root_items(&step_import(&text).unwrap()), [("Holder", &[101][..])]);
    }
}

/// The number that chooses one body counts the bodies of every shape and of every part, as it did
/// before the reader knew alternatives, so the number a design or a script holds means the same
/// body. A design made then keeps its parts too.
#[test]
fn alternative_shapes_do_not_renumber_the_bodies() {
    let two_parts = |named: &str| mapped_block(&[EXACT, named], "");
    let one_part = |named: &str| shaped_block(CENTIMETRES, &[EXACT, LOD_1, named]);
    for (then, now, count) in [(two_parts(""), two_parts(LOD_1_IS_ALTERNATIVE), 3), (one_part(""), one_part(LOD_1_IS_ALTERNATIVE), 2)] {
        let before = step_import(&then).unwrap();
        assert_eq!(before.bodies.len(), count);
        assert_eq!(step_import(&now).unwrap().bodies.len(), 1);
        for (index, body) in before.bodies.iter().enumerate() {
            for saved in [&[][..], &before.tree] {
                let one = step_import_of_design(&now, None, Some(index), StepReadMode::default(), saved).unwrap();
                assert_eq!((one.bodies.len(), one.bodies[0].source_item, &one.bodies[0].path), (1, body.source_item, &body.path), "{index}");
                assert_eq!(one.tree, step_import_selection_shared(&then, Some(index)).unwrap().tree);
                assert_eq!(one.representations.iter().filter(|s| s.used).count(), 1);
            }
        }
        let past = step_import_selection_shared(&now, Some(count)).unwrap_err().to_string();
        assert!(past.contains(&format!("the file has {count} body slots")), "{past}");
        assert_eq!(step_import_of_design(&now, None, None, StepReadMode::default(), &before.tree).unwrap().tree, before.tree);
    }
}

/// A design holds the shapes it was saved with, not every shape of the part: a third one that no
/// reader of its time could read stays out, at the part's own place and where the part is mapped.
#[test]
fn a_shape_a_design_does_not_hold_stays_out_of_it() {
    let no_lod_2 = |text: String| text.replace(TETRAHEDRON, "TRIANGULATED_SURFACE_SET('',#771,4,(),(),())");
    let names = [LOD_1_IS_ALTERNATIVE, LOD_2_IS_ALTERNATIVE];
    let one = |names: [&str; 2]| shaped_block(CENTIMETRES, &[EXACT, LOD_1, LOD_2, names[0], names[1]]);
    let mapped = |names: [&str; 2]| mapped_block(&[EXACT, LOD_2, names[0], names[1]], "");
    let holder = ("Holder", &[101][..]);
    for (then, now, items) in [
        (no_lod_2(one(["", ""])), one(names), vec![("Block", &[770, 101][..])]),
        (no_lod_2(mapped(["", ""])), mapped(names), vec![("Block", &[770, 101]), holder]),
    ] {
        let then = step_import(&then).unwrap();
        assert_eq!(root_items(&then), items);
        for workers in [1, 8] {
            let kept = step_import_of_design(&now, Some(workers), None, StepReadMode::default(), &then.tree).unwrap();
            assert_eq!(root_items(&kept), items, "{:?}", kept.warnings);
            assert_eq!(kept.representations.iter().map(|s| s.used).collect::<Vec<_>>(), [true, true, false]);
        }
    }
}

/// A design keeps what it was made with: one saved when each shape of a part was a body of its
/// own is read again with all of them, known by the items its product tree lists; one from before
/// it listed them is as old. A design that holds only the mesh of a part, because no reader of its
/// time could read the exact shape, keeps the mesh its later steps work on. A design made now reads
/// as a new import does.
#[test]
fn a_design_saved_with_every_shape_as_a_body_keeps_them() {
    let text = shaped_block(CENTIMETRES, &[EXACT, LOD_1, LOD_1_IS_ALTERNATIVE]);
    let now = step_import_shared(&text).unwrap();
    // The same file without the name is read as 0.71.0 read it with the name.
    let then = step_import(&shaped_block(CENTIMETRES, &[EXACT, LOD_1])).unwrap();
    assert_eq!((now.bodies.len(), then.bodies.len()), (1, 2));
    let mut unnamed = then.tree.clone();
    unnamed[0].items.clear();
    let read = |saved: &[StepNode], index| step_import_of_design(&text, None, index, StepReadMode::default(), saved).unwrap();
    for saved in [&then.tree, &unnamed, &Vec::new()] {
        let kept = read(saved, None);
        assert_eq!(kept.tree, then.tree);
        assert!(kept.bodies.iter().zip(&then.bodies).all(|(a, b)| a.source_item == b.source_item && a.body.is_mesh() == b.body.is_mesh()));
    }
    assert_eq!(read(&now.tree, None).tree, now.tree);
    let mut only_mesh = now.tree.clone();
    only_mesh[0].items = vec![770];
    let kept = read(&only_mesh, None);
    assert_eq!(kinds_and_volumes(&kept).iter().map(|(mesh, _)| *mesh).collect::<Vec<_>>(), [true]);
    assert_eq!((kept.tree[0].items.as_slice(), listed(&kept)), (&[770][..], vec![("", false, false), ("LOD_1", true, true)]));
    assert!(kept.warnings.is_empty(), "{:?}", kept.warnings);
    assert_eq!(read(&then.tree, Some(0)).bodies.len(), 1);
    // Kept between runs, the read of one shape comes back with the shapes it lists, and is not
    // taken for the read of every shape. (One a caller still holds is not read again.)
    use std::sync::atomic::Ordering;
    let shapes = now.representations.clone();
    drop(now);
    let store = Arc::new(MemoryStore::default());
    for hits in [0, 1] {
        super::forget_recent_step_imports();
        let one = super::with_import_store(store.clone(), || step_import_shared(&text)).unwrap();
        one.report.checks.wait();
        store.wait_for(1);
        assert_eq!((one.bodies.len(), &one.representations, store.hits.load(Ordering::SeqCst)), (1, &shapes, hits));
    }
    assert_eq!(super::with_import_store(store.clone(), || read(&then.tree, None)).bodies.len(), 2);
}

#[test]
fn hand_written_assembly() {
    let t = two_instance_assembly();
    let imp = step_import(&t).unwrap();
    assert_same_import(&step_import_with_workers(&t, 1).unwrap(), &step_import_with_workers(&t, 8).unwrap());
    let expanded = t.replace("(#101,#65)", "(#101,#2000,#2001,#2002,#2003,#65)");
    let extra: String = (0..4).map(|i| format!("#{}=MANIFOLD_SOLID_BREP('Extra{i}',#100);\n", 2000 + i)).collect();
    let expanded = expanded.replace(TAIL, &(extra + TAIL));
    let serial = step_import_with_workers(&expanded, 1).unwrap();
    assert_eq!(serial.bodies.len(), 10);
    assert_same_import(&serial, &step_import_with_workers(&expanded, 8).unwrap());
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 2);
    let boxes: Vec<_> = imp.bodies.iter().map(|b| measure(&b.body).unwrap()).collect();
    for m in &boxes {
        assert!(rel(m.volume, 1000.0) < 1e-9, "{}", m.volume);
    }
    // First at the origin, second moved 100 mm along X and turned 90° about Z.
    assert!(boxes[0].bbox.min.dist(Vec3::ZERO) < 1e-6 && boxes[0].bbox.max.dist(Vec3::new(10.0, 10.0, 10.0)) < 1e-6);
    assert!(boxes[1].bbox.min.dist(Vec3::new(90.0, 0.0, 0.0)) < 1e-6, "{:?}", boxes[1].bbox);
    assert!(boxes[1].bbox.max.dist(Vec3::new(100.0, 10.0, 10.0)) < 1e-6, "{:?}", boxes[1].bbox);
    assert_eq!(imp.tree.len(), 1);
    let root = &imp.tree[0];
    assert_eq!(root.name, "Assembly");
    assert_eq!(root.children.len(), 2);
    assert!(root.children.iter().all(|c| c.name == "Block" && c.bodies.len() == 1));
    assert_eq!(imp.bodies[1].path, vec!["Assembly".to_string(), "Block".to_string()]);
    assert_eq!([imp.bodies[0].instance.as_deref(), imp.bodies[1].instance.as_deref()], [Some("Block:0"), Some("Block:1")]);
    assert!((root.children[1].transform[3][0] - 100.0).abs() < 1e-9);
}

/// Writers disagree on the order of a placement's two items: the part's own origin first (the
/// fixture), the assembly's placement first though the part's representation comes first
/// (HOOPS Exchange), or both items listed in the assembly. Each places the part the same way,
/// with each item read in the units of the representation that lists it.
#[test]
fn assembly_placement_items_in_any_order() {
    let usual = two_instance_assembly();
    let expected = step_import(&usual).unwrap().tree[0].children[1].transform;
    for items in ["#84,#65", "#81,#84"] {
        let t = usual.replace("ITEM_DEFINED_TRANSFORMATION('','',#65,#84)", &format!("ITEM_DEFINED_TRANSFORMATION('','',{items})"));
        assert_ne!(t, usual);
        let imp = step_import(&t).unwrap();
        assert!(imp.warnings.is_empty(), "{items}: {:?}", imp.warnings);
        let got = imp.tree[0].children[1].transform;
        for (a, b) in got.iter().flatten().zip(expected.iter().flatten()) {
            assert!((a - b).abs() < 1e-9, "{items}: {got:?} instead of {expected:?}");
        }
        let m = measure(&imp.bodies[1].body).unwrap();
        assert!(m.bbox.min.dist(Vec3::new(90.0, 0.0, 0.0)) < 1e-6, "{items}: {:?}", m.bbox);
    }
}

/// HOOPS Exchange as Onshape runs it lists one identity placement in every representation, so
/// the part's origin is listed in the assembly too and says nothing about the order. Written
/// either way round, the part lands where the usual order puts it.
#[test]
fn assembly_placement_items_with_an_origin_both_representations_list() {
    let usual = two_instance_assembly();
    let expected = step_import(&usual).unwrap().tree[0].children[1].transform;
    let shared = usual.replace("#80=SHAPE_REPRESENTATION('',(#81,#84),#30)", "#80=SHAPE_REPRESENTATION('',(#81,#84,#65),#30)");
    assert_ne!(shared, usual);
    for items in ["#84,#65", "#65,#84"] {
        let t = shared.replace("ITEM_DEFINED_TRANSFORMATION('','',#65,#84)", &format!("ITEM_DEFINED_TRANSFORMATION('','',{items})"));
        let imp = step_import(&t).unwrap();
        assert!(imp.warnings.is_empty(), "{items}: {:?}", imp.warnings);
        let got = imp.tree[0].children[1].transform;
        for (a, b) in got.iter().flatten().zip(expected.iter().flatten()) {
            assert!((a - b).abs() < 1e-9, "{items}: {got:?} instead of {expected:?}");
        }
        let m = measure(&imp.bodies[1].body).unwrap();
        assert!(m.bbox.min.dist(Vec3::new(90.0, 0.0, 0.0)) < 1e-6, "{items}: {:?}", m.bbox);
    }
}

/// The cube part (in cm) placed `n` times in a millimetre assembly, each instance moved along X
/// and turned about Z.
fn instanced_assembly(n: u64) -> String {
    instanced_assembly_of(1, n)
}

/// [`instanced_assembly`] with `parts` distinct parts (the cube solid under different items and
/// products), instance `k` placing part `k % parts`.
fn instanced_assembly_of(parts: u64, n: u64) -> String {
    let mut t = String::from(HEAD);
    t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
    t += &cube_entities();
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.))");
    t += &context(30, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += &product(70, "Assembly");
    for p in 0..parts {
        let pd = 1000 + p * 100;
        t += &product(pd, if p == 0 { "Block".to_string() } else { format!("Block{p}") }.as_str());
        let item = if p == 0 { 101 } else { pd + 20 };
        if p > 0 {
            t += &format!("#{item}=MANIFOLD_SOLID_BREP('Cube{p}',#100);\n");
        }
        t += &format!("#{}=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{item},#{}),#20);\n", pd + 10, pd + 15);
        t += &format!("#{}=SHAPE_DEFINITION_REPRESENTATION(#{},#{});\n", pd + 11, pd + 4, pd + 10);
        t += &format!("#{}=AXIS2_PLACEMENT_3D('',#{},$,$);\n#{}=CARTESIAN_POINT('',(0.,0.,0.));\n", pd + 15, pd + 16, pd + 16);
    }
    let items: Vec<String> = (0..n).map(|k| format!("#{}", 3000 + k * 10)).collect();
    t += &format!("#80=SHAPE_REPRESENTATION('',({}),#30);\n#88=SHAPE_DEFINITION_REPRESENTATION(#74,#80);\n", items.join(","));
    for k in 0..n {
        let (a, turn, pd) = (3000 + k * 10, k as f64 * 0.7, 1000 + (k % parts) * 100);
        t += &format!("#{a}=AXIS2_PLACEMENT_3D('',#{},#{},#{});\n", a + 1, a + 2, a + 3);
        t += &format!("#{}=CARTESIAN_POINT('',({}.,0.,0.));\n", a + 1, 50 * k);
        t += &format!("#{}=DIRECTION('',(0.,0.,1.));\n#{}=DIRECTION('',({},{},0.));\n", a + 2, a + 3, turn.det_cos(), turn.det_sin());
        let u = 6000 + k * 10;
        t += &format!("#{u}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('{k}','Block:{k}','',#70,#{pd},$);\n");
        t += &format!("#{}=PRODUCT_DEFINITION_SHAPE('','',#{u});\n", u + 1);
        t += &format!("#{}=ITEM_DEFINED_TRANSFORMATION('','',#{},#{a});\n", u + 2, pd + 15);
        t += &format!(
            "#{}=(REPRESENTATION_RELATIONSHIP('','',#{},#80)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{})SHAPE_REPRESENTATION_RELATIONSHIP());\n",
            u + 3,
            pd + 10,
            u + 2
        );
        t += &format!("#{}=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{},#{});\n", u + 4, u + 3, u + 1);
    }
    t += TAIL;
    t
}

#[test]
fn finishing_a_partly_read_assembly_reuses_its_placed_parts() {
    let text = instanced_assembly_of(4, (3 * MAX_WINDOW + 1) as u64);
    let mut reading = StepReading::with_workers(&text, 3).unwrap();
    assert!(reading.step());
    assert_eq!(reading.progress().0, MAX_WINDOW);
    let finished = reading.finish().unwrap();
    assert_same_import(&step_import_with_workers(&text, 1).unwrap(), &finished);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn ready_step_parts_and_work_ahead_fit_in_two_windows() {
    let text = boxes_step(3 * MAX_WINDOW, "work ahead");
    let mut reading = StepReading::with_workers(&text, 2).unwrap();
    let ex = reading.rd.ex.clone();
    parallel::with_queue(&ex, 2, 0, |queue| {
        let queue = queue.expect("the STEP worker pool");
        assert!(reading.rd.convert_window(false, Some(queue)));
        assert_eq!(reading.rd.bodies.len(), MAX_WINDOW);
        assert!(queue.peak_ahead > MAX_WINDOW, "workers can start parts beyond the current window");
        assert!(queue.peak_ahead <= 2 * MAX_WINDOW, "{} parts ahead of publication", queue.peak_ahead);
    });
}

/// A heavier solid written past two windows at the end of a STEP assembly is seeded and dispatched
/// to workers first while preserving bounded work-ahead and exact file publication order (#25383).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn heaviest_late_step_part_is_dispatched_first_and_keeps_file_order() {
    let count = 2 * MAX_WINDOW;
    let mut bodies: Vec<_> = (0..count)
        .map(|i| {
            let at = Vec3::new((i % 32) as f64 * 12.0, (i / 32) as f64 * 12.0, 0.0);
            box_solid(at, at + Vec3::new(10.0, 10.0, 10.0)).unwrap()
        })
        .collect();
    // Put a filleted box (more faces than a plain 6-face box) last, past the two-window boundary.
    let base = box_solid(Vec3::new(500.0, 0.0, 0.0), Vec3::new(530.0, 20.0, 10.0)).unwrap();
    let heavy =
        fillet(&base, &[Vec3::new(515.0, 0.0, 10.0), Vec3::new(515.0, 20.0, 10.0), Vec3::new(500.0, 10.0, 10.0), Vec3::new(530.0, 10.0, 10.0)], 2.0)
            .unwrap();
    bodies.push(heavy);
    let text = step_export(&bodies.iter().collect::<Vec<_>>(), "late heavy").unwrap();

    let mut reading = StepReading::with_workers(&text, 2).unwrap();
    let ex = reading.rd.ex.clone();
    let heavy_item = reading.rd.plan.last().expect("last planned solid").item;
    let box_item = reading.rd.plan[0].item;
    assert!(parallel::item_weight(&ex, heavy_item) > parallel::item_weight(&ex, box_item), "filleted box must weigh more than a plain 6-face box");

    let mut first_pop = None;
    parallel::with_queue(&ex, 1, 0, |queue| {
        let queue = queue.expect("the STEP worker pool");
        // Seed the queue and wait for the sole worker's first pop before starting conversion so
        // the reader cannot steal every item before the worker wakes.
        queue.fill(&reading.rd);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if let Some(first) = queue.dispatched.lock().unwrap().first().copied() {
                first_pop = Some(first);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        while reading.rd.convert_window(false, Some(queue)) {}
        assert!(queue.peak_ahead <= 2 * MAX_WINDOW, "{} parts ahead of publication", queue.peak_ahead);
    });
    assert_eq!(first_pop, Some(heavy_item), "heaviest late part must be popped first");

    // Output matches serial 1-worker import in exact file order.
    let serial = step_import_with_workers(&text, 1).unwrap();
    let threaded = step_import_with_workers(&text, 4).unwrap();
    assert_same_import(&serial, &threaded);

    // On a 64-worker machine with 33 heavy items where the 33rd heavy item sits past the prefix
    // window, the first fill seeds all 33 heavy items AND still admits prefix item 0 within the
    // two-window pending limit.
    let prefix_count = 2 * MAX_WINDOW;
    let heavy_count = 33usize;
    let mut big_bodies: Vec<_> = (0..prefix_count)
        .map(|i| {
            let at = Vec3::new((i % 32) as f64 * 12.0, (i / 32) as f64 * 12.0, 0.0);
            box_solid(at, at + Vec3::new(10.0, 10.0, 10.0)).unwrap()
        })
        .collect();
    let filleted = fillet(
        &box_solid(Vec3::new(500.0, 0.0, 0.0), Vec3::new(530.0, 20.0, 10.0)).unwrap(),
        &[Vec3::new(515.0, 0.0, 10.0), Vec3::new(515.0, 20.0, 10.0), Vec3::new(500.0, 10.0, 10.0), Vec3::new(530.0, 10.0, 10.0)],
        2.0,
    )
    .unwrap();
    for _ in 0..heavy_count {
        big_bodies.push(filleted.clone());
    }
    let big_text = step_export(&big_bodies.iter().collect::<Vec<_>>(), "64-worker seed").unwrap();
    let big_reading = StepReading::with_workers(&big_text, 1).unwrap();
    let rank_33_item = big_reading.rd.plan.last().expect("33rd heavy solid").item;
    let first_prefix_item = big_reading.rd.plan[0].item;
    let mut q64 = parallel::Queue::test_queue(64, 0);
    q64.fill(&big_reading.rd);
    assert!(q64.pending_len() < 2 * MAX_WINDOW, "pending {} exceeds 2*MAX_WINDOW-1", q64.pending_len());
    assert!(q64.pending_contains(rank_33_item), "33rd heavy item past prefix window must be seeded for 64 workers");
    assert!(q64.pending_contains(first_prefix_item), "prefix item 0 must still be admitted alongside heavy seeds");
}

#[test]
fn item_weight_ranks_high_control_point_bspline_curves_and_handles_cycles() {
    // A single-face solid with a 200-control-point B-spline curve (including wrapped in
    // SURFACE_CURVE -> TRIMMED_CURVE) weighs more than a 6-face box.
    let pts_def: String = (0..200).map(|i| format!("#{}=CARTESIAN_POINT('',({i}.0,0.0,0.0));\n", 100 + i)).collect();
    let pts_refs: String = (0..200).map(|i| format!("#{}", 100 + i)).collect::<Vec<_>>().join(",");
    let bspline_step = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','2026-01-01',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n\
        {pts_def}\
        #1=B_SPLINE_CURVE_WITH_KNOTS('',3,({pts_refs}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);\n\
        #12=TRIMMED_CURVE('',#1,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.);\n\
        #13=SURFACE_CURVE('',#12,(),.PCURVE_S1.);\n\
        #2=VERTEX_POINT('',#100);\n\
        #3=EDGE_CURVE('',#2,#2,#13,.T.);\n\
        #4=ORIENTED_EDGE('',*,*,#3,.T.);\n\
        #5=EDGE_LOOP('',(#4));\n\
        #6=FACE_OUTER_BOUND('',#5,.T.);\n\
        #7=PLANE('',#8);\n\
        #8=AXIS2_PLACEMENT_3D('',#100,$,$);\n\
        #9=ADVANCED_FACE('',(#6),#7,.T.);\n\
        #10=CLOSED_SHELL('',(#9));\n\
        #11=MANIFOLD_SOLID_BREP('',#10);\n\
        ENDSEC;\nEND-ISO-10303-21;\n"
    );
    let ex_bspline = p21::parse(&bspline_step).unwrap();
    let ex_box = p21::parse(&boxes_step(1, "box")).unwrap();
    let box_item = StepReading::with_workers(&boxes_step(1, "box"), 1).unwrap().rd.plan[0].item;
    assert!(
        parallel::item_weight(&ex_bspline, 11) > parallel::item_weight(&ex_box, box_item),
        "a B-spline curve with 200 control points must outweigh a 6-face box: {} vs {}",
        parallel::item_weight(&ex_bspline, 11),
        parallel::item_weight(&ex_box, box_item)
    );

    // Hostile cyclic references stop cleanly without panicking.
    let cyclic = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','2026-01-01',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n\
        #1=MANIFOLD_SOLID_BREP('',#2);\n\
        #2=ORIENTED_CLOSED_SHELL('',*,#2,.T.);\n\
        ENDSEC;\nEND-ISO-10303-21;\n";
    let ex_cyclic = p21::parse(cyclic).unwrap();
    assert_eq!(parallel::item_weight(&ex_cyclic, 1), 0);
}

/// A box with `edges` of its four top edges rounded: 6, 7, 8 or 10 faces.
fn rounded_box(edges: usize) -> Body {
    let base = box_solid(Vec3::new(500.0, 0.0, 0.0), Vec3::new(530.0, 20.0, 10.0)).unwrap();
    let picks = [Vec3::new(515.0, 0.0, 10.0), Vec3::new(515.0, 20.0, 10.0), Vec3::new(500.0, 10.0, 10.0), Vec3::new(530.0, 10.0, 10.0)];
    if edges == 0 { base } else { fillet(&base, &picks[..edges], 2.0).unwrap() }
}

/// The reading's planned items, checked to be distinct (no instances).
fn distinct_plan(reading: &LiveReading) -> Vec<u64> {
    let plan: Vec<u64> = reading.rd.plan.iter().map(|p| p.item).collect();
    assert_eq!(plan.iter().collect::<std::collections::HashSet<_>>().len(), plan.len(), "one planned solid per item");
    plan
}

/// What the first fill of a queue with `workers` workers must submit for `plan`, the reader's
/// distinct planned items in file order: the `workers` heaviest (the earlier first among equal
/// weights), then the file's own order up to the two-window limit (#25383).
fn expected_first_fill(ex: &Exchange, plan: &[u64], workers: usize) -> std::collections::HashSet<u64> {
    let weights: Vec<u64> = plan.iter().map(|&item| parallel::item_weight(ex, item)).collect();
    let mut order: Vec<usize> = (0..plan.len()).collect();
    order.sort_by(|&a, &b| weights[b].cmp(&weights[a]).then(a.cmp(&b)));
    let limit = 2 * MAX_WINDOW - 1;
    let mut expected: std::collections::HashSet<u64> = order.iter().take(workers.min(limit - MAX_WINDOW / 2)).map(|&i| plan[i]).collect();
    for &item in plan {
        if expected.len() >= limit {
            break;
        }
        expected.insert(item);
    }
    expected
}

/// The first fill weighs the assembly's distinct parts on several threads, and seeds exactly the
/// parts the weights rank first (equal weights in file order), as weighing them one by one does.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn first_fill_weighs_parts_on_threads_and_seeds_the_same_parts() {
    // Plain boxes, with rounded boxes of three weights past the two-window prefix, each weight
    // written two or three times so the tie between equal weights decides which are seeded.
    let mut bodies: Vec<Body> = (0..3 * MAX_WINDOW)
        .map(|i| {
            let at = Vec3::new((i % 32) as f64 * 12.0, (i / 32) as f64 * 12.0, 0.0);
            box_solid(at, at + Vec3::new(10.0, 10.0, 10.0)).unwrap()
        })
        .collect();
    let (four, two, one) = (rounded_box(4), rounded_box(2), rounded_box(1));
    for (at, body) in [(140, &two), (150, &four), (155, &one), (160, &two), (170, &four), (175, &one), (180, &two), (190, &four)] {
        bodies[at] = body.clone();
    }
    let text = step_export(&bodies.iter().collect::<Vec<_>>(), "weighed seeds").unwrap();
    let reading = StepReading::with_workers(&text, 1).unwrap();
    let ex = reading.rd.ex.clone();
    let plan = distinct_plan(&reading);
    assert_eq!(plan.len(), bodies.len());
    let weight = |at: usize| parallel::item_weight(&ex, plan[at]);
    assert!(weight(150) > weight(140) && weight(140) > weight(155) && weight(155) > weight(0), "rounding edges adds weight");
    assert_eq!((weight(150), weight(140)), (weight(190), weight(180)), "equal parts weigh the same");

    for workers in [1, 2, 4, 5] {
        let mut queue = parallel::Queue::test_queue(workers, 0);
        queue.fill(&reading.rd);
        let expected = expected_first_fill(&ex, &plan, workers);
        let seeded: Vec<usize> = (0..plan.len()).filter(|&at| queue.pending_contains(plan[at])).collect();
        let wanted: Vec<usize> = (0..plan.len()).filter(|&at| expected.contains(&plan[at])).collect();
        assert_eq!(seeded, wanted, "{workers} workers");
        assert_eq!(queue.pending_len(), 2 * MAX_WINDOW - 1);
    }
    // Four workers: the three heaviest, then the earliest of the next weight.
    let mut queue = parallel::Queue::test_queue(4, 0);
    queue.fill(&reading.rd);
    let seeded_late: Vec<usize> = (2 * MAX_WINDOW..plan.len()).filter(|&at| queue.pending_contains(plan[at])).collect();
    assert_eq!(seeded_late, [140, 150, 170, 190]);

    // The assembled import is the same with one worker as with several.
    assert_same_import(&step_import_with_workers(&text, 1).unwrap(), &step_import_with_workers(&text, 4).unwrap());
}

/// Time of the first fill of an assembly's queue, which weighs every distinct part before any
/// worker gets a job, with the weights and the seeded parts as deterministic checks:
/// `cargo test -p solidcraft-kernel-solidcore --lib -- step_in::tests::first_fill_weighing_timing --ignored --nocapture`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "benchmark: run by hand"]
fn first_fill_weighing_timing() {
    let parts = 4000;
    let rounded = rounded_box(4);
    let bodies = vec![&rounded; parts];
    let text = step_export(&bodies, "weighing timing").unwrap();
    let reading = StepReading::with_workers(&text, 1).unwrap();
    let ex = reading.rd.ex.clone();
    let plan = distinct_plan(&reading);
    assert_eq!(plan.len(), parts);
    let start = std::time::Instant::now();
    let weight_sum: u64 = plan.iter().map(|&item| parallel::item_weight(&ex, item)).sum();
    let serial = start.elapsed();
    let workers = parallel::workers();
    let mut times = Vec::new();
    let mut pending = 0;
    let mut seeded_sum = 0u64;
    for _ in 0..7 {
        let mut queue = parallel::Queue::test_queue(workers, 0);
        let start = std::time::Instant::now();
        queue.fill(&reading.rd);
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        pending = queue.pending_len();
        seeded_sum = plan.iter().copied().filter(|&item| queue.pending_contains(item)).sum();
    }
    times.sort_by(f64::total_cmp);
    println!(
        "ITEMWEIGHT_FIRST_FILL parts={parts} workers={workers} weight_sum={weight_sum} pending={pending} seeded_sum={seeded_sum} serial_weigh_ms={:.3} fill_min_ms={:.3} fill_median_ms={:.3}",
        serial.as_secs_f64() * 1000.0,
        times[0],
        times[times.len() / 2]
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn cancelling_a_large_read_discards_work_ahead_and_allows_retry() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct CancelAtWindow(AtomicBool);
    impl crate::watch::Watch for CancelAtWindow {
        fn cancelled(&self) -> bool {
            self.0.load(Ordering::Relaxed)
        }

        fn progress(&self, stage: &'static str, done: usize, _: usize) {
            if stage == "converting" && done == MAX_WINDOW {
                self.0.store(true, Ordering::Relaxed);
            }
        }
    }
    let text = boxes_step(MAX_WINDOW * 2 + 3, "cancel work ahead");
    let watch = Arc::new(CancelAtWindow(AtomicBool::new(false)));
    let err = crate::watch::watching(watch, || StepReading::with_workers(&text, 3)?.finish_shared()).unwrap_err();
    assert!(err.to_string().contains("cancelled"), "{err}");
    let imported = step_import_shared(&text).unwrap();
    assert_eq!(imported.bodies.len(), MAX_WINDOW * 2 + 3);
}

/// A part placed many times is oriented (meshed whole) once, not once per instance (#2814:
/// an assembly with hundreds of instances spent most of an hour re-meshing the same parts),
/// and every instance still comes out outward-facing at its own place.
#[test]
fn instanced_parts_are_oriented_once() {
    let n = 24;
    let t = instanced_assembly(n);
    let imp = step_import_with_workers(&t, 1).unwrap();
    assert_eq!(imp.bodies.len(), n as usize);
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    for (k, b) in imp.bodies.iter().enumerate() {
        let m = measure(&b.body).unwrap();
        assert!(rel(m.volume, 1000.0) < 1e-9, "instance {k}: {}", m.volume);
        let centre = (m.bbox.min + m.bbox.max) * 0.5;
        let turn = k as f64 * 0.7;
        let expected = Vec3::new(50.0 * k as f64 + 5.0 * (turn.det_cos() - turn.det_sin()), 5.0 * (turn.det_sin() + turn.det_cos()), 5.0);
        assert!(centre.dist(expected) < 1e-6, "instance {k}: {centre:?} vs {expected:?}");
    }
    assert_same_import(&imp, &step_import_with_workers(&t, 8).unwrap());
}

/// Distinct parts are oriented together, not one occurrence at a time: an assembly placing
/// two parts in turn converts in one step (both parts' orientations found side by side on the
/// workers, every other instance placed after its part's first), where converting instance by
/// instance took one step each, and stopping the step at a part's second instance two.
#[test]
fn distinct_parts_convert_together_across_instances() {
    let n = 24;
    let t = instanced_assembly_of(2, n);
    let mut reading = StepReading::with_workers(&t, 8).unwrap();
    let mut steps = 0;
    while reading.step() {
        steps += 1;
    }
    assert_eq!(steps, 1, "both parts and every other instance in one step");
    let threaded = reading.finish().unwrap();
    assert_eq!(threaded.bodies.len(), n as usize);
    assert!(threaded.warnings.is_empty(), "{:?}", threaded.warnings);
    let serial = step_import_with_workers(&t, 1).unwrap();
    assert_same_import(&serial, &threaded);
    assert_eq!(threaded.bodies[1].name, "Cube1");
    assert_eq!(threaded.bodies[1].path, vec!["Assembly".to_string(), "Block1".to_string()]);
}

/// A part an assembly places twice is meshed once: the second instance shows the first one's
/// display mesh, placed (the same triangles and faces, at its own place), and keeps its own
/// placed geometry for everything else.
#[test]
fn later_instances_show_the_first_instances_mesh_placed() {
    let imp = step_import(&two_instance_assembly()).unwrap();
    let (first, second) = (&imp.bodies[0].body, &imp.bodies[1].body);
    // The first instance shows the shared mesh as well (meshing its own would mesh the part twice).
    let (Some(a), Some(b)) = (first.display_of.as_deref(), second.display_of.as_deref()) else { panic!("both instances share a display") };
    assert!(std::sync::Arc::ptr_eq(&a.0, &b.0));
    let a = first.mesh(&crate::MeshTolerance { chord: 0.01, angle: Some(crate::DISPLAY_ANGLE) }).unwrap();
    let b = second.mesh(&crate::MeshTolerance { chord: 0.01, angle: Some(crate::DISPLAY_ANGLE) }).unwrap();
    assert_eq!(a.triangles, b.triangles);
    assert_eq!(a.tri_face, b.tri_face);
    assert_eq!(a.edges.len(), b.edges.len());
    // Turned 90 degrees about Z and moved 100 mm along X.
    for (p, q) in a.positions.iter().zip(&b.positions) {
        assert!(q.dist(Vec3::new(100.0 - p.y, p.x, p.z)) < 1e-9, "{p:?} -> {q:?}");
    }
    let own = measure(second).unwrap().bbox;
    let shown = b.bounds();
    assert!(shown.min.dist(own.min) < 1e-6 && shown.max.dist(own.max) < 1e-6, "{shown:?} vs {own:?}");
    // Anything that changes what the body shows drops the shared mesh.
    let split = second.clone().with_split_lines(Some(std::sync::Arc::new(vec![vec![Vec3::new(91.0, 0.0, 5.0), Vec3::new(91.0, 10.0, 5.0)]])));
    assert!(split.display_of.is_none());
}

/// A body knows the product that holds it and the assembly occurrence it is, next to the name of
/// its solid: a caller can name bodies after the part or the instance when the solids carry the
/// name of the last feature that made them (`Cut-Extrude3`), which says nothing about the part.
#[test]
fn bodies_know_their_product_and_instance() {
    use crate::step_out::{ExportBody, ExportProduct, StepHeader, step_export_products};
    let plate = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 2.0)).unwrap();
    let post = box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 8.0)).unwrap();
    let at = |x: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
    let part = |name: &str, label: &str, body| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: vec![ExportBody { name: label.into(), body, color: None }],
        children: Vec::new(),
    };
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Frame".into(),
            bodies: Vec::new(),
            children: vec![(1, at(0.0), "Plate-1".into()), (2, at(20.0), "Post-1".into()), (2, at(30.0), "Post-2".into())],
        },
        part("Plate", "Cut-Extrude3", &plate),
        part("Post", "Boss-Extrude1", &post),
    ];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let imp = step_import(&text).unwrap();
    let seen: Vec<(&str, Vec<&str>, Option<&str>)> =
        imp.bodies.iter().map(|b| (b.name.as_str(), b.path.iter().map(String::as_str).collect(), b.instance.as_deref())).collect();
    assert_eq!(
        seen,
        [
            ("Cut-Extrude3", vec!["Frame", "Plate"], Some("Plate-1")),
            ("Boss-Extrude1", vec!["Frame", "Post"], Some("Post-1")),
            ("Boss-Extrude1", vec!["Frame", "Post"], Some("Post-2")),
        ]
    );
    // The same product's two placements are two occurrences, told apart by their names.
    assert_eq!(imp.tree[0].children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Plate", "Post", "Post"]);
}

/// Each placement in the tree keeps the name of the usage that places it (a board tool writes a
/// footprint's reference designator there, `R1`), else the usage's id; a placeholder is no name:
/// a label a writer makes from its own document's tree (`=>[0:1:1:9]`), and a bare number.
#[test]
fn occurrences_keep_their_usage_names_and_skip_placeholders() {
    let usual = two_instance_assembly();
    let usage = |k: u64| format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE('{k}','Block:{k}'");
    let with = |first: &str, second: &str| {
        usual
            .replace(&usage(0), &format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE({first}"))
            .replace(&usage(1), &format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE({second}"))
    };
    for (first, second, expected) in [
        // The names.
        ("'1','R1'", "'2','C7'", [Some("R1"), Some("C7")]),
        // A writer's label gives way to the id, an empty name too.
        ("'U3','=>[0:1:1:9]'", "'J2',''", [Some("U3"), Some("J2")]),
        // Neither says anything: no name.
        ("'1','=>[0:1:1:2]'", "'2','=>[0:1:1:3]'", [None, None]),
        // Generated usage IDs give way to the product name. An explicit placement name wins.
        ("'NAUO1',' '", "'NAUO2','NAUO7'", [None, Some("NAUO7")]),
        // Only a nonempty run of digits after NAUO is a generated serial.
        ("'NAUO',''", "'NAUO2A',''", [Some("NAUO"), Some("NAUO2A")]),
    ] {
        let text = with(first, second);
        let imp = step_import(&text).unwrap();
        assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
        let root = &imp.tree[0];
        assert_eq!(root.occurrence, None, "a root is placed by no usage");
        assert_eq!([root.children[0].occurrence.as_deref(), root.children[1].occurrence.as_deref()], expected, "{first} {second}");
        assert_eq!([imp.bodies[0].instance.as_deref(), imp.bodies[1].instance.as_deref()], expected, "{first} {second}");
    }
    assert!(writer_label("=>[0:1:1:9]") && writer_label(" =>[12] "));
    assert!(!writer_label("=>[]") && !writer_label("=>[0::1]") && !writer_label("=>[R1]") && !writer_label("R1"));
}

/// A product named by a bare number (Onshape names every product `'0'` and writes the part's
/// own name on its shape representation) takes its shape representation's name, written as a
/// simple or a complex instance. A product's own name stays, another placeholder such as
/// `(unnamed)` too, and so does a number when the representation has no name.
#[test]
fn a_placeholder_product_takes_its_shape_representations_name() {
    let usual = two_instance_assembly();
    let product_named = |name: &str| {
        let t = usual.replace("PRODUCT('Block','Block'", &format!("PRODUCT('{name}','{name}'"));
        assert_ne!(t, usual);
        t
    };
    let named_shape = |t: String| {
        let named = t.replace("#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',", "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('Hinge leaf',");
        assert_ne!(named, t);
        named
    };
    // The same representation as a complex instance: its name is in the REPRESENTATION record.
    let complex_named_shape = |t: String| {
        let complex = t.replace(
            "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101,#65),#20);",
            "#60=(ADVANCED_BREP_SHAPE_REPRESENTATION()REPRESENTATION('Hinge leaf',(#101,#65),#20)SHAPE_REPRESENTATION());",
        );
        assert_ne!(complex, t);
        complex
    };
    for (text, expected) in [
        (named_shape(product_named("0")), "Hinge leaf"),
        (complex_named_shape(product_named("0")), "Hinge leaf"),
        (named_shape(product_named("(unnamed)")), "(unnamed)"),
        (named_shape(usual.clone()), "Block"),
        (product_named("0"), "0"),
        (product_named("31082"), "31082"),
    ] {
        let imp = step_import(&text).unwrap();
        assert!(imp.warnings.is_empty(), "{expected}: {:?}", imp.warnings);
        let root = &imp.tree[0];
        assert_eq!(root.name, "Assembly");
        assert_eq!(root.children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), [expected, expected]);
        assert!(
            imp.bodies.iter().all(|b| b.path == ["Assembly", expected]),
            "{expected}: {:?}",
            imp.bodies.iter().map(|b| &b.path).collect::<Vec<_>>()
        );
    }
}

/// The import keeps a conversion only where the file can ask for the item again. A flat file of
/// separate solids converts each item exactly once (no second copy of the whole import is held);
/// an assembly that instances one item keeps it, and each instance still gets geometry of its
/// own. Both files import to the same bodies either way.
#[test]
fn repeated_items_are_shared_and_one_use_items_are_not() {
    let a = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let b = box_solid(Vec3::new(20.0, 0.0, 0.0), Vec3::new(30.0, 10.0, 10.0)).unwrap();
    let flat = step_export(&[&a, &b], "test").unwrap();
    let ex = std::sync::Arc::new(p21::parse(&flat).unwrap());
    let mut rd = Reader::new(ex.clone(), 1);
    rd.index();
    assert_eq!(rd.once.len(), 2, "each solid of a flat file is converted once");
    let imp = step_import(&flat).unwrap();
    assert_eq!(imp.bodies.len(), 2);
    assert!(imp.bodies.iter().all(|b| b.closed));
    let vol: f64 = imp.bodies.iter().map(|b| measure(&b.body).unwrap().volume).sum();
    assert!(rel(vol, 2000.0) < 1e-6, "{vol}");

    let assembly = two_instance_assembly();
    let ex = std::sync::Arc::new(p21::parse(&assembly).unwrap());
    let mut rd = Reader::new(ex.clone(), 1);
    rd.index();
    assert!(rd.once.is_empty(), "an assembly may convert an item again for the second instance");
    let imp = step_import(&assembly).unwrap();
    assert_eq!(imp.bodies.len(), 2);
    assert!(imp.bodies.iter().all(|b| b.name == "Cube" && b.closed));
    let boxes: Vec<_> = imp.bodies.iter().map(|b| measure(&b.body).unwrap()).collect();
    for m in &boxes {
        assert!(rel(m.volume, 1000.0) < 1e-9, "{}", m.volume);
    }
    // Each instance owns its placed geometry: the two bodies are not one shared solid.
    assert!(!imp.bodies[0].body.same(&imp.bodies[1].body));
    // The two instances sit at their own placements, so the second conversion was not skipped.
    assert!(boxes[1].bbox.min.dist(Vec3::new(90.0, 0.0, 0.0)) < 1e-6, "{:?}", boxes[1].bbox);
}

/// Rigid instances of one single-shell part retain the source record until geometry is read.
/// Count pending records before measuring: a measure intentionally materializes its instance.
#[test]
fn repeated_single_shell_instances_keep_lazy_geometry() {
    for n in [8, 64, 256] {
        let imp = step_import(&instanced_assembly(n)).unwrap();
        assert_eq!(imp.bodies.len(), n as usize);
        assert_eq!(
            imp.bodies.iter().filter(|b| b.body.has_pending_lazy_record()).count(),
            n as usize - 1,
            "only the identity instance needs its source record, at {n} instances"
        );
        // Each instance owns its placement wrapper; only the display inside it is shared.
        let first = &imp.bodies[0].body.display_of.as_ref().unwrap().0;
        assert!(imp.bodies.iter().all(|b| std::sync::Arc::ptr_eq(first, &b.body.display_of.as_ref().unwrap().0)));
    }
}

/// A face on a surface the reader does not know is left out and named; the rest of the solid
/// comes in as a surface body of the faces that read, with no "open body" warning on top (as
/// `a_refused_solid_comes_in_as_a_surface_body_of_the_faces_that_read`).
#[test]
fn unsupported_face_is_left_out_and_reported() {
    let mut t = String::from(HEAD);
    let cube = cube_entities().replace("#410=PLANE('',#409);", "#410=CURVE_BOUNDED_SURFACE('',#409,(),.F.);");
    t += &cube;
    t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n";
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    let imp = step_import(&t).unwrap();
    assert_eq!(imp.bodies.len(), 1);
    assert!(!imp.bodies[0].closed);
    assert_eq!(imp.bodies[0].body.face_count(), 5);
    assert!(imp.bodies[0].body.is_surface() && !imp.bodies[0].body.is_mesh());
    let unsupported = "face #411: not supported yet: surface CURVE_BOUNDED_SURFACE";
    assert!(imp.warnings.iter().any(|w| w.contains("'Cube': imported as surfaces: ") && w.contains(unsupported)), "{:?}", imp.warnings);
    assert!(imp.warnings.iter().any(|w| w.contains("'Cube': left out: ") && w.contains(unsupported)), "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("open body")), "{:?}", imp.warnings);
}

/// `text` with each edge on a CIRCLE, also one under a SURFACE_CURVE, written as the LINE between its vertices.
fn arcs_as_chords(text: &str) -> String {
    let ex = p21::parse(text).unwrap();
    let mut next = ex.entities.keys().next_back().unwrap() + 1;
    let mut out = text.to_string();
    for (id, edge) in ex.entities.iter().filter(|(_, e)| e.name() == "EDGE_CURVE") {
        let of = |i: usize| edge.params()[i].as_ref_id().unwrap();
        let curve = ex.get(of(3)).unwrap();
        let round = match curve.name() {
            "SURFACE_CURVE" => ex.get(curve.params()[1].as_ref_id().unwrap()).unwrap().name() == "CIRCLE",
            name => name == "CIRCLE",
        };
        if !round {
            continue;
        }
        let point = |vertex: u64| {
            let at = ex.get(vertex).unwrap().params()[1].as_ref_id().unwrap();
            let p: Vec<f64> = ex.get(at).unwrap().params()[1].as_list().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
            (at, Vec3::new(p[0], p[1], p[2]))
        };
        let ((start, a), (end, b)) = (point(of(1)), point(of(2)));
        let (from, d) = if edge.params()[4].as_bool().unwrap() { (start, b - a) } else { (end, a - b) };
        let d = d * (1.0 / d.len());
        let written = out.find(&format!("#{id}=EDGE_CURVE(")).unwrap();
        let stop = written + out[written..].find(';').unwrap();
        let swapped = out[written..stop].replace(&format!("#{},", of(3)), &format!("#{next},"));
        let line = format!(
            "#{next}=LINE('',#{from},#{});\n#{}=VECTOR('',#{},1.);\n#{}=DIRECTION('',({:.15},{:.15},{:.15}));\n",
            next + 1,
            next + 1,
            next + 2,
            next + 2,
            d.x,
            d.y,
            d.z
        );
        out.replace_range(written..stop, &format!("{line}{swapped}"));
        next += 3;
    }
    // The rods below have four arcs each: the seam cuts the round wall, and so both its rims, in two.
    let lines = |s: &str| s.matches("VECTOR(").count();
    assert_eq!(lines(&out), lines(text) + 4 * text.matches("MANIFOLD_SOLID_BREP(").count(), "{text}");
    out
}

/// A quarter of a rod whose arcs the file writes as their chords (#14207) comes in whole. With one of
/// its flat faces on a surface the reader does not know, that face alone is left out, as it is from
/// the same file with its arcs: the wall is read with its arcs by itself too. It was read with the
/// lines, refused, and left out as well.
#[test]
fn a_refused_part_keeps_the_wall_whose_arcs_are_written_as_chords() {
    let block = box_solid(Vec3::new(0.0, 0.0, -1.0), Vec3::new(11.0, 11.0, 13.0)).unwrap();
    let rod = boolean(&cylinder(Vec3::ZERO, Vec3::Z, 10.0, 12.0).unwrap(), &block, BoolOp::Intersect).unwrap().unwrap();
    let with_arcs = step_export(&[&rod], "rod").unwrap();
    let text = arcs_as_chords(&with_arcs);
    let (whole, real) = (step_import(&text).unwrap(), step_import(&with_arcs).unwrap());
    assert!(whole.bodies[0].closed && real.bodies[0].closed, "{:?}", whole.warnings);
    assert_eq!(whole.bodies[0].body.face_count(), real.bodies[0].body.face_count());
    assert!(rel(measure(&whole.bodies[0].body).unwrap().volume, 300.0 * std::f64::consts::PI) < 1e-6);

    // The flat face at x = 0 or y = 0, which has no arc.
    let ex = p21::parse(&text).unwrap();
    let along = |id: u64, i: usize| ex.get(id).unwrap().params()[i].as_ref_id().unwrap();
    let mut planes = ex.entities.iter().filter(|(_, e)| e.name() == "PLANE").map(|(id, _)| (*id, along(*id, 1)));
    let (plane, axis) = planes
        .find(|&(_, axis)| {
            let normal = ex.get(along(axis, 2)).unwrap().params()[1].as_list().unwrap();
            normal[2].as_f64().unwrap().abs() < 0.5
        })
        .unwrap();
    let read = |file: &str| {
        let refused = file.replace(&format!("#{plane}=PLANE('',#{axis})"), &format!("#{plane}=CURVE_BOUNDED_SURFACE('',#{axis},(),.F.)"));
        assert_ne!(refused, file);
        let imp = step_import(&refused).unwrap();
        let left_out: Vec<&String> = imp.warnings.iter().filter(|w| w.contains("left out: ")).collect();
        assert!(left_out.len() == 1 && left_out[0].contains("CURVE_BOUNDED_SURFACE"), "{:?}", imp.warnings);
        (imp.bodies.len(), imp.bodies[0].body.face_count(), imp.bodies[0].file_faces)
    };
    let (chords, arcs) = (read(&text), read(&with_arcs));
    assert!(chords == arcs && arcs.0 == 1, "{chords:?} with chords, {arcs:?} with arcs");
}

/// A body stitched from faces read one by one says which of its edges were read as arcs, as one read
/// whole does (#14207): of a quarter of a rod whose four arcs are written as chords, all its faces
/// together say four, though each arc bounds two of them; one round face alone says its own; and
/// the faces without an arc say nothing.
#[test]
fn a_body_stitched_from_its_faces_says_which_chords_were_read_as_arcs() {
    use super::parallel::{Note, repaired_alone};

    let block = box_solid(Vec3::new(0.0, 0.0, -1.0), Vec3::new(11.0, 11.0, 13.0)).unwrap();
    let rod = boolean(&cylinder(Vec3::ZERO, Vec3::Z, 10.0, 12.0).unwrap(), &block, BoolOp::Intersect).unwrap().unwrap();
    let ex = p21::parse(&arcs_as_chords(&step_export(&[&rod], "rod").unwrap())).unwrap();
    let item = *ex.entities.iter().find(|(_, e)| e.name() == "MANIFOLD_SOLID_BREP").unwrap().0;
    let units = solidcore_step::units::Context::default();
    let faces = solidcore_step::topology::read_faces_with(&ex, item, units, &solidcraft_smlib::pcurves::SmlibImportTrims).unwrap();
    let said = |returned: Vec<u64>| -> Vec<String> {
        let notes = repaired_alone(&faces, &returned).into_iter();
        notes.map(|(Note::Repaired(m) | Note::LeftOut(m) | Note::NotSewn(m) | Note::NeedsRepair(m))| m).collect()
    };
    let arcs = |n: usize| vec![format!("{n} straight edges across a cylinder read as the arcs they are the chords of")];
    assert_eq!(said(faces.iter().map(|f| f.face).collect()), arcs(4));
    let round = faces.iter().find(|f| !f.chords.is_empty()).unwrap();
    assert_eq!(said(vec![round.face]), arcs(round.chords.len()));
    assert!(faces.iter().any(|f| f.chords.is_empty()));
    assert_eq!(said(faces.iter().filter(|f| f.chords.is_empty()).map(|f| f.face).collect()), Vec::<String>::new());
}

/// Two quarter rods in one file with their arcs written as chords (#14207), the second one turned
/// about a slanted axis and away from the origin, go on as any solid does. A slot 3 mm high through
/// the round wall takes off the quarter disc's strip from y = 2 to 5 mm, whose area is the integral of
/// sqrt(100 - y^2): 83.894 mm³ in all. The slotted parts written to STEP again come back closed, with
/// the same volume. Each step has as many faces as the same rods read with their arcs. With the lines
/// kept, neither rod comes in closed.
#[test]
fn parts_whose_arcs_were_chords_are_cut_and_exported_again() {
    let block = box_solid(Vec3::new(0.0, 0.0, -1.0), Vec3::new(11.0, 11.0, 13.0)).unwrap();
    let rod = boolean(&cylinder(Vec3::ZERO, Vec3::Z, 10.0, 12.0).unwrap(), &block, BoolOp::Intersect).unwrap().unwrap();
    let placed = |b: &Body| crate::transform(b, Vec3::new(40.0, -25.0, 15.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 2.0), 0.7).unwrap();
    let with_arcs = step_export(&[&rod, &placed(&rod)], "rods").unwrap();
    let (imp, real) = (step_import(&arcs_as_chords(&with_arcs)).unwrap(), step_import(&with_arcs).unwrap());
    assert_eq!((imp.bodies.len(), real.bodies.len()), (2, 2), "{:?}", imp.warnings);
    let slot = box_solid(Vec3::new(-1.0, 2.0, 4.0), Vec3::new(12.0, 5.0, 7.0)).unwrap();
    let left = 300.0 * std::f64::consts::PI - 83.894_156_591_63;
    for (which, (part, slot)) in imp.bodies.iter().zip([slot.clone(), placed(&slot)]).enumerate() {
        assert!(part.closed, "rod {which}: {:?}", imp.warnings);
        let real = boolean(&real.bodies[which].body, &slot, BoolOp::Cut).unwrap().unwrap();
        let cut = boolean(&part.body, &slot, BoolOp::Cut).unwrap().unwrap();
        let volume = measure(&cut).unwrap().volume;
        assert!(rel(volume, left) < 1e-6, "rod {which}: {volume} vs {left}");
        assert_eq!(cut.face_count(), real.face_count(), "rod {which}");
        let again = step_import(&step_export(&[&cut], "slotted").unwrap()).unwrap();
        assert!(again.bodies.len() == 1 && again.bodies[0].closed, "rod {which}: {:?}", again.warnings);
        assert!(rel(measure(&again.bodies[0].body).unwrap().volume, left) < 1e-6, "rod {which}");
    }
}

#[test]
fn hostile_files_never_panic() {
    let good = step_export(&[&box_solid(Vec3::ZERO, Vec3::new(5.0, 5.0, 5.0)).unwrap()], "t").unwrap();
    let mut cases: Vec<String> = vec![
        String::new(),
        "ISO-10303-21;".into(),
        format!("{HEAD}{TAIL}"),
        format!("{HEAD}#1=MANIFOLD_SOLID_BREP('',#1);\n#2=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#1),#3);\n{TAIL}"),
        format!(
            "{HEAD}#1=MANIFOLD_SOLID_BREP('',#2);\n#2=CLOSED_SHELL('',(#3));\n#3=ADVANCED_FACE('',(#4),#5,.T.);\n#4=FACE_BOUND('',#6,.T.);\n#6=EDGE_LOOP('',(#7));\n#7=ORIENTED_EDGE('',*,*,#7,.T.);\n#5=PLANE('',#5);\n#9=SHAPE_REPRESENTATION('',(#1),#10);\n{TAIL}"
        ),
        format!(
            "{HEAD}#1=CARTESIAN_POINT('',(1.E308,1.E308,1.E308,1.,2.));\n#2=MANIFOLD_SOLID_BREP('',#1);\n#3=SHAPE_REPRESENTATION('',(#2),$);\n{TAIL}"
        ),
        format!(
            "{HEAD}#1=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#2,#2,$);\n#2=PRODUCT_DEFINITION('','',#3,#3);\n#3=PRODUCT_DEFINITION_FORMATION('','',#3);\n{TAIL}"
        ),
    ];
    // Truncations and byte flips of a real file.
    for cut in (0..good.len()).step_by(97) {
        cases.push(good.get(..cut).unwrap_or("").to_string());
    }
    for (i, from, to) in [(0, "1.0", "-1.0"), (1, "#1", "#9999"), (2, ".T.", ".F."), (3, "(0.0", "(nan"), (4, "B_SPLINE", "X_SPLINE")] {
        let _ = i;
        cases.push(good.replacen(from, to, 3));
    }
    cases.push(good.replace("CLOSED_SHELL", "OPEN_SHELL"));
    for c in &cases {
        let r = std::panic::catch_unwind(|| step_import(c));
        assert!(r.is_ok(), "panicked on {:?}", c.get(..c.len().min(200)));
    }
}

#[test]
fn assembly_cycles_are_bounded() {
    let mut t = String::from(HEAD);
    t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
    t += &cube_entities();
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += &product(50, "A");
    t += &product(70, "B");
    t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n";
    // A contains B contains A.
    t += "#90=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#50,#70,$);\n#91=NEXT_ASSEMBLY_USAGE_OCCURRENCE('2','','',#70,#50,$);\n";
    t += TAIL;
    let r = step_import(&t);
    // Every product is somebody's component: the solid is still imported (outside the tree).
    let imp = r.unwrap();
    assert_eq!(imp.bodies.len(), 1);
}

/// Three products and the usages given: a file whose products no top-level product may reach.
fn unreached_file(usages: &str) -> StepImport {
    let mut t = String::from(HEAD);
    t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
    t += &cube_entities();
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += &product(50, "A");
    t += &product(70, "B");
    t += &product(90, "Top");
    t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n";
    t += usages;
    t += TAIL;
    step_import(&t).unwrap()
}

fn unreached_warning(imp: &StepImport) -> String {
    imp.warnings.iter().find(|w| w.contains("not reachable from any top-level product")).cloned().unwrap_or_default()
}

/// Products that are components of one another, with nothing above them, have no structure to read: the solid
/// comes in, and the warning says the structure was left out and that they contain one another.
#[test]
fn an_assembly_cycle_with_no_top_level_product_is_said() {
    let imp =
        unreached_file("#190=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#50,#70,$);\n#191=NEXT_ASSEMBLY_USAGE_OCCURRENCE('2','','',#70,#50,$);\n");
    assert_eq!(imp.bodies.len(), 1);
    let w = unreached_warning(&imp);
    assert!(
        w.starts_with("2 product definition(s) are not reachable from any top-level product, and some of them are components of one another"),
        "{w}"
    );
    assert!(w.contains("(first #50, \"A\")"), "{w}");
}

/// A product that hangs off such a loop is cut off too, and the loop is still named.
#[test]
fn a_product_under_a_rootless_cycle_is_counted_and_the_cycle_named() {
    let imp = unreached_file(
        "#190=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#50,#70,$);\n#191=NEXT_ASSEMBLY_USAGE_OCCURRENCE('2','','',#70,#50,$);\n#192=NEXT_ASSEMBLY_USAGE_OCCURRENCE('3','','',#70,#90,$);\n",
    );
    let w = unreached_warning(&imp);
    assert!(
        w.starts_with("3 product definition(s) are not reachable from any top-level product, and some of them are components of one another"),
        "{w}"
    );
}

/// A chain under a product the file does not define is cut off without any loop: the warning must not say one.
#[test]
fn an_orphan_chain_is_not_called_a_cycle() {
    let imp =
        unreached_file("#190=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#999,#50,$);\n#191=NEXT_ASSEMBLY_USAGE_OCCURRENCE('2','','',#50,#70,$);\n");
    assert_eq!(imp.bodies.len(), 1);
    let w = unreached_warning(&imp);
    assert!(w.starts_with("2 product definition(s) are not reachable from any top-level product (first #50, \"A\")"), "{w}");
    assert!(!w.contains("one another"), "{w}");
}

/// The same loop under a top-level product is walked and has its own warning: nothing is cut off.
#[test]
fn a_cycle_under_a_top_level_product_is_not_called_unreachable() {
    let imp = unreached_file(
        "#190=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#50,#70,$);\n#191=NEXT_ASSEMBLY_USAGE_OCCURRENCE('2','','',#70,#50,$);\n#192=NEXT_ASSEMBLY_USAGE_OCCURRENCE('3','','',#90,#50,$);\n",
    );
    assert_eq!(unreached_warning(&imp), "");
}

#[test]
fn exponential_assemblies_are_bounded() {
    // P0 uses P1 twice, P1 uses P2 twice, … 30 levels: 2^30 occurrences if followed blindly.
    let mut t = String::from(HEAD);
    t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
    t += &cube_entities();
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    let levels = 30u64;
    for l in 0..=levels {
        t += &product(1000 + l * 10, &format!("P{l}"));
        if l < levels {
            for k in 0..2 {
                t += &format!("#{}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#{},#{},$);\n", 2000 + l * 10 + k, 1000 + l * 10, 1000 + (l + 1) * 10);
            }
        }
    }
    t += &format!("#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#{},#60);\n", 1000 + levels * 10 + 4);
    t += TAIL;
    let imp = step_import(&t).unwrap();
    assert!(!imp.bodies.is_empty() && imp.bodies.len() <= MAX_BODIES);
    assert!(imp.warnings.iter().any(|w| w.contains("left out")), "{:?}", imp.warnings);
}

#[test]
fn validator_catches_broken_files() {
    assert!(step_validate(&format!("{HEAD}#1=SHAPE_DEFINITION_REPRESENTATION(#2);\n#2=B();\n{TAIL}")).is_ok());
    assert!(
        step_validate(&format!("{HEAD}#1=SHAPE_DEFINITION_REPRESENTATION(#2);\n#2=B();\n#3=C();\n{TAIL}")).unwrap_err().contains("not referenced")
    );
    assert!(step_validate(&format!("{HEAD}#1=SHAPE_DEFINITION_REPRESENTATION(#2);\n#2=B();\n#2=C();\n{TAIL}")).unwrap_err().contains("duplicate"));
    assert!(step_validate(&format!("{HEAD}#1=A((#7));\n{TAIL}")).unwrap_err().contains("undefined"));
    assert!(step_validate(&format!("{HEAD}#1=SHAPE_DEFINITION_REPRESENTATION(#5);\n#5=B();\n{TAIL}")).unwrap_err().contains("dense"));
}

/// Revolved faces of a mirrored tool keep their orientation through STEP (the writer used to
/// drop an inverted or mirrored revolution's sense).
#[test]
fn mirrored_revolved_faces_round_trip() {
    for mirror in [false, true] {
        let pl = Plane { origin: Vec3::new(20.0, 15.0, 0.0), ..Plane::XZ };
        let prof =
            Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 4.0), Vec2::new(3.0, 5.0), Vec2::new(3.0, 12.0), Vec2::new(0.0, 12.0)]), holes: vec![] };
        let mut tool = revolve(&pl, &[prof], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap();
        if mirror {
            tool =
                crate::transform_matrix(&tool, [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 0.0, 16.0, 1.0]]).unwrap();
        }
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        round_trip(&boolean(&plate, &tool, BoolOp::Cut).unwrap().unwrap());
    }
}

/// Faces whose boundaries are nowhere near their surfaces, or wild B-spline surfaces, mesh
/// within bounded work (the mesher once looped for ever on such input) and are reported if
/// they cannot be meshed.
#[test]
fn hostile_boundaries_mesh_in_bounded_time() {
    let t0 = std::time::Instant::now();
    // A wild 12 × 12 B-spline patch (alternating ±50 mm) bounded by four straight edges that
    // lie far from it, plus a plane face bounded by a circle 500 mm off the plane. The bound
    // catches a hang, not a slow machine (it took ~50 s at 24 × 24 with the machine loaded).
    let n = 12;
    let mut t = String::from(HEAD);
    let mut rows = Vec::new();
    for i in 0..n {
        let mut row = Vec::new();
        for j in 0..n {
            let id = 1000 + i * n + j;
            let z = if (i * 7 + j * 13) % 2 == 0 { 50.0 } else { -50.0 };
            t += &format!("#{id}=CARTESIAN_POINT('',({}.,{}.,{z}));\n", i * 10, j * 10);
            row.push(format!("#{id}"));
        }
        rows.push(format!("({})", row.join(",")));
    }
    let knots = |m: usize| {
        let mut mult = vec!["4".to_string()];
        mult.extend(std::iter::repeat_n("1".to_string(), m - 4));
        mult.push("4".into());
        let ks: Vec<String> = (0..=(m - 3)).map(|k| format!("{k}.")).collect();
        (mult.join(","), ks.join(","))
    };
    let (mu, ku) = knots(n);
    t += &format!(
        "#10=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,({}),.UNSPECIFIED.,.F.,.F.,.F.,({mu}),({mu}),({ku}),({ku}),.UNSPECIFIED.);\n",
        rows.join(",")
    );
    let corners = [(0, 0), (110, 0), (110, 110), (0, 110)];
    for (k, (x, y)) in corners.iter().enumerate() {
        t += &format!("#{}=CARTESIAN_POINT('',({x}.,{y}.,300.));\n#{}=VERTEX_POINT('',#{});\n", 20 + k, 30 + k, 20 + k);
    }
    t += "#40=DIRECTION('',(1.,0.,0.));\n#41=VECTOR('',#40,1.);\n";
    for k in 0..4 {
        t += &format!(
            "#{}=LINE('',#{},#41);\n#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n#{}=ORIENTED_EDGE('',*,*,#{},.T.);\n",
            50 + k,
            20 + k,
            60 + k,
            30 + k,
            30 + (k + 1) % 4,
            50 + k,
            70 + k,
            60 + k
        );
    }
    t += "#80=EDGE_LOOP('',(#70,#71,#72,#73));\n#81=FACE_OUTER_BOUND('',#80,.T.);\n#82=ADVANCED_FACE('',(#81),#10,.T.);\n";
    t += "#90=CARTESIAN_POINT('',(0.,0.,0.));\n#91=DIRECTION('',(0.,0.,1.));\n#92=AXIS2_PLACEMENT_3D('',#90,#91,#40);\n#93=PLANE('',#92);\n";
    t += "#94=CARTESIAN_POINT('',(0.,0.,500.));\n#95=AXIS2_PLACEMENT_3D('',#94,#91,#40);\n#96=CIRCLE('',#95,30.);\n#97=CARTESIAN_POINT('',(30.,0.,500.));\n#98=VERTEX_POINT('',#97);\n";
    t += "#99=EDGE_CURVE('',#98,#98,#96,.T.);\n#100=ORIENTED_EDGE('',*,*,#99,.T.);\n#101=EDGE_LOOP('',(#100));\n#102=FACE_OUTER_BOUND('',#101,.T.);\n#103=ADVANCED_FACE('',(#102),#93,.T.);\n";
    t += "#110=OPEN_SHELL('',(#82,#103));\n#111=SHELL_BASED_SURFACE_MODEL('Wild',(#110));\n#112=SHAPE_REPRESENTATION('',(#111),$);\n";
    t += TAIL;
    let r = std::panic::catch_unwind(|| step_import(&t));
    assert!(r.is_ok(), "panicked");
    if let Ok(Ok(imp)) = r {
        for b in &imp.bodies {
            let _ = measure(&b.body);
        }
    }
    assert!(t0.elapsed().as_secs_f64() < 180.0, "took {:?}", t0.elapsed());
}

/// A cylinder written as a surface of revolution, oriented the ISO 10303-42 way (normal
/// ∂S/∂angle × ∂S/∂profile, outward here, so `same_sense` .T.). Strict readers read such faces this
/// way; reading them with the profile's parameter first turned faces inside out.
#[test]
fn surface_of_revolution_sense_follows_iso() {
    let mut t = String::from(HEAD);
    t += "#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',(0.,0.,1.));\n#3=DIRECTION('',(1.,0.,0.));\n#4=AXIS1_PLACEMENT('',#1,#2);\n";
    t += "#5=CARTESIAN_POINT('',(5.,0.,0.));\n#6=VECTOR('',#2,1.);\n#7=LINE('',#5,#6);\n#8=SURFACE_OF_REVOLUTION('',#7,#4);\n";
    t += "#10=CARTESIAN_POINT('',(5.,0.,10.));\n#11=VERTEX_POINT('',#5);\n#12=VERTEX_POINT('',#10);\n";
    t += "#13=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n#14=CIRCLE('',#13,5.);\n#15=CARTESIAN_POINT('',(0.,0.,10.));\n#16=AXIS2_PLACEMENT_3D('',#15,#2,#3);\n#17=CIRCLE('',#16,5.);\n";
    t += "#20=EDGE_CURVE('',#11,#11,#14,.T.);\n#21=EDGE_CURVE('',#12,#12,#17,.T.);\n#22=EDGE_CURVE('',#11,#12,#7,.T.);\n";
    t += "#30=ORIENTED_EDGE('',*,*,#20,.T.);\n#31=ORIENTED_EDGE('',*,*,#22,.T.);\n#32=ORIENTED_EDGE('',*,*,#21,.F.);\n#33=ORIENTED_EDGE('',*,*,#22,.F.);\n";
    t += "#34=EDGE_LOOP('',(#30,#31,#32,#33));\n#35=FACE_OUTER_BOUND('',#34,.T.);\n#36=ADVANCED_FACE('',(#35),#8,.T.);\n";
    t += "#40=PLANE('',#13);\n#41=ORIENTED_EDGE('',*,*,#20,.F.);\n#42=EDGE_LOOP('',(#41));\n#43=FACE_OUTER_BOUND('',#42,.T.);\n#44=ADVANCED_FACE('',(#43),#40,.F.);\n";
    t += "#50=PLANE('',#16);\n#51=ORIENTED_EDGE('',*,*,#21,.T.);\n#52=EDGE_LOOP('',(#51));\n#53=FACE_OUTER_BOUND('',#52,.T.);\n#54=ADVANCED_FACE('',(#53),#50,.T.);\n";
    t += "#60=CLOSED_SHELL('',(#36,#44,#54));\n#61=MANIFOLD_SOLID_BREP('Cyl',#60);\n#62=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#61),#70);\n";
    t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    assert_eq!(step_orientation_errors(&t).unwrap(), Vec::<String>::new());
    let imp = step_import(&t).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    let want = std::f64::consts::PI * 25.0 * 10.0;
    assert!(rel(m.volume, want) < 1e-3, "{} vs {want}", m.volume);
    // Read into schema 4 (a placed revolution), the same cylinder, outward.
    let v = schema_4_volume(&t);
    assert!(rel(v, want) < 1e-3, "schema 4: {v} vs {want}");
    // The same face with the opposite sense is inside out.
    let flipped = t.replace("#36=ADVANCED_FACE('',(#35),#8,.T.);", "#36=ADVANCED_FACE('',(#35),#8,.F.);");
    let bad = step_import(&flipped).unwrap();
    let v = measure(&bad.bodies[0].body).map(|m| m.volume).unwrap_or(0.0);
    assert!(!bad.warnings.is_empty() || rel(v, want) > 1e-2, "{v}");
}

/// A tube revolved about a line it touches (a horn torus, as a tight sweep makes) is written as
/// one rational B-spline face whose loop passes the pole twice, with no zero-length edge there:
/// no TOROIDAL_SURFACE (it would be degenerate) and no surface of revolution. (Its volume, built
/// and read back, is the rig's import/cov-step-horn-torus-quarter-round-trip.)
#[test]
fn horn_torus_written_as_one_spline_face() {
    let prof = Region2 { outer: Loop2::circle(Vec2::new(5.0, 0.0), 5.0), holes: vec![] };
    let b = revolve(&Plane::XZ, &[prof], Vec2::ZERO, Vec2::Y, std::f64::consts::FRAC_PI_2).unwrap().pop().unwrap();
    let text = step_export(&[&b], "t").unwrap();
    assert!(!text.contains("TOROIDAL_SURFACE") && !text.contains("SURFACE_OF_REVOLUTION"));
    assert_eq!(text.matches("ADVANCED_FACE(").count(), 3, "{text}");
}

/// How a torus-capped cylinder ([`torus_capped_cylinder`]) ends.
enum Tip {
    /// The tube's quarter from its outside over to its top, at `z`, and a disc there of radius `r`.
    Disc { z: f64, r: f64 },
    /// The tube on to where it meets the axis: the pole, a vertex at height `apex` on the axis
    /// reached by the tube's meridian as the torus face's seam, or (`seam` false) not, its one
    /// bound the circle at z = 0.
    Pole { apex: f64, seam: bool },
}

/// A cylinder about Z of radius `major + minor` from z = -2 to 0, its top a torus about Z with
/// those radii (`torus`: the surface entity at #5 on placement #4) ending as `tip` says.
fn torus_capped_cylinder(torus: &str, major: f64, minor: f64, tip: Tip) -> String {
    let outer = major + minor;
    let mut t = String::from(HEAD);
    t += "#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',(0.,0.,1.));\n#3=DIRECTION('',(1.,0.,0.));\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n";
    t += &format!("{torus}\n#6=CYLINDRICAL_SURFACE('',#4,{outer:.16});\n");
    t += "#7=CARTESIAN_POINT('',(0.,0.,-2.));\n#8=AXIS2_PLACEMENT_3D('',#7,#2,#3);\n#9=PLANE('',#8);\n";
    t += &format!(
        "#13=CARTESIAN_POINT('',({outer:.16},0.,-2.));\n#14=VERTEX_POINT('',#13);\n#15=CARTESIAN_POINT('',({outer:.16},0.,0.));\n#16=VERTEX_POINT('',#15);\n"
    );
    t += &format!(
        "#19=CIRCLE('',#8,{outer:.16});\n#20=EDGE_CURVE('',#14,#14,#19,.T.);\n#21=CIRCLE('',#4,{outer:.16});\n#22=EDGE_CURVE('',#16,#16,#21,.T.);\n"
    );
    t += "#25=VECTOR('',#2,1.);\n#26=LINE('',#13,#25);\n#27=EDGE_CURVE('',#14,#16,#26,.T.);\n";
    t += "#40=ORIENTED_EDGE('',*,*,#20,.F.);\n#41=EDGE_LOOP('',(#40));\n#42=FACE_OUTER_BOUND('',#41,.T.);\n#43=ADVANCED_FACE('',(#42),#9,.F.);\n";
    t += "#44=ORIENTED_EDGE('',*,*,#20,.T.);\n#45=ORIENTED_EDGE('',*,*,#27,.T.);\n#46=ORIENTED_EDGE('',*,*,#22,.F.);\n#47=ORIENTED_EDGE('',*,*,#27,.F.);\n";
    t += "#48=EDGE_LOOP('',(#44,#45,#46,#47));\n#49=FACE_OUTER_BOUND('',#48,.T.);\n#50=ADVANCED_FACE('',(#49),#6,.T.);\n#51=ORIENTED_EDGE('',*,*,#22,.T.);\n";
    // The tube's meridian at u = 0 from (outer, 0, 0) to `end`, the torus face's seam: centre
    // (major, 0, 0), angle from X towards Z (its axis -Y).
    let meridian = |t: &mut String, end: [f64; 2]| {
        *t += &format!("#17=CARTESIAN_POINT('',({:.16},0.,{:.16}));\n#18=VERTEX_POINT('',#17);\n", end[0], end[1]);
        *t += &format!(
            "#28=CARTESIAN_POINT('',({major:.16},0.,0.));\n#29=DIRECTION('',(0.,-1.,0.));\n#30=AXIS2_PLACEMENT_3D('',#28,#29,#3);\n#31=CIRCLE('',#30,{minor:.16});\n#32=EDGE_CURVE('',#16,#18,#31,.T.);\n"
        );
        *t += "#52=ORIENTED_EDGE('',*,*,#32,.T.);\n#54=ORIENTED_EDGE('',*,*,#32,.F.);\n";
    };
    let faces = match tip {
        Tip::Disc { z, r } => {
            meridian(&mut t, [r, z]);
            t += &format!("#10=CARTESIAN_POINT('',(0.,0.,{z:.16}));\n#11=AXIS2_PLACEMENT_3D('',#10,#2,#3);\n#12=PLANE('',#11);\n");
            t += &format!("#23=CIRCLE('',#11,{r:.16});\n#24=EDGE_CURVE('',#18,#18,#23,.T.);\n#53=ORIENTED_EDGE('',*,*,#24,.F.);\n");
            t += "#55=EDGE_LOOP('',(#51,#52,#53,#54));\n#56=FACE_OUTER_BOUND('',#55,.T.);\n#57=ADVANCED_FACE('',(#56),#5,.T.);\n";
            t += "#58=ORIENTED_EDGE('',*,*,#24,.T.);\n#59=EDGE_LOOP('',(#58));\n#60=FACE_OUTER_BOUND('',#59,.T.);\n#61=ADVANCED_FACE('',(#60),#12,.T.);\n";
            "#43,#50,#57,#61"
        }
        Tip::Pole { apex, seam } => {
            if seam {
                meridian(&mut t, [0.0, apex]);
                t += "#55=EDGE_LOOP('',(#51,#52,#54));\n";
            } else {
                t += "#55=EDGE_LOOP('',(#51));\n";
            }
            t += "#56=FACE_OUTER_BOUND('',#55,.T.);\n#57=ADVANCED_FACE('',(#56),#5,.T.);\n";
            "#43,#50,#57"
        }
    };
    t += &format!("#62=CLOSED_SHELL('',({faces}));\n#63=MANIFOLD_SOLID_BREP('Pin',#62);\n#64=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#63),#70);\n");
    t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    t
}

/// The one closed body of `text`, its volume and area against the closed forms; `warnings`
/// the import's warnings. `fails_check`: SMLib's full check fails the body, and the import's
/// last warning is the one that says so, built from that check; otherwise the check passes.
fn assert_closed_measures(text: &str, volume: f64, area: f64, warnings: &[&str], fails_check: bool) {
    let imp = step_import(text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let check = crate::validation::failing_check(&imp.bodies[0].body).unwrap().into_failure();
    assert_eq!(check.is_some(), fails_check, "{check:?}");
    let mut warnings: Vec<String> = warnings.iter().map(|w| (*w).to_string()).collect();
    if let Some(check) = check {
        let name = &imp.bodies[0].name;
        warnings.push(format!("solid '{name}': needs repair before it can be modelled: SMLib's check fails it: {check}"));
    }
    assert_eq!(imp.warnings, warnings, "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, volume) < 1e-3, "volume {} vs {volume}", m.volume);
    assert!(rel(m.area, area) < 1e-3, "area {} vs {area}", m.area);
}

/// A horn torus (major radius = minor, its tube touching its axis) as a round of radius 1 on a
/// cylinder of radius 2, from the cylinder's top edge over to a disc of radius 1 at z = 1 (a
/// round pin tip). Under the round, the solid's radius at height z is 1 + √(1 − z²):
/// V = 8π + π∫₀¹(1 + √(1 − z²))² dz = 8π + π(5/3 + π/2); the round's area is
/// 2π∫₀^{π/2}(1 + cos v) dv = π² + 2π, with the cylinder's 8π and the discs' 4π and π.
#[test]
fn horn_torus_round_on_a_pin_imports_whole() {
    use std::f64::consts::PI;
    let t = torus_capped_cylinder("#5=TOROIDAL_SURFACE('',#4,1.,1.);", 1.0, 1.0, Tip::Disc { z: 1.0, r: 1.0 });
    assert_closed_measures(&t, 8.0 * PI + PI * (5.0 / 3.0 + PI / 2.0), 15.0 * PI + PI * PI, &[], false);
}

/// The volume and area of a spindle torus's pin end ([`Tip::Pole`]): in the meridian plane the
/// disc of radius `r` about (`major`, 0) above z = 0 and right of the axis, which the tube meets
/// at z = c = √(r² − R²) (cos v = −R/r). With s = √(r² − z²) and S(a) = ∫₀^a s dz =
/// (a√(r² − a²) + r² asin(a/r))/2: V = π∫₀^c (R + s)² dz + π∫_c^r 4Rs dz =
/// π(R²c + r²c − c³/3 + 2R·S(c)) + 4πR(S(r) − S(c)); area 2πr(R·acos(−R/r) + c).
fn pin_end(major: f64, r: f64) -> (f64, f64) {
    use std::f64::consts::PI;
    let c = (r * r - major * major).sqrt();
    let s = |a: f64| 0.5 * (a * (r * r - a * a).max(0.0).sqrt() + r * r * (a / r).det_asin());
    let volume = PI * (major * major * c + r * r * c - c.det_powi(3) / 3.0 + 2.0 * major * s(c)) + 4.0 * PI * major * (s(r) - s(c));
    (volume, 2.0 * PI * r * (major * (-major / r).det_acos() + c))
}

/// A spindle torus (major radius below the minor, its tube across its axis) as a pin's end: the
/// apple's part from the cylinder at z = 0 up over the tube's top and down to where the tube
/// meets the axis, a pole in a dimple ([`pin_end`], with the cylinder's side and its disc).
/// Major 1, minor 2 (the tube meets the axis at z = √3: V = 3√3π + 8π²/3, area
/// 4π(2π/3 + √3)), written as a TOROIDAL_SURFACE (as SolidWorks writes it) and as the schema's
/// DEGENERATE_TOROIDAL_SURFACE, its apple selected; with a seam to the pole, and with the
/// circle at z = 0 its one bound (the reader adds the seam).
#[test]
fn spindle_torus_pin_tip_imports_whole() {
    use std::f64::consts::PI;
    let s3 = 3f64.sqrt();
    let (volume, area) = pin_with_cylinder(1.0, 2.0);
    assert!(rel(volume, 18.0 * PI + 3.0 * s3 * PI + 8.0 * PI * PI / 3.0) < 1e-12 && rel(area, 21.0 * PI + 4.0 * PI * (2.0 * PI / 3.0 + s3)) < 1e-12);
    for torus in ["#5=TOROIDAL_SURFACE('',#4,1.,2.);", "#5=DEGENERATE_TOROIDAL_SURFACE('',#4,1.,2.,.T.);"] {
        for (seam, warnings) in [(true, &[][..]), (false, &["solid 'Pin': 1 seam edges added to faces that wind around their surface"][..])] {
            let t = torus_capped_cylinder(torus, 1.0, 2.0, Tip::Pole { apex: s3, seam });
            assert_closed_measures(&t, volume, area, warnings, false);
        }
    }
}

/// [`pin_end`] on its cylinder from z = -2 ([`torus_capped_cylinder`]): its volume and area.
fn pin_with_cylinder(major: f64, minor: f64) -> (f64, f64) {
    use std::f64::consts::PI;
    let (v, a) = pin_end(major, minor);
    let outer = major + minor;
    (v + 2.0 * PI * outer * outer, a + 4.0 * PI * outer + PI * outer * outer)
}

/// #40001: a barrel 30 long between two flats of radius 9, its side a torus whose tube (radius
/// sqrt 241) is wider than its ring (5), the torus's axis leaning by `lean` rad off the circles'. The
/// circles lie within 5e-7 of it and the file states 1e-5. From a lean of about 5e-8 the trim of the
/// lower circle ran across the seam's line at both its ends, was cut at neither, and the side was
/// left out, in the directions here at 5e-8 and 1e-7. The side is read at every lean.
///
/// By hand, with w² = 241 − z²: the volume is π ∫ (5 + w)² dz from −15 to 15,
/// π (750 + 10 (60 + 241 asin(15 / sqrt 241)) + 7230 − 2250).
#[test]
fn a_barrel_whose_torus_leans_a_hair_keeps_its_side() {
    use std::f64::consts::PI;
    let tube = 241.0_f64.sqrt();
    let volume = PI * (5730.0 + 10.0 * (60.0 + 241.0 * (15.0 / tube).det_asin()));
    for lean in [0.0, 1e-8, 5e-8, 1e-7, 2e-7] {
        for towards in [18.4_f64, 200.0] {
            let (c, s) = (towards.to_radians().det_cos(), towards.to_radians().det_sin());
            let (up, down, x) = ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
            let mut w = Entities::default();
            let rims = [0.0, 30.0].map(|z| {
                let v = w.vertex([9.0, 0.0, z]);
                let a = w.axis([0.0, 0.0, z], up, x);
                let circle = w.add(format!("CIRCLE('',#{a},9.0)"));
                w.add(format!("EDGE_CURVE('',#{v},#{v},#{circle},.T.)"))
            });
            let a = w.axis([0.0, 0.0, 15.0], [lean * c, lean * s, 1.0], x);
            let torus = w.add(format!("TOROIDAL_SURFACE('',#{a},5.0,{tube:?})"));
            let bounds = [(rims[0], "T"), (rims[1], "F")].map(|(e, way)| {
                let o = w.add(format!("ORIENTED_EDGE('',*,*,#{e},.{way}.)"));
                let l = w.add(format!("EDGE_LOOP('',(#{o}))"));
                w.add(format!("FACE_BOUND('',#{l},.T.)"))
            });
            let side = w.add(format!("ADVANCED_FACE('',(#{},#{}),#{torus},.T.)", bounds[0], bounds[1]));
            let mut faces = vec![side];
            for (z, normal, edge, way) in [(0.0, down, rims[0], false), (30.0, up, rims[1], true)] {
                let a = w.axis([0.0, 0.0, z], normal, x);
                let plane = w.add(format!("PLANE('',#{a})"));
                faces.push(w.face(&[(edge, way)], plane));
            }
            let text = w.solid(&faces).replace("LENGTH_MEASURE(1.E-3)", "LENGTH_MEASURE(1.E-5)");
            let case = format!("a lean of {lean:e} towards {towards} degrees");
            let imp = step_import(&text).unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(imp.bodies.len(), 1, "{case}: {:?}", imp.warnings);
            let body = &imp.bodies[0];
            assert!(body.closed, "{case}: {:?}", imp.warnings);
            assert_eq!(body.face_origin.len(), 3, "{case}: {:?}", imp.warnings);
            let m = measure(&body.body).unwrap_or_else(|e| panic!("{case}: {e}"));
            assert!(rel(m.volume, volume) < 1e-9, "{case}: volume {} for {volume}", m.volume);
        }
    }
}

/// A nearly round pin end as SolidWorks writes it: a spindle torus of major radius 0.005 and
/// minor 0.345 on a cylinder of radius 0.35, its apple's part in two halves (u in [0, π] and
/// [π, 2π]) between the meridians at u = 0 and π, which meet at an apex vertex written at the
/// tube's top, z = 0.345: 3.6e-5 mm above the pole (z = √(0.345² − 0.005²)), in a file of
/// uncertainty 1e-5 mm. The meridians end 1.7e-6 rad short of the pole, where the tube's
/// circle about the axis is 1.2e-6 mm across: a pole to within the uncertainty, so each half's
/// loop jumps from one meridian to the other there. Volume and area as [`pin_end`].
#[test]
fn nearly_round_spindle_torus_pin_end_in_halves_imports_whole() {
    let (major, minor) = (0.005, 0.345);
    let outer = major + minor;
    let mut t = String::from(HEAD);
    t += "#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',(0.,0.,1.));\n#3=DIRECTION('',(1.,0.,0.));\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n";
    // The torus's angle from 45° below X: the halves are u in [π/4, 5π/4] and [5π/4, 9π/4] on
    // it, three quarters of its NURBS form each, the meridians two apart.
    t += "#88=DIRECTION('',(0.7071067811865476,-0.7071067811865476,0.));\n#89=AXIS2_PLACEMENT_3D('',#1,#2,#88);\n";
    t += &format!("#5=TOROIDAL_SURFACE('',#89,{major:.16},{minor:.16});\n#6=CYLINDRICAL_SURFACE('',#4,{outer:.16});\n");
    t += "#7=CARTESIAN_POINT('',(0.,0.,-2.));\n#8=AXIS2_PLACEMENT_3D('',#7,#2,#3);\n#9=PLANE('',#8);\n";
    t += &format!(
        "#13=CARTESIAN_POINT('',({outer:.16},0.,-2.));\n#14=VERTEX_POINT('',#13);\n#15=CARTESIAN_POINT('',({outer:.16},0.,0.));\n#16=VERTEX_POINT('',#15);\n"
    );
    t += &format!(
        "#65=CARTESIAN_POINT('',({:.16},0.,0.));\n#66=VERTEX_POINT('',#65);\n#17=CARTESIAN_POINT('',(0.,0.,{minor:.16}));\n#18=VERTEX_POINT('',#17);\n",
        -outer
    );
    t += &format!("#19=CIRCLE('',#8,{outer:.16});\n#20=EDGE_CURVE('',#14,#14,#19,.T.);\n#21=CIRCLE('',#4,{outer:.16});\n");
    t += "#22=EDGE_CURVE('',#16,#66,#21,.T.);\n#67=EDGE_CURVE('',#66,#16,#21,.T.);\n#25=VECTOR('',#2,1.);\n#26=LINE('',#13,#25);\n#27=EDGE_CURVE('',#14,#16,#26,.T.);\n";
    // The meridians, each angle from -Z: at u = 0 about (major, 0, 0) towards X (axis -Y); at
    // u = π about (-major, 0, 0) towards -X (axis +Y).
    t += "#82=DIRECTION('',(0.,0.,-1.));\n";
    t += &format!(
        "#28=CARTESIAN_POINT('',({major:.16},0.,0.));\n#29=DIRECTION('',(0.,-1.,0.));\n#30=AXIS2_PLACEMENT_3D('',#28,#29,#82);\n#31=CIRCLE('',#30,{minor:.16});\n#32=EDGE_CURVE('',#16,#18,#31,.T.);\n"
    );
    t += &format!(
        "#80=CARTESIAN_POINT('',({:.16},0.,0.));\n#81=DIRECTION('',(0.,1.,0.));\n#83=AXIS2_PLACEMENT_3D('',#80,#81,#82);\n#84=CIRCLE('',#83,{minor:.16});\n#85=EDGE_CURVE('',#66,#18,#84,.T.);\n",
        -major
    );
    t += "#40=ORIENTED_EDGE('',*,*,#20,.F.);\n#41=EDGE_LOOP('',(#40));\n#42=FACE_OUTER_BOUND('',#41,.T.);\n#43=ADVANCED_FACE('',(#42),#9,.F.);\n";
    t += "#44=ORIENTED_EDGE('',*,*,#20,.T.);\n#45=ORIENTED_EDGE('',*,*,#27,.T.);\n#46=ORIENTED_EDGE('',*,*,#67,.F.);\n#47=ORIENTED_EDGE('',*,*,#22,.F.);\n#48=ORIENTED_EDGE('',*,*,#27,.F.);\n";
    t += "#49=EDGE_LOOP('',(#44,#45,#46,#47,#48));\n#50=FACE_OUTER_BOUND('',#49,.T.);\n#51=ADVANCED_FACE('',(#50),#6,.T.);\n";
    t += "#52=ORIENTED_EDGE('',*,*,#22,.T.);\n#53=ORIENTED_EDGE('',*,*,#85,.T.);\n#54=ORIENTED_EDGE('',*,*,#32,.F.);\n#55=EDGE_LOOP('',(#52,#53,#54));\n#56=FACE_OUTER_BOUND('',#55,.T.);\n#57=ADVANCED_FACE('',(#56),#5,.T.);\n";
    t += "#58=ORIENTED_EDGE('',*,*,#67,.T.);\n#59=ORIENTED_EDGE('',*,*,#32,.T.);\n#60=ORIENTED_EDGE('',*,*,#85,.F.);\n#61=EDGE_LOOP('',(#58,#59,#60));\n#62=FACE_OUTER_BOUND('',#61,.T.);\n#63=ADVANCED_FACE('',(#62),#5,.T.);\n";
    t += "#64=CLOSED_SHELL('',(#43,#51,#57,#63));\n#86=MANIFOLD_SOLID_BREP('Pin',#64);\n#87=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#86),#70);\n";
    t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))").replace("LENGTH_MEASURE(1.E-6)", "LENGTH_MEASURE(1.E-5)");
    t += TAIL;
    let (volume, area) = pin_with_cylinder(major, minor);
    // The part passes SMLib's check (#17706, fixed by #17856: the check measured the apex
    // against the far pole).
    assert_closed_measures(&t, volume, area, &[], false);
    // The check's verdict is backed by proved gaps: each meridian lies on both torus halves within
    // a certified 1e-8 (edge tolerance 5e-6), and the apex's exact distance to the torus,
    // √(major² + minor²) − minor = 3.62e-5, is inside its vertex tolerance.
    let imp = step_import(&t).unwrap();
    let body = &imp.bodies[0].body;
    let (rec, sm) = (body.record(), body.smlib().unwrap());
    // Record order: faces 0 plane, 1 cylinder, 2 and 3 the torus halves (their surface is held as a NURBS).
    let torus = [2usize, 3];
    let apex = rec.vertices.iter().position(|v| v.point == [0.0, 0.0, minor]).unwrap();
    let meridians: Vec<usize> = (0..rec.edges.len()).filter(|&e| rec.edges[e].vertices.contains(&(apex as u32))).collect();
    assert_eq!(meridians.len(), 2);
    for &e in &meridians {
        let edge = &rec.edges[e];
        for &f in &torus {
            let b = sm.curve_face_gap_bound(edge.nurbs.as_deref().unwrap_or(&edge.curve), edge.interval, f, 1e-9).unwrap().unwrap();
            assert!(b < 1e-8 && b < edge.tolerance, "edge {e} face {f}: {b}");
        }
    }
    let gap = (major * major + minor * minor).sqrt() - minor; // exact to ~1e-17
    assert!((gap - 3.62299817e-5).abs() < 1e-12 && rec.vertices[apex].tolerance > gap * (1.0 + 1e-9));
}

/// The lemon of a spindle torus (the tube's part across the axis: a closed surface with a pole
/// at each end), one face bounded by its meridian used both ways, written with a negative major
/// radius (-1, minor 2: the tube's centre on the other side of the axis, as some writers have
/// it) and as the schema's DEGENERATE_TOROIDAL_SURFACE with its lemon selected (major radius 1,
/// where the lemon is the tube's far side, R + r cos v < 0, and the surface's normal
/// ∂S/∂u × ∂S/∂v points into it: `same_sense` .F.). Its radius at height z is √(4 − z²) − 1
/// for |z| ≤ √3: V = π∫(5 − z² − 2√(4 − z²)) dz = π(6√3 − 8π/3); area
/// 2π∫_{−π/3}^{π/3}(2 cos v − 1)·2 dv = 4π(2√3 − 2π/3).
#[test]
fn spindle_torus_lemon_with_a_negative_major_radius_imports_whole() {
    use std::f64::consts::PI;
    let s3 = 3f64.sqrt();
    for (torus, sense) in [("#5=TOROIDAL_SURFACE('',#4,-1.,2.);", "T"), ("#5=DEGENERATE_TOROIDAL_SURFACE('',#4,1.,2.,.F.);", "F")] {
        let mut t = String::from(HEAD);
        t += "#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',(0.,0.,1.));\n#3=DIRECTION('',(1.,0.,0.));\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n";
        t += torus;
        // The meridian at u = 0: the circle about (-1, 0, 0) from v = -π/3 to π/3, angle from X
        // towards Z (its axis -Y).
        t += &format!(
            "\n#6=CARTESIAN_POINT('',(0.,0.,{:.16}));\n#7=VERTEX_POINT('',#6);\n#8=CARTESIAN_POINT('',(0.,0.,{s3:.16}));\n#9=VERTEX_POINT('',#8);\n",
            -s3
        );
        t += "#10=CARTESIAN_POINT('',(-1.,0.,0.));\n#11=DIRECTION('',(0.,-1.,0.));\n#12=AXIS2_PLACEMENT_3D('',#10,#11,#3);\n#13=CIRCLE('',#12,2.);\n#14=EDGE_CURVE('',#7,#9,#13,.T.);\n";
        t += "#15=ORIENTED_EDGE('',*,*,#14,.T.);\n#16=ORIENTED_EDGE('',*,*,#14,.F.);\n#17=EDGE_LOOP('',(#15,#16));\n#18=FACE_OUTER_BOUND('',#17,.T.);\n";
        t += &format!("#19=ADVANCED_FACE('',(#18),#5,.{sense}.);\n");
        t += "#20=CLOSED_SHELL('',(#19));\n#21=MANIFOLD_SOLID_BREP('Lemon',#20);\n#22=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#21),#70);\n";
        t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        t += TAIL;
        assert_closed_measures(&t, PI * (6.0 * s3 - 8.0 * PI / 3.0), 4.0 * PI * (2.0 * s3 - 2.0 * PI / 3.0), &[], false);
    }
}

/// The part of a quarter disc (centre (2, 0), radius 1) turned about Z, bounded by the tube's
/// inner upper quarter (the arc from the top over to the axis side), the cylinder of radius 2
/// under the top, and the flat ring below, with the tube written as a SURFACE_OF_REVOLUTION of a
/// rational B-spline circle (what some writers make of a torus): the face's tube angles run
/// from 90 to 180 degrees, past its profile's own parameter range (0 to 1), which the face's
/// range on the form must not be taken for. V = 2π(2 − 4/(3π))(π/4).
#[test]
fn torus_written_as_a_revolution_of_a_spline_circle_imports_whole() {
    use std::f64::consts::PI;
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let mut t = String::from(HEAD);
    t += "#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',(0.,0.,1.));\n#3=DIRECTION('',(1.,0.,0.));\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n";
    t += "#7=CARTESIAN_POINT('',(2.,0.,0.));\n#8=DIRECTION('',(0.,-1.,0.));\n#9=AXIS2_PLACEMENT_3D('',#7,#8,#3);\n";
    // The profile: the tube's circle from (3, 0, 0) towards +Z, four rational quarter arcs.
    let points = [(3., 0.), (3., 1.), (2., 1.), (1., 1.), (1., 0.), (1., -1.), (2., -1.), (3., -1.), (3., 0.)];
    for (i, (x, z)) in points.iter().enumerate() {
        t += &format!("#{}=CARTESIAN_POINT('',({x:.1},0.,{z:.1}));\n", 101 + i);
    }
    t += "#100=(BOUNDED_CURVE()B_SPLINE_CURVE(2,(#101,#102,#103,#104,#105,#106,#107,#108,#109),.UNSPECIFIED.,.U.,.U.)B_SPLINE_CURVE_WITH_KNOTS((3,2,2,2,3),(0.,0.25,0.5,0.75,1.),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()";
    t += &format!("RATIONAL_B_SPLINE_CURVE((1.,{w:.16},1.,{w:.16},1.,{w:.16},1.,{w:.16},1.))REPRESENTATION_ITEM(''));\n");
    t += "#110=AXIS1_PLACEMENT('',#1,#2);\n#5=SURFACE_OF_REVOLUTION('',#100,#110);\n#6=CYLINDRICAL_SURFACE('',#4,2.);\n";
    t += "#10=CARTESIAN_POINT('',(2.,0.,1.));\n#11=VERTEX_POINT('',#10);\n#12=VERTEX_POINT('',#7);\n#13=CARTESIAN_POINT('',(1.,0.,0.));\n#14=VERTEX_POINT('',#13);\n";
    t += "#16=CARTESIAN_POINT('',(0.,0.,1.));\n#17=AXIS2_PLACEMENT_3D('',#16,#2,#3);\n#18=CIRCLE('',#17,2.);\n#19=EDGE_CURVE('',#11,#11,#18,.T.);\n";
    t += "#20=CIRCLE('',#4,2.);\n#21=EDGE_CURVE('',#12,#12,#20,.T.);\n#22=CIRCLE('',#4,1.);\n#23=EDGE_CURVE('',#14,#14,#22,.T.);\n";
    t += "#24=VECTOR('',#2,1.);\n#25=LINE('',#7,#24);\n#26=EDGE_CURVE('',#12,#11,#25,.T.);\n#30=CIRCLE('',#9,1.);\n#31=EDGE_CURVE('',#11,#14,#30,.T.);\n";
    t += "#50=ORIENTED_EDGE('',*,*,#21,.T.);\n#51=ORIENTED_EDGE('',*,*,#26,.T.);\n#52=ORIENTED_EDGE('',*,*,#19,.F.);\n#53=ORIENTED_EDGE('',*,*,#26,.F.);\n";
    t += "#54=EDGE_LOOP('',(#50,#51,#52,#53));\n#55=FACE_OUTER_BOUND('',#54,.T.);\n#56=ADVANCED_FACE('',(#55),#6,.T.);\n";
    t += "#40=DIRECTION('',(0.,0.,-1.));\n#41=AXIS2_PLACEMENT_3D('',#1,#40,#3);\n#42=PLANE('',#41);\n";
    t += "#43=ORIENTED_EDGE('',*,*,#21,.F.);\n#44=EDGE_LOOP('',(#43));\n#45=FACE_OUTER_BOUND('',#44,.T.);\n";
    t += "#46=ORIENTED_EDGE('',*,*,#23,.T.);\n#47=EDGE_LOOP('',(#46));\n#48=FACE_BOUND('',#47,.T.);\n#49=ADVANCED_FACE('',(#45,#48),#42,.T.);\n";
    t += "#60=ORIENTED_EDGE('',*,*,#19,.T.);\n#61=ORIENTED_EDGE('',*,*,#31,.T.);\n#62=ORIENTED_EDGE('',*,*,#23,.F.);\n#63=ORIENTED_EDGE('',*,*,#31,.F.);\n";
    t += "#64=EDGE_LOOP('',(#60,#61,#62,#63));\n#65=FACE_OUTER_BOUND('',#64,.T.);\n#66=ADVANCED_FACE('',(#65),#5,.T.);\n";
    t += "#70=CLOSED_SHELL('',(#56,#49,#66));\n#71=MANIFOLD_SOLID_BREP('Quarter',#70);\n#72=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#71),#80);\n";
    t += &context(80, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    // The area: the ring π(4 − 1), the cylinder 2π·2·1, and the tube 2π∫(2 + cos v)dv over
    // [π/2, π] = 2π(π − 1).
    let volume = 2.0 * PI * (2.0 - 4.0 / (3.0 * PI)) * (PI / 4.0);
    let ring = PI * 3.0;
    let wall = 2.0 * PI * 2.0;
    let tube = 2.0 * PI * (PI - 1.0);
    assert_closed_measures(&t, volume, ring + wall + tube, &[], false);
}

/// A wire of rectangular section (radius 2 to 3, 0.5 high) wound two turns round the Z axis, rising
/// one pitch a turn: a thread's flank. Its outer and inner walls are cylinder strips two turns
/// long, each bounded by two helices (cubic B-splines, one Bezier arc every 15 degrees) and two
/// lines along the axis, which a face of at most a turn cannot hold; its top and bottom are ruled
/// B-spline surfaces between the helices, its ends planes. The reader once clamped a strip's box
/// to a turn, which put its edges 4 mm off the form it made ("an edge lies 3.9 mm off the face's
/// surface"); the strips now import on forms of two turns and the solid closes.
/// V = h(R² − r²)/2·4π; the walls R·h·4π and r·h·4π, the ends 2(R − r)h, and the ruled faces
/// 4π∫√(c² + ρ²)dρ over r to R (c = pitch/2π) between them.
#[test]
fn a_face_winding_two_turns_round_its_cylinder_imports_whole() {
    use std::f64::consts::TAU;
    let (outer, inner, pitch, height, turns) = (3.0f64, 2.0f64, 1.0f64, 0.5f64, 2usize);
    let rise = pitch / TAU;
    let arcs = turns * 24;
    let step = TAU * turns as f64 / arcs as f64;
    let top = pitch * turns as f64;
    let mut t = String::from(HEAD);
    t += "#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',(0.,0.,1.));\n#3=DIRECTION('',(1.,0.,0.));\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n";
    t += "#5=CYLINDRICAL_SURFACE('',#4,3.);\n#6=CYLINDRICAL_SURFACE('',#4,2.);\n";
    // The control points of the helix of `radius` from angle 0 at height `lift`.
    let controls = |radius: f64, lift: f64| -> Vec<[f64; 3]> {
        let point = |angle: f64| [radius * angle.det_cos(), radius * angle.det_sin(), rise * angle + lift];
        let slope = |angle: f64| [-radius * angle.det_sin(), radius * angle.det_cos(), rise];
        let mut points = vec![point(0.0)];
        for k in 0..arcs {
            let (a, b) = (k as f64 * step, (k + 1) as f64 * step);
            let (pa, pb, ta, tb) = (point(a), point(b), slope(a), slope(b));
            points.push(std::array::from_fn(|i| pa[i] + step / 3.0 * ta[i]));
            points.push(std::array::from_fn(|i| pb[i] - step / 3.0 * tb[i]));
            points.push(pb);
        }
        points
    };
    let mults: Vec<String> = (0..=arcs).map(|k| if k == 0 || k == arcs { "4" } else { "3" }.to_string()).collect();
    let knots: Vec<String> = (0..=arcs).map(|k| format!("{:.16}", k as f64 / arcs as f64)).collect();
    let mut next = 1000;
    // A helix as a curve: its points, then the curve over them.
    let mut helix = |t: &mut String, radius: f64, lift: f64| {
        let first = next;
        for c in controls(radius, lift) {
            *t += &format!("#{next}=CARTESIAN_POINT('',({:.16},{:.16},{:.16}));\n", c[0], c[1], c[2]);
            next += 1;
        }
        let list: Vec<String> = (first..next).map(|i| format!("#{i}")).collect();
        *t += &format!(
            "#{next}=B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.);\n",
            list.join(","),
            mults.join(","),
            knots.join(",")
        );
        next += 1;
        next - 1
    };
    let (outer_low, outer_high) = (helix(&mut t, outer, 0.0), helix(&mut t, outer, height));
    let (inner_low, inner_high) = (helix(&mut t, inner, 0.0), helix(&mut t, inner, height));
    // The surface ruled from the helix of the inner radius to the one of the outer at `lift`.
    let mut ruled = |t: &mut String, lift: f64| {
        let mut rows = Vec::new();
        for (p, q) in controls(inner, lift).iter().zip(controls(outer, lift)) {
            let mut pair = Vec::new();
            for c in [*p, q] {
                *t += &format!("#{next}=CARTESIAN_POINT('',({:.16},{:.16},{:.16}));\n", c[0], c[1], c[2]);
                pair.push(format!("#{next}"));
                next += 1;
            }
            rows.push(format!("({})", pair.join(",")));
        }
        *t += &format!(
            "#{next}=B_SPLINE_SURFACE_WITH_KNOTS('',3,1,({}),.UNSPECIFIED.,.F.,.F.,.F.,({}),(2,2),({}),(0.,1.),.UNSPECIFIED.);\n",
            rows.join(","),
            mults.join(","),
            knots.join(",")
        );
        next += 1;
        next - 1
    };
    let (bottom_surface, top_surface) = (ruled(&mut t, 0.0), ruled(&mut t, height));
    // Vertices: from 10 the outer ones (low start, high start, low end, high end), from 20 the inner.
    for (base, radius) in [(10, outer), (20, inner)] {
        for (i, z) in [0.0, height, top, top + height].into_iter().enumerate() {
            t += &format!(
                "#{}=CARTESIAN_POINT('',({radius:.16},0.,{z:.16}));\n#{}=VERTEX_POINT('',#{});\n",
                base + 2 * i,
                base + 2 * i + 1,
                base + 2 * i
            );
        }
    }
    t += "#30=VECTOR('',#2,1.);\n#31=DIRECTION('',(1.,0.,0.));\n#32=VECTOR('',#31,1.);\n";
    t += "#33=LINE('',#10,#30);\n#34=LINE('',#14,#30);\n#35=LINE('',#20,#30);\n#36=LINE('',#24,#30);\n";
    t += "#37=LINE('',#20,#32);\n#38=LINE('',#22,#32);\n#39=LINE('',#24,#32);\n#40=LINE('',#26,#32);\n";
    // Edges 41 to 44 the helices (outer low, outer high, inner low, inner high), 45 to 48 the
    // lines up the axis (outer start, outer end, inner start, inner end), 49 to 52 the radial lines
    // (bottom start, top start, bottom end, top end).
    t += &format!(
        "#41=EDGE_CURVE('',#11,#15,#{outer_low},.T.);\n#42=EDGE_CURVE('',#13,#17,#{outer_high},.T.);\n#43=EDGE_CURVE('',#21,#25,#{inner_low},.T.);\n#44=EDGE_CURVE('',#23,#27,#{inner_high},.T.);\n"
    );
    t += "#45=EDGE_CURVE('',#11,#13,#33,.T.);\n#46=EDGE_CURVE('',#15,#17,#34,.T.);\n#47=EDGE_CURVE('',#21,#23,#35,.T.);\n#48=EDGE_CURVE('',#25,#27,#36,.T.);\n";
    t += "#49=EDGE_CURVE('',#21,#11,#37,.T.);\n#50=EDGE_CURVE('',#23,#13,#38,.T.);\n#51=EDGE_CURVE('',#25,#15,#39,.T.);\n#52=EDGE_CURVE('',#27,#17,#40,.T.);\n";
    // An edge's uses: 101 + 2·(edge − 41) along it, the next one against it.
    for e in 41..=52 {
        let o = 101 + 2 * (e - 41);
        t += &format!("#{o}=ORIENTED_EDGE('',*,*,#{e},.T.);\n#{}=ORIENTED_EDGE('',*,*,#{e},.F.);\n", o + 1);
    }
    let (along, against) = (|e: usize| 101 + 2 * (e - 41), |e: usize| 102 + 2 * (e - 41));
    // The planes at the wire's start (facing -y) and end (facing +y).
    t += "#60=DIRECTION('',(0.,-1.,0.));\n#61=AXIS2_PLACEMENT_3D('',#1,#60,#31);\n#62=PLANE('',#61);\n";
    t += &format!(
        "#63=CARTESIAN_POINT('',(0.,0.,{top:.16}));\n#64=DIRECTION('',(0.,1.,0.));\n#65=AXIS2_PLACEMENT_3D('',#63,#64,#31);\n#66=PLANE('',#65);\n"
    );
    // Each face: its surface, whether its normal is the surface's, and its loop.
    let faces = [
        (5, true, [along(41), along(46), against(42), against(45)]),
        (6, false, [along(47), along(44), against(48), against(43)]),
        (bottom_surface, true, [along(43), along(51), against(41), against(49)]),
        (top_surface, false, [along(50), along(42), against(52), against(44)]),
        (62, true, [along(49), along(45), against(50), against(47)]),
        (66, true, [along(48), along(52), against(46), against(51)]),
    ];
    let mut shell = Vec::new();
    for (i, (surface, same_sense, uses)) in faces.into_iter().enumerate() {
        let n = 200 + 10 * i;
        let list: Vec<String> = uses.iter().map(|u| format!("#{u}")).collect();
        let sense = if same_sense { ".T." } else { ".F." };
        t += &format!(
            "#{n}=EDGE_LOOP('',({}));\n#{}=FACE_OUTER_BOUND('',#{n},.T.);\n#{}=ADVANCED_FACE('',(#{}),#{surface},{sense});\n",
            list.join(","),
            n + 1,
            n + 2,
            n + 1
        );
        shell.push(format!("#{}", n + 2));
    }
    t += &format!(
        "#300=CLOSED_SHELL('',({}));\n#301=MANIFOLD_SOLID_BREP('Wire',#300);\n#302=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#301),#310);\n",
        shell.join(",")
    );
    t += &context(310, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    let angle = TAU * turns as f64;
    let c = pitch / TAU;
    let ruled_area = |r: f64| 0.5 * (r * (r * r + c * c).sqrt() + c * c * (r + (r * r + c * c).sqrt()).det_ln());
    let volume = height * (outer * outer - inner * inner) / 2.0 * angle;
    let area = (outer + inner) * height * angle + 2.0 * (outer - inner) * height + 2.0 * angle * (ruled_area(outer) - ruled_area(inner));
    // Each Bezier arc of a helix runs inside its circle, by r(1 − cos h − θ·sin h/4) at its middle
    // (θ = 15°, h = θ/2): 3.666e-5 mm on the outer wall, 2.444e-5 on the inner, where the file
    // states 1e-6. The four helix edges are raised to twice the gap the reader proves, the widest
    // on the outer wall. Samples at sixteenths of an edge land on every third knot, where the
    // helix is on its circle, and found no gap (#17740).
    let (theta, h) = (TAU / 24.0, TAU / 48.0);
    let sag = outer * (1.0 - h.det_cos() - theta * h.det_sin() / 4.0);
    let imp = step_import(&t).unwrap();
    let note = imp.warnings.first().cloned().unwrap_or_default();
    let most: f64 = note
        .strip_prefix("solid 'Wire': 4 edges lie off their faces' surfaces (up to ")
        .and_then(|rest| rest.split_once(" mm, the edge from "))
        .filter(|(_, rest)| rest.ends_with(": their tolerances cover the gaps"))
        .map(|(gap, _)| gap)
        .and_then(|v| v.parse().ok())
        .unwrap_or(f64::NAN);
    // The note gives the gap itself, in three digits: the sag, less its rounding, to 1 % over.
    assert!((sag * 0.999..sag * 1.01).contains(&most), "{note:?}: the sag is {sag:e}");
    // SMLib's check fails the part as the reader makes it (#17706): the import says so.
    assert_closed_measures(&t, volume, area, &[&note], true);
}

/// No warning that a face was left out or that the solid came in as surfaces.
fn no_face_lost(imp: &StepImport) {
    assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("as surfaces")), "{:?}", imp.warnings);
}

/// A cylinder (radius 5, 10 high) whose bottom rim is a closed rational B-spline circle starting
/// at (5, 0, 0), its one vertex half way round at (−5, 0, 0), on a knot. The rim was read from the
/// curve's own start, its vertex 10 mm off both ends, and the wall and the bottom were left out
/// (#16930: a thread's end loop as some writers make it). The edge is the whole curve started at
/// its vertex now, and the solid closes. V = 250π, A = 150π.
#[test]
fn a_closed_edge_whose_vertex_is_half_way_round_its_spline_imports_whole() {
    use std::f64::consts::PI;
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let mut t = String::from(HEAD);
    t += "#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',(0.,0.,1.));\n#3=DIRECTION('',(1.,0.,0.));\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n";
    t += "#5=CYLINDRICAL_SURFACE('',#4,5.);\n#6=CARTESIAN_POINT('',(0.,0.,10.));\n#7=AXIS2_PLACEMENT_3D('',#6,#2,#3);\n#8=PLANE('',#7);\n";
    t += "#9=DIRECTION('',(0.,0.,-1.));\n#10=AXIS2_PLACEMENT_3D('',#1,#9,#3);\n#11=PLANE('',#10);\n";
    let points = [(5., 0.), (5., 5.), (0., 5.), (-5., 5.), (-5., 0.), (-5., -5.), (0., -5.), (5., -5.), (5., 0.)];
    for (i, (x, y)) in points.iter().enumerate() {
        t += &format!("#{}=CARTESIAN_POINT('',({x:.1},{y:.1},0.));\n", 101 + i);
    }
    t += "#100=(BOUNDED_CURVE()B_SPLINE_CURVE(2,(#101,#102,#103,#104,#105,#106,#107,#108,#109),.UNSPECIFIED.,.T.,.U.)B_SPLINE_CURVE_WITH_KNOTS((3,2,2,2,3),(0.,0.25,0.5,0.75,1.),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()";
    t += &format!("RATIONAL_B_SPLINE_CURVE((1.,{w:.16},1.,{w:.16},1.,{w:.16},1.,{w:.16},1.))REPRESENTATION_ITEM(''));\n");
    t += "#20=CARTESIAN_POINT('',(5.,0.,10.));\n#21=VERTEX_POINT('',#20);\n#22=VERTEX_POINT('',#105);\n";
    t += "#23=CIRCLE('',#7,5.);\n#24=EDGE_CURVE('',#21,#21,#23,.T.);\n#25=EDGE_CURVE('',#22,#22,#100,.T.);\n";
    t += "#30=ORIENTED_EDGE('',*,*,#24,.F.);\n#31=EDGE_LOOP('',(#30));\n#32=FACE_BOUND('',#31,.T.);\n";
    t += "#33=ORIENTED_EDGE('',*,*,#25,.T.);\n#34=EDGE_LOOP('',(#33));\n#35=FACE_BOUND('',#34,.T.);\n#36=ADVANCED_FACE('',(#32,#35),#5,.T.);\n";
    t += "#40=ORIENTED_EDGE('',*,*,#24,.T.);\n#41=EDGE_LOOP('',(#40));\n#42=FACE_OUTER_BOUND('',#41,.T.);\n#43=ADVANCED_FACE('',(#42),#8,.T.);\n";
    t += "#50=ORIENTED_EDGE('',*,*,#25,.F.);\n#51=EDGE_LOOP('',(#50));\n#52=FACE_OUTER_BOUND('',#51,.T.);\n#53=ADVANCED_FACE('',(#52),#11,.T.);\n";
    t += "#60=CLOSED_SHELL('',(#36,#43,#53));\n#61=MANIFOLD_SOLID_BREP('Rod',#60);\n#62=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#61),#70);\n";
    t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    let imp = step_import(&t).unwrap();
    no_face_lost(&imp);
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, 250.0 * PI) < 1e-3, "volume {}", m.volume);
    assert!(rel(m.area, 150.0 * PI) < 1e-3, "area {}", m.area);
}

/// `thread_crest_band` (tests/step-regressions): a thread's crest as some writers make it (a cap
/// screw's major-diameter cylinder, #16930). One cylinder face (radius 3) runs from a circle at
/// z = 3 down to the thread, whose groove (a quarter turn wide) winds two turns from its open end
/// at z = 0 up to its cap at z = 2. The face's second loop runs along the bottom rim three
/// quarters round, up one helix two turns, across the groove's cap and down the other helix: it
/// reaches every angle more than once, so no angle about the axis was clear for the seam joining
/// the two loops, and the face was left out ("a band whose other loops leave its seam no angle").
/// The seam now runs from where the groove's cap starts straight up to the circle, the first loop
/// that ruling meets. The face is the band less the groove, a parallelogram a quarter turn wide
/// and two turns high when the cylinder is unrolled: A = 3(2π·3 − (π/2)·2) = 15π.
#[test]
fn a_band_whose_loop_winds_round_its_cylinder_more_than_once_gets_its_seam() {
    let imp = step_import(include_str!("../../../../tests/step-regressions/thread_crest_band.step")).unwrap();
    no_face_lost(&imp);
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    let want = 15.0 * std::f64::consts::PI;
    assert!(rel(m.area, want) < 1e-3, "area {} vs {want}", m.area);
}

/// The cube's bottom and side use separate STEP edges on the same segment. Its topology is
/// open, but merging the duplicate edges recovers the whole unit cube before shell validation.
/// The repair is reported; it must not label the resulting solid as surfaces.
#[test]
fn a_shell_the_sewing_closes_has_no_incomplete_import_note() {
    let cube = cube_entities();
    let edge = "#400=ORIENTED_EDGE('',*,*,#323,.F.);";
    assert!(cube.contains(edge));
    let mut t = String::from(HEAD);
    t += &cube.replacen(edge, "#400=ORIENTED_EDGE('',*,*,#800,.F.);", 1);
    // Edge #323 runs from vertex #213 to #210 on line #303. Give just its bottom-face
    // use a distinct identity, leaving its geometry and all six faces unchanged.
    t += "#800=EDGE_CURVE('',#213,#210,#303,.T.);\n";
    t += &context(10, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += "#9=ADVANCED_BREP_SHAPE_REPRESENTATION('Box',(#101),#10);\n";
    t += TAIL;
    let imp = step_import(&t).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let closed = &imp.bodies[0];
    assert!(closed.closed && !closed.body.is_surface(), "{:?}", imp.warnings);
    assert!(closed.refused.is_none(), "{:?}", closed.refused);
    assert!(imp.warnings.iter().any(|w| w.contains("1 edges the file writes twice")), "{:?}", imp.warnings);
    let m = measure(&closed.body).unwrap();
    assert_eq!(m.faces, 6);
    // Sewing coincident edges changes no geometry: the unit cube has volume 1 mm³.
    assert!(rel(m.volume, 1.0) < 1e-9, "volume {}", m.volume);
    assert!(m.notes.iter().all(|n| !n.contains("imported as surfaces") && !n.contains("faces left out")), "{:?}", m.notes);
}

/// A solid whose shell the file leaves open (a unit cube written without its top face, as a
/// MANIFOLD_SOLID_BREP of a CLOSED_SHELL) was refused as a whole when sewing its faces did not
/// close it. It is now read as one sheet with all five of its faces, which share the edges they
/// do (12 minus the 4 of the top face are each used twice, the top's 4 once).
#[test]
fn an_open_shell_the_sewing_leaves_open_is_read_as_a_sheet_with_all_its_faces() {
    let cube = cube_entities();
    assert!(cube.contains("#431,"), "the cube's top face");
    let mut t = String::from(HEAD);
    t += &cube.replacen("#431,", "", 1);
    t += &context(10, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += "#9=ADVANCED_BREP_SHAPE_REPRESENTATION('Box',(#101),#10);\n";
    t += TAIL;
    let imp = step_import(&t).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let open = &imp.bodies[0];
    // The sewing leaves the shell open, so it comes in as surfaces and says so.
    assert!(open.body.is_surface() && !open.closed, "{:?}", imp.warnings);
    assert!(imp.warnings.iter().any(|w| w.contains("imported as surfaces") && w.contains("not closed")), "{:?}", imp.warnings);
    assert_eq!((open.file_faces, open.body.face_count()), (5, 5), "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("left out")), "{:?}", imp.warnings);
    // Five unit faces, each once.
    assert!(rel(measure(&open.body).unwrap().area, 5.0) < 1e-9, "{}", measure(&open.body).unwrap().area);
}

/// A box of 20 × 10 × 10 mm written as its two halves' ten outside faces and, at `place` of
/// them, the face at x = 10 that divides it: loose faces of one CLOSED_SHELL, each with vertices
/// and edges of its own. The second value is the dividing face's entity.
fn box_with_a_dividing_face(place: Option<usize>) -> (String, Option<u64>) {
    type Face = ([[f64; 3]; 4], [f64; 3]);
    // A half from x = `a` to `b`: its four sides and its end at `end`, corners counter-clockwise
    // seen from outside.
    let half = |a: f64, b: f64, end: f64| -> Vec<Face> {
        let end_face = if end == a {
            ([[a, 0.0, 0.0], [a, 0.0, 10.0], [a, 10.0, 10.0], [a, 10.0, 0.0]], [-1.0, 0.0, 0.0])
        } else {
            ([[b, 0.0, 0.0], [b, 10.0, 0.0], [b, 10.0, 10.0], [b, 0.0, 10.0]], [1.0, 0.0, 0.0])
        };
        vec![
            end_face,
            ([[a, 0.0, 0.0], [b, 0.0, 0.0], [b, 0.0, 10.0], [a, 0.0, 10.0]], [0.0, -1.0, 0.0]),
            ([[a, 10.0, 0.0], [a, 10.0, 10.0], [b, 10.0, 10.0], [b, 10.0, 0.0]], [0.0, 1.0, 0.0]),
            ([[a, 0.0, 0.0], [a, 10.0, 0.0], [b, 10.0, 0.0], [b, 0.0, 0.0]], [0.0, 0.0, -1.0]),
            ([[a, 0.0, 10.0], [b, 0.0, 10.0], [b, 10.0, 10.0], [a, 10.0, 10.0]], [0.0, 0.0, 1.0]),
        ]
    };
    let mut faces = half(0.0, 10.0, 0.0);
    faces.extend(half(10.0, 20.0, 20.0));
    if let Some(at) = place {
        faces.insert(at, ([[10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [10.0, 10.0, 10.0], [10.0, 0.0, 10.0]], [1.0, 0.0, 0.0]));
    }
    let list = |v: [f64; 3]| format!("({:?},{:?},{:?})", v[0], v[1], v[2]);
    let mut t = String::from(HEAD);
    let mut used = Vec::new();
    for (i, (corners, normal)) in faces.iter().enumerate() {
        // Face i's entities are #(100 (i + 1)) on.
        let id = 100 * (i + 1);
        let along = |k: usize| {
            let (p, q) = (corners[k], corners[(k + 1) % 4]);
            let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
            // (an edge runs along one axis, so its length is its one step)
            let length = d.iter().map(|c| c.abs()).sum::<f64>();
            d.map(|c| c / length)
        };
        for (k, corner) in corners.iter().enumerate() {
            let (point, vertex, next) = (id + k, id + 10 + k, id + 10 + (k + 1) % 4);
            t += &format!("#{point}=CARTESIAN_POINT('',{});\n#{vertex}=VERTEX_POINT('',#{point});\n", list(*corner));
            t += &format!("#{}=DIRECTION('',{});\n#{}=VECTOR('',#{},1.);\n", id + 20 + k, list(along(k)), id + 30 + k, id + 20 + k);
            t += &format!(
                "#{}=LINE('',#{point},#{});\n#{}=EDGE_CURVE('',#{vertex},#{next},#{},.T.);\n",
                id + 40 + k,
                id + 30 + k,
                id + 50 + k,
                id + 40 + k
            );
            t += &format!("#{}=ORIENTED_EDGE('',*,*,#{},.T.);\n", id + 60 + k, id + 50 + k);
        }
        t += &format!("#{}=EDGE_LOOP('',(#{},#{},#{},#{}));\n", id + 70, id + 60, id + 61, id + 62, id + 63);
        t += &format!("#{}=FACE_OUTER_BOUND('',#{},.T.);\n#{}=DIRECTION('',{});\n", id + 71, id + 70, id + 72, list(*normal));
        t += &format!("#{}=AXIS2_PLACEMENT_3D('',#{id},#{},#{});\n#{}=PLANE('',#{});\n", id + 73, id + 72, id + 20, id + 74, id + 73);
        t += &format!("#{}=ADVANCED_FACE('',(#{}),#{},.T.);\n", id + 75, id + 71, id + 74);
        used.push(format!("#{}", id + 75));
    }
    t += &format!("#20=CLOSED_SHELL('',({}));\n#21=MANIFOLD_SOLID_BREP('Halves',#20);\n", used.join(","));
    t += &context(10, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += "#9=ADVANCED_BREP_SHAPE_REPRESENTATION('Halves',(#21),#10);\n";
    t += TAIL;
    (t, place.map(|at| 100 * (at as u64 + 1) + 75))
}

/// #41762: a face that divides a solid in two was dropped by the sewing that closes the solid,
/// and nothing said so. Wherever it stands in the file it is now in the body or named, by the
/// import and by the body itself. The box is 20 · 10 · 10 = 2000 mm³ with 2 (200 + 200 + 100) =
/// 1000 mm² outside, the dividing face 100 mm².
#[test]
fn a_dividing_face_of_a_solid_is_kept_or_named_wherever_it_stands() {
    let mut solids = 0;
    for place in 0..=10 {
        let (t, divider) = box_with_a_dividing_face(Some(place));
        let divider = divider.unwrap();
        let imp = step_import(&t).unwrap_or_else(|e| panic!("place {place}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "place {place}: {:?}", imp.warnings);
        let made = &imp.bodies[0];
        let m = measure(&made.body).unwrap();
        let named = format!("left out: face #{divider}: ");
        let lost = imp.report.issues.iter().filter(|i| i.kind == IssueKind::FaceLeftOut).collect::<Vec<_>>();
        if made.closed {
            solids += 1;
            assert!(rel(m.volume, 2000.0) < 1e-9 && rel(m.area, 1000.0) < 1e-9, "place {place}: {} mm³, {} mm²", m.volume, m.area);
            assert!(lost.len() == 1 && lost[0].faces == 1 && lost[0].detail.contains(&named), "place {place}: {lost:?}");
            assert!(m.notes.iter().any(|n| n.contains(&named)), "place {place}: {:?}", m.notes);
        } else {
            assert!(rel(m.area, 1100.0) < 1e-9 && lost.is_empty(), "place {place}: {} mm², {lost:?}", m.area);
        }
    }
    assert!(solids > 0, "a place where the other faces are sewn into the solid");
    // The same faces without the dividing one: a solid, with nothing left out.
    let imp = step_import(&box_with_a_dividing_face(None).0).unwrap();
    assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, 2000.0) < 1e-9 && !m.notes.iter().any(|n| n.contains("left out")), "{} mm³, {:?}", m.volume, m.notes);
    assert!(!imp.warnings.iter().any(|w| w.contains("left out")), "{:?}", imp.warnings);
}

/// Booleans and blends build the same body every time, so an export is byte-identical from
/// run to run (an export once listed a boolean's faces in hash order of their addresses). The
/// tee of oracle 35 with its rolling-ball fillet round the junction.
#[test]
fn tee_fillet_exports_byte_identical() {
    let main = cylinder(Vec3::new(-40.0, 0.0, 0.0), Vec3::X, 15.0, 80.0).unwrap();
    let branch = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 35.0).unwrap();
    let export = || {
        let tee = boolean(&main, &branch, BoolOp::Union).unwrap().unwrap();
        let f = fillet(&tee, &[Vec3::new(0.0, 10.0, 125f64.sqrt())], 3.0).unwrap();
        step_export(&[&f], "tee").unwrap()
    };
    let first = export();
    for _ in 0..2 {
        assert!(export() == first, "export differs between runs");
    }
}

/// A plate with a hole glued to its mirror image: the faces split at the mirror plane and the
/// hole's B-spline halves are written as one plane or one cylinder each, as other systems
/// count them.
#[test]
fn glued_halves_export_as_whole_faces() {
    let half = Region2 {
        outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 40.0), Vec2::new(0.0, 40.0)]),
        holes: vec![Loop2::circle(Vec2::new(15.0, 20.0), 4.0).reversed()],
    };
    let right = extrude(&Plane::XY, &[half], 0.0, 10.0).unwrap().pop().unwrap();
    let left = crate::transform_matrix(&right, [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]).unwrap();
    let b = boolean(&right, &left, BoolOp::Union).unwrap().unwrap();
    let text = step_export(&[&b], "t").unwrap();
    assert!(!text.contains("B_SPLINE_SURFACE"), "{text}");
    assert_eq!(text.matches("CYLINDRICAL_SURFACE(").count(), 2);
    let imp = round_trip(&b);
    // Box sides and caps (6) and two holes.
    assert_eq!(imp.bodies[0].file_faces, 8);
}

/// A slot plate with a round on its top outline (issue #612): every surface the file writes is
/// bounded by its face, whatever kind it is written as. The rounds' sheets once reached far past
/// their edges, and a reader bounding the part by its surfaces saw a 60 mm part as 130 mm long.
/// Read back, the part has its exact volume.
#[test]
fn rounded_slot_exports_cylinders() {
    use solidcore_record::Seg2;
    use std::f64::consts::{FRAC_PI_2, PI};
    let outer = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(10.0, -10.0), b: Vec2::new(50.0, -10.0) },
            Seg2::Arc { center: Vec2::new(50.0, 0.0), radius: 10.0, start: -FRAC_PI_2, sweep: PI },
            Seg2::Line { a: Vec2::new(50.0, 10.0), b: Vec2::new(10.0, 10.0) },
            Seg2::Arc { center: Vec2::new(10.0, 0.0), radius: 10.0, start: FRAC_PI_2, sweep: PI },
        ],
    };
    let plate = extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 4.0).unwrap().pop().unwrap();
    let edges = [Vec3::new(30.0, -10.0, 4.0), Vec3::new(30.0, 10.0, 4.0), Vec3::new(0.0, 0.0, 4.0), Vec3::new(60.0, 0.0, 4.0)];
    let b = fillet(&plate, &edges, 1.0).unwrap();
    let text = step_export(&[&b], "t").unwrap();
    // No point of the file (control points and surface placements included) lies outside the part.
    let imp = round_trip(&b);
    for line in text.lines().filter(|l| l.contains("CARTESIAN_POINT")) {
        let Some(xyz) = line.split("((").nth(1).and_then(|r| r.split("))").next()) else { continue };
        let x: f64 = xyz.split(',').next().unwrap().trim().parse().unwrap();
        assert!((-1e-6..=60.0 + 1e-6).contains(&x), "{line}");
    }
    // The volume analytically: the plate less the round's corner section swept along the edges
    // (Pappus: the section's centroid runs 0.2234 r inside the edge round the arcs).
    let section = 1.0 - PI / 4.0;
    let centroid = (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI));
    let want = (800.0 + PI * 100.0) * 4.0 - section * (80.0 + std::f64::consts::TAU * (10.0 - centroid));
    assert!(rel(measure(&imp.bodies[0].body).unwrap().volume, want) < 1e-3);
}

/// A slot plate rounded along its top and bottom outlines, with a ramp cut across one end
/// (issue #1198): every surface the file writes is cut down to its face, so nothing reaches past
/// the part's ends (the rounds' sheets once reached 35 mm past both, and readers bounding the part
/// by its surfaces saw a 60 mm part as 130 mm long), and the part reads back whole.
#[test]
fn ramp_cut_slot_exports_sheets_bounded_by_their_faces() {
    use solidcore_record::Seg2;
    use std::f64::consts::{FRAC_PI_2, PI};
    let outer = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(10.0, -10.0), b: Vec2::new(50.0, -10.0) },
            Seg2::Arc { center: Vec2::new(50.0, 0.0), radius: 10.0, start: -FRAC_PI_2, sweep: PI },
            Seg2::Line { a: Vec2::new(50.0, 10.0), b: Vec2::new(10.0, 10.0) },
            Seg2::Arc { center: Vec2::new(10.0, 0.0), radius: 10.0, start: FRAC_PI_2, sweep: PI },
        ],
    };
    let plate = extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 4.0).unwrap().pop().unwrap();
    let outline = |z: f64| [Vec3::new(30.0, -10.0, z), Vec3::new(30.0, 10.0, z), Vec3::new(0.0, 0.0, z), Vec3::new(60.0, 0.0, z)];
    let rounded = fillet(&fillet(&plate, &outline(4.0), 1.0).unwrap(), &outline(0.0), 1.0).unwrap();
    // The ramp: from the top at x = 40 down to z = 2 past the end, across the whole width.
    let side = Plane::new(Vec3::new(0.0, -6.0, 0.0), Vec3::X, Vec3::Z).unwrap();
    let ramp =
        Region2 { outer: Loop2::polygon(&[Vec2::new(40.0, 4.0), Vec2::new(62.0, 2.0), Vec2::new(62.0, 6.0), Vec2::new(40.0, 6.0)]), holes: vec![] };
    let tool = extrude(&side, &[ramp], -12.0, 0.0).unwrap().pop().unwrap();
    let b = boolean(&rounded, &tool, BoolOp::Cut).unwrap().unwrap();
    let text = step_export(&[&b], "t").unwrap();
    // No point of the file (control points and placements included) lies past the part's ends.
    for line in text.lines().filter(|l| l.contains("CARTESIAN_POINT")) {
        let Some(xyz) = line.split("((").nth(1).and_then(|r| r.split("))").next()) else { continue };
        let x: f64 = xyz.split(',').next().unwrap().trim().parse().unwrap();
        assert!((-1e-6..=60.0 + 1e-6).contains(&x), "{line}");
    }
    let imp = round_trip(&b);
    assert_eq!(imp.bodies.len(), 1);
    assert!(rel(measure(&imp.bodies[0].body).unwrap().volume, measure(&b).unwrap().volume) < 1e-4);
}

/// A countersink cut into a plate (issue #612): the cone is a tapered extrusion of a disc, a
/// B-spline sheet per half, written as one CONICAL_SURFACE face (the sheets reached below the
/// plate).
#[test]
fn countersink_exports_one_cone() {
    use std::f64::consts::FRAC_PI_4;
    let plate = box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 4.0)).unwrap();
    // A 90° countersink, radius 4 at the top face, down from 1 mm above it to radius 1.8, and the
    // 2 mm drill through.
    let disc = Region2 { outer: Loop2::circle(Vec2::ZERO, 5.0), holes: vec![] };
    let cone = crate::extrude_tapered(&Plane::XY.offset(5.0), &disc, 3.2, -1.0, -FRAC_PI_4, crate::DraftCorner::default()).unwrap();
    let drill = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 2.0, 6.0).unwrap();
    let b = boolean(&boolean(&plate, &cone, BoolOp::Cut).unwrap().unwrap(), &drill, BoolOp::Cut).unwrap().unwrap();
    let text = step_export(&[&b], "t").unwrap();
    assert!(!text.contains("B_SPLINE_SURFACE"), "{text}");
    assert_eq!(text.matches("CONICAL_SURFACE(").count(), 1, "{text}");
    assert_eq!(text.matches("CYLINDRICAL_SURFACE(").count(), 1, "{text}");
    let imp = round_trip(&b);
    // Six box faces, the countersink and the drill.
    assert_eq!(imp.bodies[0].file_faces, 8);
}

/// Knot multiplicities are checked before anything is expanded: 1,000,000 knots of multiplicity
/// 64 against two control points asked for a 500 MB vector (20,000,000 for 10 GB) only to reject
/// it afterwards, and an allocation failure aborts the process where an error does not. A knot
/// above degree + 1 is refused on its own; knots each within it are refused by their sum.
#[test]
fn knot_multiplicities_are_checked_before_they_are_expanded() {
    let curve = |n: usize, mult: usize| {
        let knots: Vec<String> = (0..n).map(|i| format!("{i}.")).collect();
        let mults: Vec<String> = std::iter::repeat_n(mult.to_string(), n).collect();
        format!(
            "{HEAD}#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=CARTESIAN_POINT('',(1.,0.,0.));\n\
             #3=B_SPLINE_CURVE_WITH_KNOTS('',1,(#1,#2),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.);\n{TAIL}",
            mults.join(","),
            knots.join(",")
        )
    };
    let read = |text: &str| {
        let ex = p21::parse(text).unwrap();
        solidcore_step::read::Reader::new(&ex, Default::default()).curve(3).map(|_| ())
    };
    // These diagnostics come from the checks before expansion; wall-clock time depends on CI load.
    // Test change (#32001): 1,000,000 entries on 2 points of degree 1 are longer than
    // 2 + 1 + 1 = 4, so both reads stop before any multiplicity is converted.
    for mult in [64, 2] {
        let error = read(&curve(1_000_000, mult)).unwrap_err();
        assert!(error.contains("too many knots for the control points"), "{error}");
    }
    // Lists short enough to reach the multiplicity and sum checks (2 + 2 + 2 is 6, not 4).
    let error = read(&curve(2, 64)).unwrap_err();
    assert!(error.contains("bad knot multiplicity"), "{error}");
    let error = read(&curve(3, 2)).unwrap_err();
    assert!(error.contains("knot multiplicities do not match"), "{error}");
    // A degree-1 curve with two control points needs exactly four knot values.
    assert!(read(&curve(2, 2)).is_ok());
    assert!(read(&curve(4, 1)).is_ok());
    assert!(read(&curve(2, 3)).is_err());
}

/// One `ADVANCED_FACE` may list any number of bounds, and each one clones its edge handles into
/// a new wire that the face extent then samples. A face naming the same loop a million times
/// held 1e11 handles.
#[test]
fn faces_with_too_many_bounds_are_refused() {
    let good = step_export(&[&box_solid(Vec3::ZERO, Vec3::new(5.0, 5.0, 5.0)).unwrap()], "t").unwrap();
    // One extra face on the cube's shell, listing its outer bound 100,001 times: one more than a
    // face may have.
    let bounds = std::iter::repeat_n("#900001", 100_001).collect::<Vec<_>>().join(",");
    let mut extra = format!("#900000=ADVANCED_FACE('',({bounds}),#900010,.T.);\n");
    extra += "#900001=FACE_OUTER_BOUND('',#900002,.T.);\n#900002=EDGE_LOOP('',(#900003));\n";
    extra += "#900003=ORIENTED_EDGE('',*,*,#900004,.T.);\n#900004=EDGE_CURVE('',#900005,#900005,#900007,.T.);\n";
    extra += "#900005=VERTEX_POINT('',#900006);\n#900006=CARTESIAN_POINT('',(0.,0.,0.));\n";
    extra += "#900007=LINE('',#900006,#900008);\n#900008=VECTOR('',#900009,1.);\n#900009=DIRECTION('',(1.,0.,0.));\n";
    extra += "#900010=PLANE('',#900011);\n#900011=AXIS2_PLACEMENT_3D('',#900006,#900012,#900009);\n#900012=DIRECTION('',(0.,0.,1.));\n";
    let text =
        good.replacen("CLOSED_SHELL('',(", "CLOSED_SHELL('',(#900000,", 1).replacen("ENDSEC;\nEND-ISO", &format!("{extra}ENDSEC;\nEND-ISO"), 1);

    let start = std::time::Instant::now();
    let imp = step_import(&text).unwrap();
    assert!(imp.warnings.iter().any(|w| w.contains("face #900000 with 100001 bounds")), "{:?}", imp.warnings);
    assert!(start.elapsed() < std::time::Duration::from_secs(10), "took {:?}", start.elapsed());
}

/// A solid over the size limit comes in without its faces of more than 10,000 loops (the top and
/// bottom of a plate with many thousands of holes), each named with why, as before such faces were
/// read; a face with 10,000 loops is not left out for them (#8873).
#[test]
fn a_solid_over_the_size_limit_leaves_out_its_faces_of_very_many_holes() {
    let cube = step_export(&[&box_solid(Vec3::ZERO, Vec3::new(5.0, 5.0, 5.0)).unwrap()], "t").unwrap();
    let too_large = "portable B-rep: the file is valid but too large: 4000001 items, cap 4000000";
    // The cube's shell with one more face: a disc of radius 200 at z = 50 with holes of diameter 1.
    let with_disc = |loops: usize| {
        let mut extra = String::from("#900000=DIRECTION('',(0.,0.,1.));\n#900001=DIRECTION('',(1.,0.,0.));\n");
        let mut bounds = Vec::new();
        for i in 0..loops {
            let [at, frame, circle, start, vertex, edge, used, ring, bound] = std::array::from_fn(|k| 900_010 + 10 * i + k);
            // The outline first, then the holes on a 2 mm grid.
            let (x, y, r, name, sense) = match i.checked_sub(1) {
                None => (0.0, 0.0, 200.0, "FACE_OUTER_BOUND", ".T."),
                Some(k) => (2.0 * (k % 100) as f64 - 99.0, 2.0 * (k / 100) as f64 - 99.0, 0.5, "FACE_BOUND", ".F."),
            };
            extra += &format!("#{at}=CARTESIAN_POINT('',({x:?},{y:?},50.));\n#{frame}=AXIS2_PLACEMENT_3D('',#{at},#900000,#900001);\n");
            extra += &format!("#{circle}=CIRCLE('',#{frame},{r:?});\n#{start}=CARTESIAN_POINT('',({:?},{y:?},50.));\n", x + r);
            extra += &format!("#{vertex}=VERTEX_POINT('',#{start});\n#{edge}=EDGE_CURVE('',#{vertex},#{vertex},#{circle},.T.);\n");
            extra += &format!("#{used}=ORIENTED_EDGE('',*,*,#{edge},{sense});\n#{ring}=EDGE_LOOP('',(#{used}));\n#{bound}={name}('',#{ring},.T.);\n");
            bounds.push(format!("#{bound}"));
        }
        extra += &format!("#900003=PLANE('',#900011);\n#900002=ADVANCED_FACE('',({}),#900003,.T.);\nENDSEC;\nEND-ISO", bounds.join(","));
        cube.replacen("CLOSED_SHELL('',(", "CLOSED_SHELL('',(#900002,", 1).replacen("ENDSEC;\nEND-ISO", &extra, 1)
    };
    let left_out = |text: &str| {
        let ex = solidcore_step::p21::parse(text).unwrap();
        let item = ex.entities.iter().find(|(_, e)| e.name() == "MANIFOLD_SOLID_BREP").map(|(id, _)| *id).unwrap();
        parallel::refused_part(&ex, item, too_large)
    };
    let (faces, why) = left_out(&with_disc(10_001)).unwrap();
    assert_eq!(faces, 6);
    assert!(matches!(why.as_slice(), [w] if w.contains("face #900002 with 10001 loops") && w.contains("more than the 4000000 points")), "{why:?}");
    // Beside it a face that can't be read is left out too, with its own reason.
    let bad = with_disc(10_001).replacen("CLOSED_SHELL('',(", "CLOSED_SHELL('',(#900004,", 1);
    let bad = bad.replacen("ENDSEC;\nEND-ISO", "#900004=ADVANCED_FACE('',(#900018),$,.T.);\nENDSEC;\nEND-ISO", 1);
    let (faces, why) = left_out(&bad).unwrap();
    assert_eq!(faces, 6);
    assert!(why.len() == 2 && why[0].contains("face #900004") && why[1].contains("face #900002 with 10001 loops"), "{why:?}");
    // Of the cube alone, or with one loop fewer, no face is left out for its loops.
    assert_eq!(left_out(&cube), Ok((6, Vec::new())));
    let fewer = left_out(&with_disc(10_000));
    assert!(!format!("{fewer:?}").contains("10000 loops"), "{fewer:?}");
}

/// Independent boxes as one STEP file (about 3 KB a box).
/// Times making SMLib's body of a block with nine cavities read from STEP, keeping the file's
/// order of its shells ([`solidcraft_smlib::Brep::from_record_enclosing_first`]) and, alternating,
/// proving it again by casting rays ([`solidcraft_smlib::Brep::from_record`]). Run by hand, without
/// other builds running:
/// `cargo test -p solidcraft-kernel --profile ci benchmark_declared_void_order -- --ignored --nocapture`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "benchmark: run by hand"]
fn benchmark_declared_void_order() {
    let mut w = Synthetic::default();
    let block = w.voided_block([0.0, 0.0], 10, [200, 8], [4, 0]);
    let text = w.file(&[block]);
    let ex = p21::parse(&text).unwrap();
    let solid = solidcore_step::topology::read_solid_with(&ex, block, Units::default(), &solidcraft_smlib::pcurves::SmlibImportTrims).unwrap();
    assert!(solid.enclosing_shell_first);
    for run in 0..5 {
        for keep in if run % 2 == 0 { [true, false] } else { [false, true] } {
            let start = std::time::Instant::now();
            let body = if keep {
                solidcraft_smlib::Brep::from_record_enclosing_first(&solid.brep, true)
            } else {
                solidcraft_smlib::Brep::from_record(&solid.brep, true)
            }
            .unwrap();
            let elapsed = start.elapsed();
            println!(
                "STEP_BENCH keep_declared_order={keep} run={run} proven={} ms={:.1}",
                body.enclosing_shell_order_proven(),
                elapsed.as_secs_f64() * 1000.0
            );
        }
    }
}

/// A block whose top is one cubic B-spline of 4,400 x 2 control points (more than the 4096 a
/// spline held before #25446) imports whole, six faces facing out, its volume the closed form
/// of its poles' outline to within the curve's distance from it. Its orientation check is
/// bounded by a work budget (`solidcore_step`'s
/// `a_shell_with_a_net_past_4096_controls_is_oriented_within_a_work_budget`): it evaluated
/// 27,000 enclosure cells first, half the import's time.
#[test]
fn a_block_with_a_4400_point_spline_lid_imports_whole_facing_out() {
    let mut w = Synthetic::default();
    let block = w.spline_lid_block(4_400, 3, |x| 10.0 + (x / 40.0).det_sin());
    let imp = step_import(&w.file(&[block])).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    assert_eq!(imp.bodies[0].body.face_count(), 6);
    // 10 mm deep, under 10 + sin(x / 40) from 0 to 4399
    let length = 4_399.0_f64;
    let want = 10.0 * (10.0 * length + 40.0 * (1.0 - (length / 40.0).det_cos()));
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, want) < 1e-5, "volume {} vs {want}", m.volume);
}

/// A block under a B-spline top split by a cubic B-spline edge of 5,000 control points lying on
/// it ([`Synthetic::split_top_block`]). SMLib gives the edge's trim on the top as cubic Bézier
/// pieces, 3 · 4,997 + 1 = 14,992 points: the export dropped a trim past 4,096 points (the
/// record's old cap, raised to `MAX_SPLINE_CONTROLS` by #25446) and left it to the kernel, which
/// builds only straight (u, v) trims on a spline surface, so both top faces were left out ("no
/// exact p-curve of a B-spline on a spline surface") and the body came in open. Its volume does not
/// depend on the split: 50 · ∫₀¹⁰⁰ (10 + 0.003 x²) dx = 50 · (1,000 + 1,000) = 100,000 mm³. The
/// 1,368-point edge (a trim of exactly 4,096 points) imported closed before, and still does.
#[test]
fn a_spline_top_split_by_an_edge_with_a_trim_past_4096_points_imports_closed() {
    for poles in [1_368, 5_000] {
        let mut w = Synthetic::default();
        let block = w.split_top_block(poles);
        let imp = step_import(&w.file(&[block])).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{poles}: {:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|m| m.contains("left out") || m.contains("as surfaces")), "{poles}: {:?}", imp.warnings);
        let body = &imp.bodies[0];
        assert!(body.closed && !body.body.is_surface(), "{poles}: {:?}", imp.warnings);
        let m = measure(&body.body).unwrap();
        assert!(rel(m.volume, 100_000.0) < 1e-9, "{poles}: volume {} vs 100000", m.volume);
    }
}

/// The same block, its splitting edge of 5,000 control points rippled by 1 µm so that no 4,096 of
/// them hold it to within half the edge's tolerance. The edge was refused ("cannot be reduced to the
/// 4096 the record holds"), its two faces were left out and the solid with them. The volume does
/// not depend on where the top is split: 100,000 mm³ as above.
#[test]
fn a_spline_top_split_by_a_plain_edge_that_needs_its_5000_points_imports_closed() {
    let mut w = Synthetic::default();
    let block = w.rippled_split_top_block(5_000, 1e-3);
    let imp = step_import(&w.file(&[block])).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|m| m.contains("left out") || m.contains("not imported") || m.contains("as surfaces")), "{:?}", imp.warnings);
    let body = &imp.bodies[0];
    assert!(body.closed && !body.body.is_surface(), "{:?}", imp.warnings);
    assert_eq!(body.body.face_count(), 7);
    let m = measure(&body.body).unwrap();
    assert!(rel(m.volume, 100_000.0) < 1e-9, "volume {} vs 100000", m.volume);
}

/// #28105: a solid whose B-spline top is split by a rational cubic B-spline edge of 5,185 control
/// points (more than 4,096, within `MAX_SPLINE_CONTROLS = 131,072`) imports whole and closed.
/// Before the fix, `smlib::export::long_spline` rejected any rational edge spline over 4,096
/// control points when building the top faces' SMLib pcurves, dropping the solid.
#[test]
fn a_spline_top_split_by_a_rational_edge_past_4096_points_imports_closed() {
    let mut w = Synthetic::default();
    let block = w.rational_split_top_block(1_728);
    let imp = step_import(&w.file(&[block])).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|m| m.contains("left out") || m.contains("not imported") || m.contains("as surfaces")), "{:?}", imp.warnings);
    let body = &imp.bodies[0];
    assert!(body.closed && !body.body.is_surface(), "{:?}", imp.warnings);
    assert_eq!(body.body.face_count(), 7);
    let m = measure(&body.body).unwrap();
    assert!(rel(m.volume, 100_000.0) < 1e-9, "volume {} vs 100000", m.volume);
}

/// Times importing a block whose top is one B-spline surface of 4,400 x 2 control points (cubic
/// along its length, a gentle wave; [`Synthetic::spline_lid_block`]), and prints its faces,
/// volume and warnings. `SPLINE_LID_POLES` and `SPLINE_LID_DEGREE` change the net. Run by hand:
/// `cargo test -p solidcraft-kernel --release --lib benchmark_spline_lid_block -- --ignored --nocapture`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "benchmark: run by hand"]
fn benchmark_spline_lid_block() {
    let env = |name: &str, default: usize| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default);
    let (poles, degree) = (env("SPLINE_LID_POLES", 4_400), env("SPLINE_LID_DEGREE", 3));
    let mut w = Synthetic::default();
    let block = w.spline_lid_block(poles, degree, |x| 10.0 + (x / 40.0).det_sin());
    let text = w.file(&[block]);
    for run in 0..env("SPLINE_LID_RUNS", 1) {
        let start = std::time::Instant::now();
        let imp = step_import(&text);
        let elapsed = start.elapsed().as_secs_f64();
        match imp {
            Ok(imp) => {
                let faces: usize = imp.bodies.iter().map(|b| b.body.face_count()).sum();
                let volume: f64 = imp.bodies.iter().filter_map(|b| measure(&b.body).ok()).map(|m| m.volume).sum();
                println!(
                    "SPLINE_LID poles={poles} degree={degree} run={run} s={elapsed:.3} bodies={} faces={faces} volume={volume:.6} warnings={:?}",
                    imp.bodies.len(),
                    imp.warnings
                );
            }
            Err(e) => println!("SPLINE_LID poles={poles} degree={degree} run={run} s={elapsed:.3} error={e}"),
        }
    }
}

fn boxes_step(count: usize, name: &str) -> String {
    let bodies: Vec<_> = (0..count)
        .map(|i| {
            let at = Vec3::new((i % 32) as f64 * 12.0, (i / 32) as f64 * 12.0, 0.0);
            box_solid(at, at + Vec3::new(10.0, 10.0, 10.0)).unwrap()
        })
        .collect();
    step_export(&bodies.iter().collect::<Vec<_>>(), name).unwrap()
}

struct TestWatch {
    cancel_after: usize,
    reports: std::sync::atomic::AtomicUsize,
    last: std::sync::Mutex<(&'static str, usize, usize)>,
}

impl crate::watch::Watch for TestWatch {
    fn cancelled(&self) -> bool {
        self.reports.load(std::sync::atomic::Ordering::Relaxed) >= self.cancel_after
    }
    fn progress(&self, stage: &'static str, done: usize, total: usize) {
        self.reports.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *self.last.lock().unwrap() = (stage, done, total);
    }
}

#[test]
fn uncertainty_check_stops_when_the_last_reading_callback_cancels() {
    let edition = crate::Ap242Edition::Fourth;
    let text = format!(
        "ISO-10303-21;HEADER;FILE_SCHEMA(('{}'));ENDSEC;DATA;{}{TAIL}",
        edition.schema(),
        context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))")
    );
    let watch = Arc::new(TestWatch { cancel_after: 1, reports: Default::default(), last: std::sync::Mutex::new(("", 0, 0)) });
    let error = crate::watch::watching(watch.clone(), || crate::step_check_uncertainty(&text, edition)).unwrap_err();
    assert_eq!(watch.last.lock().unwrap().0, "reading");
    assert!(error.to_string().contains("cancelled"), "{error}");
    crate::step_check_uncertainty(&text, edition).unwrap();
}

#[test]
fn watched_import_reports_progress_and_stops_on_cancel_without_caching() {
    let text = boxes_step(40, "watched import");
    let watch = Arc::new(TestWatch { cancel_after: usize::MAX, reports: Default::default(), last: std::sync::Mutex::new(("", 0, 0)) });
    let imp = crate::watch::watching(watch.clone(), || step_import(&text)).unwrap();
    assert_eq!(imp.bodies.len(), 40);
    let (stage, done, total) = *watch.last.lock().unwrap();
    assert_eq!((stage, total), ("converting", 40));
    assert!(done <= total && watch.reports.load(std::sync::atomic::Ordering::Relaxed) > 1);

    // Cancelled part way: an error, no partial result, and nothing cached for the text.
    let text = boxes_step(41, "cancelled import");
    let watch = Arc::new(TestWatch { cancel_after: 3, reports: Default::default(), last: std::sync::Mutex::new(("", 0, 0)) });
    let err = crate::watch::watching(watch.clone(), || step_import_shared(&text).map(|_| ())).unwrap_err();
    assert!(err.to_string().contains("cancelled"), "{err}");
    let (_, done, _) = *watch.last.lock().unwrap();
    assert!(done < 41, "stopped before converting everything ({done})");
    // Unwatched, the same text imports in full (no cached failure or partial import).
    assert_eq!(step_import_shared(&text).unwrap().bodies.len(), 41);
    // Without a watch nothing is reported or stopped.
    assert_eq!(step_import(&boxes_step(2, "unwatched")).unwrap().bodies.len(), 2);
}

#[test]
fn large_imports_are_freed_with_their_last_user() {
    let text = boxes_step(400, "large shared import");
    assert!(text.len() > KEEP_SMALL_BYTES, "{} bytes", text.len());
    let first = step_import_shared(&text).unwrap();
    let again = step_import_shared(&text).unwrap();
    assert!(Arc::ptr_eq(&first, &again), "read once while it is in use");
    let weak = Arc::downgrade(&first);
    drop((first, again));
    assert!(weak.upgrade().is_none(), "the cache must not keep a large import alive after its design is gone");
}

/// A three-quarter turn of a rectangle about Z: planar end caps, revolved cylinders and annuli.
fn three_quarter_ring() -> Body {
    let rect =
        Region2 { outer: Loop2::polygon(&[Vec2::new(5.0, 0.0), Vec2::new(25.0, 0.0), Vec2::new(25.0, 5.0), Vec2::new(5.0, 5.0)]), holes: vec![] };
    revolve(&Plane::XZ, &[rect], Vec2::ZERO, Vec2::Y, 1.5 * std::f64::consts::PI).unwrap().pop().unwrap()
}

fn scaled(b: &Body, x: f64, y: f64, z: f64) -> Body {
    crate::transform_matrix(b, [[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0], [0.0, 0.0, 0.0, 1.0]]).unwrap()
}

/// A scale across the revolution axis that differs from the scale along it (how a shell or an
/// offset moves a revolved face) keeps the faces surfaces of revolution. The writer refused it
/// ("non-uniform scale"), and the refusal surfaced as a panic in export (robustness seeds 19, 24).
#[test]
fn revolved_faces_scaled_across_the_axis_round_trip() {
    let ring = three_quarter_ring();
    let v0 = measure(&ring).unwrap().volume;
    let b = scaled(&ring, 1.5, 1.5, 0.5);
    assert!(rel(measure(&b).unwrap().volume, v0 * 1.5 * 1.5 * 0.5) < 1e-3);
    round_trip(&b);
}

/// A transform that does not keep the faces surfaces of revolution: export may refuse the body,
/// but with an error, never a panic (the browser build aborts on any panic), and anything it does
/// write must read back as the same solid.
#[test]
fn revolved_faces_skewed_never_panic_on_export() {
    let b = scaled(&three_quarter_ring(), 1.5, 1.0, 1.0);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| step_export(&[&b], "t")));
    let Ok(r) = r else { panic!("STEP export panicked") };
    match r {
        Err(e) => assert!(e.to_string().contains("not supported yet"), "{e}"),
        Ok(_) => {
            round_trip(&b);
        }
    }
}

/// Weights of a rational quadratic full circle through nine control points.
const CIRCLE_WEIGHTS: &str = "1.,0.707106781187,1.,0.707106781187,1.,0.707106781187,1.,0.707106781187,1.";
/// Angle knots as OpenCascade writes a closed (periodic) quadratic circle: the end knots
/// appear once, so the B-spline is defined from knot 2 to knot 9 only, -π to π.
const PERIODIC_MULTS: &str = "1,2,2,2,2,2,1";
const PERIODIC_KNOTS: &str = "-4.712388980385,-3.14159265359,-1.570796326795,0.,1.570796326795,3.14159265359,4.712388980385";

/// Nine control points of a quadratic circle of radius `r` about (`x`, 0, `z`), from angle 0.
fn circle_net(first: u64, x: f64, r: f64, z: f64) -> (String, Vec<String>) {
    let (mut s, mut ids) = (String::new(), Vec::new());
    for i in 0..9u64 {
        let a = i as f64 * std::f64::consts::FRAC_PI_4;
        let q = if i % 2 == 1 { r * std::f64::consts::SQRT_2 } else { r };
        s += &format!("#{}=CARTESIAN_POINT('',({:?},{:?},{z:?}));\n", first + i, x + q * a.det_cos(), q * a.det_sin());
        ids.push(format!("#{}", first + i));
    }
    (s, ids)
}

/// A tube face of radius `r` and length `h` about the Z axis through (`x`, 0, 0), written the
/// way OpenCascade writes one: a rational degree (1, 2) B-spline surface with the periodic
/// angle knots above, bounded by its two rims and a seam. Entities from `first` on; returns
/// them and the face's id.
fn periodic_knot_tube(first: u64, x: f64, r: f64, h: f64) -> (String, u64) {
    let id = |k: u64| first + k;
    let (net0, row0) = circle_net(id(40), x, r, 0.0);
    let (net1, row1) = circle_net(id(50), x, r, h);
    let (p0, p1, v0, v1) = (id(0), id(1), id(2), id(3));
    let (c0, c1, up, down, ref_dir) = (id(4), id(5), id(6), id(7), id(8));
    let (a0, a1, rim0, rim1) = (id(9), id(10), id(11), id(12));
    let (e0, e1, along, seam_line, seam) = (id(13), id(14), id(15), id(16), id(17));
    let (o0, o1, o2, o3, lp, bound, surface, face) = (id(18), id(19), id(20), id(21), id(22), id(23), id(24), id(25));
    let mut s = net0 + &net1;
    let xr = x + r;
    s += &format!("#{p0}=CARTESIAN_POINT('',({xr:?},0.,0.));\n#{p1}=CARTESIAN_POINT('',({xr:?},0.,{h:?}));\n");
    s += &format!("#{v0}=VERTEX_POINT('',#{p0});\n#{v1}=VERTEX_POINT('',#{p1});\n");
    s += &format!("#{c0}=CARTESIAN_POINT('',({x:?},0.,0.));\n#{c1}=CARTESIAN_POINT('',({x:?},0.,{h:?}));\n");
    s += &format!("#{up}=DIRECTION('',(0.,0.,1.));\n#{down}=DIRECTION('',(0.,0.,-1.));\n#{ref_dir}=DIRECTION('',(1.,0.,0.));\n");
    s += &format!("#{a0}=AXIS2_PLACEMENT_3D('',#{c0},#{up},#{ref_dir});\n#{a1}=AXIS2_PLACEMENT_3D('',#{c1},#{down},#{ref_dir});\n");
    s += &format!("#{rim0}=CIRCLE('',#{a0},{r:?});\n#{rim1}=CIRCLE('',#{a1},{r:?});\n");
    s += &format!("#{e0}=EDGE_CURVE('',#{v0},#{v0},#{rim0},.T.);\n#{e1}=EDGE_CURVE('',#{v1},#{v1},#{rim1},.T.);\n");
    s += &format!("#{along}=VECTOR('',#{up},1.);\n#{seam_line}=LINE('',#{p0},#{along});\n#{seam}=EDGE_CURVE('',#{v0},#{v1},#{seam_line},.T.);\n");
    s += &format!(
        "#{o0}=ORIENTED_EDGE('',*,*,#{e0},.F.);\n#{o1}=ORIENTED_EDGE('',*,*,#{seam},.T.);\n#{o2}=ORIENTED_EDGE('',*,*,#{e1},.F.);\n#{o3}=ORIENTED_EDGE('',*,*,#{seam},.F.);\n"
    );
    s += &format!("#{lp}=EDGE_LOOP('',(#{o0},#{o1},#{o2},#{o3}));\n#{bound}=FACE_BOUND('',#{lp},.T.);\n");
    s += &format!(
        "#{surface}=(BOUNDED_SURFACE()B_SPLINE_SURFACE(1,2,(({}),({})),.UNSPECIFIED.,.F.,.T.,.F.)B_SPLINE_SURFACE_WITH_KNOTS((2,2),({PERIODIC_MULTS}),(0.,{:?}),({PERIODIC_KNOTS}),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE((({CIRCLE_WEIGHTS}),({CIRCLE_WEIGHTS})))REPRESENTATION_ITEM('')SURFACE());\n",
        row0.join(","),
        row1.join(","),
        h / r
    );
    s += &format!("#{face}=ADVANCED_FACE('',(#{bound}),#{surface},.T.);\n");
    (s, face)
}

/// Two such tubes far apart in one body: the body's size sets a chord tolerance coarse beside
/// the tubes, and meshing a face at it divided the surface's whole parameter box, whose
/// corners lay outside the domain. The division never converged there (#1374's recursion),
/// and the import grew by gigabytes without end. The sheet comes in as SMLib's B-rep of its two
/// faces, each the file's face (SMLib lists the seam edges in another canonical order than the
/// file, and keeps the file's own order), each a cylinder's side.
#[test]
fn periodic_knot_tube_faces_import_and_mesh() {
    let t0 = std::time::Instant::now();
    let (r, h) = (1.7, 1.5);
    let (a, fa) = periodic_knot_tube(100, 0.0, r, h);
    let (b, fb) = periodic_knot_tube(200, 700.0, r, h);
    let text = format!(
        "{HEAD}{a}{b}#1=OPEN_SHELL('',(#{fa},#{fb}));\n#2=SHELL_BASED_SURFACE_MODEL('Tubes',(#1));\n#3=SHAPE_REPRESENTATION('',(#2),$);\n{TAIL}"
    );
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let tubes = &imp.bodies[0];
    assert!(tubes.refused.is_none() && !tubes.body.is_mesh() && tubes.body.is_surface(), "{:?} {:?}", tubes.refused, imp.warnings);
    assert_eq!(tubes.face_origin, vec![fa, fb], "{:?}", imp.warnings);
    // Each face is the file's quadratic circle of radius r (corner weights √2/2 to 12 digits,
    // a radius off by under 1e-12 of r) moved straight along its axis by h: a cylinder's side,
    // 2π r h. SMLib integrates to 1e-8.
    let m = measure(&tubes.body).unwrap();
    let area = 2.0 * std::f64::consts::TAU * r * h;
    assert!(rel(m.area, area) < 1e-6, "area {} (expected {area})", m.area);
    assert_eq!(tubes.body.unmeshed_faces(), 0);
    assert!(t0.elapsed().as_secs_f64() < 60.0, "took {:?}", t0.elapsed());
}

/// An original analytic STEP patch: a 7 mm high, 0.002 radian strip on a 3 m
/// cylinder. Its explicit outer bound encloses the strip even when the surface's
/// supplied sense disagrees with the loop (#1974).
fn shallow_cylinder_patch(sense: bool, outer: bool) -> String {
    shallow_cylinder_patch_at_radius(sense, outer, 3000.0)
}

fn shallow_cylinder_patch_at_radius(sense: bool, outer: bool, r: f64) -> String {
    let (angle, h) = (6.0 / r, 7.0);
    let (x, y) = (10.0 + r * (angle.det_cos() - 1.0), r * angle.det_sin());
    let origin = 10.0 - r;
    let bound = if outer { "FACE_OUTER_BOUND" } else { "FACE_BOUND" };
    let sense = if sense { "T" } else { "F" };
    format!(
        "{HEAD}
#1=CARTESIAN_POINT('',({origin},0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=CYLINDRICAL_SURFACE('',#4,{r});
#6=CARTESIAN_POINT('',(10.,0.,0.));
#7=CARTESIAN_POINT('',({x},{y},0.));
#8=CARTESIAN_POINT('',({x},{y},{h}));
#9=CARTESIAN_POINT('',(10.,0.,{h}));
#10=VERTEX_POINT('',#6);
#11=VERTEX_POINT('',#7);
#12=VERTEX_POINT('',#8);
#13=VERTEX_POINT('',#9);
#14=CIRCLE('',#4,{r});
#15=CARTESIAN_POINT('',({origin},0.,{h}));
#16=AXIS2_PLACEMENT_3D('',#15,#2,#3);
#17=CIRCLE('',#16,{r});
#18=VECTOR('',#2,1.);
#19=LINE('',#7,#18);
#20=LINE('',#6,#18);
#21=EDGE_CURVE('',#10,#11,#14,.T.);
#22=EDGE_CURVE('',#11,#12,#19,.T.);
#23=EDGE_CURVE('',#12,#13,#17,.F.);
#24=EDGE_CURVE('',#13,#10,#20,.F.);
#25=ORIENTED_EDGE('',*,*,#21,.T.);
#26=ORIENTED_EDGE('',*,*,#22,.T.);
#27=ORIENTED_EDGE('',*,*,#23,.T.);
#28=ORIENTED_EDGE('',*,*,#24,.T.);
#29=EDGE_LOOP('',(#25,#26,#27,#28));
#30={bound}('',#29,.T.);
#31=ADVANCED_FACE('',(#30),#5,.{sense}.);
#32=OPEN_SHELL('',(#31));
#33=SHELL_BASED_SURFACE_MODEL('Strip',(#32));
#34=SHAPE_REPRESENTATION('',(#33),$);
{TAIL}"
    )
}

#[test]
fn explicit_outer_bound_keeps_shallow_cylinder_patch_trimmed() {
    for (sense, radius) in [(true, 3000.), (false, 3000.), (true, 188_980.), (false, 188_980.)] {
        let imp = step_import(&shallow_cylinder_patch_at_radius(sense, true, radius)).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        let b = &imp.bodies[0];
        assert_eq!(b.file_faces, 1);
        assert!(!b.closed);
        for mesh in [
            b.body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap(),
            b.body.mesh(&crate::MeshTolerance { chord: 0.01, angle: Some(crate::DISPLAY_ANGLE) }).unwrap(),
            b.body.mesh(&crate::MeshTolerance { chord: 0.01, angle: Some(crate::DISPLAY_ANGLE) }).unwrap(),
        ] {
            assert!(!mesh.triangles.is_empty());
            assert!(mesh.bounds().diagonal() < 10.0, "sense={sense}: {:?}", mesh.bounds());
            assert!((mesh.measure().area - 42.0).abs() < 0.01, "sense={sense}: area {}", mesh.measure().area);
            assert!(mesh.normals.iter().all(|n| n.x > 0.99), "the outer loop determines the face normal");
        }
    }
}

/// The strip's one bound, not marked outer, on a face whose same_sense runs against it: the
/// loop bounds the face and the face is turned over. Its complement is no face: the cylinder is
/// unbounded along its axis, so the loop as a hole would leave a face with no outer boundary.
#[test]
fn implicit_bound_against_its_face_sense_turns_the_face_over() {
    let imp = step_import(&shallow_cylinder_patch(false, false)).unwrap();
    assert!(imp.warnings.iter().any(|w| w.contains("1 faces turned over: their loops disagree with their same_sense")), "{:?}", imp.warnings);
    let mesh = imp.bodies[0].body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
    assert!(mesh.bounds().diagonal() < 10.0, "{:?}", mesh.bounds());
    assert!((mesh.measure().area - 42.0).abs() < 0.01, "area {}", mesh.measure().area);
    assert!(mesh.normals.iter().all(|n| n.x > 0.99), "the loop determines the face normal");
}

#[test]
fn explicit_outer_bound_crossing_a_closed_nurbs_seam_stays_trimmed() {
    // The same analytic strip, with its cylinder expressed as a rational B-spline.
    // Put the parameter seam halfway through the strip, independently of its edges.
    let mut points = String::new();
    let mut rows = Vec::new();
    let mut weights = Vec::new();
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let circle = [(1., 0., 1.), (1., 1., w), (0., 1., 1.), (-1., 1., w), (-1., 0., 1.), (-1., -1., w), (0., -1., 1.), (1., -1., w), (1., 0., 1.)];
    let (sin, cos) = 0.001_f64.det_sin_cos();
    for (i, (x, y, weight)) in circle.into_iter().enumerate() {
        let id = 1000 + i * 2;
        let (x, y) = (10.0 - 3000.0 + 3000.0 * (x * cos - y * sin), 3000.0 * (x * sin + y * cos));
        points += &format!("#{id}=CARTESIAN_POINT('',({x:.16},{y:.16},0.));\n#{}=CARTESIAN_POINT('',({x:.16},{y:.16},7.));\n", id + 1);
        rows.push(format!("(#{id},#{})", id + 1));
        weights.push(format!("({weight:.16},{weight:.16})"));
    }
    let surface = format!(
        "#5=(BOUNDED_SURFACE() B_SPLINE_SURFACE(2,1,({}),.UNSPECIFIED.,.T.,.F.,.F.) B_SPLINE_SURFACE_WITH_KNOTS((3,2,2,2,3),(2,2),(0.,1.,2.,3.,4.),(0.,1.),.UNSPECIFIED.) GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_SURFACE(({})) REPRESENTATION_ITEM('') SURFACE());",
        rows.join(","),
        weights.join(",")
    );
    for sense in [true, false] {
        let text = shallow_cylinder_patch(sense, true);
        let old = "#5=CYLINDRICAL_SURFACE('',#4,3000);";
        assert!(text.contains(old));
        let text = text.replacen(old, &surface, 1).replace(TAIL, &format!("{points}{TAIL}"));
        let imp = step_import(&text).unwrap();
        let body = &imp.bodies[0].body;
        let mesh = body.mesh(&crate::MeshTolerance { chord: 0.01, angle: Some(crate::DISPLAY_ANGLE) }).unwrap();
        assert!(!mesh.triangles.is_empty(), "{:?}", imp.warnings);
        assert!(mesh.bounds().diagonal() < 10.0, "sense={sense}: {:?}", mesh.bounds());
        assert!((mesh.measure().area - 42.0).abs() < 0.01, "sense={sense}: area {}", mesh.measure().area);
    }
}

#[test]
fn extruded_ellipse_patch_crossing_profile_seam_stays_trimmed() {
    for (sense, outer) in [(true, true), (false, true), (true, false)] {
        for radius in [9.0, 3000.0] {
            let text = shallow_cylinder_patch_at_radius(sense, outer, radius);
            let old = format!("#5=CYLINDRICAL_SURFACE('',#4,{radius});");
            let angle = 3.0 / radius;
            let surface = format!(
                "#5=SURFACE_OF_LINEAR_EXTRUSION('',#35,#18);
#35=ELLIPSE('',#36,{radius},{radius});
#36=AXIS2_PLACEMENT_3D('',#1,#2,#37);
#37=DIRECTION('',({},{},0.));",
                angle.det_cos(),
                angle.det_sin()
            );
            assert!(text.contains(&old));
            let text = text.replacen(&old, &surface, 1);
            let imported = step_import(&text).unwrap();
            // Against its loop (same_sense false) the face is turned over, and the import says so.
            // The strip is a surface model of an open shell: open by definition, with no note.
            let turned = "solid 'Strip': 1 faces turned over: their loops disagree with their same_sense";
            let want: &[&str] = if sense { &[] } else { &[turned] };
            assert_eq!(imported.warnings, want, "sense={sense}, outer={outer}, radius={radius}");
            assert_eq!(imported.bodies.len(), 1);
            let body = &imported.bodies[0].body;
            assert_eq!(imported.bodies[0].file_faces, 1);
            let plan = body.mesh_plan(&crate::MeshTolerance::chord(0.01)).unwrap();
            for mesh in [
                plan.evaluate_mesh(),
                body.mesh(&crate::MeshTolerance { chord: 0.01, angle: Some(crate::DISPLAY_ANGLE) }).unwrap(),
                body.mesh(&crate::MeshTolerance { chord: 0.01, angle: Some(crate::DISPLAY_ANGLE) }).unwrap(),
                body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap(),
            ] {
                assert!(!mesh.triangles.is_empty());
                assert!(mesh.bounds().diagonal() < 10.0, "radius={radius}, sense={sense}, outer={outer}: {:?}", mesh.bounds());
                assert!((mesh.measure().area - 42.0).abs() < 0.1, "radius={radius}, sense={sense}, outer={outer}: area {}", mesh.measure().area);
            }
        }
    }
}

/// A surface model of planar rectangular sheets standing on the z axis from (0,0,0) to (0,0,10),
/// one per `(x, y)` direction, all sharing the one `EDGE_CURVE` along the axis.
fn sheets_on_one_edge(directions: &[[f64; 2]]) -> String {
    let mut out = String::from(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','hand','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n\
#1=CARTESIAN_POINT('',(0.,0.,0.));#2=CARTESIAN_POINT('',(0.,0.,10.));#3=VERTEX_POINT('',#1);#4=VERTEX_POINT('',#2);\n\
#5=DIRECTION('',(0.,0.,1.));#6=VECTOR('',#5,1.);#7=LINE('',#1,#6);#8=EDGE_CURVE('',#3,#4,#7,.T.);#9=ORIENTED_EDGE('',*,*,#8,.T.);\n",
    );
    let mut faces = Vec::new();
    let mut id = 10;
    for [dx, dy] in directions {
        let (a, b, c, d) = (id, id + 1, id + 2, id + 3);
        // Far corners (top, bottom), their vertices, and the three edges round the shared one.
        out += &format!("#{a}=CARTESIAN_POINT('',({},{},10.));#{b}=CARTESIAN_POINT('',({},{},0.));\n", dx * 10.0, dy * 10.0, dx * 10.0, dy * 10.0);
        out += &format!("#{c}=VERTEX_POINT('',#{a});#{d}=VERTEX_POINT('',#{b});\n");
        let dir = id + 4;
        out += &format!("#{dir}=DIRECTION('',({dx:.1},{dy:.1},0.));#{}=VECTOR('',#{dir},1.);#{}=LINE('',#2,#{});\n", dir + 1, dir + 2, dir + 1);
        out += &format!("#{}=DIRECTION('',(0.,0.,-1.));#{}=VECTOR('',#{},1.);#{}=LINE('',#{a},#{});\n", dir + 3, dir + 4, dir + 3, dir + 5, dir + 4);
        out += &format!(
            "#{}=DIRECTION('',({:.1},{:.1},0.));#{}=VECTOR('',#{},1.);#{}=LINE('',#{b},#{});\n",
            dir + 6,
            -dx,
            -dy,
            dir + 7,
            dir + 6,
            dir + 8,
            dir + 7
        );
        let e = dir + 9;
        out += &format!(
            "#{e}=EDGE_CURVE('',#4,#{c},#{},.T.);#{}=EDGE_CURVE('',#{c},#{d},#{},.T.);#{}=EDGE_CURVE('',#{d},#3,#{},.T.);\n",
            dir + 2,
            e + 1,
            dir + 5,
            e + 2,
            dir + 8
        );
        let o = e + 3;
        out += &format!(
            "#{o}=ORIENTED_EDGE('',*,*,#{e},.T.);#{}=ORIENTED_EDGE('',*,*,#{},.T.);#{}=ORIENTED_EDGE('',*,*,#{},.T.);\n",
            o + 1,
            e + 1,
            o + 2,
            e + 2
        );
        // The loop runs up the shared edge, out, down and back, so its normal is (-dy, dx, 0).
        let (nx, ny) = (-dy, *dx);
        out += &format!(
            "#{}=EDGE_LOOP('',(#9,#{o},#{},#{}));#{}=FACE_OUTER_BOUND('',#{},.T.);\n#{}=DIRECTION('',({nx:.1},{ny:.1},0.));#{}=AXIS2_PLACEMENT_3D('',#1,#{},#{dir});#{}=PLANE('',#{});\n",
            o + 3,
            o + 1,
            o + 2,
            o + 4,
            o + 3,
            o + 5,
            o + 6,
            o + 5,
            o + 7,
            o + 6
        );
        out += &format!("#{}=ADVANCED_FACE('',(#{}),#{},.T.);\n", o + 8, o + 4, o + 7);
        faces.push(format!("#{}", o + 8));
        id = o + 9;
    }
    out += &format!(
        "#{id}=OPEN_SHELL('',({}));#{}=SHELL_BASED_SURFACE_MODEL('Sheets',(#{id}));\n#{}=SHAPE_REPRESENTATION('',(#{}),$);\nENDSEC;\nEND-ISO-10303-21;\n",
        faces.join(","),
        id + 1,
        id + 2,
        id + 1
    );
    out
}

/// Sheets standing on one edge, three of them (a "T"): the edge has three face uses, which an
/// open body may have, so the model is one open body with every face, not refused.
#[test]
fn a_surface_model_with_an_edge_of_three_faces_imports_as_one_open_body() {
    let imp = step_import(&sheets_on_one_edge(&[[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0]])).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let body = &imp.bodies[0].body;
    assert!(!imp.bodies[0].closed);
    assert_eq!(body.face_count(), 3);
    // Nine outer edges and the shared one, and the third use on a copy of its own: eleven.
    assert_eq!(body.edge_count(), 11);
    // The axial edges: the first two uses keep the edge, the third has the copy to itself, with
    // the same curve and the same vertices.
    let record = body.record();
    let mut uses = vec![0usize; record.edges.len()];
    for face in &record.faces {
        for l in &face.loops {
            if let solidcore_record::brep::Loop::Edges { edges } = l {
                for u in edges {
                    uses[u.edge as usize] += 1;
                }
            }
        }
    }
    let axial: Vec<usize> = (0..record.edges.len())
        .filter(|&i| {
            let e = &record.edges[i];
            e.vertices.iter().all(|&v| {
                let p = record.vertices[v as usize].point;
                p[0].abs() < 1e-9 && p[1].abs() < 1e-9
            })
        })
        .collect();
    assert_eq!(axial.len(), 2, "{axial:?}");
    let mut counts: Vec<usize> = axial.iter().map(|&i| uses[i]).collect();
    counts.sort_unstable();
    assert_eq!(counts, [1, 2]);
    assert_eq!(record.edges[axial[0]].curve, record.edges[axial[1]].curve);
    assert_eq!(record.edges[axial[0]].vertices, record.edges[axial[1]].vertices);
    // One original edge was split, once.
    assert_eq!(imp.report.split_edges, 1);
}

/// Two sheets sharing an edge, as before.
#[test]
fn a_surface_model_with_an_edge_of_two_faces_still_imports_as_one_open_body() {
    let imp = step_import(&sheets_on_one_edge(&[[1.0, 0.0], [0.0, 1.0]])).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(!imp.bodies[0].closed);
    assert_eq!(imp.bodies[0].body.face_count(), 2);
    assert_eq!(imp.report.split_edges, 0);
}

/// Parts of known shape from the step-conformance corpus (`tests/step-conformance`, generated
/// from formulas by https://github.com/dan335/step-conformance at 96f30bb, CC0 1.0):
/// each reads back with its exact volume (from the generator's own profile), its box and its
/// face count. Left out: `torus_ring` (meshes below its equator, a meshing issue for the
/// tessellation work) and the 1.4 MB `plate_900_holes`.
#[test]
fn step_conformance_parts_read_back_their_exact_shape() {
    // (file, exact volume (mm³), box (min, max), kernel faces, bodies, seam edges the reader adds
    // to the items it reads: `cylinder_twice` places one item twice)
    #[rustfmt::skip]
    let parts: [(&str, &str, f64, [f64; 6], usize, usize, usize); 17] = [
        ("cone_point", include_str!("../../../../tests/step-conformance/cone_point.step"), 1000.0 * std::f64::consts::PI, [-10.0, -10.0, 0.0, 10.0, 10.0, 30.0], 2, 1, 1),
        ("cone_point_vertex", include_str!("../../../../tests/step-conformance/cone_point_vertex.step"), 1000.0 * std::f64::consts::PI, [-10.0, -10.0, 0.0, 10.0, 10.0, 30.0], 2, 1, 1),
        ("cylinder", include_str!("../../../../tests/step-conformance/cylinder.step"), 9424.778, [-10.0, -10.0, 0.0, 10.0, 10.0, 30.0], 3, 1, 1),
        ("cylinder_inch", include_str!("../../../../tests/step-conformance/cylinder_inch.step"), 9424.778, [-10.0, -10.0, 0.0, 10.0, 10.0, 30.0], 3, 1, 1),
        ("cylinder_nurbs", include_str!("../../../../tests/step-conformance/cylinder_nurbs.step"), 9424.778, [-10.0, -10.0, 0.0, 10.0, 10.0, 30.0], 3, 1, 1),
        ("cylinder_placed", include_str!("../../../../tests/step-conformance/cylinder_placed.step"), 9424.778, [31.835, -33.165, 1.835, 65.485, 0.485, 35.485], 3, 1, 1),
        ("cylinder_seam", include_str!("../../../../tests/step-conformance/cylinder_seam.step"), 9424.778, [-10.0, -10.0, 0.0, 10.0, 10.0, 30.0], 3, 1, 0),
        ("cylinder_twice", include_str!("../../../../tests/step-conformance/cylinder_twice.step"), 18849.556, [-10.0, -10.0, 0.0, 90.0, 10.0, 30.0], 6, 2, 1),
        ("dome", include_str!("../../../../tests/step-conformance/dome.step"), 16755.161, [-20.0, -20.0, 0.0, 20.0, 20.0, 20.0], 2, 1, 1),
        ("dome_nurbs", include_str!("../../../../tests/step-conformance/dome_nurbs.step"), 16755.161, [-20.0, -20.0, 0.0, 20.0, 20.0, 20.0], 2, 1, 1),
        ("far_cylinder", include_str!("../../../../tests/step-conformance/far_cylinder.step"), 9424.778, [99990.0, -10.0, 0.0, 100010.0, 10.0, 30.0], 3, 1, 1),
        ("grooved_shaft", include_str!("../../../../tests/step-conformance/grooved_shaft.step"), 153532.251, [-10.0, -10.0, 0.0, 10.0, 10.0, 501.0], 753, 1, 0),
        ("plate_100_holes", include_str!("../../../../tests/step-conformance/plate_100_holes.step"), 71588.321, [0.0, 0.0, 0.0, 100.0, 100.0, 10.0], 110, 1, 0),
        ("sheet_disc", include_str!("../../../../tests/step-conformance/sheet_disc.step"), 193396443.755, [-1800.0, -1800.0, 0.0, 1800.0, 1800.0, 19.0], 3, 1, 1),
        ("tiny_pin", include_str!("../../../../tests/step-conformance/tiny_pin.step"), std::f64::consts::FRAC_PI_8, [-0.25, -0.25, 0.0, 0.25, 0.25, 2.0], 3, 1, 1),
        ("torus_ring_nurbs", include_str!("../../../../tests/step-conformance/torus_ring_nurbs.step"), 4934.802, [-25.0, -25.0, 0.0, 25.0, 25.0, 5.0], 2, 1, 1),
        ("washer", include_str!("../../../../tests/step-conformance/washer.step"), 3534.292, [-20.0, -20.0, 0.0, 20.0, 20.0, 3.0], 4, 1, 2),
    ];
    for (name, text, volume, bbox, faces, bodies, seams) in parts {
        let imp = step_import(text).unwrap_or_else(|e| panic!("{name}: {e}"));
        // A face that winds around its surface without a seam edge (a cone or a dome bounded by
        // its base circle alone, a cylinder by its two rims) gets one, and the import says so.
        let added: Option<usize> = imp
            .warnings
            .iter()
            .map(|w| w.strip_suffix(" seam edges added to faces that wind around their surface")?.rsplit(": ").next()?.parse::<usize>().ok())
            .sum();
        assert_eq!(added, Some(seams), "{name}: {:?}", imp.warnings);
        assert_eq!(imp.bodies.len(), bodies, "{name}");
        let (mut v, mut n) = (0.0, 0);
        let mut b = solidcraft_geom::Aabb3::EMPTY;
        for body in &imp.bodies {
            let m = measure(&body.body).unwrap_or_else(|e| panic!("{name}: {e}"));
            v += m.volume;
            n += m.faces;
            b = b.union(&m.bbox);
        }
        assert!(rel(v, volume) < 1e-3, "{name}: volume {v} vs {volume}");
        assert_eq!(n, faces, "{name}: faces");
        let [x0, y0, z0, x1, y1, z1] = bbox;
        let size = Vec3::new(x1 - x0, y1 - y0, z1 - z0).len();
        for (got, want) in [(b.min, Vec3::new(x0, y0, z0)), (b.max, Vec3::new(x1, y1, z1))] {
            assert!(got.dist(want) <= size * 1e-3, "{name}: box corner {got:?} vs {want:?}");
        }
    }
}

/// Synthetic parts (`tests/synthetic-step`, written entity by entity from formulas by
/// `tools/synthetic-step/generate.py`): shafts and washers of planes, cones, cylinders and tori
/// (their rims as circles or as rational splines), plates with through holes, blocks with a flat or
/// a bulged spline top, and one file of nine bodies, among them a box with a void and an open
/// sheet. Each body reads back under its generated name with the generator's closed-form values in
/// `truth.json`: whether it is closed, its face count, its exact box and, where the formulas give
/// one, its volume, all to 1e-6.
#[test]
fn synthetic_parts_read_back_their_formula_truth() {
    let truth: serde_json::Value = serde_json::from_str(include_str!("../../../../tests/synthetic-step/truth.json")).unwrap();
    #[rustfmt::skip]
    let files: [(&str, &str); 10] = [
        ("cr_mix_0054", include_str!("../../../../tests/synthetic-step/step/cr_mix_0054.step")),
        ("cr_mix_0076", include_str!("../../../../tests/synthetic-step/step/cr_mix_0076.step")),
        ("cr_plate_0012", include_str!("../../../../tests/synthetic-step/step/cr_plate_0012.step")),
        ("cr_plate_0014", include_str!("../../../../tests/synthetic-step/step/cr_plate_0014.step")),
        ("cr_shaft_0000", include_str!("../../../../tests/synthetic-step/step/cr_shaft_0000.step")),
        ("cr_shaft_0002", include_str!("../../../../tests/synthetic-step/step/cr_shaft_0002.step")),
        ("cr_spline_block_0020", include_str!("../../../../tests/synthetic-step/step/cr_spline_block_0020.step")),
        ("cr_spline_block_0022", include_str!("../../../../tests/synthetic-step/step/cr_spline_block_0022.step")),
        ("cr_washer_0006", include_str!("../../../../tests/synthetic-step/step/cr_washer_0006.step")),
        ("cr_washer_0008", include_str!("../../../../tests/synthetic-step/step/cr_washer_0008.step")),
    ];
    assert_eq!(truth.as_object().map(serde_json::Map::len), Some(files.len()), "truth.json lists the files below");
    for (name, text) in files {
        let imp = step_import(text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("not imported")), "{name}: {:?}", imp.warnings);
        let bodies = truth[name]["bodies"].as_array().unwrap();
        assert_eq!(imp.bodies.len(), bodies.len(), "{name}");
        for t in bodies {
            let label = t["name"].as_str().unwrap();
            let body = imp.bodies.iter().find(|b| b.name == label).unwrap_or_else(|| panic!("{name}: no body {label}"));
            assert_eq!(body.closed, !t["open"].as_bool().unwrap_or(false), "{label}: closed");
            let m = measure(&body.body).unwrap_or_else(|e| panic!("{label}: {e}"));
            assert_eq!(t["faces"], serde_json::json!(m.faces), "{label}: faces");
            let bbox: Vec<f64> = t["bbox_mm"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
            let (lo, hi) = (Vec3::new(bbox[0], bbox[1], bbox[2]), Vec3::new(bbox[3], bbox[4], bbox[5]));
            let size = hi.dist(lo);
            for (got, want) in [(m.bbox.min, lo), (m.bbox.max, hi)] {
                assert!(got.dist(want) <= size * 1e-6, "{label}: box corner {got:?} vs {want:?}");
            }
            if let Some(volume) = t["volume_mm3"].as_f64() {
                assert!(rel(m.volume, volume) < 1e-6, "{label}: volume {} vs {volume}", m.volume);
            }
        }
    }
}

/// `tiny_rounds_coarse_tolerance` (tests/step-regressions): a pin's quarter round, a corner ball
/// and a rim's quarter torus, each of radius 0.05 mm, in a file of 0.1 mm uncertainty. Every
/// face comes in with its exact area (a quarter turn of the round 1 mm long, an eighth of the
/// ball, a quarter of the torus's tube on a quarter of its ring). A collapse test that took a
/// surface thinner than the tolerance for a pole refused all three ("a face whose boundary does
/// not lie on its surface"); the step-conformance files all state 1e-6 mm or less and never met
/// it.
#[test]
fn faces_smaller_than_a_coarse_tolerance_read() {
    let text = include_str!("../../../../tests/step-regressions/tiny_rounds_coarse_tolerance.step");
    let imp = step_import(text).unwrap_or_else(|e| panic!("{e}"));
    assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("not imported")), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!(m.faces, 3);
    let (r, ring) = (0.05, 2.0);
    let half = std::f64::consts::FRAC_PI_2;
    let area = half * r + 4.0 * std::f64::consts::PI * r * r / 8.0 + half * r * (ring * half + r);
    assert!(rel(m.area, area) < 1e-3, "area {} vs {area}", m.area);
}

/// `tiny_rounds_stepped_bar` (tests/step-regressions): a stepped bar 1 mm deep with two of its
/// edges rounded 0.008 mm through 45 degrees, in a file stating 0.01 mm. The round's arcs are
/// 0.0061 mm long, and at the stated tolerance a round's loop encloses no (u, v) area, so the bar
/// came in as open surfaces. It is read again at a quarter of that arc, as one closed solid with
/// all 11 faces and the profile's area times the depth: 8 + 3.5 u - u^2 with sharp corners, where
/// u = r (sqrt 2 - 1) is the height of the middle step, less r^2 (tan(pi / 8) - pi / 8) for each
/// round.
#[test]
fn a_round_with_no_area_at_the_stated_tolerance_is_read_finer() {
    let imp = step_import(include_str!("../../../../tests/step-regressions/tiny_rounds_stepped_bar.step")).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let body = &imp.bodies[0];
    assert!(body.closed, "{:?}", imp.warnings);
    assert_eq!(body.body.face_count(), 11);
    let note = "the file states a tolerance of 0.01 mm, but at it a face with edges as short as 6.123e-3 mm encloses no area: read at 1.531e-3 mm";
    assert!(imp.warnings.iter().any(|w| w.ends_with(note)), "{:?}", imp.warnings);
    assert_eq!(crate::validation::failing_check(&body.body).unwrap(), crate::validation::Checked::Passed, "{:?}", imp.warnings);
    let r = 0.008;
    let t = std::f64::consts::SQRT_2 - 1.0;
    let u = r * t;
    let volume = 8.0 + 3.5 * u - u * u - 2.0 * r * r * (t - std::f64::consts::FRAC_PI_8);
    let m = measure(&body.body).unwrap();
    assert!(rel(m.volume, volume) < 1e-9, "volume {} vs {volume}", m.volume);
}

/// Knot insertion leaves a rational quarter-cylinder unchanged. A ball as wide as
/// the quarter-cylinder rounds its top edge into an octant of the sphere (#431).
#[test]
fn a_top_fillet_at_the_radius_of_an_imported_spline_corner_builds() {
    use std::f64::consts::{FRAC_1_SQRT_2, PI};
    use std::fmt::Write as _;

    let (cx, cy) = (300.0, 8.0);
    let block = box_solid(Vec3::new(cx - 9.0, cy - 11.0, 0.0), Vec3::new(cx + 1.0, cy + 1.0, 10.0)).unwrap();
    let rounded = fillet(&block, &[Vec3::new(cx + 1.0, cy + 1.0, 5.0)], 1.0).unwrap();
    let text = step_export(&[&rounded], "corner").unwrap();

    // The quadratic quarter-circle's three homogeneous poles are (0,1,1), (k,k,k)
    // and (1,0,1), k = cos(pi/4). Knot insertion gives each new pole by evaluating
    // the symmetric bilinear form of the original arc at two successive knots.
    let mut points = String::new();
    let mut rows = Vec::new();
    let mut weights = Vec::new();
    for (i, span) in [0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0].windows(2).enumerate() {
        let (u, v) = (span[0], span[1]);
        let a = (1.0 - u) * (1.0 - v);
        let b = FRAC_1_SQRT_2 * ((1.0 - u) * v + u * (1.0 - v));
        let c = u * v;
        let w = a + b + c;
        let (x, y) = (cx + (b + c) / w, cy + (a + b) / w);
        let top = 900000 + 2 * i;
        let bottom = top + 1;
        writeln!(points, "#{top}=CARTESIAN_POINT('',({x:?},{y:?},10.0));").unwrap();
        writeln!(points, "#{bottom}=CARTESIAN_POINT('',({x:?},{y:?},0.0));").unwrap();
        rows.push(format!("(#{top},#{bottom})"));
        weights.push(format!("({w:?},{w:?})"));
    }
    let wall = text.lines().find(|line| line.contains("=CYLINDRICAL_SURFACE(")).unwrap();
    let (id, _) = wall.split_once('=').unwrap();
    let spline = format!(
        "{id}=(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,1,({}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS((3,1,1,1,3),(2,2),(0.,0.25,0.5,0.75,1.),(0.,1.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE());",
        rows.join(","),
        weights.join(",")
    );
    let imported = step_import(&stating(&text.replace(wall, &spline), &points)).unwrap();
    let edges = [Vec3::new(cx + 1.0, cy - 5.5, 10.0), Vec3::new(cx + FRAC_1_SQRT_2, cy + FRAC_1_SQRT_2, 10.0), Vec3::new(cx - 4.5, cy + 1.0, 10.0)];
    let top = fillet(&imported.bodies[0].body, &edges, 1.0).unwrap();
    // The straight rounds remove corners of cross-section 1 - pi/4 along 10, 9 and 11 mm.
    // The meeting of the three rounds leaves a sphere octant in the quarter cylinder's top 1 mm.
    let expected = 1200.0 - 30.0 * (1.0 - PI / 4.0) - PI / 12.0;
    let actual = measure(&top).unwrap().volume;
    assert!((actual - expected).abs() < 1e-6, "{actual} vs {expected}");
}

/// `cylinder_spline_rims` (tests/step-regressions): a cylinder of radius 10 and height 5 whose
/// rims are closed rational cubic splines of two pieces, each an exact half circle, with no seam
/// edge. A piece reaching half a turn about the axis was taken to reach every angle, so the wall
/// had no angle left for its seam and was left out ("a band whose other loops leave its seam no
/// angle"), the part coming in as two discs. It reads whole, with its exact volume.
#[test]
fn a_cylinder_whose_rims_are_splines_of_two_half_circles_keeps_its_wall() {
    let text = include_str!("../../../../tests/step-regressions/cylinder_spline_rims.step");
    let imp = step_import(text).unwrap_or_else(|e| panic!("{e}"));
    assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("not imported") || w.contains("as surfaces")), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!(m.faces, 3);
    let volume = std::f64::consts::PI * 10.0 * 10.0 * 5.0;
    assert!(rel(m.volume, volume) < 1e-6, "volume {} vs {volume}", m.volume);
}

/// `cylinder_rim_off_its_wall` (tests/step-regressions): a cylinder of radius 10 and height 5
/// whose upper rim is a circle of radius 10.0002, 0.2 um outside the wall, in a file stating
/// 0.01 um; the rims' vertices are half a turn apart. The wall's seam runs from the lower vertex
/// up its ruling to the upper rim, split there 0.2 um off the cylinder, so the seam's middle is
/// 0.1 um off: held to the file's 0.01 um, the wall was left out ("a seam off its surface") and
/// the part came in as two discs. A seam is as far off as its ends are, and the part reads whole.
#[test]
fn a_cylinder_whose_rim_lies_a_little_off_its_wall_keeps_its_wall() {
    let text = include_str!("../../../../tests/step-regressions/cylinder_rim_off_its_wall.step");
    let imp = step_import(text).unwrap_or_else(|e| panic!("{e}"));
    assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("not imported") || w.contains("as surfaces")), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!(m.faces, 3);
    // Between the cylinder's volume and that of one as wide as the upper rim.
    let (low, high) = (std::f64::consts::PI * 10.0 * 10.0 * 5.0, std::f64::consts::PI * 10.0002 * 10.0002 * 5.0);
    assert!(m.volume > low * (1.0 - 1e-6) && m.volume < high * (1.0 + 1e-6), "volume {} outside {low}..{high}", m.volume);
}

/// `bar_stepped_end_sloped` (tests/step-regressions): a round bar of radius 10 and top at z = 20
/// whose lower end is two flat cuts meeting along a diameter, one 0.05 mm above the other, each
/// sloping away from the diameter by 0.05 mm per mm. The wall's lower rim is two half ellipses,
/// each one rational cubic piece going exactly half way round the axis, and the two short
/// straight edges of the step. One piece's end angle read a rounding short of half a turn, so it
/// was not halved: its arc was widened by the tolerance over its hull's distance from the axis,
/// a rounding, to the whole turn, and the wall, left no angle for its seam, was left out ("a band
/// whose other loops leave its seam no angle, and no ruling that crosses each of them once"), the
/// part coming in open. It reads whole, with its closed-form volume.
#[test]
fn a_bar_whose_stepped_end_has_sloped_half_turn_spline_rims_keeps_its_wall() {
    let text = include_str!("../../../../tests/step-regressions/bar_stepped_end_sloped.step");
    let imp = step_import(text).unwrap_or_else(|e| panic!("{e}"));
    assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("not imported") || w.contains("as surfaces")), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!(m.faces, 5);
    // The bar down to z = 0, less the half disc of the step, plus the two wedges under the slopes.
    let (r, step, slope) = (10.0_f64, 0.05, 0.05);
    let volume = std::f64::consts::PI * r * r * (20.0 - step / 2.0) + 4.0 * slope * r * r * r / 3.0;
    assert!(rel(m.volume, volume) < 1e-6, "volume {} vs {volume}", m.volume);
}

/// `cylinder_rim_two_edges_at_spline_seam` (tests/step-regressions): a cylinder of radius 10
/// about z from z = 0 up to the plane z = 20 + x / 2, whose upper rim (an ellipse, a closed
/// rational cubic spline) is two edges between two vertices 1.1 µm and 3.3 µm before the
/// spline's seam, in a file stating 0.01 mm: one from the nearer through the seam and round to
/// the farther, one the 2.2 µm between them, as another kernel writes a rim it has split a hair
/// from its curve's start (#12859). Both vertices are within the file's uncertainty of the seam,
/// so the long edge was taken for a few µm across the seam and refused ("a short edge across a
/// closed spline's seam"), and the top and the wall were left out. It reads whole: the plane
/// cuts the cylinder at a mean height of 20, so its volume is π 10² 20.
#[test]
fn a_rim_written_as_two_edges_between_two_vertices_at_its_splines_seam_keeps_its_faces() {
    let text = include_str!("../../../../tests/step-regressions/cylinder_rim_two_edges_at_spline_seam.step");
    let imp = step_import(text).unwrap_or_else(|e| panic!("{e}"));
    assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("not imported") || w.contains("as surfaces")), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    assert!(imp.bodies[0].closed && !imp.bodies[0].body.is_surface(), "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!(m.faces, 3);
    let volume = std::f64::consts::PI * 10.0 * 10.0 * 20.0;
    assert!(rel(m.volume, volume) < 1e-6, "volume {} vs {volume}", m.volume);
}

/// `tube_patch_shorter_than_its_face` (tests/step-regressions): a tube from z = -0.005 to
/// z = 10.005 whose section is the square of side 20 with each corner rounded by the parabola
/// touching its two sides at their middles (a closed quadratic B-spline), in a file stating
/// 1 µm. Its wall is a spline patch closed round the tube that runs from z = 0 to z = 10 only:
/// the face is 5 µm longer than the patch at each end, its rims and its seam's ends on the
/// patch continued, as another kernel writes a face held on a longer patch (#12859). Closing
/// the wall's loop round the patch asked whether the seam's ends are at a pole, which is refused
/// that far past the knot range ("OffRangeBeyondReach"), and the wall was left out. It reads
/// whole, the patch continued to its rims. Between a parabola's arc and the two legs of its
/// polygon lies a third of the polygon's triangle: at each corner, with legs of 10 and 10,
/// 50 / 3, four times, off the square's 400. The section is 1000 / 3, the volume that times
/// 10.01.
#[test]
fn a_tube_whose_closed_patch_is_shorter_than_its_face_keeps_its_wall() {
    let text = include_str!("../../../../tests/step-regressions/tube_patch_shorter_than_its_face.step");
    let imp = step_import(text).unwrap_or_else(|e| panic!("{e}"));
    assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("not imported") || w.contains("as surfaces")), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    assert!(imp.bodies[0].closed && !imp.bodies[0].body.is_surface(), "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!(m.faces, 3);
    let volume = 1000.0 / 3.0 * 10.01;
    assert!(rel(m.volume, volume) < 1e-6, "volume {} vs {volume}", m.volume);
}

/// `block_bore_rim_edge_without_curve` (tests/step-regressions): a 30 x 30 x 10 block with a bore
/// of radius 5 through it, in a file stating 1 µm, whose bore's top rim is three arcs of 120°, the
/// middle one an EDGE_CURVE with no curve (`$`), as one exporter writes some edges between two
/// faces. Read as a reference, the edge refused its faces ("edge geometry: expected a
/// reference") and the block came in open. Its curve is traced where the bore's cylinder meets
/// the top plane, and the block reads closed with 7 faces and the volume 30² · 10 − π 5² · 10.
/// Moving the rim's 10.47 mm (2π · 5 / 3) by up to its tolerance moves the top face's and the
/// wall's areas by at most that times its length, their volume terms (p · n / 3: 10 / 3 and 5 / 3)
/// by 5 times it: under 1e-7 of the volume for any tolerance below 1.5e-5 mm.
#[test]
fn a_block_whose_bore_rim_edge_has_no_curve_reads_closed() {
    let text = include_str!("../../../../tests/step-regressions/block_bore_rim_edge_without_curve.step");
    let imp = step_import(text).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        !imp.warnings.iter().any(|w| w.contains("expected a reference") || w.contains("left out") || w.contains("as surfaces")),
        "{:?}",
        imp.warnings
    );
    assert!(imp.warnings.iter().any(|w| w.contains("edges with no curve rebuilt from their faces' intersection")), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    assert!(imp.bodies[0].closed && !imp.bodies[0].body.is_surface(), "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!(m.faces, 7);
    let volume = 9000.0 - std::f64::consts::PI * 250.0;
    assert!(rel(m.volume, volume) < 1e-7, "volume {} vs {volume}", m.volume);
}

/// A cylinder of radius 5 and height 4 as a general placement writes one (#18779): its wall an
/// exact rational spline closed round u whose knots start at angle `start`, bounded by the
/// file's own seam (a line at angle 0) and by rims that are rational spline circles starting at
/// their vertex there.
fn spline_band_step(start: f64) -> String {
    spline_band_step_with_seam(start, 0.0)
}

/// The same cylinder, with a cubic seam bowed along its tangent when `bend` is nonzero.
/// This changes only its internal parameter cut; its material remains a radius-5,
/// height-4 cylinder, of volume 100π and area 90π.
fn spline_band_step_with_seam(start: f64, bend: f64) -> String {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, SQRT_2, TAU};
    let (r, h) = (5.0, 4.0);
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: String| {
        out.push(format!("#{}={s};", out.len() + 1));
        out.len()
    };
    let point = |p: [f64; 3]| format!("CARTESIAN_POINT('',({:.16},{:.16},{:.16}))", p[0], p[1], p[2]);
    // Four quarter arcs from angle `a0` at height `z`: on the circle at the quarters, at the
    // corners of their square between, weighted 1/√2 there.
    let quarters = |a0: f64, z: f64| -> Vec<([f64; 3], f64)> {
        (0..9)
            .map(|k| {
                let a = a0 + f64::from(k) * FRAC_PI_4;
                let (d, w) = if k % 2 == 0 { (r, 1.0) } else { (r * SQRT_2, FRAC_1_SQRT_2) };
                ([d * a.det_cos(), d * a.det_sin(), z], w)
            })
            .collect()
    };
    let quarter_knots = format!("(0.,{FRAC_PI_2:.16},{:.16},{:.16},{TAU:.16})", 2.0 * FRAC_PI_2, 3.0 * FRAC_PI_2);
    let knots = format!("(3,2,2,2,3),{quarter_knots}");
    let ids = |v: &[usize]| v.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",");
    let mut rim = |z: f64| {
        let pts = quarters(0.0, z);
        let p: Vec<usize> = pts.iter().map(|(p, _)| add(point(*p))).collect();
        let w: Vec<String> = pts.iter().map(|(_, w)| format!("{w:.16}")).collect();
        let curve = add(format!(
            "( BOUNDED_CURVE() B_SPLINE_CURVE(2,({}),.UNSPECIFIED.,.T.,.F.) B_SPLINE_CURVE_WITH_KNOTS({knots},.UNSPECIFIED.) CURVE() GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_CURVE(({})) REPRESENTATION_ITEM('') )",
            ids(&p),
            w.join(",")
        ));
        let v = add(point([r, 0.0, z]));
        let v = add(format!("VERTEX_POINT('',#{v})"));
        (add(format!("EDGE_CURVE('',#{v},#{v},#{curve},.T.)")), v)
    };
    let ((bottom, v0), (top, v1)) = (rim(0.0), rim(h));
    let o = add(point([r, 0.0, 0.0]));
    let d = add("DIRECTION('',(0.,0.,1.))".into());
    let d = add(format!("VECTOR('',#{d},{h:.16})"));
    let line = add(format!("LINE('',#{o},#{d})"));
    let curve = if bend == 0.0 {
        line
    } else {
        let controls: Vec<_> =
            [[r, 0.0, 0.0], [r, bend, h / 3.0], [r, -bend, 2.0 * h / 3.0], [r, 0.0, h]].into_iter().map(|p| add(point(p))).collect();
        add(format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.)", ids(&controls)))
    };
    let seam = add(format!("EDGE_CURVE('',#{v0},#{v1},#{curve},.T.)"));
    let (lo, hi) = (quarters(start, 0.0), quarters(start, h));
    let rows: Vec<String> = lo.iter().zip(&hi).map(|((a, _), (b, _))| format!("(#{},#{})", add(point(*a)), add(point(*b)))).collect();
    let weights: Vec<String> = lo.iter().map(|(_, w)| format!("({w:.16},{w:.16})")).collect();
    let wall = add(format!(
        "( BOUNDED_SURFACE() B_SPLINE_SURFACE(2,1,({}),.UNSPECIFIED.,.T.,.F.,.F.) B_SPLINE_SURFACE_WITH_KNOTS((3,2,2,2,3),(2,2),{quarter_knots},(0.,{h:.16}),.UNSPECIFIED.) GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_SURFACE(({})) REPRESENTATION_ITEM('') SURFACE() )",
        rows.join(","),
        weights.join(",")
    ));
    let mut plane = |z: f64| {
        let (o, n, x) = (add(point([0.0, 0.0, z])), add("DIRECTION('',(0.,0.,1.))".into()), add("DIRECTION('',(1.,0.,0.))".into()));
        let a = add(format!("AXIS2_PLACEMENT_3D('',#{o},#{n},#{x})"));
        add(format!("PLANE('',#{a})"))
    };
    let (pb, pt) = (plane(0.0), plane(h));
    let mut face = |uses: &[(usize, bool)], surface: usize, sense: bool| {
        let oes: Vec<usize> = uses.iter().map(|(e, o)| add(format!("ORIENTED_EDGE('',*,*,#{e},{})", if *o { ".T." } else { ".F." }))).collect();
        let l = add(format!("EDGE_LOOP('',({}))", ids(&oes)));
        let b = add(format!("FACE_OUTER_BOUND('',#{l},.T.)"));
        add(format!("ADVANCED_FACE('',(#{b}),#{surface},{})", if sense { ".T." } else { ".F." }))
    };
    // Round the bottom counter-clockwise about +z, up the seam, back round the top and down the
    // seam: the wall's normal points out.
    let side = face(&[(bottom, true), (seam, true), (top, false), (seam, false)], wall, true);
    let cap_b = face(&[(bottom, false)], pb, false);
    let cap_t = face(&[(top, true)], pt, true);
    let shell = add(format!("CLOSED_SHELL('',(#{side},#{cap_b},#{cap_t}))"));
    let solid = add(format!("MANIFOLD_SOLID_BREP('Band',#{shell})"));
    add(format!("SHAPE_REPRESENTATION('',(#{solid}),$)"));
    format!("{HEAD}{}\n{TAIL}", out.join("\n"))
}

/// A cylinder whose wall is a spline closed round u with the file's own seam a little off the
/// knots' start, as a general (non-rigid) placement writes every round face. Both of the seam's
/// uses were given its one u inside the knots, a turn short: the wall enclosed no (u, v) area, was
/// left out, and the part read as surfaces. A vendor's motor plate came in as 229 loose faces for
/// one such band (#18779). The wall is started at its seam, and the part reads whole.
#[test]
fn a_band_round_a_closed_spline_with_its_seam_off_the_knots_start_reads_whole() {
    use std::f64::consts::{PI, TAU};
    // On the knots' start, the issue's 0.0376 rad off it, well inside, half a turn, just short of
    // the end.
    for start in [0.0, 0.037_592_7, 0.3, 1.0, 3.0, TAU - 0.05] {
        let imp = step_import(&spline_band_step(start)).unwrap_or_else(|e| panic!("start {start}: {e}"));
        assert!(
            !imp.warnings.iter().any(|w| w.contains("left out") || w.contains("not imported") || w.contains("as surfaces")),
            "start {start}: {:?}",
            imp.warnings
        );
        assert_eq!(imp.bodies.len(), 1, "start {start}");
        assert!(imp.bodies[0].closed, "start {start}");
        let m = measure(&imp.bodies[0].body).unwrap();
        assert_eq!(m.faces, 3, "start {start}");
        assert!(rel(m.volume, 100.0 * PI) < 1e-6, "start {start}: volume {}", m.volume);
        assert!(rel(m.area, 90.0 * PI) < 1e-6, "start {start}: area {}", m.area);
    }
}

/// A seam bowed across the closed spline's cut needs a continuous lift of the
/// projected parameters before interpolation. Wrapped samples made a cubic that
/// swung across the opposite side of the surface and the wall was left out.
#[test]
fn a_closed_spline_wall_with_a_curved_seam_keeps_all_faces() {
    for start in [0.0, 0.3] {
        let imp = step_import(&spline_band_step_with_seam(start, 0.02)).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("as surfaces")), "{:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap();
        assert_eq!(m.faces, 3);
        assert!(rel(m.volume, 100.0 * std::f64::consts::PI) < 1e-6, "{}", m.volume);
        assert_periodic_trim_domains_and_seams(&imp.bodies[0].body);
        let check = imp.bodies[0].body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "start {start}: {check}");
    }
}

/// A tube 6 high whose wall is one polynomial cubic spline, of degree 1 up the axis and closed
/// round it: eight Bézier arcs approximating the circle of radius 4, joined with double knots, as
/// a CAD system writes a round wall it has fitted. The wall is three faces. Two cover arcs `first`
/// to `first + 4` (through the knots' end when `first` is past 3), one below and one above a wavy
/// edge at about half height; the third covers the other three arcs. The wavy edge is a cubic
/// through points of the wall (Hermite pieces, double knots) whose parameter is not the wall's,
/// as an intersection edge is written; every other edge is a piece of the wall's section or a
/// line along it. The wavy edge runs round the wall at the speed `1 + 0.2 cos 2πs` along its
/// parameter s, faster at its ends than in its middle. The file states its
/// lengths to 1e-2 mm, so its edges' tolerance is 5e-3 mm. The seam split keeps a use's trim,
/// split at the edge's parameter, only where the trim's point there is within a hundredth of
/// the edge's tolerance of the edge's: here it is 1.4e-5 mm off, within the 5e-5 mm allowed,
/// and the split keeps it, as it keeps the issue's file's (2.6e-6 mm against 5e-6 mm). Stated to
/// 1e-3 mm, this file's would be dropped and made again from the edge. Returns the file and the
/// solid's volume: the section's area, by Green's theorem over the arcs (three-point
/// Gauss-Legendre, exact for the quintic `x y' - y x'`), times the height.
fn tube_with_fitted_edge_step(first: usize) -> (String, f64) {
    use std::f64::consts::{PI, TAU};
    const ARCS: usize = 8;
    const SPANS: usize = 5;
    const PIECES: usize = 64;
    let (r, h) = (4.0, 6.0);
    let step = TAU / ARCS as f64;
    let reach = 4.0 / 3.0 * (step / 4.0).det_tan() * r;
    let joint = |i: usize| {
        let a = step * i as f64;
        [r * a.det_cos(), r * a.det_sin()]
    };
    // An arc's four Bézier points: its joints, and a point along each joint's tangent.
    let arc = |i: usize| {
        let (a, b) = (step * i as f64, step * (i + 1) as f64);
        let (p, q) = (joint(i), joint(i + 1));
        [p, [p[0] - reach * a.det_sin(), p[1] + reach * a.det_cos()], [q[0] + reach * b.det_sin(), q[1] - reach * b.det_cos()], q]
    };
    // The control points of arcs `from..from + count` with double knots: the end joints and each
    // arc's two inner points (an inner joint is the midpoint of the points beside it).
    let section = |from: usize, count: usize| {
        let mut pts = vec![joint(from)];
        for i in from..from + count {
            let c = arc(i);
            pts.extend([c[1], c[2]]);
        }
        pts.push(joint(from + count));
        pts
    };
    // The section at arc coordinate `w` in [first, first + SPANS] and its derivative by `w`.
    let on_section = |w: f64| {
        let i = (w.floor() as usize).clamp(first, first + SPANS - 1);
        let (t, c) = (w - i as f64, arc(i));
        let s = 1.0 - t;
        let p =
            std::array::from_fn::<f64, 2, _>(|k| s * s * s * c[0][k] + 3.0 * s * s * t * c[1][k] + 3.0 * s * t * t * c[2][k] + t * t * t * c[3][k]);
        let d = std::array::from_fn::<f64, 2, _>(|k| {
            3.0 * (s * s * (c[1][k] - c[0][k]) + 2.0 * s * t * (c[2][k] - c[1][k]) + t * t * (c[3][k] - c[2][k]))
        });
        (p, d)
    };
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: String| {
        out.push(format!("#{}={s};", out.len() + 1));
        out.len()
    };
    let point = |p: [f64; 3]| format!("CARTESIAN_POINT('',({:.17},{:.17},{:.17}))", p[0], p[1], p[2]);
    let ids = |v: &[usize]| v.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",");
    let reals = |v: &[f64]| v.iter().map(|x| format!("{x:.17}")).collect::<Vec<_>>().join(",");
    let mults = |pieces: usize| {
        std::iter::once("4".to_string())
            .chain(std::iter::repeat_n("2".to_string(), pieces - 1))
            .chain(std::iter::once("4".to_string()))
            .collect::<Vec<_>>()
            .join(",")
    };
    let (a, b) = (first, first + SPANS);
    let mut vertex = |j: usize, z: f64| {
        let [x, y] = joint(j);
        let p = add(point([x, y, z]));
        add(format!("VERTEX_POINT('',#{p})"))
    };
    let va = [vertex(a, 0.0), vertex(a, h / 2.0), vertex(a, h)];
    let vb = [vertex(b, 0.0), vertex(b, h / 2.0), vertex(b, h)];
    let mut rim = |from: usize, count: usize, z: f64, ends: (usize, usize)| {
        let pts: Vec<usize> = section(from, count).into_iter().map(|[x, y]| add(point([x, y, z]))).collect();
        let knots: Vec<f64> = (0..=count).map(|k| k as f64).collect();
        let c = add(format!(
            "B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.)",
            ids(&pts),
            mults(count),
            reals(&knots)
        ));
        add(format!("EDGE_CURVE('',#{},#{},#{c},.T.)", ends.0, ends.1))
    };
    let low_a = rim(a, SPANS, 0.0, (va[0], vb[0]));
    let top_a = rim(a, SPANS, h, (va[2], vb[2]));
    let low_b = rim(b % ARCS, ARCS - SPANS, 0.0, (vb[0], va[0]));
    let top_b = rim(b % ARCS, ARCS - SPANS, h, (vb[2], va[2]));
    // The wavy edge at s in [0, 1]: round the wall faster at its ends than in its middle, up and
    // down about half height; its point on the wall and its derivative by s.
    let wave = |s: f64| {
        let (g, dg) = (s + 0.2 * (TAU * s).det_sin() / TAU, 1.0 + 0.2 * (TAU * s).det_cos());
        let ([x, y], [dx, dy]) = on_section(a as f64 + SPANS as f64 * g);
        let z = h / 2.0 + 0.8 * (PI * s).det_sin() * (TAU * s).det_sin();
        let dz = 0.8 * PI * ((PI * s).det_cos() * (TAU * s).det_sin() + 2.0 * (PI * s).det_sin() * (TAU * s).det_cos());
        ([x, y, z], [dx * SPANS as f64 * dg, dy * SPANS as f64 * dg, dz])
    };
    let knots: Vec<f64> = (0..=PIECES).map(|i| i as f64 / PIECES as f64).collect();
    let mut controls = vec![wave(0.0).0];
    for pair in knots.windows(2) {
        let (span, (p, dp), (q, dq)) = (pair[1] - pair[0], wave(pair[0]), wave(pair[1]));
        controls.push(std::array::from_fn(|k| p[k] + dp[k] * span / 3.0));
        controls.push(std::array::from_fn(|k| q[k] - dq[k] * span / 3.0));
    }
    controls.push(wave(1.0).0);
    let controls: Vec<usize> = controls.into_iter().map(|p| add(point(p))).collect();
    let curve = add(format!(
        "B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.)",
        ids(&controls),
        mults(PIECES),
        reals(&knots)
    ));
    let wavy = add(format!("EDGE_CURVE('',#{},#{},#{curve},.T.)", va[1], vb[1]));
    let up = add("DIRECTION('',(0.,0.,1.))".into());
    let mut side = |j: usize, (z0, z1): (f64, f64), (v0, v1): (usize, usize)| {
        let [x, y] = joint(j);
        let o = add(point([x, y, z0]));
        let d = add(format!("VECTOR('',#{up},{:.17})", z1 - z0));
        let l = add(format!("LINE('',#{o},#{d})"));
        add(format!("EDGE_CURVE('',#{v0},#{v1},#{l},.T.)"))
    };
    let (sa_low, sa_high) = (side(a, (0.0, h / 2.0), (va[0], va[1])), side(a, (h / 2.0, h), (va[1], va[2])));
    let (sb_low, sb_high) = (side(b, (0.0, h / 2.0), (vb[0], vb[1])), side(b, (h / 2.0, h), (vb[1], vb[2])));
    // The wall: u up the axis, v round it (closed); its normal points in.
    let mut wall = || {
        let rows: Vec<String> = [0.0, h]
            .into_iter()
            .map(|z| format!("({})", ids(&section(0, ARCS).into_iter().map(|[x, y]| add(point([x, y, z]))).collect::<Vec<_>>())))
            .collect();
        let knots: Vec<f64> = (0..=ARCS).map(|k| k as f64 / ARCS as f64).collect();
        add(format!(
            "B_SPLINE_SURFACE_WITH_KNOTS('',1,3,({}),.UNSPECIFIED.,.F.,.T.,.F.,(2,2),({}),(0.,1.),({}),.UNSPECIFIED.)",
            rows.join(","),
            mults(ARCS),
            reals(&knots)
        ))
    };
    let walls = [wall(), wall(), wall()];
    let mut plane = |z: f64, n: f64| {
        let (o, n, x) = (add(point([0.0, 0.0, z])), add(format!("DIRECTION('',(0.,0.,{n:.1}))")), add("DIRECTION('',(1.,0.,0.))".into()));
        let p = add(format!("AXIS2_PLACEMENT_3D('',#{o},#{n},#{x})"));
        add(format!("PLANE('',#{p})"))
    };
    let (bottom, top) = (plane(0.0, -1.0), plane(h, 1.0));
    let mut face = |uses: &[(usize, bool)], surface: usize, sense: &str| {
        let oes: Vec<usize> = uses.iter().map(|(e, o)| add(format!("ORIENTED_EDGE('',*,*,#{e},{})", if *o { ".T." } else { ".F." }))).collect();
        let l = add(format!("EDGE_LOOP('',({}))", ids(&oes)));
        let bound = add(format!("FACE_OUTER_BOUND('',#{l},.T.)"));
        add(format!("ADVANCED_FACE('',(#{bound}),#{surface},{sense})"))
    };
    // Each face's loop runs counter-clockwise seen from outside the tube; the wall faces are
    // against their surface's normal.
    let faces = [
        face(&[(low_a, true), (sb_low, true), (wavy, false), (sa_low, false)], walls[0], ".F."),
        face(&[(wavy, true), (sb_high, true), (top_a, false), (sa_high, false)], walls[1], ".F."),
        face(&[(low_b, true), (sa_low, true), (sa_high, true), (top_b, false), (sb_high, false), (sb_low, false)], walls[2], ".F."),
        face(&[(low_b, false), (low_a, false)], bottom, ".T."),
        face(&[(top_a, true), (top_b, true)], top, ".T."),
    ];
    let shell = add(format!("CLOSED_SHELL('',({}))", ids(&faces)));
    let solid = add(format!("MANIFOLD_SOLID_BREP('tube',#{shell})"));
    // Millimetres, stated to a hundredth (see above).
    let mm = add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))".into());
    let rad = add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))".into());
    let accuracy = add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-2),#{mm},'distance_accuracy_value','')"));
    let context = add(format!(
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{accuracy}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{mm},#{rad}))REPRESENTATION_CONTEXT('',''))"
    ));
    add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{solid}),#{context})"));
    let gauss = [(0.5 - 0.5 * 0.6_f64.sqrt(), 5.0 / 18.0), (0.5, 8.0 / 18.0), (0.5 + 0.5 * 0.6_f64.sqrt(), 5.0 / 18.0)];
    let mut area = 0.0;
    for i in 0..ARCS {
        let c = arc(i);
        for (t, weight) in gauss {
            let s = 1.0 - t;
            let p = |k: usize| s * s * s * c[0][k] + 3.0 * s * s * t * c[1][k] + 3.0 * s * t * t * c[2][k] + t * t * t * c[3][k];
            let d = |k: usize| 3.0 * (s * s * (c[1][k] - c[0][k]) + 2.0 * s * t * (c[2][k] - c[1][k]) + t * t * (c[3][k] - c[2][k]));
            area += weight * 0.5 * (p(0) * d(1) - p(1) * d(0));
        }
    }
    (format!("{HEAD}{}\n{TAIL}", out.join("\n")), area * h)
}

/// The tube of [`tube_with_fitted_edge_step`] with its two faces across the start of the wall's
/// knots (arcs 6 to 10), and turned so that they are not (arcs 0 to 4). Across the start the seam
/// completion splits the wavy edge where it meets the wall's seam, and its trims at the same
/// parameter; a trim fitted to the edge meets the seam a little away from there, so one piece ran
/// a sliver across the seam, the completion refused the faces and the tube came in open with two
/// faces left out (#22462). Both read closed with the section's volume. (With the wavy edge
/// faster in its middle instead, the completion meets another defect, one piece's trim made again
/// from the seam's other side, which this test does not cover.)
#[test]
fn a_tube_with_a_fitted_edge_across_its_closed_splines_start_reads_closed() {
    for first in [6, 0] {
        let (text, volume) = tube_with_fitted_edge_step(first);
        let imp = step_import(&text).unwrap_or_else(|e| panic!("first {first}: {e}"));
        assert!(
            !imp.warnings.iter().any(|w| w.contains("left out") || w.contains("not imported") || w.contains("as surfaces")),
            "first {first}: {:?}",
            imp.warnings
        );
        assert_eq!(imp.bodies.len(), 1, "first {first}");
        assert!(imp.bodies[0].closed, "first {first}");
        let m = measure(&imp.bodies[0].body).unwrap();
        assert!(rel(m.volume, volume) < 1e-9, "first {first}: volume {}, {volume} expected", m.volume);
        let check = imp.bodies[0].body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "first {first}: {check}");
    }
}

/// The last wall of a circle of radius 5 swept along a 3D spline, as SolidCraft exports it, with its
/// two caps (#21379; `tests/step-regressions/swept_tube_last_wall.step`). The wall is a spline closed
/// round u whose seam edge is its first control column, on the knots' start. The seam, a nearly
/// straight rational cubic, was read as a circle 8.6 km in radius lying about 4 µm off the wall, so
/// it projected 5.5e-8 short of the knots' end and the wall was started anew there, a sliver off its
/// seam; its rims then crossed the new start, the seam completion refused the wall and the part
/// came in as two loose caps and no volume.
#[test]
fn a_swept_tube_wall_with_its_seam_on_the_knots_start_reads_whole() {
    let imp = step_import(include_str!("../../../../tests/step-regressions/swept_tube_last_wall.step")).unwrap();
    assert!(!imp.warnings.iter().any(|w| w.contains("left out") || w.contains("not imported") || w.contains("as surfaces")), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!((m.faces, m.edges, m.vertices, m.shells), (3, 3, 2, 1));
    // The wall is straight: a cylinder of radius 5 between its rims' centres, each the middle of
    // two opposite on-circle control points of the rim as written in the file, (686.1452,
    // 187.491, 53.9195) and (682.2074, 232.5003, 70.1262): 48.0000050022914 mm apart.
    let volume = std::f64::consts::PI * 25.0 * 48.000_005_002_291_4;
    assert!(rel(m.volume, volume) < 1e-6, "volume {} against {volume}", m.volume);
    // The wall keeps the file's knots, u in [0, 1]: it is not started anew.
    let record = imp.bodies[0].body.record();
    let ranges: Vec<_> = record
        .faces
        .iter()
        .filter_map(|face| {
            let domain = solidcore_ops::eval_surface::ExactSurface::new(face.nurbs.as_deref().unwrap_or(&face.surface)).unwrap().domain();
            domain.period[0].map(|period| (domain.range[0], period))
        })
        .collect();
    assert_eq!(ranges, vec![(Some((0.0, 1.0)), 1.0)]);
    assert_periodic_trim_domains_and_seams(&imp.bodies[0].body);
    let check = imp.bodies[0].body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
}

/// The seam vertex of a piece split off a closed spline wall across its knots' start (#22638).
#[test]
fn a_seam_vertex_on_a_fitted_edge_across_a_closed_spline_start_stays_on_its_piece() {
    let imp = step_import(include_str!("../../../../tests/step-regressions/tube_fitted_edge_seam_vertex.step")).unwrap();
    assert!(!imp.warnings.iter().any(|w| w.contains("not completed") || w.contains("left out")), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert_eq!(m.faces, 7);
    // The section's area by Green's theorem over its eight Bézier arcs, times the height 6.
    assert!(rel(m.volume, 301.594_211_655_780_95) < 1e-6, "volume {}", m.volume);
    let check = imp.bodies[0].body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
}

/// Containment of the positive-weight control hull proves containment of the entire stored
/// trim, including between samples. Seam uses share an edge and its vertices, run oppositely,
/// and lie on opposite sides of the surface's base period.
fn assert_periodic_trim_domains_and_seams(body: &Body) {
    use solidcore_record::brep::{Curve2, Loop};

    let controls = |pc: &Curve2| -> Vec<[f64; 2]> {
        match pc {
            Curve2::Spline { points, .. } => points.clone(),
            Curve2::RationalSpline { homogeneous, .. } => homogeneous
                .iter()
                .map(|h| {
                    assert!(h[2].is_finite() && h[2] > 0.0);
                    [h[0] / h[2], h[1] / h[2]]
                })
                .collect(),
        }
    };
    let record = body.record();
    let mut seams = 0;
    for (fi, face) in record.faces.iter().enumerate() {
        let domain = solidcore_ops::eval_surface::ExactSurface::new(face.nurbs.as_deref().unwrap_or(&face.surface)).unwrap().domain();
        for l in &face.loops {
            let Loop::Edges { edges } = l else { continue };
            for u in edges {
                let points = controls(&u.pcurve);
                assert!(!points.is_empty());
                for p in &points {
                    for (d, range) in domain.range.iter().enumerate() {
                        if let Some((lo, hi)) = range {
                            // Only floating-point rounding at a cut, never the edge's model tolerance.
                            let round = 1e-9 * (hi - lo).abs().max(1.0);
                            assert!(
                                p[d].is_finite() && p[d] >= lo - round && p[d] <= hi + round,
                                "face {fi}, edge {}: {p:?} outside {range:?}",
                                u.edge
                            );
                        }
                    }
                }
            }
        }
        for (ei, edge) in record.edges.iter().enumerate() {
            let [a, b] = edge.uses.as_slice() else { continue };
            if a.face as usize != fi || b.face as usize != fi {
                continue;
            }
            let use_at = |r: &solidcore_record::brep::EdgeUseRef| {
                let Loop::Edges { edges } = &face.loops[r.r#loop as usize] else { panic!("a seam use must be on an edge loop") };
                &edges[r.position as usize]
            };
            let (a_use, b_use) = (use_at(a), use_at(b));
            assert_eq!(a_use.edge as usize, ei);
            assert_eq!(b_use.edge as usize, ei);
            assert_ne!(a_use.forward, b_use.forward);
            assert_eq!(a.upper, !a_use.forward);
            assert_eq!(b.upper, !b_use.forward);
            assert_ne!(edge.vertices[0], edge.vertices[1]);
            let (a_points, b_points) = (controls(&a_use.pcurve), controls(&b_use.pcurve));
            let on_cut = (0..2).any(|d| {
                let (Some(period), Some((lo, hi))) = (domain.period[d], domain.range[d]) else { return false };
                let round = 1e-9 * period;
                let at = |points: &[[f64; 2]], side: f64| points.iter().all(|p| (p[d] - side).abs() <= round);
                (at(&a_points, lo) && at(&b_points, hi)) || (at(&a_points, hi) && at(&b_points, lo))
            });
            assert!(on_cut, "face {fi}, seam edge {ei}: its uses must lie on the two sides of the base period");
            seams += 1;
        }
    }
    assert!(seams > 0, "the closed spline wall must have a seam edge");
}

/// The volume of the one solid `solidcore_step::topology` reads from `text` into schema 4,
/// measured as the body of that record.
pub(super) fn schema_4_volume(text: &str) -> f64 {
    let ex = solidcore_step::p21::parse(text).unwrap();
    let r = solidcore_step::topology::read_solids_with(&ex, &solidcraft_smlib::pcurves::SmlibImportTrims);
    assert!(r.failures.is_empty() && r.solids.len() == 1, "{:?}", r.failures);
    measure(&Body::from_record(r.solids[0].brep.clone()).unwrap()).unwrap().volume
}

/// The step-conformance parts read into the kernel: the STEP reader's
/// schema 4 record, SMLib's body of it, back as a kernel body. Each has its exact volume and
/// face count, and every face is traced to a face of the file (the NURBS cylinder, dome and
/// torus ring among them: their faces wind around a spline closed on itself, and get a seam).
#[test]
fn step_conformance_parts_read_into_smlib() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    // (file, exact volume (mm³) and faces of its solid items: cylinder_twice places its one
    // cylinder twice)
    #[rustfmt::skip]
    let parts: [(&str, f64, usize); 17] = [
        ("cone_point", 1000.0 * std::f64::consts::PI, 2), ("cone_point_vertex", 1000.0 * std::f64::consts::PI, 2),
        ("cylinder", 9424.778, 3), ("cylinder_inch", 9424.778, 3), ("cylinder_nurbs", 9424.778, 3),
        ("cylinder_placed", 9424.778, 3), ("cylinder_seam", 9424.778, 3), ("cylinder_twice", 9424.778, 3),
        ("dome", 16755.161, 2), ("dome_nurbs", 16755.161, 2), ("far_cylinder", 9424.778, 3),
        ("grooved_shaft", 153532.251, 753), ("plate_100_holes", 71588.321, 110), ("sheet_disc", 193396443.755, 3),
        ("tiny_pin", std::f64::consts::FRAC_PI_8, 3), ("torus_ring_nurbs", 4934.802, 2), ("washer", 3534.292, 4),
    ];
    for (name, volume, faces) in parts {
        let text = std::fs::read_to_string(dir.join(format!("{name}.step"))).unwrap();
        let ex = solidcore_step::p21::parse(&text).unwrap();
        // The file's one representation context, as the import reads it.
        let ctx = ex.entities.iter().find(|(_, e)| e.record("GLOBAL_UNIT_ASSIGNED_CONTEXT").is_some()).map(|(id, _)| *id);
        let units = context_units(&ex, ctx, &mut HashMap::new());
        let mut items: Vec<u64> = ex.entities.iter().filter(|(_, e)| e.name() == "MANIFOLD_SOLID_BREP").map(|(id, _)| *id).collect();
        items.sort_unstable();
        let (mut v, mut n) = (0.0, 0);
        for item in items {
            let (part, _) = parallel::smlib_part(&ex, item, units, false).unwrap_or_else(|f| panic!("{name}: {}", f.msg));
            assert_eq!(part.face_origin.len(), part.body.face_count(), "{name}");
            assert!(part.face_origin.iter().all(|f| ex.get(*f).is_some_and(|e| e.name() == "ADVANCED_FACE")), "{name}: {:?}", part.face_origin);
            let m = measure(&part.body).unwrap_or_else(|e| panic!("{name}: {e}"));
            v += m.volume;
            n += m.faces;
        }
        assert!(rel(v, volume) < 1e-3, "{name}: volume {v} vs {volume}");
        assert_eq!(n, faces, "{name}: faces");
    }
}

/// A domed cubic patch 30 mm across whose four edges, cubic B-splines on its boundary rows,
/// are written `dz` mm above it, in a file that states 1e-6 mm: an intersection curve written
/// looser than its context. The patch has no closed-form pcurves for them, so SMLib makes them,
/// on the surface, and they lie `dz` from their edges.
fn dome_with_edges_raised(dz: f64) -> String {
    patch_with_edges_raised(dz, false)
}

/// [`dome_with_edges_raised`], or with `flat` the plane z = 0 in its place: its edges' pcurves
/// are then their control points' projections onto it, in closed form.
fn patch_with_edges_raised(dz: f64, flat: bool) -> String {
    let z = |i: usize, j: usize| if !flat && (1..=2).contains(&i) && (1..=2).contains(&j) { 6.0 } else { 0.0 };
    let mut t = String::from(HEAD);
    let mut rows = Vec::new();
    for i in 0..4 {
        let row: Vec<String> = (0..4).map(|j| format!("#{}", 100 + i * 4 + j)).collect();
        for j in 0..4 {
            t += &format!("#{}=CARTESIAN_POINT('',({}.,{}.,{}));\n", 100 + i * 4 + j, i * 10, j * 10, z(i, j));
        }
        rows.push(format!("({})", row.join(",")));
    }
    if flat {
        t += "#10=PLANE('',#13);\n#11=CARTESIAN_POINT('',(0.,0.,0.));\n#12=DIRECTION('',(0.,0.,1.));\n#14=DIRECTION('',(1.,0.,0.));\n#13=AXIS2_PLACEMENT_3D('',#11,#12,#14);\n";
    } else {
        t += &format!(
            "#10=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,({}),.UNSPECIFIED.,.F.,.F.,.F.,(4,4),(4,4),(0.,1.),(0.,1.),.UNSPECIFIED.);\n",
            rows.join(",")
        );
    }
    // The boundary, counter-clockwise from above: (i, j) runs i = 0 → 3 at j = 0, j = 0 → 3 at
    // i = 3, then back; each side's control points are the patch's, raised.
    let sides: [[(usize, usize); 4]; 4] =
        [[(0, 0), (1, 0), (2, 0), (3, 0)], [(3, 0), (3, 1), (3, 2), (3, 3)], [(3, 3), (2, 3), (1, 3), (0, 3)], [(0, 3), (0, 2), (0, 1), (0, 0)]];
    let p = |(i, j): (usize, usize)| format!("({}.,{}.,{})", i * 10, j * 10, z(i, j) + dz);
    for (k, side) in sides.iter().enumerate() {
        t += &format!("#{}=CARTESIAN_POINT('',{});\n#{}=VERTEX_POINT('',#{});\n", 200 + k, p(side[0]), 210 + k, 200 + k);
        let pts: Vec<String> = (0..4).map(|m| format!("#{}", 300 + k * 4 + m)).collect();
        for (m, &q) in side.iter().enumerate() {
            t += &format!("#{}=CARTESIAN_POINT('',{});\n", 300 + k * 4 + m, p(q));
        }
        t += &format!("#{}=B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);\n", 400 + k, pts.join(","));
    }
    for k in 0..4 {
        t += &format!(
            "#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n#{}=ORIENTED_EDGE('',*,*,#{},.T.);\n",
            500 + k,
            210 + k,
            210 + (k + 1) % 4,
            400 + k,
            510 + k,
            500 + k
        );
    }
    t += "#520=EDGE_LOOP('',(#510,#511,#512,#513));\n#521=FACE_OUTER_BOUND('',#520,.T.);\n#522=ADVANCED_FACE('',(#521),#10,.T.);\n";
    t += "#530=OPEN_SHELL('',(#522));\n#531=SHELL_BASED_SURFACE_MODEL('Dome',(#530));\n#532=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#531),#540);\n";
    t += &context(540, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    t
}

#[test]
fn edges_written_off_their_spline_face_carry_their_gap_as_their_tolerance() {
    // 0.2 µm off, 200 times the file's stated uncertainty: each edge's tolerance covers its
    // gap and the face imports, its notes saying how many edges and how far.
    let imp = step_import(&dome_with_edges_raised(2e-4)).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.warnings.iter().any(|w| w.contains("4 edges lie off their faces' surfaces")), "{:?}", imp.warnings);
    let r = imp.bodies[0].body.record();
    assert!(r.edges.iter().all(|e| e.tolerance >= 2e-4 && e.tolerance < 1e-3), "{:?}", r.edges.iter().map(|e| e.tolerance).collect::<Vec<_>>());
    // Far off (1.5 mm) is refused, naming the gap.
    let far = step_import(&dome_with_edges_raised(1.5));
    let refused = match &far {
        Ok(i) => i.bodies.is_empty() && i.warnings.iter().any(|w| w.contains("off the face's surface")),
        Err(e) => e.to_string().contains("off the face's surface"),
    };
    assert!(refused, "{far:?}");
}

/// #38418, `box_top_face_above_its_edges.step`: a 20 x 20 x 10 mm box whose top plane stands
/// 0.0055 mm above the four edges round it, in a file stating 0.00002 mm. A 5 x 5 x 20 box in its
/// corner is joined to it.
///
/// The kernel's body tolerance is half the file's, 1e-5, and its check takes an edge under 1000
/// times that, 0.01. The reader gives an edge three times its gap, 1.5 times as the kernel holds
/// it: 0.00825 at 0.0055, which the check takes, and 0.01005 at 0.0067, which it does not. The
/// check's own trim raised the first to twice the gap, 0.011, and the part was refused with no
/// advice. Now the reader gives that part the tolerance its edges need, 1.02 x 0.011 / 1000 =
/// 1.122e-5, and it is joined; the part 0.0067 off is refused and says what to do.
///
/// By hand: `20 x 20 x 10 + 5 x 5 x (20 - 10) = 4250`. The top plane moves the volume by at most
/// its area times the gap, `400 x gap`.
#[test]
fn a_box_with_its_top_face_above_its_edges_joins_or_says_that_it_cannot() {
    let text = include_str!("../../../../tests/step-regressions/box_top_face_above_its_edges.step");
    assert_eq!(text.matches("10.0055000000").count(), 1, "the top plane's height");
    let post = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 5.0, 20.0)).unwrap();
    for (height, gap, sound) in [("10.0000000000", 0.0, true), ("10.0055000000", 0.0055, true), ("10.0067000000", 0.0067, false)] {
        let imp = step_import(&text.replace("10.0055000000", height)).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{height}: {:?}", imp.warnings);
        let part = &imp.bodies[0].body;
        let says = |words: &str| imp.warnings.iter().any(|w| w.contains(words));
        assert_eq!(says("edges lie off their faces' surfaces"), gap > 0.0, "{height}: {:?}", imp.warnings);
        assert_eq!(says("rebuild the faces there so that they meet"), !sound, "{height}: {:?}", imp.warnings);
        assert_eq!(says("needs repair"), !sound, "{height}: {:?}", imp.warnings);
        assert_eq!(crate::validation::check_kept(part).is_ok(), sound, "{height}: the part's own check");
        let joined = boolean(part, &post, BoolOp::Union).and_then(|made| {
            let made = made.expect("two solids that overlap");
            crate::validation::check_kept(&made).map(|()| made)
        });
        if !sound {
            let why = joined.err().map(|e| e.to_string()).unwrap_or_default();
            assert!(why.contains("SMLib's check refuses the result"), "{height}: {why}");
            continue;
        }
        let made = joined.unwrap_or_else(|e| panic!("{height}: {e}"));
        let volume = measure(&made).unwrap().volume;
        assert!((volume - 4250.0).abs() <= 400.0 * gap + 1e-6, "{height}: {volume}");
    }
}

#[test]
fn spline_edges_off_their_plane_by_less_than_the_file_states_get_their_closed_form() {
    // 0.8e-6 mm off, inside the file's 1e-6 mm but past the half of it a closed-form pcurve is
    // checked within: each edge's distance from the plane, measured first, is its tolerance
    // (with margin), and the face reads with its pcurves the edges' projections. A plane has no
    // parameter box for SMLib to make pcurves in, so without them the face is refused.
    let imp = step_import(&patch_with_edges_raised(0.8e-6, true)).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.warnings.iter().any(|w| w.contains("4 edges lie off their faces' surfaces")), "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.area, 900.0) < 1e-6, "{}", m.area);
}

/// A spherical triangle (radius 0.5) whose edge runs from the equator over the sphere's pole to
/// a vertex 1.8° past it, as a corner ball meets its rounds (Poppy Humanoid writes one): on the
/// sphere's parameters the pole is a line where that edge's pcurve would jump half a turn. The
/// edge is split at the pole, and the face reads with its area by the spherical excess.
#[test]
fn an_edge_over_a_spheres_pole_is_split_there() {
    let r = 0.5f64;
    let over = (91.8f64).to_radians();
    let a = [r, 0.0, 0.0];
    let b = [0.0, r, 0.0];
    let p = [r * over.det_cos(), 0.0, r * over.det_sin()];
    let f = |x: f64| format!("{x:.17E}");
    let pt = |id: u64, q: [f64; 3]| format!("#{id}=CARTESIAN_POINT('',({},{},{}));\n", f(q[0]), f(q[1]), f(q[2]));
    let dir = |id: u64, q: [f64; 3]| format!("#{id}=DIRECTION('',({},{},{}));\n", f(q[0]), f(q[1]), f(q[2]));
    let mut t = String::from(HEAD);
    t += &pt(1, [0.0; 3]);
    t += &dir(2, [0.0, 0.0, 1.0]);
    t += &dir(3, [1.0, 0.0, 0.0]);
    t += "#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n#5=SPHERICAL_SURFACE('',#4,0.5);\n";
    t += &pt(10, a);
    t += &pt(11, b);
    t += &pt(12, p);
    t += "#13=VERTEX_POINT('',#10);\n#14=VERTEX_POINT('',#11);\n#15=VERTEX_POINT('',#12);\n";
    // A to P in the x–z plane over the pole (normal −y, from x towards z); P to B (normal P × B,
    // from P); B to A on the equator (normal −z, from y towards x).
    let n = |u: [f64; 3], v: [f64; 3]| {
        let c = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        [c[0] / l, c[1] / l, c[2] / l]
    };
    let unit = |u: [f64; 3]| [u[0] / r, u[1] / r, u[2] / r];
    t += &dir(20, [0.0, -1.0, 0.0]);
    t += "#21=AXIS2_PLACEMENT_3D('',#1,#20,#3);\n#22=CIRCLE('',#21,0.5);\n#23=EDGE_CURVE('',#13,#15,#22,.T.);\n";
    t += &dir(30, n(p, b));
    t += &dir(31, unit(p));
    t += "#32=AXIS2_PLACEMENT_3D('',#1,#30,#31);\n#33=CIRCLE('',#32,0.5);\n#34=EDGE_CURVE('',#15,#14,#33,.T.);\n";
    t += &dir(40, [0.0, 0.0, -1.0]);
    t += &dir(41, [0.0, 1.0, 0.0]);
    t += "#42=AXIS2_PLACEMENT_3D('',#1,#40,#41);\n#43=CIRCLE('',#42,0.5);\n#44=EDGE_CURVE('',#14,#13,#43,.T.);\n";
    // Counter-clockwise seen from outside: A, B, P, so every edge the other way round.
    t += "#50=ORIENTED_EDGE('',*,*,#44,.F.);\n#51=ORIENTED_EDGE('',*,*,#34,.F.);\n#52=ORIENTED_EDGE('',*,*,#23,.F.);\n";
    t += "#53=EDGE_LOOP('',(#50,#51,#52));\n#54=FACE_OUTER_BOUND('',#53,.T.);\n#55=ADVANCED_FACE('',(#54),#5,.T.);\n";
    t += "#60=OPEN_SHELL('',(#55));\n#61=SHELL_BASED_SURFACE_MODEL('Ball corner',(#60));\n#62=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#61),#70);\n";
    t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    let imp = step_import(&t).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.warnings.iter().any(|w| w.contains("1 edges split where they pass through a face's pole")), "{:?}", imp.warnings);
    // The spherical excess of the unit vectors' triangle, tan(E/2) = |a·(b×c)| / (1 + a·b + b·c + c·a).
    let (ua, ub, up) = (unit(a), unit(b), unit(p));
    let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let triple = dot(ua, n(ub, up)) * (1.0 - dot(ub, up).det_powi(2)).sqrt();
    let excess = 2.0 * triple.abs().det_atan2(1.0 + dot(ua, ub) + dot(ub, up) + dot(up, ua));
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.area, excess * r * r) < 1e-3, "{} vs {}", m.area, excess * r * r);
}

/// A planar bicubic patch whose v = 0 side is shrunk to `side` mm (a corner of a round written as
/// a four-sided patch, Poppy Humanoid's connectors write them), bounded by three edges, its
/// boundary iso curves counter-clockwise in (u, v): up the u = 1 side, back across v = 1, down
/// the u = 0 side. The two side edges end `side` apart at one vertex, the end of the u = 0 side,
/// whose tolerance covers that gap; the face tolerance (the file's 1e-6 mm) does not.
fn patch_with_a_side_shrunk(side: f64) -> String {
    let f = |x: f64| format!("{x:.17E}");
    // (i, j), i along u: the v = 0 row runs over `side`, the v = 1 row over 30 mm.
    let p = |i: usize, j: usize| {
        let v = j as f64 / 3.0;
        [(1.0 - v) * side * i as f64 / 3.0 + v * 10.0 * i as f64, 30.0 * v, 0.0]
    };
    let pt = |id: usize, q: [f64; 3]| format!("#{id}=CARTESIAN_POINT('',({},{},{}));\n", f(q[0]), f(q[1]), f(q[2]));
    let mut t = String::from(HEAD);
    let mut rows = Vec::new();
    for i in 0..4 {
        rows.push(format!("({})", (0..4).map(|j| format!("#{}", 100 + i * 4 + j)).collect::<Vec<_>>().join(",")));
        for j in 0..4 {
            t += &pt(100 + i * 4 + j, p(i, j));
        }
    }
    t += &format!(
        "#10=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,({}),.UNSPECIFIED.,.F.,.F.,.F.,(4,4),(4,4),(0.,1.),(0.,1.),.UNSPECIFIED.);\n",
        rows.join(",")
    );
    // A at (0, 0), C at (1, 1), B at (0, 1).
    for (k, q) in [p(0, 0), p(3, 3), p(0, 3)].into_iter().enumerate() {
        t += &pt(200 + k, q);
        t += &format!("#{}=VERTEX_POINT('',#{});\n", 210 + k, 200 + k);
    }
    let sides: [[(usize, usize); 4]; 3] = [[(3, 0), (3, 1), (3, 2), (3, 3)], [(3, 3), (2, 3), (1, 3), (0, 3)], [(0, 3), (0, 2), (0, 1), (0, 0)]];
    for (k, side) in sides.iter().enumerate() {
        for (m, &(i, j)) in side.iter().enumerate() {
            t += &pt(300 + k * 4 + m, p(i, j));
        }
        let pts: Vec<String> = (0..4).map(|m| format!("#{}", 300 + k * 4 + m)).collect();
        t += &format!("#{}=B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);\n", 400 + k, pts.join(","));
        t += &format!(
            "#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n#{}=ORIENTED_EDGE('',*,*,#{},.T.);\n",
            500 + k,
            210 + k,
            210 + (k + 1) % 3,
            400 + k,
            510 + k,
            500 + k
        );
    }
    t += "#520=EDGE_LOOP('',(#510,#511,#512));\n#521=FACE_OUTER_BOUND('',#520,.T.);\n#522=ADVANCED_FACE('',(#521),#10,.T.);\n";
    t += "#530=OPEN_SHELL('',(#522));\n#531=SHELL_BASED_SURFACE_MODEL('Corner',(#530));\n#532=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#531),#540);\n";
    t += &context(540, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    t
}

#[test]
fn a_patch_side_shrunk_within_its_vertexs_tolerance_is_a_pole_of_the_loop() {
    // 4 µm: four times the face's tolerance, within the vertex's (1.5 × its 4 µm gap). The loop
    // runs along the shrunk side between the side edges' ends, a pole for it, and the face reads
    // with the patch's area: a trapezoid 30 mm high, 30 mm and `side` wide.
    let side = 4e-3 * 1e-3;
    let imp = step_import(&patch_with_a_side_shrunk(side)).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    let area = 0.5 * (30.0 + side) * 30.0;
    assert!(rel(m.area, area) < 1e-6, "{} vs {area}", m.area);
}

/// A can of radius 5 and height 10: its bottom (on a plane facing up, the face against it), its
/// wall, and its lid on the plane `lid_z` (10 where the lid's rim lies on it).
fn can_with_its_lid_at(lid_z: f64) -> String {
    format!(
        "{HEAD}
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=DIRECTION('',(0.,0.,-1.));
#5=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#6=AXIS2_PLACEMENT_3D('',#1,#4,#3);
#7=CARTESIAN_POINT('',(5.,0.,0.));
#8=VERTEX_POINT('',#7);
#9=CIRCLE('',#5,5.);
#10=EDGE_CURVE('',#8,#8,#9,.T.);
#11=ORIENTED_EDGE('',*,*,#10,.F.);
#12=EDGE_LOOP('',(#11));
#13=FACE_OUTER_BOUND('',#12,.T.);
#14=PLANE('',#5);
#15=ADVANCED_FACE('Bottom',(#13),#14,.F.);
#16=ORIENTED_EDGE('',*,*,#10,.T.);
#17=EDGE_LOOP('',(#16));
#18=FACE_BOUND('',#17,.T.);
#19=CYLINDRICAL_SURFACE('',#5,5.);
#20=ADVANCED_FACE('Wall',(#18,#37),#19,.T.);
#30=CARTESIAN_POINT('',(0.,0.,10.));
#31=AXIS2_PLACEMENT_3D('',#30,#2,#3);
#32=CARTESIAN_POINT('',(5.,0.,10.));
#33=VERTEX_POINT('',#32);
#34=CIRCLE('',#31,5.);
#35=EDGE_CURVE('',#33,#33,#34,.T.);
#36=ORIENTED_EDGE('',*,*,#35,.F.);
#37=FACE_BOUND('',#38,.T.);
#38=EDGE_LOOP('',(#36));
#39=ORIENTED_EDGE('',*,*,#35,.T.);
#40=EDGE_LOOP('',(#39));
#41=FACE_OUTER_BOUND('',#40,.T.);
#42=CARTESIAN_POINT('',(0.,0.,{lid_z:?}));
#43=AXIS2_PLACEMENT_3D('',#42,#2,#3);
#44=PLANE('',#43);
#45=ADVANCED_FACE('Lid',(#41),#44,.T.);
#21=CLOSED_SHELL('',(#15,#20,#45));
#22=MANIFOLD_SOLID_BREP('Can',#21);
#23=SHAPE_REPRESENTATION('',(#22),$);
{TAIL}"
    )
}

/// A file whose only face cannot be made (its circle 1.5 mm off its plane) gives nothing to
/// open; the error names the face, why and how far, not only that the import failed.
#[test]
fn a_file_whose_only_face_cannot_be_made_names_it_and_how_far_off() {
    let text = format!(
        "{HEAD}
#1=CARTESIAN_POINT('',(0.,0.,10.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=CARTESIAN_POINT('',(5.,0.,10.));
#6=VERTEX_POINT('',#5);
#7=CIRCLE('',#4,5.);
#8=EDGE_CURVE('',#6,#6,#7,.T.);
#9=ORIENTED_EDGE('',*,*,#8,.T.);
#10=EDGE_LOOP('',(#9));
#11=FACE_OUTER_BOUND('',#10,.T.);
#12=CARTESIAN_POINT('',(0.,0.,11.5));
#13=AXIS2_PLACEMENT_3D('',#12,#2,#3);
#14=PLANE('',#13);
#15=ADVANCED_FACE('Lid',(#11),#14,.T.);
#16=OPEN_SHELL('',(#15));
#17=SHELL_BASED_SURFACE_MODEL('Sheet',(#16));
#18=SHAPE_REPRESENTATION('',(#17),$);
{TAIL}"
    );
    let err = step_import(&text).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("only face, #15") && err.contains("1.5") && err.contains("off the face's surface"), "{err}");
}

/// solidcore's step-brep read this Discord fillet operand (a reported part, its fillet the
/// subject of #2595) as one closed solid; SolidCraft's reader does too, its spline faces trimmed
/// by SMLib. Ported from step-brep's `tests/discord_fillet.rs`, with its fixture, now
/// solidcore-step's.
#[test]
fn discord_fillet_operand_reads_as_one_closed_solid() {
    let text = include_str!("../../../../solidcore/crates/solidcore-step/tests/fixtures/discord-2026-10-30-fillet.step");
    let imp = step_import(text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let b = &imp.bodies[0];
    assert!(b.closed && b.refused.is_none(), "{:?}", imp.warnings);
    assert_eq!(b.body.face_count(), b.file_faces, "{:?}", imp.warnings);
}

/// A face no shell lists (a file of a bare face, as cadmpeg's root fixtures and STEP Tools'
/// faceted samples hold) is a one-face sheet. Ported from step-brep's
/// `tests/issue_2581_faceted_brep.rs` (`standalone_face_without_shell_is_single_face_sheet`).
#[test]
fn a_face_no_shell_lists_is_a_one_face_sheet() {
    let text = format!(
        "{HEAD}
#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));
#3=CARTESIAN_POINT('',(0.,0.,0.));
#4=CARTESIAN_POINT('',(9.,0.,0.));
#5=CARTESIAN_POINT('',(0.,7.,0.));
#6=POLY_LOOP('',(#3,#4,#5));
#7=FACE_OUTER_BOUND('',#6,.T.);
#8=DIRECTION('',(0.,0.,1.));
#9=DIRECTION('',(1.,0.,0.));
#10=AXIS2_PLACEMENT_3D('',#3,#8,#9);
#11=PLANE('',#10);
#12=FACE_SURFACE('',(#7),#11,.T.);
{TAIL}"
    );
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let b = &imp.bodies[0];
    assert!(!b.closed && b.body.face_count() == 1, "{:?}", imp.warnings);
    assert!(rel(measure(&b.body).unwrap().area, 31.5) < 1e-9, "{}", measure(&b.body).unwrap().area);
    // Styled and on a layer, it is still a face no shell lists: a presentation's reference is not
    // the topology's.
    let styled = text.replace(
        "#12=FACE_SURFACE('',(#7),#11,.T.);",
        "#12=FACE_SURFACE('',(#7),#11,.T.);
#13=PRESENTATION_STYLE_ASSIGNMENT(());
#14=STYLED_ITEM('',(#13),#12);
#15=PRESENTATION_LAYER_ASSIGNMENT('1','',(#12));",
    );
    let imp = step_import(&styled).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert_eq!(imp.bodies[0].body.face_count(), 1, "{:?}", imp.warnings);
}

/// SMLib's refusal of a face by its index in the record (NIST CTC 02's face whose NURBS form is
/// not its analytic surface, which SMLib numbers 90) names the file's face, so the face is left
/// out and the import's warning says which: "face #1202".
#[test]
fn a_face_smlib_refuses_by_its_index_is_named_as_the_files_face() {
    let msg = "SMLib: solidcore: flat arrays: face 2: a NURBS form that is not its analytic surface";
    let named = super::parallel::name_record_face(msg, &[15, 20, 1202]);
    assert_eq!(named, format!("face #1202: {msg}"));
    assert_eq!(solidcore_step::topology::named_face(&named), Some(1202));
    // An index past the record's faces, or no index, leaves the message as it is.
    assert_eq!(super::parallel::name_record_face(msg, &[15]), msg);
    assert_eq!(super::parallel::name_record_face("SMLib: no face here", &[15]), "SMLib: no face here");
}

/// A solid no B-rep can be made of comes in as an open surface body of its exact faces, the
/// faces that make it refused left out and named, as Poppy Humanoid's stock head (a face around
/// an open surface of revolution with one bound) and Congé19 (an edge further off its face than
/// any tolerance SMLib takes) do. A can whose lid lies 1.5 mm off its rim: the lid is left out,
/// the bottom and the wall come in sharing their rim, and the existing surface tools close the
/// can again (the rim patched, the patch stitched on): a solid with the can's volume.
#[test]
fn a_refused_solid_comes_in_as_a_surface_body_of_the_faces_that_read() {
    let pi = std::f64::consts::PI;
    let whole = step_import(&can_with_its_lid_at(10.0)).unwrap();
    assert_eq!(whole.bodies.len(), 1, "{:?}", whole.warnings);
    assert!(whole.bodies[0].closed && whole.bodies[0].refused.is_none(), "{:?}", whole.warnings);
    assert!(rel(measure(&whole.bodies[0].body).unwrap().volume, 250.0 * pi) < 1e-6);

    let imp = step_import(&can_with_its_lid_at(11.5)).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let can = &imp.bodies[0];
    assert!(!can.body.is_mesh() && can.body.is_surface() && !can.closed, "{:?}", imp.warnings);
    let why = can.refused.as_deref().unwrap_or_default();
    assert!(why.contains("face #45") && why.contains("off the face's surface"), "{why}");
    assert_eq!((can.file_faces, can.body.face_count()), (3, 2));
    assert_eq!(can.face_origin, [15, 20]);
    // The bottom faces down as the file has it, against its plane's natural normal (SMLib gives
    // a sheet's faces back on their natural side; the import turns it back).
    let r = can.body.record();
    let bottom = can.face_origin.iter().position(|f| *f == 15).unwrap();
    let uses: Vec<bool> = r
        .shells
        .iter()
        .flat_map(|s| match s {
            solidcore_record::brep::Shell::Faces { faces, .. } => faces.iter().filter(|f| f.face as usize == bottom).map(|f| f.forward).collect(),
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(uses, [false], "the bottom's use");
    // The report keeps the refusal and names the face left out; no "open body" warning on top.
    assert!(imp.warnings.iter().any(|w| w.contains("'Can': imported as surfaces: ") && w.contains(why)), "{:?}", imp.warnings);
    assert!(imp.warnings.iter().any(|w| w.contains("'Can': left out: ") && w.contains("face #45")), "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("open body")), "{:?}", imp.warnings);
    // Exact: the bottom's disk and the wall's 10 mm of cylinder.
    assert!(rel(measure(&can.body).unwrap().area, 125.0 * pi) < 1e-6, "{}", measure(&can.body).unwrap().area);
    // Closed again with the existing tools.
    let lid = crate::patch_edges(&can.body, &[Vec3::new(0.0, 5.0, 10.0)]).unwrap();
    let back = crate::stitch(&[&can.body, &lid], 0.0).unwrap();
    assert!(!back.is_surface(), "closed");
    assert!(rel(measure(&back).unwrap().volume, 250.0 * pi) < 1e-6, "{}", measure(&back).unwrap().volume);
}

/// The can of [`can_with_its_lid_at`] with a cavity, a 1 mm ball at its middle, written as a
/// BREP_WITH_VOIDS (the void's closed shell used through an ORIENTED_CLOSED_SHELL `.F.`).
fn hollow_can_with_its_lid_at(lid_z: f64) -> String {
    let renumber = |text: &str, by: u64| {
        let mut out = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            out.push(c);
            if c == '#' {
                let mut n = String::new();
                while let Some(d) = chars.next_if(char::is_ascii_digit) {
                    n.push(d);
                }
                out += &(n.parse::<u64>().unwrap() + by).to_string();
            }
        }
        out
    };
    let ball = seam_sphere_step(Vec3::new(0.0, 0.0, 5.0), 1.0, Vec3::Z, Vec3::X, 0.0, false, std::f64::consts::PI);
    let ball = &ball[ball.find("#1=").unwrap()..ball.find("#21=").unwrap()];
    let brep = "#22=MANIFOLD_SOLID_BREP('Can',#21);\n";
    let can = can_with_its_lid_at(lid_z);
    assert!(can.contains(brep));
    let voids = format!("{}#1200=ORIENTED_CLOSED_SHELL('',*,#1020,.F.);\n#22=BREP_WITH_VOIDS('Can',#21,(#1200));\n", renumber(ball, 1000));
    can.replacen(brep, &voids, 1)
}

/// A solid with a cavity no B-rep can be made of comes in as surfaces, as a solid without one
/// does ([`a_refused_solid_comes_in_as_a_surface_body_of_the_faces_that_read`]), never dropped:
/// the hollow can whose lid lies 1.5 mm off its rim is its bottom, wall and cavity, the lid left
/// out and named. An engine block and a cylinder head of an assembly, both written with voids,
/// were lost whole on one face each.
#[test]
fn a_refused_solid_with_a_cavity_comes_in_as_surfaces() {
    let pi = std::f64::consts::PI;
    let whole = step_import(&hollow_can_with_its_lid_at(10.0)).unwrap();
    assert_eq!(whole.bodies.len(), 1, "{:?}", whole.warnings);
    assert!(whole.bodies[0].closed && whole.bodies[0].refused.is_none(), "{:?}", whole.warnings);
    let want = 250.0 * pi - 4.0 / 3.0 * pi;
    let v = measure(&whole.bodies[0].body).unwrap().volume;
    assert!(rel(v, want) < 1e-3, "{v} vs {want}");

    let imp = step_import(&hollow_can_with_its_lid_at(11.5)).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let can = &imp.bodies[0];
    assert!(!can.body.is_mesh() && can.body.is_surface() && !can.closed, "{:?}", imp.warnings);
    let why = can.refused.as_deref().unwrap_or_default();
    assert!(why.contains("face #45"), "{why}");
    assert_eq!(can.file_faces, 4);
    assert_eq!(can.body.face_count(), 3, "{:?}", imp.warnings);
    assert!(!can.face_origin.contains(&45));
    assert!(imp.warnings.iter().any(|w| w.contains("'Can': imported as surfaces: ")), "{:?}", imp.warnings);
    assert!(imp.warnings.iter().any(|w| w.contains("'Can': left out: ") && w.contains("face #45")), "{:?}", imp.warnings);
    // Only the lid is not imported: the recovery read left it out, so it is named; the solid is not lost.
    let lost: Vec<&str> = imp.warnings.iter().map(String::as_str).filter(|w| w.contains("not imported")).collect();
    assert_eq!(lost, ["solid 'Can': face #45 not imported: excluded while recovering the remaining faces"], "{:?}", imp.warnings);
    // The bottom, the wall and the cavity's ball.
    let mut kept = can.face_origin.clone();
    kept.sort_unstable();
    assert_eq!(kept[..2], [15, 20], "{kept:?}");
    assert!(kept[2] > 1000, "the cavity's face: {kept:?}");
}

/// A ring of an elliptic tube (half-axes 1 and 0.6 mm, 3 mm from the axis) as two half-turn
/// faces on one closed rational spline surface, each closed round the tube on a seam it uses
/// twice. The seam runs half a turn round the tube from where the spline starts, once below and
/// once above it. 0.69.1 read a trim one period off the spline's knots, and the ring came in
/// closed with 32.3996 or 30.8401 mm³. By Pappus it has 2π · 3 · π · 1 · 0.6 mm³.
#[test]
fn an_elliptic_ring_whose_seam_is_opposite_its_splines_start_keeps_its_volume() {
    let want = 3.6 * std::f64::consts::PI * std::f64::consts::PI;
    for text in [
        include_str!("../../../../tests/step-regressions/elliptic_ring_seam_opposite_spline_start.step"),
        include_str!("../../../../tests/step-regressions/elliptic_ring_seam_opposite_spline_start_above.step"),
    ] {
        let imp = step_import(text).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap();
        assert!(rel(m.volume, want) < 1e-6, "volume {} vs {want}: {:?}", m.volume, imp.warnings);
    }
}

/// Rings of an elliptic tube on one closed rational spline surface whose first and last control
/// points come out of the writer's arithmetic a rounding apart, their faces' seam away from the
/// spline's start (#38249). One is a ring of revolution in three faces, which came in closed with
/// 115.9774 mm³; the other is stretched along two axes and tilted, in two faces, and came in as
/// open surfaces. The volume is Pappus' 2π · M · π · a · b, times the stretch, with M, a, b and the
/// stretch as the files were written from them.
#[test]
fn elliptic_rings_whose_splines_ends_are_a_rounding_apart_are_whole_solids() {
    for (text, faces, want) in [
        (include_str!("../../../../tests/step-regressions/elliptic_ring_ends_a_rounding_apart.step"), 3, 132.398945298),
        (include_str!("../../../../tests/step-regressions/elliptic_ring_stretched_ends_a_rounding_apart.step"), 2, 44.484154720),
    ] {
        let imp = step_import(text).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("needs repair")), "{:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap();
        assert_eq!(m.faces, faces);
        assert!(rel(m.volume, want) < 1e-6, "volume {} vs {want}: {:?}", m.volume, imp.warnings);
    }
}

/// Rings on one closed rational spline surface whose ends lie up to 2e-8 mm apart along both
/// parameters, as a file written with few digits has them (#38635): farther than a rounding, far
/// within the file's 1e-5 mm. The one in four faces came in closed with 3.2590 mm³, the stretched
/// and tilted one in two faces with 63.0660 mm³. The volume is Pappus' 2π · M · π · a · b, times the
/// stretch, for the ring each was written from.
#[test]
fn rings_whose_splines_ends_are_within_the_files_uncertainty_keep_their_volume() {
    for (text, faces, want) in [
        (include_str!("../../../../tests/step-regressions/ring_spline_ends_apart.step"), 4, 75.5943),
        (include_str!("../../../../tests/step-regressions/ring_spline_ends_apart_two_faces.step"), 2, 69.751140239),
    ] {
        let imp = step_import(text).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("needs repair")), "{:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap();
        assert_eq!(m.faces, faces);
        assert!(rel(m.volume, want) < 1e-6, "volume {} vs {want}: {:?}", m.volume, imp.warnings);
    }
}

/// A sector of a cylinder (radius 5, height 10) about z, `sweep` radians from `start` on the
/// wall's frame: a pie slice of the cylinder, its two sides through the axis.
fn cylinder_sector(start: f64, sweep: f64) -> String {
    let (r, h) = (5.0, 10.0);
    let p = |x: f64, y: f64, z: f64| format!("({x:.17},{y:.17},{z:.17})");
    let (a0, a1) = (start, start + sweep);
    let (c0, s0, c1, s1) = (a0.det_cos(), a0.det_sin(), a1.det_cos(), a1.det_sin());
    let line = |id: u32, from: (f64, f64, f64), to: (f64, f64, f64)| {
        let d = Vec3::new(to.0 - from.0, to.1 - from.1, to.2 - from.2);
        let u = d.normalized().unwrap();
        format!(
            "#{id}=LINE('',#{},#{});\n#{}=CARTESIAN_POINT('',{});\n#{}=VECTOR('',#{},{:.17});\n#{}=DIRECTION('',{});\n",
            id + 1,
            id + 2,
            id + 1,
            p(from.0, from.1, from.2),
            id + 2,
            id + 3,
            d.len(),
            id + 3,
            p(u.x, u.y, u.z)
        )
    };
    let (a_0, a_1, p0, p1, q0, q1) =
        ((0.0, 0.0, 0.0), (0.0, 0.0, h), (r * c0, r * s0, 0.0), (r * c0, r * s0, h), (r * c1, r * s1, 0.0), (r * c1, r * s1, h));
    let mut lines = String::new();
    for (id, from, to) in [(100, a_0, a_1), (110, a_0, p0), (120, a_0, q0), (130, a_1, p1), (140, a_1, q1), (150, p0, p1), (160, q0, q1)] {
        lines.push_str(&line(id, from, to));
    }
    format!(
        "{HEAD}
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=DIRECTION('',(0.,0.,-1.));
#5=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#6=AXIS2_PLACEMENT_3D('',#1,#4,#3);
#7=CARTESIAN_POINT('',(0.,0.,{h:?}));
#8=AXIS2_PLACEMENT_3D('',#7,#2,#3);
#10=VERTEX_POINT('',#11);
#11=CARTESIAN_POINT('',{});
#12=VERTEX_POINT('',#13);
#13=CARTESIAN_POINT('',{});
#14=VERTEX_POINT('',#15);
#15=CARTESIAN_POINT('',{});
#16=VERTEX_POINT('',#17);
#17=CARTESIAN_POINT('',{});
#18=VERTEX_POINT('',#19);
#19=CARTESIAN_POINT('',{});
#20=VERTEX_POINT('',#21);
#21=CARTESIAN_POINT('',{});
{lines}#30=CIRCLE('',#5,{r:?});
#31=CIRCLE('',#8,{r:?});
#40=EDGE_CURVE('',#10,#12,#100,.T.);
#41=EDGE_CURVE('',#10,#14,#110,.T.);
#42=EDGE_CURVE('',#10,#18,#120,.T.);
#43=EDGE_CURVE('',#12,#16,#130,.T.);
#44=EDGE_CURVE('',#12,#20,#140,.T.);
#45=EDGE_CURVE('',#14,#16,#150,.T.);
#46=EDGE_CURVE('',#18,#20,#160,.T.);
#47=EDGE_CURVE('',#14,#18,#30,.T.);
#48=EDGE_CURVE('',#16,#20,#31,.T.);
#50=CYLINDRICAL_SURFACE('',#5,{r:?});
#51=EDGE_LOOP('',(#200,#201,#202,#203));
#200=ORIENTED_EDGE('',*,*,#47,.T.);
#201=ORIENTED_EDGE('',*,*,#46,.T.);
#202=ORIENTED_EDGE('',*,*,#48,.F.);
#203=ORIENTED_EDGE('',*,*,#45,.F.);
#52=FACE_OUTER_BOUND('',#51,.T.);
#53=ADVANCED_FACE('Wall',(#52),#50,.T.);
#54=PLANE('',#6);
#55=EDGE_LOOP('',(#204,#205,#206));
#204=ORIENTED_EDGE('',*,*,#42,.T.);
#205=ORIENTED_EDGE('',*,*,#47,.F.);
#206=ORIENTED_EDGE('',*,*,#41,.F.);
#56=FACE_OUTER_BOUND('',#55,.T.);
#57=ADVANCED_FACE('Bottom',(#56),#54,.T.);
#58=PLANE('',#8);
#59=EDGE_LOOP('',(#207,#208,#209));
#207=ORIENTED_EDGE('',*,*,#43,.T.);
#208=ORIENTED_EDGE('',*,*,#48,.T.);
#209=ORIENTED_EDGE('',*,*,#44,.F.);
#60=FACE_OUTER_BOUND('',#59,.T.);
#61=ADVANCED_FACE('Top',(#60),#58,.T.);
#62=DIRECTION('',{});
#63=AXIS2_PLACEMENT_3D('',#1,#62,#2);
#64=PLANE('',#63);
#65=EDGE_LOOP('',(#210,#211,#212,#213));
#210=ORIENTED_EDGE('',*,*,#41,.T.);
#211=ORIENTED_EDGE('',*,*,#45,.T.);
#212=ORIENTED_EDGE('',*,*,#43,.F.);
#213=ORIENTED_EDGE('',*,*,#40,.F.);
#66=FACE_OUTER_BOUND('',#65,.T.);
#67=ADVANCED_FACE('Start',(#66),#64,.T.);
#68=DIRECTION('',{});
#69=AXIS2_PLACEMENT_3D('',#1,#68,#2);
#70=PLANE('',#69);
#71=EDGE_LOOP('',(#214,#215,#216,#217));
#214=ORIENTED_EDGE('',*,*,#40,.T.);
#215=ORIENTED_EDGE('',*,*,#44,.T.);
#216=ORIENTED_EDGE('',*,*,#46,.F.);
#217=ORIENTED_EDGE('',*,*,#42,.F.);
#72=FACE_OUTER_BOUND('',#71,.T.);
#73=ADVANCED_FACE('End',(#72),#70,.T.);
#80=CLOSED_SHELL('',(#53,#57,#61,#67,#73));
#81=MANIFOLD_SOLID_BREP('Sector',#80);
#82=SHAPE_REPRESENTATION('',(#81),$);
{TAIL}",
        p(a_0.0, a_0.1, a_0.2),
        p(a_1.0, a_1.1, a_1.2),
        p(p0.0, p0.1, p0.2),
        p(p1.0, p1.1, p1.2),
        p(q0.0, q0.1, q0.2),
        p(q1.0, q1.1, q1.2),
        p(s0, -c0, 0.0),
        p(-s1, c1, 0.0),
    )
}

/// A round face of less than one turn that does not start on a quarter line of its frame (a
/// 300° sector of a cylinder from 75°, or 350° from 200°) needed a fifth quarter on the frame's quarter grid, so its
/// form ran past one turn and SMLib refused the solid (it came in as surfaces, an edge "12 mm off
/// the face's surface"). Its frame is turned about its axis to start on a quarter line: the same
/// cylinder, a form of four quarters, and the solid with its exact volume and area. One that fits
/// in four quarters as it is (300° from 37°) keeps its frame.
#[test]
fn a_round_face_off_its_frames_quarter_lines_is_formed_within_one_turn() {
    for (start, sweep) in
        [(75f64.to_radians(), 300f64.to_radians()), (37f64.to_radians(), 300f64.to_radians()), (200f64.to_radians(), 350f64.to_radians())]
    {
        let imp = step_import(&cylinder_sector(start, sweep)).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        let b = &imp.bodies[0];
        assert!(b.closed && b.refused.is_none(), "{start} {sweep}: {:?} {:?}", b.refused, imp.warnings);
        let wall = b.face_origin.iter().position(|f| *f == 53).unwrap();
        let Some(solidcore_record::brep::Surface::RationalSpline { u_knots, .. }) = b.body.record().faces[wall].nurbs.as_deref() else {
            panic!("the wall's form")
        };
        assert!(u_knots[u_knots.len() - 1] - u_knots[0] <= 4.0, "{start}: the wall's form spans {u_knots:?}");
        let m = measure(&b.body).unwrap();
        let (volume, area) = (0.5 * sweep * 25.0 * 10.0, sweep * 25.0 + sweep * 5.0 * 10.0 + 2.0 * 5.0 * 10.0);
        assert!(rel(m.volume, volume) < 1e-6, "{start}: volume {} vs {volume}", m.volume);
        assert!(rel(m.area, area) < 1e-6, "{start}: area {} vs {area}", m.area);
    }
}

/// A ball (radius 10, axis z) between the planes y = -6 and y = 6, its two halves z > 0 and
/// z < 0 meeting on the equator, neither with a seam: each gets one from the first vertex of its
/// loop to the pole it covers. The upper loop starts at (8, -6, 0), the lower at (8, 6, 0)
/// (`lower_first` 0) or (-8, -6, 0) (2): the seams are 73.7 degrees apart, so no one turn of
/// the frames the equator joins puts both on a quarter line. The lower half was left past one
/// turn of its form, its trim across the form's end crossed the face, and its mesh had 15.6
/// times its area, folded over the ball (a torn ball in a rotor's STEP file). Each half is
/// turned on its own: forms of four quarters, and each half's mesh has its area.
#[test]
fn a_balls_halves_with_seams_off_each_others_quarter_lines_each_form_within_one_turn() {
    let (r, c) = (10.0f64, 6.0f64);
    let rr = (r * r - c * c).sqrt();
    let p = |x: f64, y: f64, z: f64| format!("({x:.17},{y:.17},{z:.17})");
    for lower_first in [0usize, 2] {
        let lower = [
            "#60=ORIENTED_EDGE('',*,*,#40,.F.)",
            "#61=ORIENTED_EDGE('',*,*,#45,.F.)",
            "#62=ORIENTED_EDGE('',*,*,#41,.F.)",
            "#63=ORIENTED_EDGE('',*,*,#43,.T.)",
        ];
        let order: Vec<&str> = (0..4).map(|k| lower[(lower_first + k) % 4].split('=').next().unwrap_or("")).collect();
        let text = format!(
            "{HEAD}#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=SPHERICAL_SURFACE('',#4,{r:?});
#10=CARTESIAN_POINT('',{});
#11=CARTESIAN_POINT('',{});
#12=CARTESIAN_POINT('',{});
#13=CARTESIAN_POINT('',{});
#14=VERTEX_POINT('',#10);
#15=VERTEX_POINT('',#11);
#16=VERTEX_POINT('',#12);
#17=VERTEX_POINT('',#13);
#20=DIRECTION('',(0.,-1.,0.));
#21=CARTESIAN_POINT('',(0.,{c:?},0.));
#22=AXIS2_PLACEMENT_3D('',#21,#20,#3);
#23=CARTESIAN_POINT('',(0.,{:?},0.));
#24=AXIS2_PLACEMENT_3D('',#23,#20,#3);
#30=CIRCLE('',#4,{r:?});
#31=CIRCLE('',#22,{rr:.17});
#32=CIRCLE('',#24,{rr:.17});
#40=EDGE_CURVE('',#14,#15,#30,.T.);
#41=EDGE_CURVE('',#16,#17,#30,.T.);
#42=EDGE_CURVE('',#15,#16,#31,.T.);
#43=EDGE_CURVE('',#16,#15,#31,.T.);
#44=EDGE_CURVE('',#14,#17,#32,.T.);
#45=EDGE_CURVE('',#17,#14,#32,.T.);
#50=ORIENTED_EDGE('',*,*,#40,.T.);
#51=ORIENTED_EDGE('',*,*,#42,.T.);
#52=ORIENTED_EDGE('',*,*,#41,.T.);
#53=ORIENTED_EDGE('',*,*,#44,.F.);
#54=EDGE_LOOP('',(#50,#51,#52,#53));
#55=FACE_OUTER_BOUND('',#54,.T.);
#56=ADVANCED_FACE('Upper',(#55),#5,.T.);
{};
{};
{};
{};
#64=EDGE_LOOP('',({}));
#65=FACE_OUTER_BOUND('',#64,.T.);
#66=ADVANCED_FACE('Lower',(#65),#5,.T.);
#70=DIRECTION('',(0.,1.,0.));
#71=AXIS2_PLACEMENT_3D('',#21,#70,#3);
#72=PLANE('',#71);
#73=ORIENTED_EDGE('',*,*,#43,.F.);
#74=ORIENTED_EDGE('',*,*,#42,.F.);
#75=EDGE_LOOP('',(#73,#74));
#76=FACE_OUTER_BOUND('',#75,.T.);
#77=ADVANCED_FACE('Top',(#76),#72,.T.);
#79=PLANE('',#24);
#80=ORIENTED_EDGE('',*,*,#44,.T.);
#81=ORIENTED_EDGE('',*,*,#45,.T.);
#82=EDGE_LOOP('',(#80,#81));
#83=FACE_OUTER_BOUND('',#82,.T.);
#84=ADVANCED_FACE('Bottom',(#83),#79,.T.);
#90=CLOSED_SHELL('',(#56,#66,#77,#84));
#91=MANIFOLD_SOLID_BREP('Ball',#90);
#92=SHAPE_REPRESENTATION('',(#91),$);
{TAIL}",
            p(rr, -c, 0.0),
            p(rr, c, 0.0),
            p(-rr, c, 0.0),
            p(-rr, -c, 0.0),
            -c,
            lower[0],
            lower[1],
            lower[2],
            lower[3],
            order.join(","),
        );
        let imp = step_import(&text).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        let b = &imp.bodies[0];
        assert!(b.closed && b.refused.is_none(), "{lower_first}: {:?} {:?}", b.refused, imp.warnings);
        let pi = std::f64::consts::PI;
        let m = measure(&b.body).unwrap();
        let (volume, area) = (pi * (r * r * 2.0 * c - 2.0 * c.det_powi(3) / 3.0), 4.0 * pi * r * c + 2.0 * pi * rr * rr);
        // Measured on the sphere to 1e-5.
        assert!(rel(m.volume, volume) < 1e-4, "{lower_first}: volume {} vs {volume}", m.volume);
        assert!(rel(m.area, area) < 1e-4, "{lower_first}: area {} vs {area}", m.area);
        let mesh = b.body.mesh(&crate::MeshTolerance::chord(0.005)).unwrap();
        for half in [56, 66] {
            let fi = b.face_origin.iter().position(|f| *f == half).unwrap();
            let Some(solidcore_record::brep::Surface::RationalSpline { u_knots, .. }) = b.body.record().faces[fi].nurbs.as_deref() else {
                panic!("the half's form")
            };
            assert!(u_knots[u_knots.len() - 1] - u_knots[0] <= 4.0, "{lower_first}: face #{half}'s form spans {u_knots:?}");
            // Each half is a zone of the sphere 2c high, halved: pi r 2c.
            let want = pi * r * 2.0 * c;
            let area: f64 = mesh
                .triangles
                .iter()
                .zip(&mesh.tri_face)
                .filter(|(_, face)| **face as usize == fi)
                .filter_map(|(t, _)| mesh.tri(t))
                .map(|[a, b, c]| (b - a).cross(c - a).len() * 0.5)
                .sum();
            assert!(rel(area, want) < 1e-2, "{lower_first}: face #{half}'s mesh has area {area} of {want}");
        }
    }
}

/// A circle edge between two vertices its file's uncertainty does not tell apart is the short arc
/// between them, not a full turn (the engine assembly's water pump housing has a 20.4 um arc
/// between two vertices in a part whose uncertainty is 20.5 um). A can whose wall is
/// split by two rulings 0.6 um apart, under the default 1 um: read as turns, the sliver of wall
/// between them wound once round the can with no second bound and the can came in as surfaces.
#[test]
fn a_circle_edge_between_two_vertices_closer_than_the_tolerance_is_the_arc_between_them() {
    let (r, h) = (5.0f64, 10.0f64);
    let delta = 0.6e-3 / r;
    let (c, s) = (r * delta.det_cos(), r * delta.det_sin());
    let text = format!(
        "{HEAD}
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#5=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#6=CARTESIAN_POINT('',(0.,0.,{h:?}));
#7=AXIS2_PLACEMENT_3D('',#6,#2,#3);
#10=CARTESIAN_POINT('',({r:?},0.,0.));
#11=CARTESIAN_POINT('',({c:?},{s:?},0.));
#12=CARTESIAN_POINT('',({r:?},0.,{h:?}));
#13=CARTESIAN_POINT('',({c:?},{s:?},{h:?}));
#14=VERTEX_POINT('',#10);
#15=VERTEX_POINT('',#11);
#16=VERTEX_POINT('',#12);
#17=VERTEX_POINT('',#13);
#20=CIRCLE('',#5,{r:?});
#21=CIRCLE('',#7,{r:?});
#22=VECTOR('',#2,1.);
#23=LINE('',#10,#22);
#24=LINE('',#11,#22);
#30=EDGE_CURVE('',#14,#15,#20,.T.);
#31=EDGE_CURVE('',#15,#14,#20,.T.);
#32=EDGE_CURVE('',#16,#17,#21,.T.);
#33=EDGE_CURVE('',#17,#16,#21,.T.);
#34=EDGE_CURVE('',#14,#16,#23,.T.);
#35=EDGE_CURVE('',#15,#17,#24,.T.);
#40=ORIENTED_EDGE('',*,*,#31,.F.);
#41=ORIENTED_EDGE('',*,*,#30,.F.);
#42=EDGE_LOOP('',(#40,#41));
#43=FACE_OUTER_BOUND('',#42,.T.);
#44=PLANE('',#5);
#45=ADVANCED_FACE('Bottom',(#43),#44,.F.);
#50=ORIENTED_EDGE('',*,*,#32,.T.);
#51=ORIENTED_EDGE('',*,*,#33,.T.);
#52=EDGE_LOOP('',(#50,#51));
#53=FACE_OUTER_BOUND('',#52,.T.);
#54=PLANE('',#7);
#55=ADVANCED_FACE('Top',(#53),#54,.T.);
#60=ORIENTED_EDGE('',*,*,#30,.T.);
#61=ORIENTED_EDGE('',*,*,#35,.T.);
#62=ORIENTED_EDGE('',*,*,#32,.F.);
#63=ORIENTED_EDGE('',*,*,#34,.F.);
#64=EDGE_LOOP('',(#60,#61,#62,#63));
#65=FACE_OUTER_BOUND('',#64,.T.);
#66=CYLINDRICAL_SURFACE('',#5,{r:?});
#67=ADVANCED_FACE('Sliver',(#65),#66,.T.);
#70=ORIENTED_EDGE('',*,*,#31,.T.);
#71=ORIENTED_EDGE('',*,*,#34,.T.);
#72=ORIENTED_EDGE('',*,*,#33,.F.);
#73=ORIENTED_EDGE('',*,*,#35,.F.);
#74=EDGE_LOOP('',(#70,#71,#72,#73));
#75=FACE_OUTER_BOUND('',#74,.T.);
#77=ADVANCED_FACE('Wall',(#75),#66,.T.);
#80=CLOSED_SHELL('',(#45,#55,#67,#77));
#81=MANIFOLD_SOLID_BREP('Can',#80);
#82=SHAPE_REPRESENTATION('',(#81),$);
{TAIL}"
    );
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let can = &imp.bodies[0];
    assert!(can.closed && can.refused.is_none() && !can.body.is_surface(), "{:?} {:?}", can.refused, imp.warnings);
    let pi = std::f64::consts::PI;
    let m = measure(&can.body).unwrap();
    assert!(rel(m.volume, pi * r * r * h) < 1e-6, "{}", m.volume);
    assert!(rel(m.area, 2.0 * pi * r * r + 2.0 * pi * r * h) < 1e-6, "{}", m.area);
}

/// A ring torus (R 10, r 3) about z, as a closed solid: with `tube` its whole turn about the axis
/// and its tube from `tube.0` for `tube.1` radians, the gap across the tube closed by a cone
/// through the two circles where the tube ends (face #53, its seam a tube arc, the cone #57);
/// without it the whole tube for `sweep` radians from `start` about the axis, closed by two discs
/// (its seam an arc of the outer equator).
fn torus_part(tube: Option<(f64, f64)>, (start, sweep): (f64, f64)) -> String {
    let (big, small) = (10.0, 3.0);
    let p = |x: f64, y: f64, z: f64| format!("({x:.17},{y:.17},{z:.17})");
    let head = format!(
        "{HEAD}#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',(0.,0.,1.));\n#3=DIRECTION('',(1.,0.,0.));\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n#50=TOROIDAL_SURFACE('',#4,{big:?},{small:?});\n"
    );
    let tail = "#80=CLOSED_SHELL('',(#53,#57,#61));\n#81=MANIFOLD_SOLID_BREP('Torus part',#80);\n#82=SHAPE_REPRESENTATION('',(#81),$);\n";
    if let Some((v0, dv)) = tube {
        // The circles about the axis at the tube's two ends, and the cone through them from the
        // narrower one, its axis toward the wider; its sense outward from the tube.
        let v1 = v0 + dv;
        let ring = |v: f64| (big + small * v.det_cos(), small * v.det_sin());
        let ((ra, za), (rb, zb)) = (ring(v0), ring(v1));
        let ((r_near, z_near), (r_far, z_far)) = if ra < rb { ((ra, za), (rb, zb)) } else { ((rb, zb), (ra, za)) };
        let k = (z_far - z_near).signum();
        let semi = ((r_far - r_near) / (z_far - z_near).abs()).det_atan();
        // The cone's natural normal at u = 0, (1, 0, −k tan) in (radial, axial), against the way
        // out of the tube at the chord's middle.
        let (mx, mz) = (0.5 * (ra + rb) - big, 0.5 * (za + zb));
        let sense = if mx - k * semi.det_tan() * mz > 0.0 { "T" } else { "F" };
        format!(
            "{head}#5=DIRECTION('',(0.,0.,{k:.1}));
#6=CARTESIAN_POINT('',{});
#7=AXIS2_PLACEMENT_3D('',#6,#2,#3);
#8=CARTESIAN_POINT('',{});
#9=AXIS2_PLACEMENT_3D('',#8,#2,#3);
#10=VERTEX_POINT('',#11);
#11=CARTESIAN_POINT('',{});
#12=VERTEX_POINT('',#13);
#13=CARTESIAN_POINT('',{});
#30=CIRCLE('',#7,{ra:.17});
#31=CIRCLE('',#9,{rb:.17});
#40=EDGE_CURVE('',#10,#10,#30,.T.);
#41=EDGE_CURVE('',#12,#12,#31,.T.);
#14=CARTESIAN_POINT('',({big:?},0.,0.));
#15=DIRECTION('',(0.,-1.,0.));
#16=AXIS2_PLACEMENT_3D('',#14,#15,#3);
#32=CIRCLE('',#16,{small:?});
#42=EDGE_CURVE('',#10,#12,#32,.T.);
#200=ORIENTED_EDGE('',*,*,#40,.T.);
#201=ORIENTED_EDGE('',*,*,#41,.F.);
#204=ORIENTED_EDGE('',*,*,#42,.T.);
#205=ORIENTED_EDGE('',*,*,#42,.F.);
#51=EDGE_LOOP('',(#200,#204,#201,#205));
#54=FACE_OUTER_BOUND('',#51,.T.);
#53=ADVANCED_FACE('Tube',(#54),#50,.T.);
#202=ORIENTED_EDGE('',*,*,#40,.F.);
#203=ORIENTED_EDGE('',*,*,#41,.T.);
#56=EDGE_LOOP('',(#202));
#58=EDGE_LOOP('',(#203));
#59=FACE_OUTER_BOUND('',#56,.T.);
#60=FACE_BOUND('',#58,.T.);
#62=CARTESIAN_POINT('',{});
#63=AXIS2_PLACEMENT_3D('',#62,#5,#3);
#64=CONICAL_SURFACE('',#63,{r_near:.17},{semi:.17});
#57=ADVANCED_FACE('Gap',(#59,#60),#64,.{sense}.);
#80=CLOSED_SHELL('',(#53,#57));
#81=MANIFOLD_SOLID_BREP('Torus part',#80);
#82=SHAPE_REPRESENTATION('',(#81),$);
{TAIL}",
            p(0.0, 0.0, za),
            p(0.0, 0.0, zb),
            p(ra, 0.0, za),
            p(rb, 0.0, zb),
            p(0.0, 0.0, z_near),
        )
    } else {
        // A tube circle in each end's meridian plane, run with the tube angle, and the discs.
        let end = |u: f64| {
            let (c, s) = (u.det_cos(), u.det_sin());
            ((big * c, big * s), (c, s), (s, -c))
        };
        let (((x0, y0), (c0, s0), (a0x, a0y)), ((x1, y1), (c1, s1), (a1x, a1y))) = (end(start), end(start + sweep));
        format!(
            "{head}#6=CARTESIAN_POINT('',{});
#7=DIRECTION('',{});
#8=DIRECTION('',{});
#9=AXIS2_PLACEMENT_3D('',#6,#7,#8);
#14=CARTESIAN_POINT('',{});
#15=DIRECTION('',{});
#16=DIRECTION('',{});
#17=AXIS2_PLACEMENT_3D('',#14,#15,#16);
#10=VERTEX_POINT('',#11);
#11=CARTESIAN_POINT('',{});
#12=VERTEX_POINT('',#13);
#13=CARTESIAN_POINT('',{});
#30=CIRCLE('',#9,{small:?});
#31=CIRCLE('',#17,{small:?});
#40=EDGE_CURVE('',#10,#10,#30,.T.);
#41=EDGE_CURVE('',#12,#12,#31,.T.);
#32=CIRCLE('',#4,{:.17});
#43=EDGE_CURVE('',#10,#12,#32,.T.);
#200=ORIENTED_EDGE('',*,*,#40,.F.);
#201=ORIENTED_EDGE('',*,*,#41,.T.);
#204=ORIENTED_EDGE('',*,*,#43,.T.);
#205=ORIENTED_EDGE('',*,*,#43,.F.);
#51=EDGE_LOOP('',(#204,#201,#205,#200));
#54=FACE_OUTER_BOUND('',#51,.T.);
#53=ADVANCED_FACE('Tube',(#54),#50,.T.);
#202=ORIENTED_EDGE('',*,*,#40,.T.);
#56=EDGE_LOOP('',(#202));
#59=FACE_OUTER_BOUND('',#56,.T.);
#64=PLANE('',#9);
#57=ADVANCED_FACE('Start',(#59),#64,.T.);
#203=ORIENTED_EDGE('',*,*,#41,.F.);
#58=EDGE_LOOP('',(#203));
#60=FACE_OUTER_BOUND('',#58,.T.);
#65=DIRECTION('',{});
#66=AXIS2_PLACEMENT_3D('',#14,#65,#16);
#67=PLANE('',#66);
#61=ADVANCED_FACE('End',(#60),#67,.T.);
{tail}{TAIL}",
            p(x0, y0, 0.0),
            p(a0x, a0y, 0.0),
            p(c0, s0, 0.0),
            p(x1, y1, 0.0),
            p(a1x, a1y, 0.0),
            p(c1, s1, 0.0),
            p(x0 + small * c0, y0 + small * s0, 0.0),
            p(x1 + small * c1, y1 + small * s1, 0.0),
            big + small,
            p(-a1x, -a1y, 0.0),
        )
    }
}

/// A torus face round most of its tube off the tube's quarter lines (326° of the tube from
/// −113.8°, as an exhaust collector has it) needed a fifth quarter along the tube: its form ran
/// past a full turn of the tube and SMLib refused the solid. Its tube start moves to where the
/// face's tube begins: the same torus, a form of four quarters along the tube, and the solid with
/// its exact volume and area. A face round the whole tube (300° about the axis from 75°, which
/// turns its frame instead) keeps its tube start and its four quarters.
#[test]
fn a_torus_face_round_most_of_its_tube_is_formed_within_one_turn_of_it() {
    use std::f64::consts::PI;
    let (big, small) = (10.0f64, 3.0f64);
    let (v0, dv) = ((-113.8f64).to_radians(), 326f64.to_radians());
    for (tube, about) in [(Some((v0, dv)), (0.0, 2.0 * PI)), (None, (75f64.to_radians(), 300f64.to_radians()))] {
        let imp = step_import(&torus_part(tube, about)).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        let b = &imp.bodies[0];
        assert!(b.closed && b.refused.is_none(), "{tube:?}: {:?} {:?}", b.refused, imp.warnings);
        let face = b.face_origin.iter().position(|f| *f == 53).unwrap();
        let record = b.body.record();
        let Some(solidcore_record::brep::Surface::RationalSpline { v_knots, .. }) = record.faces[face].nurbs.as_deref() else {
            panic!("the tube's form")
        };
        assert!(v_knots[v_knots.len() - 1] - v_knots[0] <= 4.0, "{tube:?}: the tube's form spans {v_knots:?}");
        let m = measure(&b.body).unwrap();
        let (volume, area) = match tube {
            Some((v0, dv)) => {
                // The whole torus less the segment of the tube the cone cuts off, revolved
                // (Pappus); the tube's face and the cone's.
                let gap = 2.0 * PI - dv;
                let segment = 0.5 * small * small * (gap - gap.det_sin());
                let centroid = 4.0 * small * (0.5 * gap).det_sin().det_powi(3) / (3.0 * (gap - gap.det_sin()));
                let middle = v0 + dv + 0.5 * gap;
                let volume = 2.0 * PI * PI * big * small * small - segment * 2.0 * PI * (big + centroid * middle.det_cos());
                let ring = |v: f64| big + small * v.det_cos();
                let chord = 2.0 * small * (0.5 * gap).det_sin();
                let area = 2.0 * PI * small * (big * dv + small * ((v0 + dv).det_sin() - v0.det_sin())) + PI * (ring(v0) + ring(v0 + dv)) * chord;
                (volume, area)
            }
            None => {
                assert_eq!(v_knots[v_knots.len() - 1] - v_knots[0], 4.0, "a whole tube is four quarters");
                let sweep = about.1;
                (PI * small * small * big * sweep, sweep * 2.0 * PI * small * big + 2.0 * PI * small * small)
            }
        };
        assert!(rel(m.volume, volume) < 1e-6, "{tube:?}: volume {} vs {volume}", m.volume);
        assert!(rel(m.area, area) < 1e-6, "{tube:?}: area {} vs {area}", m.area);
    }
}

/// A body's physical material goes out as a STEP material property and comes back on the body it
/// was written for (#25169), each of two bodies with its own; a body with no material writes the
/// very bytes it wrote before materials were written, and comes back with none.
#[test]
fn a_bodys_material_goes_out_and_comes_back() {
    let block = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let pin = cylinder(Vec3::new(40.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 2.0, 8.0).unwrap();
    let plain = step_export(&[&block, &pin], "materials").unwrap();
    assert!(!plain.contains("PROPERTY_DEFINITION") && !plain.contains("MASS_UNIT"), "{plain}");
    assert_eq!(step_import(&plain).unwrap().bodies.iter().map(|b| b.material.clone()).collect::<Vec<_>>(), vec![None, None]);

    let steel = crate::PhysicalMaterial { name: "Steel".into(), density: 7.85 };
    let brass = crate::PhysicalMaterial { name: "Brass".into(), density: 8.5 };
    let block_steel = block.clone().with_material(Some(steel));
    let pin_brass = pin.clone().with_material(Some(brass));
    let text = step_export(&[&block_steel, &pin_brass], "materials").unwrap();
    let imp = step_import(&text).unwrap();
    // The material properties are the bodies' materials, not text properties of their parts.
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    let got: Vec<(f64, Option<FileMaterial>)> =
        imp.bodies.iter().map(|b| (measure(&b.body).unwrap().bbox.min.x.round(), b.material.clone())).collect();
    let file = |name: &str, density: f64| Some(FileMaterial { name: Some(name.into()), density: Some(density) });
    assert_eq!(got, vec![(0.0, file("Steel", 7.85)), (38.0, file("Brass", 8.5))]);
    // Both with one material: it is the part's, and every body of the part has it.
    let both =
        step_export(&[&block_steel, &pin.with_material(Some(crate::PhysicalMaterial { name: "Steel".into(), density: 7.85 }))], "materials").unwrap();
    assert!(!both.contains("SHAPE_ASPECT"), "{both}");
    assert!(step_import(&both).unwrap().bodies.iter().all(|b| b.material == file("Steel", 7.85)));
}

/// The material property of `of` as the CAx-IF practice writes it (`#base` to `#base + 7`): the
/// name `name` and the density `kg_m3` in kilograms per cubic metre (the unit #34 that
/// [`MATERIAL_UNITS`] writes), in the context #20.
fn material_property(base: u64, of: &str, name: &str, kg_m3: &str) -> String {
    let n = |k: u64| base + k;
    format!(
        "#{}=PROPERTY_DEFINITION('material property','material name',{of});\n#{}=DESCRIPTIVE_REPRESENTATION_ITEM('{name}','{name}');\n\
         #{}=REPRESENTATION('material name',(#{}),#20);\n#{}=PROPERTY_DEFINITION_REPRESENTATION(#{},#{});\n\
         #{}=PROPERTY_DEFINITION('material property','density',{of});\n\
         #{}=MEASURE_REPRESENTATION_ITEM('density measure',POSITIVE_RATIO_MEASURE({kg_m3}),#34);\n\
         #{}=REPRESENTATION('density',(#{}),#20);\n#{}=PROPERTY_DEFINITION_REPRESENTATION(#{},#{});\n",
        n(0),
        n(1),
        n(2),
        n(1),
        n(3),
        n(0),
        n(2),
        n(4),
        n(5),
        n(6),
        n(5),
        n(7),
        n(4),
        n(6)
    )
}

/// Kilograms per cubic metre (#34), and the contexts the products need (#8, #9).
const MATERIAL_UNITS: &str = "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n\
    #30=(MASS_UNIT()NAMED_UNIT(*)SI_UNIT(.KILO.,.GRAM.));\n#31=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.));\n\
    #32=DERIVED_UNIT_ELEMENT(#30,1.);\n#33=DERIVED_UNIT_ELEMENT(#31,-3.);\n#34=DERIVED_UNIT((#32,#33));\n";

/// The unit cube (#101) and its closed shell (#100) in millimetres (context #20), with
/// [`MATERIAL_UNITS`] and `entities`.
fn cube_with(entities: &str) -> Vec<(u64, Option<FileMaterial>)> {
    let mut t = String::from(HEAD);
    t += &cube_entities();
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += MATERIAL_UNITS;
    t += entities;
    t += TAIL;
    let imp = step_import(&t).unwrap();
    imp.bodies.iter().map(|b| (b.source_item, b.material.clone())).collect()
}

fn file_material(name: &str, density: f64) -> Option<FileMaterial> {
    Some(FileMaterial { name: Some(name.into()), density: Some(density) })
}

/// A part's material reaches a solid its shape places by a mapped item (#25169 review): the
/// part's shape #60 maps #63, which holds the cube.
#[test]
fn a_parts_material_reaches_a_solid_it_maps() {
    let file = file_material;
    let mapped = product(50, "Plate")
        + "#60=SHAPE_REPRESENTATION('',(#61,#65),#20);\n#61=MAPPED_ITEM('',#62,#65);\n#62=REPRESENTATION_MAP(#65,#63);\n\
           #63=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101,#65),#20);\n#64=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n\
           #65=AXIS2_PLACEMENT_3D('',#66,$,$);\n#66=CARTESIAN_POINT('',(0.,0.,0.));\n"
        + &material_property(700, "#50", "Steel", "7850.");
    assert_eq!(cube_with(&mapped), vec![(101, file("Steel", 7.85))]);
}

/// Two parts whose shapes are the one representation of the cube, each with a material of its own
/// (#25169 review): each part's body has its own part's material.
#[test]
fn parts_sharing_a_solid_each_give_it_their_own_material() {
    let file = file_material;
    let shared = product(50, "Steel part")
        + &product(70, "Aluminium part")
        + "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n\
           #81=SHAPE_DEFINITION_REPRESENTATION(#74,#60);\n"
        + &material_property(700, "#50", "Steel", "7850.")
        + &material_property(720, "#70", "Aluminium", "2700.");
    assert_eq!(cube_with(&shared), vec![(101, file("Steel", 7.85)), (101, file("Aluminium", 2.7))]);
}

/// A representation two parts both own keeps, where one of them maps it, that part's material,
/// not the other part's for having the lower id (#25169 review, raised by CodeRabbit): the
/// Aluminium part's shape #60 maps #63, which holds the cube and which a relationship links to
/// #60, so that both parts own both. Every body of each part has its own part's material.
#[test]
fn a_mapped_representation_two_parts_own_keeps_the_mapping_parts_material() {
    let mut t = String::from(HEAD);
    t += &cube_entities();
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += MATERIAL_UNITS;
    t += &(product(50, "Steel part")
        + &product(70, "Aluminium part")
        + "#63=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101,#65),#20);
#64=SHAPE_DEFINITION_REPRESENTATION(#54,#63);
           #60=SHAPE_REPRESENTATION('',(#61,#65),#20);
#61=MAPPED_ITEM('',#62,#65);
#62=REPRESENTATION_MAP(#65,#63);
           #81=SHAPE_DEFINITION_REPRESENTATION(#74,#60);
#82=SHAPE_REPRESENTATION_RELATIONSHIP('','',#60,#63);
           #65=AXIS2_PLACEMENT_3D('',#66,$,$);
#66=CARTESIAN_POINT('',(0.,0.,0.));
" + &material_property(700, "#50", "Steel", "7850.")
        + &material_property(720, "#70", "Aluminium", "2700."));
    t += TAIL;
    let imp = step_import(&t).unwrap();
    let got: Vec<(String, Option<FileMaterial>)> =
        imp.bodies.iter().map(|b| (b.path.last().cloned().unwrap_or_default(), b.material.clone())).collect();
    assert!(got.iter().any(|(part, _)| part == "Aluminium part") && got.iter().any(|(part, _)| part == "Steel part"), "{got:?}");
    for (part, material) in &got {
        let want = if part == "Steel part" { file_material("Steel", 7.85) } else { file_material("Aluminium", 2.7) };
        assert_eq!(material, &want, "{part}: {got:?}");
    }
}

/// A surface model of the cube's closed shell beside a unit square sheet at z = 5: the shell comes
/// in as a solid of its own (#100), the sheet as the model (#110), and both have the material of
/// the part, or of a shape aspect of the model (#25169 review).
#[test]
fn a_surface_models_solid_piece_has_the_models_material() {
    let file = file_material;
    let mut model = String::new();
    let corners = [(0, 0), (1, 0), (1, 1), (0, 1)];
    for (i, (x, y)) in corners.iter().enumerate() {
        model += &format!("#{}=CARTESIAN_POINT('',({x}.,{y}.,5.));\n#{}=VERTEX_POINT('',#{});\n", 800 + i, 810 + i, 800 + i);
    }
    let mut oes = Vec::new();
    for i in 0..4 {
        let (a, b) = (corners[i], corners[(i + 1) % 4]);
        model += &format!("#{}=DIRECTION('',({}.,{}.,0.));\n#{}=VECTOR('',#{},1.);\n", 820 + 2 * i, b.0 - a.0, b.1 - a.1, 821 + 2 * i, 820 + 2 * i);
        model += &format!("#{}=LINE('',#{},#{});\n", 830 + i, 800 + i, 821 + 2 * i);
        model += &format!("#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n", 840 + i, 810 + i, 810 + (i + 1) % 4, 830 + i);
        model += &format!("#{}=ORIENTED_EDGE('',*,*,#{},.T.);\n", 850 + i, 840 + i);
        oes.push(format!("#{}", 850 + i));
    }
    model += &format!("#860=EDGE_LOOP('',({}));\n#861=FACE_OUTER_BOUND('',#860,.T.);\n", oes.join(","));
    model += "#862=CARTESIAN_POINT('',(0.,0.,5.));\n#863=DIRECTION('',(0.,0.,1.));\n#864=AXIS2_PLACEMENT_3D('',#862,#863,$);\n#865=PLANE('',#864);\n";
    model += "#866=ADVANCED_FACE('',(#861),#865,.T.);\n#130=OPEN_SHELL('',(#866));\n#110=SHELL_BASED_SURFACE_MODEL('Thigh',(#100,#130));\n";
    model += &product(50, "Thigh");
    model += "#60=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#110),#20);\n#61=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n";
    let of_part = model.clone() + &material_property(700, "#50", "Steel", "7850.");
    assert_eq!(cube_with(&of_part), vec![(100, file("Steel", 7.85)), (110, file("Steel", 7.85))]);
    let aspect = "#40=SHAPE_ASPECT('Thigh','',#54,.F.);\n#41=PROPERTY_DEFINITION('','',#40);\n#42=SHAPE_REPRESENTATION('',(#110),#20);\n\
                  #43=SHAPE_DEFINITION_REPRESENTATION(#41,#42);\n";
    let of_aspect = model + aspect + &material_property(700, "#40", "Brass", "8500.");
    assert_eq!(cube_with(&of_aspect), vec![(100, file("Brass", 8.5)), (110, file("Brass", 8.5))]);
}

/// A colour comes in with its name in the file: `COLOUR_RGB`'s own, or a pre-defined colour's,
/// decoded and made safe as a design keeps names (no control characters, at most 128
/// characters); an empty or blank name is none. A face's over-riding style names the face's
/// colour, a see-through style keeps its name, and an export writes the names back.
#[test]
fn colour_names_come_in_with_their_colours_and_go_out_again() {
    let style = |id: u64, item: &str, colour: &str, extra: &str| {
        format!(
            "#{id}=STYLED_ITEM('',(#{}),{item});\n#{}=PRESENTATION_STYLE_ASSIGNMENT((#{}));\n#{}=SURFACE_STYLE_USAGE(.BOTH.,#{});\n#{}=SURFACE_SIDE_STYLE('',(#{}{extra}));\n#{}=SURFACE_STYLE_FILL_AREA(#{});\n#{}=FILL_AREA_STYLE('',(#{}));\n#{}=FILL_AREA_STYLE_COLOUR('',#{});\n#{}={colour};\n",
            id + 1,
            id + 1,
            id + 2,
            id + 2,
            id + 3,
            id + 3,
            id + 4,
            id + 4,
            id + 5,
            id + 5,
            id + 6,
            id + 6,
            id + 7,
            id + 7,
        )
    };
    let import = |styles: &str| {
        let mut t = String::from(HEAD);
        t += &cube_entities();
        t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n";
        t += styles;
        t += TAIL;
        let imp = step_import(&t).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        imp.bodies.into_iter().next().unwrap()
    };
    // An opaque colour without a name needs no paint; with one, the paint holds it.
    let named = |name: &str| import(&style(70, "#101", &format!("COLOUR_RGB('{name}',1.,0.5,0.)"), "")).body.paint().and_then(|p| p.name.clone());
    assert_eq!(named("Steel - Satin").as_deref(), Some("Steel - Satin"));
    assert_eq!(named("Opaque(97,69,55)").as_deref(), Some("Opaque(97,69,55)"));
    assert_eq!(named(""), None);
    assert_eq!(named("   "), None);
    assert_eq!(named("  Blue  ").as_deref(), Some("Blue"));
    assert_eq!(named(r"Bl\X2\00E9\X0\").as_deref(), Some("Blé"), "escapes are decoded");
    assert_eq!(named(r"a\X\0Ab\X\09c").as_deref(), Some("abc"), "control characters are dropped");
    assert_eq!(named(&"x".repeat(300)).map(|n| n.chars().count()), Some(crate::COLOUR_NAME_MAX));
    // A pre-defined colour is called by its name.
    let red = import(&style(70, "#101", "DRAUGHTING_PRE_DEFINED_COLOUR('red')", ""));
    assert_eq!((red.color, red.body.paint().unwrap().name.as_deref()), (Some([1.0, 0.0, 0.0]), Some("red")));
    // A see-through colour keeps its name.
    let glass = import(&(style(70, "#101", "COLOUR_RGB('Smoked',0.4,0.4,0.4)", ",#90") + "#90=SURFACE_STYLE_TRANSPARENT(0.5);\n"));
    let paint = glass.body.paint().unwrap();
    assert_eq!((paint.opacity, paint.name.as_deref()), (0.5, Some("Smoked")));
    // A face over-ridden by a style of its own: its colour is named as the file names it.
    let cube = cube_entities();
    let face = cube.split('\n').find(|l| l.contains("=ADVANCED_FACE(")).and_then(|l| l.split('=').next()).unwrap().to_string();
    let styles = style(70, "#101", "COLOUR_RGB('Body grey',0.5,0.5,0.5)", "") + &style(80, &face, "COLOUR_RGB('Accent',0.,0.,1.)", "");
    let painted = import(&styles);
    let paint = painted.body.paint().unwrap();
    assert_eq!(paint.name.as_deref(), Some("Body grey"));
    assert_eq!(paint.faces.iter().map(|f| (f.color, f.name.as_deref())).collect::<Vec<_>>(), [([0.0, 0.0, 1.0], Some("Accent"))]);
    // Written out and read back, the names come back with their colours.
    let text = step_export(&[&painted.body.clone().with_color(painted.color)], "named").unwrap();
    assert!(text.contains("COLOUR_RGB('Body grey'") && text.contains("COLOUR_RGB('Accent'"), "{text}");
    let back = step_import(&text).unwrap().bodies.remove(0);
    let back_paint = back.body.paint().unwrap();
    assert_eq!(back_paint.name.as_deref(), Some("Body grey"));
    assert_eq!(back_paint.faces.iter().map(|f| f.name.as_deref()).collect::<Vec<_>>(), [Some("Accent")]);
}

/// #38463: a file can style the outside (`.POSITIVE.`) and the inside (`.NEGATIVE.`) of one face
/// apart. The outside's colour and see-through part are the face's, whichever is listed first; the
/// inside's are used only where nothing styles the outside.
#[test]
fn a_face_styled_apart_on_its_two_sides_takes_its_outside() {
    // One side's style from `#id`: red 0.6 outside, grey 0.9 inside; `clear` is its transparency.
    let usage = |id: u64, side: &str, red: &str, clear: Option<&str>| {
        let [a, b, c, d, e, t] = [1, 2, 3, 4, 5, 6].map(|k| id + k);
        let (extra, see_through) = clear.map_or(Default::default(), |v| (format!(",#{t}"), format!("#{t}=SURFACE_STYLE_TRANSPARENT({v});\n")));
        format!(
            "#{id}=SURFACE_STYLE_USAGE(.{side}.,#{a});\n#{a}=SURFACE_SIDE_STYLE('',(#{b}{extra}));\n#{b}=SURFACE_STYLE_FILL_AREA(#{c});\n#{c}=FILL_AREA_STYLE('',(#{d}));\n#{d}=FILL_AREA_STYLE_COLOUR('',#{e});\n#{e}=COLOUR_RGB('',{red},0.5,0.5);\n{see_through}"
        )
    };
    let cube = cube_entities();
    let face = cube.split('\n').find(|l| l.contains("=ADVANCED_FACE(")).and_then(|l| l.split('=').next()).unwrap().to_string();
    let read = |usages: &str, order: &str| {
        let mut t = String::from(HEAD);
        t += &cube;
        t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n";
        t += &format!("#70=STYLED_ITEM('',(#71),{face});\n#71=PRESENTATION_STYLE_ASSIGNMENT(({order}));\n{usages}");
        t += TAIL;
        let imp = step_import(&t).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        let paint = imp.bodies[0].body.paint().unwrap();
        assert_eq!(paint.faces.len(), 1);
        (paint.faces[0].color[0], paint.faces[0].opacity)
    };
    let (outside, inside) = (usage(80, "POSITIVE", "0.6", None), usage(90, "NEGATIVE", "0.9", Some("0.5")));
    let both = outside.clone() + &inside;
    for order in ["#80,#90", "#90,#80"] {
        assert_eq!(read(&both, order), (0.6, 1.0), "{order}: the outside, which is not see-through");
    }
    assert_eq!(read(&(usage(80, "BOTH", "0.6", Some("0.25")) + &inside), "#80,#90"), (0.6, 0.75), "both sides, then the inside again");
    assert_eq!(read(&inside, "#90"), (0.9, 0.5), "the inside alone");
    // The inside styled by an item of its own, after the outside's.
    let apart = format!("#75=STYLED_ITEM('',(#76),{face});\n#76=PRESENTATION_STYLE_ASSIGNMENT((#90));\n");
    assert_eq!(read(&(apart + &both), "#80"), (0.6, 1.0), "two styled items: the outside, which is not see-through");
}

/// A body an `INVISIBILITY` record names, through its styled item, its representation or a
/// presentation layer it is assigned to, is read hidden; the body is still there, so it can be
/// shown again.
#[test]
fn an_invisibility_record_hides_its_styled_item_and_representation() {
    let import = |extra: &str| {
        let mut t = String::from(HEAD);
        t += &cube_entities();
        t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n";
        t += extra;
        t += TAIL;
        step_import(&t).unwrap()
    };
    // A styled item: the record names the item, not the solid it styles.
    let styled = import("#70=STYLED_ITEM('',(),#101);\n#459=INVISIBILITY((#70));\n");
    assert_eq!(styled.bodies.len(), 1, "{:?}", styled.warnings);
    assert!(styled.bodies[0].hidden);
    assert!(measure(&styled.bodies[0].body).unwrap().volume > 0.0, "the hidden body is still modelled");
    // A representation: every item it lists is hidden.
    let represented = import("#459=INVISIBILITY((#60));\n");
    assert_eq!(represented.bodies.len(), 1, "{:?}", represented.warnings);
    assert!(represented.bodies[0].hidden);
    // A layer: every item assigned to it is hidden, whether the layer lists the solid or its
    // representation.
    let layered = import("#80=PRESENTATION_LAYER_ASSIGNMENT('Hidden parts','',(#101));\n#459=INVISIBILITY((#80));\n");
    assert_eq!(layered.bodies.len(), 1, "{:?}", layered.warnings);
    assert!(layered.bodies[0].hidden, "a body on a hidden layer");
    let layered = import("#80=PRESENTATION_LAYER_ASSIGNMENT('Hidden parts','',(#60));\n#459=INVISIBILITY((#80));\n");
    assert!(layered.bodies[0].hidden, "a representation on a hidden layer");
    // A layer no INVISIBILITY record names leaves its items shown.
    let shown_layer = import("#80=PRESENTATION_LAYER_ASSIGNMENT('Parts','',(#101));\n");
    assert!(!shown_layer.bodies[0].hidden);
    // A file with no INVISIBILITY record leaves the body shown.
    let shown = import("");
    assert_eq!(shown.bodies.len(), 1, "{:?}", shown.warnings);
    assert!(!shown.bodies[0].hidden);
}

/// The presentation layer a file puts a body on is read with it, whether the layer lists the
/// solid, its styled item or its representation; a body on two layers is on the first, a blank
/// layer name is no layer, and a body on none has none.
#[test]
fn a_body_is_read_with_the_layer_it_is_assigned_to() {
    let layer_of = |extra: &str| {
        let mut t = String::from(HEAD);
        t += &cube_entities();
        t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n";
        t += extra;
        t += TAIL;
        let imported = step_import(&t).unwrap();
        assert_eq!(imported.bodies.len(), 1, "{:?}", imported.warnings);
        imported.bodies[0].layer.clone()
    };
    assert_eq!(layer_of("#80=PRESENTATION_LAYER_ASSIGNMENT('Frame/Rails','',(#101));\n").as_deref(), Some("Frame/Rails"));
    assert_eq!(layer_of("#70=STYLED_ITEM('',(),#101);\n#80=PRESENTATION_LAYER_ASSIGNMENT('Styled','',(#70));\n").as_deref(), Some("Styled"));
    assert_eq!(layer_of("#80=PRESENTATION_LAYER_ASSIGNMENT('Represented','',(#60));\n").as_deref(), Some("Represented"));
    let two = "#80=PRESENTATION_LAYER_ASSIGNMENT('First','',(#101));\n#81=PRESENTATION_LAYER_ASSIGNMENT('Second','',(#101));\n";
    assert_eq!(layer_of(two).as_deref(), Some("First"));
    assert_eq!(layer_of("#80=PRESENTATION_LAYER_ASSIGNMENT(' ','',(#101));\n"), None);
    assert_eq!(layer_of(""), None);
}

/// #12291: a part styled with a surface colour and, beside it, a curve style (its edges) is the
/// surface colour, whichever style the file lists first or last. The edge's colour once painted
/// the whole solid, because the first colour found was taken.
#[test]
fn a_curve_style_beside_a_surface_style_does_not_colour_the_solid() {
    let surface = "#71=PRESENTATION_STYLE_ASSIGNMENT((#72));\n#72=SURFACE_STYLE_USAGE(.BOTH.,#73);\n#73=SURFACE_SIDE_STYLE('',(#74));\n#74=SURFACE_STYLE_FILL_AREA(#75);\n#75=FILL_AREA_STYLE('',(#76));\n#76=FILL_AREA_STYLE_COLOUR('',#77);\n#77=COLOUR_RGB('',1.,0.5,0.);\n";
    let curve = "#81=PRESENTATION_STYLE_ASSIGNMENT((#82));\n#82=CURVE_STYLE('',#83,POSITIVE_LENGTH_MEASURE(0.1),#84);\n#83=DRAUGHTING_PRE_DEFINED_CURVE_FONT('continuous');\n#84=COLOUR_RGB('',0.,0.,1.);\n";
    for (list, name) in [("(#71,#81)", "surface first"), ("(#81,#71)", "curve first")] {
        let mut t = String::from(HEAD);
        t += &cube_entities();
        t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n";
        t += &format!("#70=STYLED_ITEM('',{list},#101);\n");
        t += surface;
        t += curve;
        t += TAIL;
        let imp = step_import(&t).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{name}: {:?}", imp.warnings);
        assert_eq!(imp.bodies[0].color, Some([1.0, 0.5, 0.0]), "{name}");
    }
    // A surface style whose boundary lines are drawn in another colour is still its fill's colour.
    let mut t = String::from(HEAD);
    t += &cube_entities();
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);
#70=STYLED_ITEM('',(#71),#101);
";
    t += &surface.replace("SURFACE_SIDE_STYLE('',(#74))", "SURFACE_SIDE_STYLE('',(#74,#78))");
    t += "#78=SURFACE_STYLE_BOUNDARY(#79);
#79=CURVE_STYLE_RENDERING(.CONSTANT_SHADING.,#80);
#80=SURFACE_RENDERING_PROPERTIES(#84);
#84=COLOUR_RGB('',0.,0.,1.);
";
    t += TAIL;
    assert_eq!(step_import(&t).unwrap().bodies[0].color, Some([1.0, 0.5, 0.0]), "boundary lines");
    // A solid styled with a curve style alone has no colour of its own.
    let mut t = String::from(HEAD);
    t += &cube_entities();
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n#70=STYLED_ITEM('',(#81),#101);\n";
    t += curve;
    t += TAIL;
    assert_eq!(step_import(&t).unwrap().bodies[0].color, None);
}

/// Entities written one by one, numbered as they come.
#[derive(Default)]
struct Entities(Vec<String>);

impl Entities {
    fn add(&mut self, e: impl Into<String>) -> usize {
        self.0.push(e.into());
        self.0.len()
    }
    fn axis(&mut self, o: [f64; 3], z: [f64; 3], x: [f64; 3]) -> usize {
        let v = |p: [f64; 3]| format!("({:?},{:?},{:?})", p[0], p[1], p[2]);
        let o = self.add(format!("CARTESIAN_POINT('',{})", v(o)));
        let z = self.add(format!("DIRECTION('',{})", v(z)));
        let x = self.add(format!("DIRECTION('',{})", v(x)));
        self.add(format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"))
    }
    fn vertex(&mut self, p: [f64; 3]) -> usize {
        let p = self.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2]));
        self.add(format!("VERTEX_POINT('',#{p})"))
    }
    /// A face of one outer bound of `(edge, orientation)` uses.
    fn face(&mut self, uses: &[(usize, bool)], surface: usize) -> usize {
        let oes: Vec<String> =
            uses.iter().map(|&(e, o)| format!("#{}", self.add(format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if o { "T" } else { "F" })))).collect();
        let l = self.add(format!("EDGE_LOOP('',({}))", oes.join(",")));
        let b = self.add(format!("FACE_OUTER_BOUND('',#{l},.T.)"));
        self.add(format!("ADVANCED_FACE('',(#{b}),#{surface},.T.)"))
    }
    /// The file of one closed solid of `faces`, in millimetres.
    fn solid(mut self, faces: &[usize]) -> String {
        let list: Vec<String> = faces.iter().map(|f| format!("#{f}")).collect();
        let shell = self.add(format!("CLOSED_SHELL('',({}))", list.join(",")));
        let brep = self.add(format!("MANIFOLD_SOLID_BREP('part',#{shell})"));
        let n = self.0.len();
        self.add(format!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{},#{}))REPRESENTATION_CONTEXT('',''))",
            n + 2,
            n + 3,
            n + 4
        ));
        self.add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-3),#{},'','')", n + 3));
        self.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        self.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
        self.add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{brep}),#{})", n + 1));
        let body: String = self.0.iter().enumerate().map(|(i, e)| format!("#{}={e};\n", i + 1)).collect();
        format!("{HEAD}{body}{TAIL}")
    }
}

fn assert_closed_solid(text: &str, faces: usize, volume: f64) {
    let imp = step_import(text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let body = &imp.bodies[0];
    assert!(body.closed && body.refused.is_none(), "{:?}", imp.warnings);
    assert_eq!(body.face_origin.len(), faces, "{:?}", imp.warnings);
    let m = measure(&body.body).unwrap();
    assert!(rel(m.volume, volume) < 1e-4, "volume {} vs {volume}: {:?}", m.volume, imp.warnings);
}

/// #40001: a barrel between two flats, its side a torus whose tube is wider than its ring, so that
/// it crosses its own axis, away from the barrel. The torus's axis leans by 3e-8 to 1e-7 rad off the
/// rims' and its seam starts as little beside the rims' start, as a writer's rounding leaves them.
/// The seam joined to the rims takes the trims off their edges by no more than it moves their
/// ends. That was undone as if it were beside the torus's pole, and the side was left out.
///
/// By hand, with ring radius a and tube radius b: the volume is pi times the integral of
/// (a + sqrt(b^2 - z^2))^2, and its primitive is
/// a^2 z + a (z sqrt(b^2 - z^2) + b^2 asin(z / b)) + b^2 z - z^3 / 3.
#[test]
fn a_barrel_whose_torus_leans_a_hair_and_starts_beside_its_rims_keeps_its_side() {
    let barrels = [
        (
            24.14458805453951,
            30.040158613935716,
            [-12.14790373168323, 12.14790373168323],
            [-1.587983725433854e-08, -6.817500105446074e-08],
            8.942817426479754e-08,
        ),
        (
            6.483011865658687,
            12.521301141233128,
            [-11.318279371481815, 11.318279371481815],
            [-5.3494622851485835e-08, -8.916667112173318e-08],
            -3.5619328882363443e-07,
        ),
        (
            8.171155666596864,
            24.6629336956812,
            [-10.910646248500905, 4.138383068948729],
            [-9.464514874659553e-09, 7.793345658929689e-08],
            1.6035513745161454e-07,
        ),
        (
            10.869509757471771,
            17.385637642455347,
            [-12.189920745581066, 12.189920745581066],
            [-1.7989784648207446e-08, 3.461276065457433e-08],
            -2.868887414618628e-07,
        ),
        (
            18.494554006010503,
            27.596825916774442,
            [-14.402410396967007, 14.402410396967007],
            [1.9579509892474256e-08, 2.866788189779322e-08],
            -1.5448444665240044e-07,
        ),
        (
            5.297360023772579,
            8.310923127349735,
            [-2.102801204418839, 3.6752482251703724],
            [-2.3745869130849618e-08, 2.8702792858375895e-08],
            -3.872075935119872e-07,
        ),
    ];
    for (a, b, ends, lean, start) in barrels {
        let (up, down, x) = ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        let across = |z: f64| (b * b - z * z).sqrt();
        let mut w = Entities::default();
        let rims = ends.map(|z| {
            let radius: f64 = a + across(z);
            let v = w.vertex([radius, 0.0, z]);
            let axis = w.axis([0.0, 0.0, z], up, x);
            let circle = w.add(format!("CIRCLE('',#{axis},{radius:?})"));
            w.add(format!("EDGE_CURVE('',#{v},#{v},#{circle},.T.)"))
        });
        let axis = w.axis([0.0; 3], [lean[0], lean[1], 1.0], [1.0, start, 0.0]);
        let torus = w.add(format!("TOROIDAL_SURFACE('',#{axis},{a:?},{b:?})"));
        let bounds = [(rims[0], "T"), (rims[1], "F")].map(|(e, way)| {
            let used = w.add(format!("ORIENTED_EDGE('',*,*,#{e},.{way}.)"));
            let l = w.add(format!("EDGE_LOOP('',(#{used}))"));
            w.add(format!("FACE_BOUND('',#{l},.T.)"))
        });
        let mut faces = vec![w.add(format!("ADVANCED_FACE('',(#{},#{}),#{torus},.T.)", bounds[0], bounds[1]))];
        for (z, normal, rim, way) in [(ends[0], down, rims[0], false), (ends[1], up, rims[1], true)] {
            let axis = w.axis([0.0, 0.0, z], normal, x);
            let plane = w.add(format!("PLANE('',#{axis})"));
            faces.push(w.face(&[(rim, way)], plane));
        }
        let text = w.solid(&faces).replace("LENGTH_MEASURE(1.E-3)", "LENGTH_MEASURE(1.E-5)");
        let below = |z: f64| a * a * z + a * (z * across(z) + b * b * (z / b).det_asin()) + b * b * z - z * z * z / 3.0;
        let volume = std::f64::consts::PI * (below(ends[1]) - below(ends[0]));
        let case = format!("ring {a}, tube {b}");
        let imp = step_import(&text).unwrap_or_else(|e| panic!("{case}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{case}: {:?}", imp.warnings);
        let body = &imp.bodies[0];
        assert!(body.closed && body.face_origin.len() == 3, "{case}: {:?}", imp.warnings);
        let got = measure(&body.body).unwrap_or_else(|e| panic!("{case}: {e}")).volume;
        assert!(rel(got, volume) < 1e-7, "{case}: volume {got}, by hand {volume}");
    }
}

/// A ball end cut by a plane, its sphere split in two along a meridian plane through its pole,
/// each half a loop from the rim down to the pole and back up the meridian half a turn round,
/// with the meridian circles placed from the rim (as files write them): at the pole the
/// parameter round the axis is anything, so the loop's turns are counted from the points either
/// side of it. Both halves read and the solid is closed.
#[test]
fn a_ball_end_split_through_its_pole_imports_closed() {
    let (r, h) = (1.5_f64, 0.7_f64);
    let rim = (r * r - h * h).sqrt();
    let mut w = Entities::default();
    let (east, west, pole) = (w.vertex([rim, 0.0, h]), w.vertex([-rim, 0.0, h]), w.vertex([0.0, 0.0, -r]));
    let circle = |w: &mut Entities, o: [f64; 3], z: [f64; 3], x: [f64; 3], radius: f64| {
        let a = w.axis(o, z, x);
        w.add(format!("CIRCLE('',#{a},{radius:?})"))
    };
    let rim_c = circle(&mut w, [0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], rim);
    let rim_n = w.add(format!("EDGE_CURVE('',#{east},#{west},#{rim_c},.T.)"));
    let rim_s = w.add(format!("EDGE_CURVE('',#{west},#{east},#{rim_c},.T.)"));
    let east_c = circle(&mut w, [0.0; 3], [0.0, -1.0, 0.0], [rim / r, 0.0, h / r], r);
    let west_c = circle(&mut w, [0.0; 3], [0.0, 1.0, 0.0], [-rim / r, 0.0, h / r], r);
    let up_east = w.add(format!("EDGE_CURVE('',#{pole},#{east},#{east_c},.T.)"));
    let up_west = w.add(format!("EDGE_CURVE('',#{pole},#{west},#{west_c},.T.)"));
    let sphere = |w: &mut Entities| {
        let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        w.add(format!("SPHERICAL_SURFACE('',#{a},{r:?})"))
    };
    let (s1, s2) = (sphere(&mut w), sphere(&mut w));
    let north = w.face(&[(up_west, true), (rim_n, false), (up_east, false)], s1);
    let south = w.face(&[(up_east, true), (rim_s, false), (up_west, false)], s2);
    let top = w.axis([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let plane = w.add(format!("PLANE('',#{top})"));
    let disk = w.face(&[(rim_n, true), (rim_s, true)], plane);
    // The cap below z = h: π H² (3R − H) / 3 with H = R + h.
    let cap = r + h;
    assert_closed_solid(&w.solid(&[north, south, disk]), 3, std::f64::consts::PI * cap * cap * (3.0 * r - cap) / 3.0);
}

/// A lens-like solid: a dome turned about the x axis from a quadratic B-spline profile that
/// starts on the axis, a cylindrical band and a flat back, each split into halves along the
/// plane z = 0, with no pcurves in the file (as a 2016 lens export has it). Each dome half is a
/// SURFACE_OF_REVOLUTION face bounded by its two meridians (B-spline edges meeting at the pole)
/// and half the rim circle, and its loop starts on a meridian, runs into the pole and comes back
/// out on the other one. The band's frame is turned 45° about the axis, so the rim is labelled
/// on it and has no closed-form pcurve on the dome. The meridian out of the pole and the rim's
/// first point were projected from the last point before the pole, across the axis, and
/// settled on the pole: each half's box stopped a sample short of its meridian, the rim's pcurve
/// was cut back to that box, and both dome halves were left out. They read whole and the solid
/// is closed, its volume the dome's π ∫ y² dx and the band's π r² l.
#[test]
fn a_dome_of_revolution_split_through_its_pole_keeps_both_halves() {
    // Profile (0, 0), (0, 2), (1.5, 3): x = 1.5 t², y = 4t − t², so π ∫ y² x' dt = 7.7 π.
    let (h, r, back) = (1.5_f64, 3.0_f64, 2.5_f64);
    let k = std::f64::consts::FRAC_1_SQRT_2;
    let mut w = Entities::default();
    let point = |w: &mut Entities, p: [f64; 3]| w.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2]));
    let quadratic = |w: &mut Entities, side: f64| {
        let ps: Vec<String> = [[0.0, 0.0, 0.0], [0.0, 2.0 * side, 0.0], [h, r * side, 0.0]].iter().map(|p| format!("#{}", point(w, *p))).collect();
        w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',2,({}),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.)", ps.join(",")))
    };
    let pole = w.vertex([0.0, 0.0, 0.0]);
    let (east, west) = (w.vertex([h, r, 0.0]), w.vertex([h, -r, 0.0]));
    let (east2, west2) = (w.vertex([back, r, 0.0]), w.vertex([back, -r, 0.0]));
    let (east_c, west_c) = (quadratic(&mut w, 1.0), quadratic(&mut w, -1.0));
    let mer_east = w.add(format!("EDGE_CURVE('',#{pole},#{east},#{east_c},.T.)"));
    let mer_west = w.add(format!("EDGE_CURVE('',#{pole},#{west},#{west_c},.T.)"));
    // Circles about the axis from +y, turning towards +z: halves from +y to −y and back.
    let circle = |w: &mut Entities, x: f64| {
        let a = w.axis([x, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        w.add(format!("CIRCLE('',#{a},{r:?})"))
    };
    let (rim_c, back_c) = (circle(&mut w, h), circle(&mut w, back));
    let rim_up = w.add(format!("EDGE_CURVE('',#{east},#{west},#{rim_c},.T.)"));
    let rim_down = w.add(format!("EDGE_CURVE('',#{west},#{east},#{rim_c},.T.)"));
    let back_up = w.add(format!("EDGE_CURVE('',#{east2},#{west2},#{back_c},.T.)"));
    let back_down = w.add(format!("EDGE_CURVE('',#{west2},#{east2},#{back_c},.T.)"));
    let line = |w: &mut Entities, y: f64| {
        let o = point(w, [h, y, 0.0]);
        let d = w.add("DIRECTION('',(1.,0.,0.))");
        let v = w.add(format!("VECTOR('',#{d},{:?})", back - h));
        w.add(format!("LINE('',#{o},#{v})"))
    };
    let (line_e_c, line_w_c) = (line(&mut w, r), line(&mut w, -r));
    let line_e = w.add(format!("EDGE_CURVE('',#{east},#{east2},#{line_e_c},.T.)"));
    let line_w = w.add(format!("EDGE_CURVE('',#{west},#{west2},#{line_w_c},.T.)"));
    let band = |w: &mut Entities| {
        let a = w.axis([h, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, k, k]);
        w.add(format!("CYLINDRICAL_SURFACE('',#{a},{r:?})"))
    };
    let dome = |w: &mut Entities| {
        let o = point(w, [0.0; 3]);
        let d = w.add("DIRECTION('',(1.,0.,0.))");
        let axis = w.add(format!("AXIS1_PLACEMENT('',#{o},#{d})"));
        w.add(format!("SURFACE_OF_REVOLUTION('',#{east_c},#{axis})"))
    };
    let (b_up, b_down, s_up, s_down) = (band(&mut w), band(&mut w), dome(&mut w), dome(&mut w));
    let band_up = w.face(&[(rim_up, true), (line_w, true), (back_up, false), (line_e, false)], b_up);
    let band_down = w.face(&[(rim_down, true), (line_e, true), (back_down, false), (line_w, false)], b_down);
    let up = w.face(&[(mer_east, false), (mer_west, true), (rim_up, false)], s_up);
    let down = w.face(&[(mer_west, false), (mer_east, true), (rim_down, false)], s_down);
    let base = w.axis([back, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let plane = w.add(format!("PLANE('',#{base})"));
    let disc = w.face(&[(back_up, true), (back_down, true)], plane);
    // The band first, as the lens export lists its faces: the rim takes the band's frame.
    let text = w.solid(&[band_up, band_down, up, down, disc]);
    let pi = std::f64::consts::PI;
    assert_closed_solid(&text, 5, 7.7 * pi + pi * r * r * (back - h));
}

/// An elliptic cylinder written as a SURFACE_OF_LINEAR_EXTRUSION of an ellipse, its side a band
/// between two closed ellipse edges, each loop going once round the profile: the profile is
/// built over its whole turn (not over the samples' angles, which leave gaps of an eighth of a
/// turn between them), the band gets its seam, and the solid is closed.
#[test]
fn a_band_round_an_extruded_ellipse_imports_closed() {
    let (a, b, height) = (1.4_f64, 0.5_f64, 1.4_f64);
    let mut w = Entities::default();
    let ellipse = |w: &mut Entities, z: f64, axis: f64| {
        let p = w.axis([a, b, z], [0.0, 0.0, axis], [1.0, 0.0, 0.0]);
        w.add(format!("ELLIPSE('',#{p},{a:?},{b:?})"))
    };
    let profile = ellipse(&mut w, 0.0, 1.0);
    let up = w.add("DIRECTION('',(0.,0.,1.))");
    let vector = w.add(format!("VECTOR('',#{up},1.)"));
    let side = w.add(format!("SURFACE_OF_LINEAR_EXTRUSION('',#{profile},#{vector})"));
    let (v0, v1) = (w.vertex([2.0 * a, b, 0.0]), w.vertex([2.0 * a, b, height]));
    let bottom_c = ellipse(&mut w, 0.0, 1.0);
    // The top edge's ellipse is written about −z, as some files do.
    let top_c = ellipse(&mut w, height, -1.0);
    let bottom = w.add(format!("EDGE_CURVE('',#{v0},#{v0},#{bottom_c},.T.)"));
    let top = w.add(format!("EDGE_CURVE('',#{v1},#{v1},#{top_c},.T.)"));
    let bands = {
        let o = w.add(format!("ORIENTED_EDGE('',*,*,#{bottom},.T.)"));
        let l0 = w.add(format!("EDGE_LOOP('',(#{o}))"));
        let o = w.add(format!("ORIENTED_EDGE('',*,*,#{top},.T.)"));
        let l1 = w.add(format!("EDGE_LOOP('',(#{o}))"));
        let (b0, b1) = (w.add(format!("FACE_BOUND('',#{l0},.T.)")), w.add(format!("FACE_BOUND('',#{l1},.T.)")));
        w.add(format!("ADVANCED_FACE('',(#{b0},#{b1}),#{side},.T.)"))
    };
    let plane = |w: &mut Entities, z: f64, normal: f64| {
        let p = w.axis([a, b, z], [0.0, 0.0, normal], [1.0, 0.0, 0.0]);
        w.add(format!("PLANE('',#{p})"))
    };
    let (p0, p1) = (plane(&mut w, 0.0, -1.0), plane(&mut w, height, 1.0));
    let floor = w.face(&[(bottom, false)], p0);
    let roof = w.face(&[(top, false)], p1);
    assert_closed_solid(&w.solid(&[bands, floor, roof]), 3, std::f64::consts::PI * a * b * height);
}

/// A prism whose long side is 10 mm of an ellipse 80 m wide, near its minor vertex (a nearly
/// straight edge, as some files write one): its outline box holds its mesh and is not much
/// larger, though the ellipse's control points lie 40 m out.
#[test]
fn an_edge_on_a_far_larger_ellipse_keeps_the_outline_to_its_piece() {
    let (a, b, h) = (40_000.0_f64, 100.0_f64, 3.0_f64);
    let y = -b + b * (1.0 - (5.0 / a).det_powi(2)).sqrt();
    let corners = |z: f64| [[5.0, y, z], [-5.0, y, z], [0.0, -5.0, z]];
    let mut w = Entities::default();
    let line = |w: &mut Entities, p: [f64; 3], q: [f64; 3]| {
        let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let o = w.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2]));
        let u = w.add(format!("DIRECTION('',({:?},{:?},{:?}))", d[0] / len, d[1] / len, d[2] / len));
        let v = w.add(format!("VECTOR('',#{u},{len:?})"));
        w.add(format!("LINE('',#{o},#{v})"))
    };
    let edge = |w: &mut Entities, from: usize, to: usize, curve: usize| w.add(format!("EDGE_CURVE('',#{from},#{to},#{curve},.T.)"));
    let ellipse = |w: &mut Entities, z: f64| {
        let p = w.axis([0.0, -b, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        w.add(format!("ELLIPSE('',#{p},{a:?},{b:?})"))
    };
    let plane = |w: &mut Entities, o: [f64; 3], n: [f64; 3], x: [f64; 3]| {
        let p = w.axis(o, n, x);
        w.add(format!("PLANE('',#{p})"))
    };
    let (vb, vt) = (corners(0.0).map(|p| w.vertex(p)), corners(h).map(|p| w.vertex(p)));
    let arcs = [(0.0, vb), (h, vt)].map(|(z, v)| {
        let e = ellipse(&mut w, z);
        edge(&mut w, v[0], v[1], e)
    });
    let sides = [(0.0, vb), (h, vt)].map(|(z, v)| {
        let p = corners(z);
        let (l12, l20) = (line(&mut w, p[1], p[2]), line(&mut w, p[2], p[0]));
        [edge(&mut w, v[1], v[2], l12), edge(&mut w, v[2], v[0], l20)]
    });
    let up = [0, 1, 2].map(|i| {
        let l = line(&mut w, corners(0.0)[i], corners(h)[i]);
        edge(&mut w, vb[i], vt[i], l)
    });
    let s = plane(&mut w, [0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let roof = w.face(&[(arcs[1], true), (sides[1][0], true), (sides[1][1], true)], s);
    let s = plane(&mut w, [0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let floor = w.face(&[(arcs[0], false), (sides[0][1], false), (sides[0][0], false)], s);
    let band = {
        let profile = ellipse(&mut w, 0.0);
        let d = w.add("DIRECTION('',(0.,0.,1.))");
        let v = w.add(format!("VECTOR('',#{d},1.)"));
        let s = w.add(format!("SURFACE_OF_LINEAR_EXTRUSION('',#{profile},#{v})"));
        w.face(&[(arcs[0], true), (up[1], true), (arcs[1], false), (up[0], false)], s)
    };
    let walls = [(1, 2, 0), (2, 0, 1)].map(|(from, to, k)| {
        let (p, q) = (corners(0.0)[from], corners(0.0)[to]);
        let len = (q[0] - p[0]).det_hypot(q[1] - p[1]);
        let d = [(q[0] - p[0]) / len, (q[1] - p[1]) / len, 0.0];
        let s = plane(&mut w, p, [d[1], -d[0], 0.0], d);
        w.face(&[(sides[0][k], true), (up[to], true), (sides[1][k], false), (up[from], false)], s)
    });
    let text = w.solid(&[roof, floor, band, walls[0], walls[1]]);
    assert_closed_solid(&text, 5, 5.0 * (5.0 + y) * h);
    let body = &step_import(&text).unwrap().bodies[0].body;
    let outline = body.outline_bounds();
    let mesh = body.mesh(&crate::MeshTolerance { chord: body.size() * 1e-3, angle: Some(crate::DISPLAY_ANGLE) }).unwrap().bounds();
    let held = outline.inflated(body.size() * 1e-6);
    assert!(held.contains(mesh.min) && held.contains(mesh.max), "outline {outline:?} holds the mesh {mesh:?}");
    assert!(outline.diagonal() <= mesh.diagonal() * 1.5, "outline {outline:?} is not much larger than the mesh {mesh:?}");
}

/// #13736: the edition an AP242 file declares is read, and a file whose edition is unknown is still
/// read in full, with one warning about the file.
#[test]
fn an_unknown_ap242_edition_is_read_with_a_warning() {
    let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let ours = step_export(&[&body], "edition").unwrap();
    let edition_1 = "{ 1 0 10303 442 1 1 4 }";
    assert!(ours.contains(edition_1), "SolidCraft writes an AP242 identifier");
    for (id, warned) in [(edition_1, false), ("{ 1 0 10303 442 7 1 4 }", false), ("{ 1 0 10303 442 9 1 4 }", true)] {
        let imp = step_import(&ours.replace(edition_1, id)).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{id}: {:?}", imp.warnings);
        assert!((measure(&imp.bodies[0].body).unwrap().volume - 6000.0).abs() < 1e-6, "{id}");
        let files: Vec<_> = imp.report.issues.iter().filter(|i| i.kind == IssueKind::File).map(|i| i.detail.as_str()).collect();
        if warned {
            assert_eq!(files.len(), 1, "{id}: {files:?}");
            assert!(files[0].contains("442 9 1 4") && files[0].contains("read as AP242"), "{files:?}");
        } else {
            assert!(imp.warnings.is_empty(), "{id}: {:?}", imp.warnings);
        }
    }
}

/// A plate 4 µm thick in a file that states 0.01 mm, as exporters do beside geometry far finer:
/// taken as the solid's tolerance, the plate's 4 µm edges are shorter than the tolerance can
/// tell from a point, and SMLib's full check refuses the body. The reader reads such a solid
/// again at a quarter of its shortest edge and says so; the body then passes the check.
#[test]
fn a_solid_with_edges_shorter_than_the_stated_tolerance_is_read_at_its_own() {
    // A plate of this thickness, as exported and as a file stating 0.01 mm.
    let stating_coarse = |thickness: f64| {
        let plate = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, thickness)).unwrap();
        let text = step_export(&[&plate], "test").unwrap();
        let line = text.lines().find(|l| l.contains("UNCERTAINTY_MEASURE_WITH_UNIT")).unwrap();
        let (head, rest) = line.split_once("LENGTH_MEASURE(").unwrap();
        let (_, tail) = rest.split_once(')').unwrap();
        let coarse = text.replace(line, &format!("{head}LENGTH_MEASURE(0.01){tail}"));
        (text, coarse)
    };
    let (text, coarse) = stating_coarse(0.004);
    let imp = step_import(&coarse).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let note = "solid 'Body1': the file states a tolerance of 0.01 mm, but the part has edges as short as 4.000e-3 mm: read at 1.000e-3 mm";
    assert_eq!(imp.warnings, [note]);
    let body = &imp.bodies[0].body;
    assert_eq!(body.record().tolerance, 1e-3);
    let report = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let m = measure(body).unwrap();
    assert!(rel(m.volume, 0.4) < 1e-9, "volume {}", m.volume);

    // A file whose stated tolerance resolves every edge is read once, at what it states.
    let imp = step_import(&text).unwrap_or_else(|e| panic!("{e}"));
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    // So is one whose shortest edge is twice the stated tolerance: its vertices' balls touch, no more.
    let (_, coarse) = stating_coarse(0.02);
    let imp = step_import(&coarse).unwrap_or_else(|e| panic!("{e}"));
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.bodies[0].body.record().tolerance, 0.01);
}

/// #3212: a bar whose end's top edge is rounded 0.01 mm, in a file that states 0.01 mm. The
/// round's edges are 0.0141 mm long: longer than the stated tolerance, so the bar was read at
/// it, but shorter than its two vertices' tolerances together, so their balls overlap. United
/// with a box whose side the rounded end touches, level with the box's top (the bar first),
/// the union made the round's lower vertex one with the box's top edge 0.01 mm above it and
/// refused ("a merged vertex needs tolerance 0.02 ... which reaches a vertex it does not
/// bound"). Read at a quarter of its shortest edge, the bar joins the box as one solid.
#[test]
fn a_round_whose_edges_the_stated_tolerance_cannot_tell_apart_joins_after_import() {
    let r = 0.01;
    let bar = fillet(&box_solid(Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.4, 0.15)).unwrap(), &[Vec3::new(0.0, 0.2, 0.15)], r).unwrap();
    let text = step_export(&[&bar], "test").unwrap();
    let line = text.lines().find(|l| l.contains("UNCERTAINTY_MEASURE_WITH_UNIT")).unwrap();
    let (head, rest) = line.split_once("LENGTH_MEASURE(").unwrap();
    let (_, tail) = rest.split_once(')').unwrap();
    let coarse = text.replace(line, &format!("{head}LENGTH_MEASURE(0.01){tail}"));
    let imp = step_import(&coarse).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let base = box_solid(Vec3::new(0.0, -1.0, -0.5), Vec3::new(1.6, 1.4, 0.15)).unwrap();
    let joined = boolean(&imp.bodies[0].body, &base, BoolOp::Union).unwrap_or_else(|e| panic!("{e}")).unwrap();
    let want = 1.6 * 2.4 * 0.65 + 0.4 * 0.15 - (1.0 - std::f64::consts::PI / 4.0) * r * r * 0.4;
    let m = measure(&joined).unwrap();
    assert!(rel(m.volume, want) < 1e-9, "volume {} want {want}", m.volume);
}

/// An imported prism whose top edge from a corner on the plane y = 0 to a corner V2 runs
/// 0.0094 mm off that plane at V2, V2's point sitting 0.0047 mm off it with a tolerance of
/// 0.0097 mm (its edges end 0.0047 mm from its point), as a part read at a coarse stated
/// tolerance comes. The plane through the first corner takes V2 for a point on it (V2's ball
/// reaches it), and also crosses V2's other top edge 0.0094 mm from V2's point, inside that
/// ball. The split refused: V2, grown to cover its edges' ends on the plane, reached the crossing
/// as a vertex it does not bound ("a merged vertex needs tolerance 0.0189 ... reaches a vertex
/// it does not bound"). The crossing is V2, and the prism splits in two.
#[test]
fn a_plane_along_an_edge_tilted_inside_its_corner_tolerance_splits_the_part() {
    let poly = [(-3.0, -5.0), (6.0, -5.0), (6.0, 3.0), (3.584, 0.336), (3.287, -0.0094), (0.0, 0.0), (-3.0, 3.0)];
    let n = poly.len();
    let mut corners: Vec<[f64; 3]> = poly.iter().map(|&(x, y)| [x, y, 0.0]).collect();
    corners.extend(poly.iter().map(|&(x, y)| [x, y, -1.0]));
    let top: Vec<usize> = (0..n).collect();
    let bottom: Vec<usize> = (0..n).rev().map(|i| i + n).collect();
    let sides: Vec<[usize; 4]> = (0..n).map(|a| [a + n, (a + 1) % n + n, (a + 1) % n, a]).collect();
    let mut cycles: Vec<&[usize]> = vec![&top, &bottom];
    cycles.extend(sides.iter().map(|s| &s[..]));
    let mut rec = polyhedron_record(&corners, &cycles, 0.005);
    let v2 = rec.vertices.iter_mut().find(|v| v.point == [3.287, -0.0094, 0.0]).unwrap();
    v2.point = [3.287, -0.0047, 0.0];
    v2.tolerance = 0.0097;
    let prism = Body::from_record(rec).unwrap();
    let area: f64 = (0..n).map(|i| poly[i].0 * poly[(i + 1) % n].1 - poly[(i + 1) % n].0 * poly[i].1).sum::<f64>() / 2.0;
    let parts = crate::ops::split_by_plane(&prism, &Plane::from_normal(Vec3::ZERO, Vec3::Y).unwrap()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(parts.len(), 2);
    let volume: f64 = parts.iter().map(|p| measure(p).unwrap().volume).sum();
    assert!(rel(volume, area) < 1e-4, "volume {volume} want {area}");
}

/// The prism of `a_plane_along_an_edge_tilted_inside_its_corner_tolerance_splits_the_part`
/// with the edges' ends at (3.287, -0.0094) as there, and the points of the top and the bottom
/// corner `offset` from them, at a tolerance of 0.0097 mm; with the profile and V2's point.
fn loose_corner_prism(offset: (f64, f64)) -> (Body, Vec<(f64, f64)>, [f64; 3]) {
    let end = (3.287, -0.0094);
    let point = [end.0 + offset.0, end.1 + offset.1, 0.0];
    let poly = vec![(-3.0, -5.0), (6.0, -5.0), (6.0, 3.0), (3.584, 0.336), end, (0.0, 0.0), (-3.0, 3.0)];
    let n = poly.len();
    let mut corners: Vec<[f64; 3]> = poly.iter().map(|&(x, y)| [x, y, 0.0]).collect();
    corners.extend(poly.iter().map(|&(x, y)| [x, y, -1.0]));
    let top: Vec<usize> = (0..n).collect();
    let bottom: Vec<usize> = (0..n).rev().map(|i| i + n).collect();
    let sides: Vec<[usize; 4]> = (0..n).map(|a| [a + n, (a + 1) % n + n, (a + 1) % n, a]).collect();
    let mut cycles: Vec<&[usize]> = vec![&top, &bottom];
    cycles.extend(sides.iter().map(|s| &s[..]));
    let mut rec = polyhedron_record(&corners, &cycles, 0.005);
    for v in rec.vertices.iter_mut().filter(|v| v.point[0] == end.0 && v.point[1] == end.1) {
        v.point = [point[0], point[1], v.point[2]];
        v.tolerance = 0.0097;
    }
    (Body::from_record(rec).unwrap(), poly, point)
}

/// A box whose corner sits on the loose corner V2's own point (where a snap puts it), cut from,
/// intersected with and joined to the prism, keeps the results it had before a split along
/// that corner's edge stopped being refused (#24694): the second try that split takes runs only
/// after a refusal, so these, which build at once, are as before. Each result is valid and holds
/// the volume of the prism's profile clipped to the box's footprint, within the corner's
/// tolerance.
#[test]
fn a_box_on_a_loose_corner_cuts_intersects_and_joins_as_before() {
    let area = |p: &[(f64, f64)]| (0..p.len()).map(|i| p[i].0 * p[(i + 1) % p.len()].1 - p[(i + 1) % p.len()].0 * p[i].1).sum::<f64>() / 2.0;
    // the profile clipped to the half planes x >= x0 and y >= y0 (the box reaches past the rest)
    let clip = |p: Vec<(f64, f64)>, inside: &dyn Fn((f64, f64)) -> f64| -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            let (da, db) = (inside(a), inside(b));
            if da >= 0.0 {
                out.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let t = da / (da - db);
                out.push((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
            }
        }
        out
    };
    let cases = [
        ((0.0, -0.0047), BoolOp::Cut),
        ((0.0, -0.0047), BoolOp::Intersect),
        ((0.0, -0.0047), BoolOp::Union),
        ((0.0047, 0.0), BoolOp::Cut),
        ((0.0047, 0.0), BoolOp::Union),
        ((0.0, 0.003), BoolOp::Union),
    ];
    for (offset, op) in cases {
        let (prism, poly, p) = loose_corner_prism(offset);
        let prism_volume = area(&poly);
        let block = box_solid(Vec3::new(p[0], p[1], -2.0), Vec3::new(9.0, 7.0, 1.0)).unwrap();
        let (x0, y0) = (p[0], p[1]);
        let common = area(&clip(clip(poly, &|q| q.0 - x0), &|q| q.1 - y0));
        let want = match op {
            BoolOp::Cut => prism_volume - common,
            BoolOp::Intersect => common,
            _ => prism_volume + (9.0 - x0) * (7.0 - y0) * 3.0 - common,
        };
        let out = boolean(&prism, &block, op).unwrap_or_else(|e| panic!("{offset:?} {op:?}: {e}")).unwrap();
        let check = out.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{offset:?} {op:?}: {check}");
        let volume = measure(&out).unwrap().volume;
        assert!((volume - want).abs() < 0.01, "{offset:?} {op:?}: volume {volume} want {want}");
    }
}

/// A closed polyhedron record from its corners and its faces (cycles of corner indices,
/// counter-clockwise seen from outside): planar faces, straight edges and pcurves, every edge
/// and vertex at `tol` and the body at a fiftieth of it.
fn polyhedron_record(corners: &[[f64; 3]], cycles: &[&[usize]], tol: f64) -> solidcore_record::brep::Brep {
    use solidcore_record::brep::{Curve, Curve2, Edge, EdgeUseRef, Face, Loop, OrientedEdge, OrientedFace, Region, Shell, Surface, Vertex};
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let unit = |a: [f64; 3]| {
        let n = dot(a, a).sqrt();
        [a[0] / n, a[1] / n, a[2] / n]
    };
    let mut edge_of = std::collections::HashMap::new();
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut uses: Vec<Vec<EdgeUseRef>> = Vec::new();
    let mut faces = Vec::new();
    for (fi, cycle) in cycles.iter().enumerate() {
        let o = corners[cycle[0]];
        let x = unit(sub(corners[cycle[1]], o));
        let z = unit(cross(x, sub(corners[cycle[cycle.len() - 1]], o)));
        let y = cross(z, x);
        let uv = |p: [f64; 3]| [dot(sub(p, o), x), dot(sub(p, o), y)];
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        let mut edges = Vec::new();
        for k in 0..cycle.len() {
            let (a, b) = (cycle[k], cycle[(k + 1) % cycle.len()]);
            let (e, forward) = match edge_of.get(&(b, a)) {
                Some(&e) => (e, false),
                None => {
                    edge_of.insert((a, b), ends.len() as u32);
                    ends.push((a, b));
                    uses.push(Vec::new());
                    (ends.len() as u32 - 1, true)
                }
            };
            uses[e as usize].push(EdgeUseRef { face: fi as u32, r#loop: 0, position: k as u32, upper: !forward });
            let (s, t) = ends[e as usize];
            for p in [uv(corners[s]), uv(corners[t])] {
                for i in 0..2 {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            }
            edges.push(OrientedEdge {
                edge: e,
                forward,
                pcurve: Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![uv(corners[s]), uv(corners[t])] }.into(),
            });
        }
        faces.push(Face {
            nurbs: None,
            surface: Surface::Plane { origin: o, u_axis: x, v_axis: y },
            domain: [[lo[0], hi[0]], [lo[1], hi[1]]],
            loops: vec![Loop::Edges { edges }],
        });
    }
    let mut vertex_of = std::collections::HashMap::new();
    let mut vertices = Vec::new();
    let edges = ends
        .iter()
        .zip(uses)
        .map(|(&(s, t), uses)| {
            let mut number = |c: usize| {
                *vertex_of.entry(c).or_insert_with(|| {
                    vertices.push(Vertex { point: corners[c], tolerance: tol });
                    vertices.len() as u32 - 1
                })
            };
            let vs = [number(s), number(t)];
            Edge { nurbs: None, curve: Curve::Line { start: corners[s], end: corners[t] }, interval: [0.0, 1.0], vertices: vs, tolerance: tol, uses }
        })
        .collect();
    solidcore_record::brep::Brep {
        version: solidcore_record::brep::VERSION,
        tolerance: tol / 50.0,
        regions: vec![Region { shells: vec![0], void: false }, Region { shells: vec![0], void: false }],
        shells: vec![Shell::Faces { faces: (0..cycles.len() as u32).map(|face| OrientedFace { face, forward: true }).collect(), wires: vec![] }],
        faces,
        edges,
        vertices,
    }
}

/// A 10 mm box whose top steps up by `step` along y = 5 (a riser `step` high between the two
/// halves of the top), as a STEP file whose stated accuracy is `accuracy`, with the corner at
/// (10, 0, 0) written `gap` off its three edges.
fn hair_step_step_file(step: f64, gap: f64, accuracy: f64) -> String {
    let h = 10.0 + step;
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 5.0, 10.0],
        [0.0, 5.0, 10.0],
        [0.0, 5.0, h],
        [10.0, 5.0, h],
        [10.0, 10.0, h],
        [0.0, 10.0, h],
    ];
    let cycles: [&[usize]; 8] =
        [&[0, 3, 2, 1], &[4, 5, 6, 7], &[7, 6, 9, 8], &[8, 9, 10, 11], &[0, 1, 5, 4], &[2, 3, 11, 10], &[1, 2, 10, 9, 6, 5], &[0, 4, 7, 8, 11, 3]];
    let mut rec = polyhedron_record(&corners, &cycles, accuracy);
    if let Some(v) = rec.vertices.iter_mut().find(|v| v.point == [10.0, 0.0, 0.0]) {
        v.point = [10.0, 0.0, gap];
    }
    let body = Body::from_record(rec).unwrap();
    let text = step_export(&[&body], "Stepped").unwrap();
    let stated = format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({accuracy:.17E}");
    let at = text.find("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(").expect("the export states its accuracy");
    let end = at + text[at..].find(')').unwrap();
    format!("{}{stated}{}", &text[..at], &text[end..])
}

/// The heal at import is honest about what it cannot do: the hair step itself is read at a
/// finer tolerance (the reader's own answer to edges shorter than the stated tolerance), so it
/// imports clean and nothing is healed, and so does a corner off its edges by a gap the stated
/// tolerance covers as the kernel's check takes it (a quarter of it, #22579); with a corner off
/// its edges past that (SMLib's pointer stage fails it, which no tolerance-scale heal reaches) it
/// still needs repair, and no heal is claimed.
#[test]
fn a_hair_step_file_imports_clean_and_a_real_gap_still_needs_repair() {
    let healed = |imp: &StepImport| imp.warnings.iter().any(|w| w.contains("healed SMLib's check failures"));
    let needs = |imp: &StepImport| imp.report.issues.iter().any(|i| matches!(i.kind, IssueKind::NeedsRepair));
    for (gap, accuracy) in [(0.0, 1e-3), (1e-4, 1e-3), (2.4e-4, 1e-3), (1e-4, 5e-4)] {
        let clean = step_import(&hair_step_step_file(3e-4, gap, accuracy)).unwrap();
        assert_eq!(clean.bodies.len(), 1);
        assert!(!needs(&clean) && !healed(&clean), "{gap} {accuracy}: {:?}", clean.warnings);
        assert_eq!(crate::validation::failing_check(&clean.bodies[0].body).unwrap(), crate::validation::Checked::Passed, "{gap} {accuracy}");
    }
    for (gap, accuracy) in [(2.6e-4, 1e-3), (4e-4, 1e-3), (4e-4, 5e-4), (6e-4, 1e-3)] {
        let imp = step_import(&hair_step_step_file(3e-4, gap, accuracy)).unwrap();
        assert!(needs(&imp) && !healed(&imp), "{gap} {accuracy}: {:?}", imp.warnings);
        assert!(crate::validation::failing_check(&imp.bodies[0].body).unwrap().failure().is_some());
    }
}

/// The hair-step box as a body (no gap, every tolerance `tol`).
fn hair_step_body(step: f64, tol: f64) -> Body {
    let h = 10.0 + step;
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 5.0, 10.0],
        [0.0, 5.0, 10.0],
        [0.0, 5.0, h],
        [10.0, 5.0, h],
        [10.0, 10.0, h],
        [0.0, 10.0, h],
    ];
    let cycles: [&[usize]; 8] =
        [&[0, 3, 2, 1], &[4, 5, 6, 7], &[7, 6, 9, 8], &[8, 9, 10, 11], &[0, 1, 5, 4], &[2, 3, 11, 10], &[1, 2, 10, 9, 6, 5], &[0, 4, 7, 8, 11, 3]];
    Body::from_record(polyhedron_record(&corners, &cycles, tol)).unwrap()
}

/// The import's heal step on a part whose check fails (the reader itself reads the synthetic
/// hair-step file at a finer tolerance, so the file never reaches it): the riser goes, the
/// part's check passes, every face left keeps its own file face, and the import notes the heal.
#[test]
fn an_imported_part_whose_check_fails_is_healed_where_it_is_read() {
    use super::parallel::{Healed, Part, heal};
    let body = hair_step_body(3e-4, 1e-3);
    let source = body.record().clone();
    assert!(crate::validation::failing_check(&body).unwrap().failure().is_some());
    let faces = body.face_count();
    assert_eq!(faces, 8);
    let origin: Vec<u64> = (100..100 + faces as u64).collect();
    let part = Part { body, closed: true, file_faces: faces, face_origin: origin.clone(), face_numbers: None, refused: None, split_edges: 0 };
    let read = heal(&part, 7, None, None);
    assert_eq!(part.body.record(), &source, "the part read stays as it was");
    let Healed::Kept(part, note, check, face_source) = read else { panic!("kept") };
    assert_eq!(part.body.face_count(), 7);
    // each face says which face of the part as read it was, as its file face does
    assert_eq!(face_source.iter().map(|&f| origin[f]).collect::<Vec<_>>(), part.face_origin);
    assert!(!face_source.contains(&2), "the riser is gone");
    assert_eq!(crate::validation::failing_check(&part.body).unwrap(), crate::validation::Checked::Passed);
    // the riser (the record's third face, file face 102) is the one face gone
    let mut kept = part.face_origin.clone();
    kept.sort_unstable();
    assert_eq!(kept, [100, 101, 103, 104, 105, 106, 107]);
    // each face keeps its own file face: it lies on that face's plane (the heal moves no
    // surface; the two tops are parallel planes 3e-4 apart, so a swap is caught)
    let plane = |f: &solidcore_record::brep::Face| match f.surface {
        solidcore_record::brep::Surface::Plane { origin, u_axis, v_axis } => {
            let n = [
                u_axis[1] * v_axis[2] - u_axis[2] * v_axis[1],
                u_axis[2] * v_axis[0] - u_axis[0] * v_axis[2],
                u_axis[0] * v_axis[1] - u_axis[1] * v_axis[0],
            ];
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            ([n[0] / l, n[1] / l, n[2] / l], origin)
        }
        _ => panic!("not a plane: {:?}", f.surface),
    };
    let healed = part.body.record();
    for (i, &o) in part.face_origin.iter().enumerate() {
        let ((n0, o0), (n1, o1)) = (plane(&source.faces[(o - 100) as usize]), plane(&healed.faces[i]));
        let dot = n0[0] * n1[0] + n0[1] * n1[1] + n0[2] * n1[2];
        let off = (o1[0] - o0[0]) * n0[0] + (o1[1] - o0[1]) * n0[1] + (o1[2] - o0[2]) * n0[2];
        assert!(dot.abs() >= 1.0 - 1e-12 && off.abs() <= 1e-9, "face {i} from file face {o}: {dot} {off}");
    }
    assert_eq!(check, None, "the kept body passes SMLib's check as kept");
    assert!(note.contains("2 edges shorter than their tolerance collapsed") && note.contains("1 sliver faces"), "{note}");

    // a part whose check passes is left as it is, with no note
    let clean = hair_step_body(3e-3, 1e-3);
    assert_eq!(crate::validation::failing_check(&clean).unwrap(), crate::validation::Checked::Passed);
    let part = Part { body: clean, closed: true, file_faces: 8, face_origin: origin.clone(), face_numbers: None, refused: None, split_edges: 0 };
    assert!(matches!(heal(&part, 7, None, None), Healed::NotKept));
}

/// Repair heals a part's tolerance-scale defects first: the hair step's riser, its end edges
/// shorter than their tolerance, goes, and the part passes SMLib's full check (#17689).
#[test]
fn repair_heals_a_hair_step_that_fails_the_check() {
    let body = hair_step_body(3e-4, 1e-3);
    assert!(crate::validation::failing_check(&body).unwrap().failure().is_some());
    let (out, report) = crate::repair(&body, &crate::RepairOptions { gap: 0.01, patch_holes: false, heal_first: true }).unwrap();
    let healed = report.healed.as_ref().expect("the heal ran");
    assert_eq!((healed.squeezed_edges, healed.collapsed_faces), (2, 1), "{healed:?}");
    assert_eq!(healed.failed, [7, 0]);
    assert!(report.changed());
    assert_eq!(out.face_count(), 7);
    assert_eq!(crate::validation::failing_check(&out).unwrap(), crate::validation::Checked::Passed);
    let (v0, v1) = (measure(&body).unwrap().volume, measure(&out).unwrap().volume);
    assert!((v1 - v0).abs() <= 601.0 * healed.largest_bound, "{v0} {v1}");
}

/// #17689: the heal changes the part every instance shares, so it is decided by the part's own
/// check, never by a placement that scales it. The block with its edge lifted 0.2 µm passes the
/// check as the file defines it and fails it stretched 100 times along z: whichever instance
/// the import reads the part at, the stretched one is reported as placed, nothing is healed, and
/// the rigid instance is the part exactly as read. Read at the stretched instance, the part's
/// own check decides (it passes: no heal) and the job's check is of the body as placed.
#[test]
fn a_scaled_instance_that_fails_as_placed_heals_nothing() {
    let block = lifted_bezier_block(2e-4);
    let alone = step_import(&block).unwrap();
    assert_eq!(alone.bodies.len(), 1);
    let read = alone.bodies[0].body.record().clone();
    assert_eq!(crate::validation::failing_check(&alone.bodies[0].body).unwrap(), crate::validation::Checked::Passed);
    let z_extent = |b: &Body| {
        let m = measure(b).unwrap();
        m.bbox.max.z - m.bbox.min.z
    };
    let label = "solid 'Bloco' as its placement scales, shears or mirrors it: needs repair before it can be modelled: SMLib's check fails it: ";
    let rigid_first = with_scaled_instance(&block, (1.0, 1.0, 100.0));
    // The same assembly with the two placements swapped: the stretched instance comes first.
    let scaled_first = rigid_first.replace("#602=", "#699=").replace("#612=", "#602=").replace("#699=", "#612=");
    for (text, stretched_at) in [(rigid_first, 1), (scaled_first, 0)] {
        let imp = step_import(&text).unwrap();
        assert_eq!(imp.bodies.len(), 2, "{:?}", imp.warnings);
        let (stretched, rigid) = (&imp.bodies[stretched_at].body, &imp.bodies[1 - stretched_at].body);
        assert!((z_extent(stretched) - 1000.0).abs() < 1e-6 && (z_extent(rigid) - 10.0).abs() < 1e-9, "instance {stretched_at} is the stretched one");
        assert!(imp.warnings.iter().all(|w| !w.contains("healed")), "{:?}", imp.warnings);
        assert_eq!(rigid.record(), &read, "the rigid instance is the part as read");
        assert_eq!((rigid.face_count(), rigid.edge_count(), rigid.vertex_count()), (6, 13, 9));
        assert_eq!(crate::validation::failing_check(rigid).unwrap(), crate::validation::Checked::Passed);
        let failure = crate::validation::failing_check(stretched).unwrap().into_failure().expect("stretched, it fails the check");
        let checked: Vec<&String> = imp.warnings.iter().filter(|w| w.contains("SMLib's check")).collect();
        assert_eq!(checked, [&format!("{label}{failure}")]);
    }

    // The part read at the stretched placement alone: the stretched body fails as placed, so
    // the part's own check is run, as the file defines it; it passes, so nothing is healed, and
    // the warning is the stretched body's.
    let stretch: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 100.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
    assert!(check_class(&stretch).is_some());
    let part = alone.bodies[0].body.clone();
    for workers in [1, 4] {
        let (issues, heals) = heal_run(&part, &[stretch], workers);
        assert!(heals.is_none(), "the part's own check passes: nothing healed");
        let stretched = parallel::placed(&part, &stretch).unwrap();
        let failure = crate::validation::failing_check(&stretched).unwrap().into_failure().expect("the stretched body fails as placed");
        let details: Vec<&str> = issues.iter().map(|i| i.detail.as_str()).collect();
        assert_eq!(
            details,
            [format!(
                "solid 'Hair' as its placement scales, shears or mirrors it: needs repair before it can be modelled: SMLib's check fails it: {failure}"
            )]
        );
    }

    // A part whose own check fails is healed even when its only instance is stretched: the
    // part's check decides, and the instance is the healed part placed, checked again as placed.
    // This section shows the heal kept at a stretched instance; it does not by itself tell the
    // part's check from the placed one: a placement scales the tolerances by its largest
    // factor, so the hair step fails as placed too (at every scale, shear and mirror tried).
    // `the_instance_a_part_is_read_at_never_decides_its_heal` is the case where the two differ.
    let hair = hair_step_body(3e-4, 1e-3);
    let stretched = crate::ops::transform_matrix(&hair, stretch).unwrap().without_history();
    assert!(crate::validation::failing_check(&stretched).unwrap().failure().is_some(), "stretched, the hair step fails as placed too");
    let (issues, heals) = heal_run(&hair, &[stretch], 2);
    let heals = heals.expect("healed");
    let healed = &heals.body(0).expect("the instance is healed").body;
    assert_eq!(healed.face_count(), 7);
    assert!((z_extent(healed) - 100.0 * z_extent(&hair)).abs() < 1e-6, "the healed part, placed");
    let recheck = crate::validation::failing_check(healed).unwrap();
    assert!(
        matches!(&issues[0], ImportIssue { kind: IssueKind::Repaired, detail, .. } if detail.contains("healed SMLib's check failures")),
        "{issues:?}"
    );
    // the healed hair step passes as placed at the stretch: the Repaired note is the one issue
    assert!(recheck.passed(), "the healed part passes as placed: {recheck:?}");
    assert_eq!(issues.len(), 1, "{issues:?}");
}

/// #17689: a heal is stopped by the token over the import's work (solidcore-ops' calls run under
/// it), and a stopped heal changes nothing: the part stays as read, and the import's checks,
/// stopped, heal nothing and say they were stopped. Repair stops with it too.
#[test]
fn a_stopped_heal_changes_nothing() {
    use super::parallel::{Healed, Part, heal};
    let hair = hair_step_body(3e-4, 1e-3);
    let source = hair.record().clone();
    assert!(crate::validation::failing_check(&hair).unwrap().failure().is_some());
    let stop = solidcraft_smlib::stop::Stop::new();
    stop.stop();
    assert_eq!(stop.within(|| crate::heal_tolerance_defects(&hair)).err(), Some(KernelError::Heal(crate::HealFailure::Stopped)));
    let part =
        Part { closed: true, file_faces: 8, face_origin: (0..8).collect(), face_numbers: None, refused: None, split_edges: 0, body: hair.clone() };
    assert!(matches!(stop.within(|| heal(&part, 7, None, None)), Healed::Stopped));
    assert_eq!(part.body.record(), &source);
    // In the import's checks: a stopped run heals nothing and says it was stopped.
    for m in [IDENTITY, translation([10.0, 0.0, 0.0])] {
        let (jobs, heals) = part_jobs(&hair, &[m]);
        let checks = ImportChecks::start(jobs, heals, 2, Some(stop.clone()));
        assert_eq!(checks.wait(), None);
        assert!(checks.stopped() && checks.heals().is_none());
    }
    let repaired = stop.within(|| crate::repair(&hair, &crate::RepairOptions { gap: 0.01, patch_holes: false, heal_first: true }));
    assert_eq!(repaired.err(), Some(KernelError::Heal(crate::HealFailure::Stopped)));
    // Not stopped, the same heal is kept.
    let Healed::Kept(healed, ..) = heal(&part, 7, None, None) else { panic!("kept") };
    assert_eq!(healed.body.face_count(), 7);
}

/// #17708 review: the healed part keeps the part's regularization protection (the sticky veto
/// that keeps authored face boundaries), in the heal and in Repair healing first; a part with
/// none gets none.
#[test]
fn a_healed_part_keeps_its_regularization_protection() {
    for protected in [false, true] {
        let mut hair = hair_step_body(3e-4, 1e-3);
        hair.regularization_protected = protected;
        let (healed, _) = crate::heal_tolerance_defects(&hair).unwrap().expect("healed");
        assert_eq!(healed.regularization_protected, protected);
        let (repaired, report) = crate::repair(&hair, &crate::RepairOptions { gap: 0.01, patch_holes: false, heal_first: true }).unwrap();
        assert!(report.healed.is_some(), "Repair healed first");
        assert_eq!(repaired.regularization_protected, protected);
    }
}

/// The hair-step box (`hair_step_body(3e-4, 1e-3)`) with its corner (10, 0, 0) lifted 4e-4 off
/// the bottom: the heal takes the riser away, as on the hair step alone, and leaves the gaps
/// at the lifted corner, which no tolerance-scale heal reaches (the corner sits off its edges
/// and faces by more than their tolerance).
fn hair_step_with_a_lifted_corner() -> Body {
    let h = 10.0 + 3e-4;
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 5.0, 10.0],
        [0.0, 5.0, 10.0],
        [0.0, 5.0, h],
        [10.0, 5.0, h],
        [10.0, 10.0, h],
        [0.0, 10.0, h],
    ];
    let cycles: [&[usize]; 8] =
        [&[0, 3, 2, 1], &[4, 5, 6, 7], &[7, 6, 9, 8], &[8, 9, 10, 11], &[0, 1, 5, 4], &[2, 3, 11, 10], &[1, 2, 10, 9, 6, 5], &[0, 4, 7, 8, 11, 3]];
    // the corner is lifted after the faces are made, so their planes stay the box's
    let mut rec = polyhedron_record(&corners, &cycles, 1e-3);
    if let Some(v) = rec.vertices.iter_mut().find(|v| v.point == [10.0, 0.0, 0.0]) {
        v.point = [10.0, 0.0, 4e-4];
    }
    Body::from_record(rec).unwrap()
}

/// The import's heal of a part it betters but leaves failing reuses the import's own check of
/// the part, which the heal compares the healed part with, rather than run it again on the
/// same body. SMLib's checks per import of such a part (each a `check` call of SMLib, counted
/// by the profiler): the import's check of the part (1), the heal's check of the healed part
/// (1; the import's check again of the healed part at the identity is that one), and the part's
/// own check, which the heal used to run again (1, now 0): 2, was 3. The heal kept is the same
/// either way: given the import's check or running its own, the heal decides on the same check
/// of the same body.
///
/// The profilers counts are process-wide, so another tests checks running at the same time
/// would be counted too: under a parallel `cargo test` the test runs again alone in a child
/// process and passes when that child does (nextest already gives each test its own process).
#[test]
fn the_heal_of_an_imported_part_reuses_the_imports_check_of_it() {
    const TEST: &str = "step_in::tests::the_heal_of_an_imported_part_reuses_the_imports_check_of_it";
    const CHILD: &str = "SOLIDCRAFT_KERNEL_HEAL_REUSE_CHILD";
    if std::env::var_os("NEXTEST_EXECUTION_MODE").is_none() && std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{}\n{stdout}\n{stderr}", output.status);
        assert!(stdout.contains("test result: ok. 1 passed; 0 failed;"), "the child must run the test: {stdout}");
        return;
    }
    let part = hair_step_with_a_lifted_corner();
    let own = crate::validation::failing_check(&part).unwrap().into_failure().expect("the part fails the check");
    let kinds = |c: &crate::CheckFailure| c.tests.iter().map(|t| t.name.clone()).collect::<std::collections::BTreeSet<_>>();
    // what the hair step alone fails, which the heal removes (`repair_heals_a_hair_step_that_fails_the_check`)
    let hair = crate::validation::failing_check(&hair_step_body(3e-4, 1e-3)).unwrap().into_failure().expect("the hair step fails");
    let gaps: std::collections::BTreeSet<String> = kinds(&own).difference(&kinds(&hair)).cloned().collect();
    assert!(!gaps.is_empty() && gaps.iter().all(|k| k.contains("Gap")), "the lifted corner fails gap tests: {own}");

    // The heal given the import's check decides as the heal that runs it.
    let (computed, given) = (crate::heal_tolerance_defects(&part).unwrap(), crate::tolerance_heal::heal_given_check(&part, Some(&own)).unwrap());
    let ((by_itself, heal), (body, given)) = (computed.expect("kept"), given.expect("kept"));
    assert_eq!(heal, given);
    assert_eq!(by_itself.record(), body.record());
    let left = heal.check.as_ref().expect("the healed part still fails");
    assert_eq!(kinds(left), gaps, "the riser's failures go, the corner's stay");
    // The check given is the one compared with: a given check the healed part does not better
    // keeps the part as it was.
    assert!(crate::tolerance_heal::heal_given_check(&part, Some(left)).unwrap().is_none());

    solidcraft_profile::set_enabled(true);
    for workers in [1, 2] {
        // The same part read again: a body keeps the check of its record once made (#3653), and
        // the checks above were made on `part`'s.
        let part = hair_step_with_a_lifted_corner();
        let mark = solidcraft_profile::mark();
        let (issues, heals) = heal_run(&part, &[IDENTITY], workers);
        let rep = mark.report();
        let checks = rep.rows.iter().filter(|r| r.category == "solidcore" && r.name == "check").map(|r| r.count).sum::<u64>();
        assert_eq!(checks, 2, "{workers} workers: the import's check of the part and the heal's of the healed part");
        assert_eq!(heals.expect("healed").body(0).expect("the instance is healed").body.record(), body.record());
        let kinds: Vec<IssueKind> = issues.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, [IssueKind::Repaired, IssueKind::NeedsRepair], "{issues:?}");
        assert!(issues[1].detail.ends_with(&format!("SMLib's check fails it: {left}")), "{issues:?}");
    }
}

/// #17689: a part whose only instance is at a rigid placement away from the identity is decided
/// by its own check and healed like any other; the instance is the healed part placed, checked
/// again, and that check passes. At the identity the heal's own check of the body it kept is the
/// job's check.
#[test]
fn a_translated_part_is_healed_on_its_own_check_and_checked_again() {
    let to = translation([10.0, -20.0, 30.0]);
    let hair = hair_step_body(3e-4, 1e-3);
    let placed = |b: &Body| crate::ops::transform_matrix(b, to).unwrap().without_history();
    assert!(crate::validation::failing_check(&placed(&hair)).unwrap().failure().is_some(), "translated, it fails too");
    for m in [to, IDENTITY] {
        let (issues, heals) = heal_run(&hair, &[m], 2);
        let heals = heals.expect("healed");
        let healed = &heals.body(0).expect("its one instance").body;
        assert_eq!(healed.face_count(), 7);
        assert_eq!(crate::validation::failing_check(healed).unwrap(), crate::validation::Checked::Passed, "the healed part as placed passes");
        assert_eq!(issues.len(), 1, "only the heal is noted: the check again passes: {issues:?}");
        assert!(issues[0].kind == IssueKind::Repaired && issues[0].detail.starts_with("solid 'Hair': healed SMLib's check failures"), "{issues:?}");
    }
}

/// #17689: whichever instance the import reads a part at, the heal is decided on the part's own
/// check, never on a placed one: at the knife edge where a far translation changes the check's
/// verdict (the riser at half its edges' tolerance), a rigid and a stretched first instance
/// find the same, and nothing the heal keeps. A rigid placement's check never stands in for the
/// part's.
#[test]
fn the_instance_a_part_is_read_at_never_decides_its_heal() {
    let stretch: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 100.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
    let verdict = |b: &Body| crate::validation::failing_check(b).unwrap().into_failure().map(|f| f.failures);
    let placed = |b: &Body, m: M4| crate::ops::transform_matrix(b, m).unwrap().without_history();
    // (riser, far translation): the part passes and fails placed, then fails and passes placed.
    for (step, far) in [(5e-4, [0.0, 0.0, 1000.0]), (4.999999999e-4, [0.0, 1e4, 1e4])] {
        let hair = hair_step_body(step, 1e-3);
        let far = translation(far);
        assert_ne!(verdict(&hair).is_some(), verdict(&placed(&hair, far)).is_some(), "{step}: the far translation changes the verdict");
        let mut decided = Vec::new();
        for order in [[far, stretch], [stretch, far]] {
            let (mut issues, heals) = heal_run(&hair, &order, 2);
            issues.sort_by(|a, b| a.detail.cmp(&b.detail));
            assert!(issues.iter().all(|i| i.kind != IssueKind::Repaired), "{step}: nothing the heal keeps: {issues:?}");
            assert!(heals.is_none(), "{step}");
            decided.push(issues.into_iter().map(|i| i.detail).collect::<Vec<_>>());
        }
        assert_eq!(decided[0], decided[1], "{step}: both orders decide the same");
    }
}

/// #17689: a stop met in the import's checks is the import's stop at every placement: a part
/// placed through SMLib's transform (a torus stretched along its axis) and the exact hair step
/// both end stopped, with nothing healed, never as a part refused.
#[test]
fn a_stopped_heal_at_a_stretched_placement_stops_the_import() {
    let stretch: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 3.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
    let ring = torus(Vec3::new(0.0, 0.0, 0.0), 10.0, 2.0).unwrap();
    let stop = solidcraft_smlib::stop::Stop::new();
    stop.stop();
    for part in [ring, hair_step_body(3e-4, 1e-3)] {
        let (jobs, heals) = part_jobs(&part, &[stretch]);
        let checks = ImportChecks::start(jobs, heals, 2, Some(stop.clone()));
        assert_eq!(checks.wait(), None, "stopped, not refused");
        assert!(checks.stopped() && checks.heals().is_none());
    }
}

/// #17689: a part checked once (its rigid instances are one class) and healed is every one of its
/// instances healed: each is the healed part at its own placement, all showing one mesh, and the
/// import notes the heal once.
#[test]
fn a_part_checked_once_heals_every_instance() {
    let hair = hair_step_body(3e-4, 1e-3);
    let at = [IDENTITY, translation([20.0, 0.0, 0.0]), translation([0.0, 30.0, 0.0]), translation([0.0, 0.0, -40.0])];
    let (jobs, _) = part_jobs(&hair, &at);
    assert_eq!(jobs.len(), 1, "one check for the four rigid instances");
    let (issues, heals) = heal_run(&hair, &at, 4);
    let heals = heals.expect("healed");
    assert_eq!(heals.bodies().iter().map(|b| b.index).collect::<Vec<_>>(), [0, 1, 2, 3]);
    for (k, m) in at.iter().enumerate() {
        let healed = &heals.body(k).unwrap().body;
        assert_eq!(healed.face_count(), 7);
        let want = parallel::placed(&heals.body(0).unwrap().body, m).unwrap();
        assert_eq!(healed.record(), want.record(), "instance {k} is the healed part at its placement");
        assert_eq!(heals.body(k).unwrap().face_origin, heals.body(0).unwrap().face_origin);
    }
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].kind, IssueKind::Repaired);
}

/// #17689: the heal in the import's checks is the same whatever the number of threads: the same
/// bodies healed, the same digest, and the same notes and warnings in the same order.
#[test]
fn the_background_heal_is_the_same_whatever_the_threads() {
    let hair = hair_step_body(3e-4, 1e-3);
    let stretch: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let at = [translation([5.0, 0.0, 0.0]), stretch, IDENTITY, translation([0.0, 7.0, 0.0])];
    let run = |workers| {
        let (issues, heals) = heal_run(&hair, &at, workers);
        let heals = heals.expect("healed");
        let bodies: Vec<_> = heals.bodies().iter().map(|b| (b.index, b.body.record().clone(), b.face_origin.clone())).collect();
        (issues, heals.digest(), bodies)
    };
    let first = run(1);
    assert_eq!(first.2.len(), 4);
    for workers in [2, 4, 8] {
        for _ in 0..2 {
            assert!(run(workers) == first, "{workers} workers");
        }
    }
}

/// #17689: an import's checks heal in the background and say so when they end: a waiting import
/// has the healed bodies, a shared one has them in its checks once they end, and both report
/// the same.
#[test]
fn the_checks_heal_a_shared_import_once_they_end() {
    let hair = hair_step_body(3e-4, 1e-3);
    let (jobs, heals) = part_jobs(&hair, &[IDENTITY, translation([20.0, 0.0, 0.0])]);
    let checks = ImportChecks::start(jobs, heals, 2, None);
    let issues = checks.wait().expect("ended");
    assert!(!checks.is_running());
    let heals = checks.heals().expect("the heal is in the checks once they end");
    let mut bodies: Vec<ImportedBody> = (0..2)
        .map(|k| ImportedBody {
            source_item: 7,
            face_origin: (0..8).collect(),
            face_numbers: None,
            name: "Hair".into(),
            common_face_name: None,
            body: hair.clone(),
            color: None,
            path: Vec::new(),
            instance: None,
            closed: true,
            file_faces: 8,
            refused: None,
            hidden: k > 1,
            layer: None,
            material: None,
        })
        .collect();
    heals.apply(&mut bodies);
    assert!(bodies.iter().all(|b| b.body.face_count() == 7 && b.face_origin.len() == 7));
    assert_eq!(issues.iter().filter(|i| i.kind == IssueKind::Repaired).count(), 1);
    let (_, again) = heal_run(&hair, &[IDENTITY, translation([20.0, 0.0, 0.0])], 1);
    assert_eq!(again.map(|h| h.digest()), Some(heals.digest()), "the same heal every time");
}

/// This thread's import checks wait for it while the guard lives
/// ([`ImportChecks::defer_on_this_thread`]), as the browser's page's do.
struct DeferredHere(bool);

impl DeferredHere {
    fn on() -> DeferredHere {
        DeferredHere(ImportChecks::defer_on_this_thread(true))
    }
}

impl Drop for DeferredHere {
    fn drop(&mut self) {
        ImportChecks::defer_on_this_thread(self.0);
    }
}

/// The browser's page has no thread for an import's checks: they wait for it
/// ([`ImportChecks::defer_on_this_thread`]) and its frames run them, a part at a time
/// ([`ImportChecks::run_deferred`]), from the frame after the import shows. They find and heal
/// exactly what a run on threads does: the same notes and warnings in the same order, the same
/// bodies healed and the same digest.
#[test]
fn checks_that_wait_for_their_thread_run_between_frames_and_heal_the_same() {
    let hair = hair_step_body(3e-4, 1e-3);
    let stretch: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let at = [translation([5.0, 0.0, 0.0]), stretch, IDENTITY, translation([0.0, 7.0, 0.0])];
    let found = |issues: Vec<ImportIssue>, heals: Option<Arc<ImportHeals>>| {
        let heals = heals.expect("healed");
        let bodies: Vec<_> = heals.bodies().iter().map(|b| (b.index, b.body.record().clone(), b.face_origin.clone())).collect();
        (issues, heals.digest(), bodies)
    };
    let (issues, heals) = heal_run(&hair, &at, 2);
    let on_threads = found(issues, heals);

    let _defer = DeferredHere::on();
    let (jobs, heals) = part_jobs(&hair, &at);
    let parts = jobs.len();
    let checks = ImportChecks::start(jobs, heals, 2, None);
    let stage = |checks: &ImportChecks| checks.progress().map(|p| (p.stage, p.done, p.total));
    assert_eq!(stage(&checks), Some((ImportCheckStage::Checking, 0, parts)), "the operations panel shows it waiting");
    assert!(ImportChecks::run_deferred(|| true), "the frame the import shows in runs none of it");
    assert!(ImportChecks::hold_deferred() && ImportChecks::hold_deferred(), "frames that open a file first run none of it");
    assert!(ImportChecks::run_deferred(|| true), "nor the frame after them, which draws what they opened");
    assert_eq!(stage(&checks), Some((ImportCheckStage::Checking, 0, parts)));
    assert!(ImportChecks::run_deferred(|| false), "a frame out of time still runs one part");
    assert_eq!(stage(&checks), Some((ImportCheckStage::Checking, 1, parts)));
    let mut frames = 1;
    while ImportChecks::run_deferred(|| false) {
        frames += 1;
        assert!(frames <= 2 * parts, "the checks end");
    }
    // One frame for each part's check and one for the heal of the part they fail; the frame that
    // takes them together ends the run.
    assert_eq!(frames, parts + 1);
    assert!(!checks.is_running());
    assert!(found((*checks.issues().expect("ended")).clone(), checks.heals()) == on_threads, "the same as on threads");
}

/// Deferred checks have no thread to wait for: a waiter runs what is left of them there and then,
/// with the same result, and a waiter that stops leaves the rest for the frames. A Cancel ends
/// them stopped, keeping nothing, and checks nobody holds any more are dropped without running.
#[test]
fn a_waiter_runs_deferred_checks_and_a_cancel_or_a_drop_ends_them() {
    let hair = hair_step_body(3e-4, 1e-3);
    let at = [IDENTITY, translation([20.0, 0.0, 0.0])];
    let (want, want_heals) = heal_run(&hair, &at, 2);
    let want_digest = want_heals.expect("healed").digest();

    let _defer = DeferredHere::on();
    let start = || {
        let (jobs, heals) = part_jobs(&hair, &at);
        ImportChecks::start(jobs, heals, 2, None)
    };
    let checks = start();
    assert_eq!(checks.wait_until(|| true), ImportCheckWait::Stopped, "a waiter stopped already runs nothing");
    assert_eq!(checks.progress().map(|p| p.done), Some(0));
    let mut asked = 0;
    let one_part = || {
        asked += 1;
        asked > 1
    };
    assert_eq!(checks.wait_until(one_part), ImportCheckWait::Stopped, "one part, then the waiter stops");
    assert_eq!(checks.progress().map(|p| p.done), Some(1), "the rest is left for the frames");
    assert_eq!(checks.wait().as_deref(), Some(&want), "a waiter runs the rest");
    assert_eq!(checks.heals().map(|h| h.digest()), Some(want_digest));
    assert!(!ImportChecks::run_deferred(|| true) && !ImportChecks::run_deferred(|| true), "nothing is left for the frames");

    let cancelled = start();
    cancelled.cancel();
    assert_eq!(cancelled.wait(), None, "a cancelled run keeps nothing it found");
    assert!(cancelled.stopped() && cancelled.heals().is_none());

    drop(start());
    assert!(!ImportChecks::run_deferred(|| true) && !ImportChecks::run_deferred(|| true), "checks nobody holds are not run");
}

/// A waiter whose own stop token stops while it runs deferred checks stops after that part, as
/// it would while waiting for a thread: it returns Stopped, the rest is left for the frames, and
/// the run goes on. The deferred checks run under the run's own tokens, not the waiter's.
#[test]
fn a_waiter_stopped_by_its_own_token_leaves_the_deferred_checks() {
    let hair = hair_step_body(3e-4, 1e-3);
    let at = [IDENTITY, translation([20.0, 0.0, 0.0])];
    let (want, _) = heal_run(&hair, &at, 2);

    let _defer = DeferredHere::on();
    let (jobs, heals) = part_jobs(&hair, &at);
    let checks = ImportChecks::start(jobs, heals, 2, None);
    let token = solidcraft_smlib::stop::Stop::new();
    let stopper = token.clone();
    let mut asked = 0;
    // The waiter's closure never says stop: its token stops when the first part is done.
    let waited = token.within(|| {
        checks.wait_until(|| {
            asked += 1;
            if asked > 1 {
                stopper.stop();
            }
            false
        })
    });
    assert_eq!(waited, ImportCheckWait::Stopped, "the waiter's own token stops it");
    assert_eq!(checks.progress().map(|p| p.done), Some(1), "the rest is left for the frames");
    assert!(!checks.cancelling(), "the run goes on");
    assert_eq!(checks.wait().as_deref(), Some(&want), "a waiter runs the rest");
}

/// The model that shows an import may let its bodies' kernel forms go before their deferred
/// checks run (#19629). The checks and the heal run on the forms the read left, as they would
/// have in the read, not on forms made again from the record, which are not always the same
/// (a part keeps the form SMLib made of the file).
#[test]
fn deferred_checks_run_on_the_forms_the_read_left() {
    let hair = hair_step_body(3e-4, 1e-3);
    assert!(crate::validation::failing_check(&hair).unwrap().failure().is_some(), "the check makes the part's SMLib form");
    let form = hair.smlib.get().expect("the part's SMLib form");

    let _defer = DeferredHere::on();
    let (jobs, heals) = part_jobs(&hair, &[IDENTITY, translation([20.0, 0.0, 0.0])]);
    let checks = ImportChecks::start(jobs, heals, 1, None);
    hair.release_kernel_form();
    assert!(hair.smlib.get().is_none(), "the model let the form go");
    let mut frames = 0;
    while ImportChecks::run_deferred(|| true) {
        frames += 1;
        assert!(frames < 10, "the checks end");
    }
    assert!(hair.smlib.get().is_some_and(|kept| Arc::ptr_eq(&kept, &form)), "the read's form, not one made again");
    assert!(checks.heals().is_some(), "healed as before");
}

/// A read on a thread whose checks wait (the browser's page) gives its parts as read without
/// checking them in its steps, with their check still to run; run between frames after, the
/// check finds what a read with no threads finds checking them in its steps.
#[test]
fn a_read_whose_checks_wait_gives_its_parts_before_their_check() {
    let text = lifted_bezier_block(2e-3);
    let read = |text: &str| {
        let mut reading = StepReading::with_workers(text, 1).unwrap();
        let mut steps = 0;
        while reading.step() {
            steps += 1;
        }
        let jobs = reading.rd.check_jobs.len();
        (steps, jobs, reading.finish_checking(None).unwrap())
    };
    let (inline_steps, jobs, inline) = read(&text);
    assert!(jobs > 0 && !inline.report.checks.is_running());
    let inline = settled(inline).unwrap();
    assert!(inline.report.issues.iter().any(|i| i.kind == IssueKind::NeedsRepair), "{:?}", inline.warnings);

    let _defer = DeferredHere::on();
    let (steps, _, imp) = read(&text);
    assert_eq!(steps + jobs, inline_steps, "no step checks a part");
    assert!(imp.report.checks.is_running(), "the check is still to run");
    let mut frames = 0;
    while ImportChecks::run_deferred(|| true) {
        frames += 1;
        assert!(frames < 10, "the check ends");
    }
    assert!(!imp.report.checks.is_running());
    let imp = settled(imp).unwrap();
    assert_eq!(imp.warnings, inline.warnings);
    assert_eq!(imp.report.issues, inline.report.issues);
    assert_eq!(imp.bodies.len(), inline.bodies.len());
    assert!(imp.bodies.iter().zip(&inline.bodies).all(|(a, b)| a.body.record() == b.body.record()));
}

/// #17708 review: the heal is the part every instance shares, so a placement whose check passed
/// on the part as read and fails (or cannot run) on the healed part keeps the part as read for
/// all of them: no heal, and the part's own check still says it needs repair.
#[test]
fn a_placement_the_healed_part_fails_keeps_the_part_as_read() {
    let hair = hair_step_body(3e-4, 1e-3);
    // No real placement is known to fail the healed hair step (rigid, scaled, mirrored, sheared
    // and far placements all pass it), so the second job's check stands in for one: as read it
    // passed, and on the healed part it cannot run (a placement that is not finite).
    let (mut jobs, heals) = part_jobs(&hair, &[IDENTITY, translation([20.0, 0.0, 0.0])]);
    let first = &jobs[0];
    let mut m = translation([20.0, 0.0, 0.0]);
    m[3][0] = f64::NAN;
    let second = checks::Job {
        item: first.item,
        part: first.part.clone(),
        what: first.what.clone(),
        body: first.body.clone(),
        times: 1,
        label: first.label.clone(),
        m,
        source: first.source.clone(),
    };
    jobs.push(second);
    let outcomes = vec![checks::Outcome::NeedsRepair(failed_as_read()), checks::Outcome::Passes];
    let run = ImportChecks::ran(&jobs, outcomes, &heals);
    assert!(!run.stopped());
    assert!(run.heals().is_none(), "the heal is not kept");
    let issues = run.issues().expect("ended");
    assert!(issues.iter().all(|i| i.kind != IssueKind::Repaired), "{issues:?}");
    assert!(issues.iter().any(|i| i.kind == IssueKind::NeedsRepair && i.detail.contains("as read")), "{issues:?}");
    // The same part at the identity alone heals: the placement is what kept it as read.
    let (jobs, heals) = part_jobs(&hair, &[IDENTITY]);
    let run = ImportChecks::ran(&jobs, vec![checks::Outcome::NeedsRepair(failed_as_read())], &heals);
    assert!(run.heals().is_some());
}

/// #17708 review: a token stopped by the time the heals end stops the run, even when no heal saw
/// it (here no part is healed at all): the run says it was stopped, with no heals, so nothing
/// holds a stopped run as finished.
#[test]
fn a_token_stopped_after_the_heals_stops_the_run() {
    let hair = hair_step_body(3e-4, 1e-3);
    let (jobs, heals) = part_jobs(&hair, &[IDENTITY]);
    let outcomes = || vec![checks::Outcome::CouldNotRun("SMLib's check could not run".into())];
    let stop = solidcraft_smlib::stop::Stop::new();
    stop.stop();
    let run = stop.within(|| ImportChecks::ran(&jobs, outcomes(), &heals));
    assert!(run.stopped());
    assert!(run.heals().is_none());
    let run = ImportChecks::ran(&jobs, outcomes(), &heals);
    assert!(!run.stopped(), "not stopped without the token");
}

/// #17708 review (#7167 with one worker, as in the browser): a heal the caller's token stops
/// at the read's last step stops the import, so no stopped run is cached for the next read of
/// the same text; the same read unstopped is cached.
#[test]
fn a_heal_stopped_with_one_worker_fails_the_import_uncached() {
    // what the cache holds is asserted below: no other test's read pushes ours out meanwhile
    let _cache = super::recent_for_tests::hold();
    let hair = hair_step_body(3e-4, 1e-3);
    let reading = |name: &str| {
        let text = boxes_step(1, name);
        let mut reading = StepReading::with_workers(&text, 1).expect("parsed");
        assert!(reading.single);
        while reading.step() {}
        // The part the read checks is the hair step, failing its check.
        let (jobs, heals) = part_jobs(&hair, &[IDENTITY]);
        reading.rd.check_jobs = jobs;
        reading.rd.check_outcomes = vec![checks::Outcome::NeedsRepair(failed_as_read())];
        reading.rd.instances = heals.instances;
        reading.rd.uses = heals.uses;
        (text_key(&text, None), reading)
    };
    let cached = |key: ImportKey| RECENT.lock().unwrap().iter().any(|r| r.key == key && r.import.strong_count() > 0);
    let (key, read) = reading("stopped heal, one worker");
    let stop = solidcraft_smlib::stop::Stop::new();
    stop.stop();
    let err = stop.within(|| read.finish_shared()).expect_err("the stopped heal stops the import");
    assert!(err.to_string().contains("cancelled"), "{err}");
    assert!(!cached(key), "a stopped import is not cached");
    let (key, read) = reading("unstopped heal, one worker");
    let imp = read.finish_shared().expect("read");
    assert!(imp.report.checks.heals().is_some(), "healed");
    assert!(cached(key));
}

/// #17708 review: with the heal preference off ([`crate::heals_tolerance_defects`]), a read keeps
/// a part its check fails as read, as before the heal: the check's warning, no heal and no note
/// of one, on one worker (the checks at the read's last steps) or several (in the background).
/// The cache of recent reads keeps such a read apart from one of the same text with the
/// preference on, which heals the part.
#[test]
fn with_the_heal_preference_off_a_failing_part_stays_as_read() {
    // what the cache holds is asserted below: no other test's read pushes ours out meanwhile
    let _cache = super::recent_for_tests::hold();
    let hair = hair_step_body(3e-4, 1e-3);
    for workers in [1, 2] {
        let name = format!("heal preference, {workers} workers");
        let text = boxes_step(1, &name);
        let read = |heal: bool| {
            let mut reading = StepReading::with_workers(&text, workers).expect("parsed");
            assert_eq!(reading.single, workers == 1);
            assert!(reading.heal, "on by default");
            reading.heal = heal;
            while reading.step() {}
            // The part the read checks is the hair step, failing its check.
            let (jobs, heals) = part_jobs(&hair, &[IDENTITY]);
            reading.rd.check_jobs = jobs;
            if reading.single {
                reading.rd.check_outcomes = vec![checks::Outcome::NeedsRepair(failed_as_read())];
            }
            reading.rd.instances = heals.instances;
            reading.rd.uses = heals.uses;
            reading.finish_shared().expect("read")
        };
        let cached =
            |heal: bool| RECENT.lock().unwrap().iter().any(|r| r.key == text_key(&text, None) && r.heal == heal && r.import.strong_count() > 0);
        let as_read = read(false);
        let issues = as_read.report.checks.wait().expect("ended");
        assert!(as_read.report.checks.heals().is_none(), "nothing healed");
        assert!(issues.iter().all(|i| i.kind != IssueKind::Repaired), "{issues:?}");
        let needs: Vec<&ImportIssue> = issues.iter().filter(|i| i.kind == IssueKind::NeedsRepair).collect();
        assert!(
            matches!(needs[..], [i] if i.detail.starts_with("solid 'Hair': needs repair before it can be modelled: SMLib's check fails it: ")),
            "{issues:?}"
        );
        assert!(cached(false) && !cached(true));
        // The same text with the preference on (as the read below asks): healed, and cached beside it.
        let healed = read(true);
        healed.report.checks.wait().expect("ended");
        let heals = healed.report.checks.heals().expect("healed");
        assert_eq!(heals.body(0).map(|b| b.body.face_count()), Some(7));
        assert!(cached(false) && cached(true));
        let shared = step_import_shared(&text).expect("cached");
        assert!(Arc::ptr_eq(&shared, &healed) && !Arc::ptr_eq(&shared, &as_read), "a read with the preference on finds the healed read");
    }
}

/// #17708 review: Repair with `heal_first` off (the heal preference off) is the repair before the
/// heal: the hair step, which SMLib takes whole, is refused with the tests its check fails, the
/// part unchanged; with it on, the part is healed.
#[test]
fn repair_without_heal_first_is_the_repair_before_the_heal() {
    let hair = hair_step_body(3e-4, 1e-3);
    let failure = crate::validation::failing_check(&hair).unwrap().into_failure().expect("the hair step fails the check");
    let off = crate::repair(&hair, &crate::RepairOptions { gap: 0.01, patch_holes: false, heal_first: false });
    assert_eq!(off.err(), Some(KernelError::Repair(crate::RepairRefusal::CheckFails(failure))));
    let (out, report) = crate::repair(&hair, &crate::RepairOptions { gap: 0.01, patch_holes: false, heal_first: true }).unwrap();
    assert!(report.healed.is_some() && out.face_count() == 7);
}

/// #18539: a face whose one boundary loop is a whole turn written as a single closed edge (the
/// way Onshape writes a parallel circle: one `EDGE_CURVE` whose two ends are the same vertex, no
/// pcurves) reads with the loop inside its face's parameter domain, so the solid measures its
/// true volume and its whole box. Read before the fix, the pcurve maker followed the rim a whole
/// turn off the face's form range, the face's domain covered only part of it and the body
/// measured a fraction of its volume with a box clipped at its rim's edge vertices.
#[test]
fn a_cap_whose_rim_is_one_closed_edge_measures_its_whole_volume() {
    let mut e = Entities::default();
    let sphere_axis = e.axis([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let sphere = e.add(format!("SPHERICAL_SURFACE('',#{sphere_axis},100.0)"));
    let rim_axis = e.axis([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let rim = e.add(format!("CIRCLE('',#{rim_axis},100.0)"));
    let v = e.vertex([6.12323e-15, 100.0, 0.0]);
    let edge = e.add(format!("EDGE_CURVE('',#{v},#{v},#{rim},.T.)"));
    let cap = e.face(&[(edge, true)], sphere);
    let bottom_axis = e.axis([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let bottom = e.add(format!("PLANE('',#{bottom_axis})"));
    let base = e.face(&[(edge, false)], bottom);
    let text = e.solid(&[cap, base]);
    // The hemisphere: 2 pi R^3 / 3.
    assert_closed_solid(&text, 2, 2.0 * std::f64::consts::PI * 100.0_f64.det_powi(3) / 3.0);
}

/// A STEP point: its number.
fn step_point(w: &mut Entities, p: [f64; 3]) -> usize {
    w.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2]))
}

/// A line edge between two vertices (given with their places) along an axis-aligned or any straight run.
fn step_line_edge(w: &mut Entities, (v1, p): (usize, [f64; 3]), (v2, q): (usize, [f64; 3])) -> usize {
    let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let dir = w.add(format!("DIRECTION('',({:?},{:?},{:?}))", d[0] / len, d[1] / len, d[2] / len));
    let vec = w.add(format!("VECTOR('',#{dir},{len:?})"));
    let origin = step_point(w, p);
    let line = w.add(format!("LINE('',#{origin},#{vec})"));
    w.add(format!("EDGE_CURVE('',#{v1},#{v2},#{line},.T.)"))
}

/// A face of several bounds, each a loop of `(edge, orientation)` uses (the first the outer one).
fn step_face_with_bounds(w: &mut Entities, loops: &[&[(usize, bool)]], surface: usize, sense: bool) -> usize {
    let mut bounds = Vec::new();
    for (k, uses) in loops.iter().enumerate() {
        let oes: Vec<String> =
            uses.iter().map(|&(e, o)| format!("#{}", w.add(format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if o { "T" } else { "F" })))).collect();
        let l = w.add(format!("EDGE_LOOP('',({}))", oes.join(",")));
        let kind = if k == 0 { "FACE_OUTER_BOUND" } else { "FACE_BOUND" };
        bounds.push(format!("#{}", w.add(format!("{kind}('',#{l},.T.)"))));
    }
    w.add(format!("ADVANCED_FACE('',({}),#{surface},.{}.)", bounds.join(","), if sense { "T" } else { "F" }))
}

/// The file's stated tolerance is 1e-5 mm, as Inventor writes it, not the builder's.
fn with_file_tolerance(text: String) -> String {
    text.replace("LENGTH_MEASURE(1.E-3)", "LENGTH_MEASURE(1.E-5)")
}

/// A quarter of a cylinder (radius 10, height 20) whose round face is an exact rational net
/// (weights 1, √½, 1 round the arc, one weight along it) ending `short` mm below the top edge.
fn quarter_cylinder_with_short_net(short: f64) -> String {
    let (r, h) = (10.0_f64, 20.0_f64);
    let mut w = Entities::default();
    let v = |w: &mut Entities, p: [f64; 3]| (w.vertex(p), p);
    let (o0, a0, b0) = (v(&mut w, [0.0, 0.0, 0.0]), v(&mut w, [r, 0.0, 0.0]), v(&mut w, [0.0, r, 0.0]));
    let (oh, ah, bh) = (v(&mut w, [0.0, 0.0, h]), v(&mut w, [r, 0.0, h]), v(&mut w, [0.0, r, h]));
    let arc = |w: &mut Entities, z: f64, from: usize, to: usize| {
        let a = w.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let c = w.add(format!("CIRCLE('',#{a},{r:?})"));
        w.add(format!("EDGE_CURVE('',#{from},#{to},#{c},.T.)"))
    };
    let (arc_bottom, arc_top) = (arc(&mut w, 0.0, a0.0, b0.0), arc(&mut w, h, ah.0, bh.0));
    let (o0a0, o0b0, ohah, ohbh) =
        (step_line_edge(&mut w, o0, a0), step_line_edge(&mut w, o0, b0), step_line_edge(&mut w, oh, ah), step_line_edge(&mut w, oh, bh));
    let (a0ah, b0bh, o0oh) = (step_line_edge(&mut w, a0, ah), step_line_edge(&mut w, b0, bh), step_line_edge(&mut w, o0, oh));
    let top = h - short;
    let net = [[[r, 0.0, 0.0], [r, 0.0, top]], [[r, r, 0.0], [r, r, top]], [[0.0, r, 0.0], [0.0, r, top]]];
    let ids: Vec<String> =
        net.iter().map(|row| format!("({})", row.iter().map(|p| format!("#{}", step_point(&mut w, *p))).collect::<Vec<_>>().join(","))).collect();
    let c = std::f64::consts::FRAC_1_SQRT_2;
    let surface = w.add(format!(
        "(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,1,({}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS((3,3),(2,2),(0.0,1.0),(0.0,1.0),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(((1.0,1.0),({c:?},{c:?}),(1.0,1.0)))REPRESENTATION_ITEM('')SURFACE())",
        ids.join(",")
    ));
    let plane = |w: &mut Entities, o: [f64; 3], z: [f64; 3], x: [f64; 3]| {
        let a = w.axis(o, z, x);
        w.add(format!("PLANE('',#{a})"))
    };
    let round = w.face(&[(arc_bottom, true), (b0bh, true), (arc_top, false), (a0ah, false)], surface);
    let (p1, p2, p3, p4) = (
        plane(&mut w, [0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
        plane(&mut w, [0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        plane(&mut w, [0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        plane(&mut w, [0.0; 3], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    );
    let faces = [
        round,
        w.face(&[(o0b0, true), (arc_bottom, false), (o0a0, false)], p1),
        w.face(&[(ohah, true), (arc_top, true), (ohbh, false)], p2),
        w.face(&[(o0a0, true), (a0ah, true), (ohah, false), (o0oh, false)], p3),
        w.face(&[(o0oh, true), (ohbh, true), (b0bh, false), (o0b0, false)], p4),
    ];
    with_file_tolerance(w.solid(&faces))
}

/// A rational face whose pcurve ends a hair past its net's range, inside the file's tolerance
/// (8e-6 mm against 1e-5), is moved onto the range and the solid closes: the net is straight
/// along the overrun, with one weight there, so the move is bounded (#20530).
#[test]
fn a_rational_net_ending_just_short_of_its_edge_within_the_tolerance_imports_closed() {
    let volume = std::f64::consts::PI * 100.0 * 20.0 / 4.0;
    assert!((volume - 1570.7963).abs() < 1e-4 * volume, "{volume}");
    assert_closed_solid(&quarter_cylinder_with_short_net(0.0), 5, volume);
    assert_closed_solid(&quarter_cylinder_with_short_net(8e-6), 5, volume);
}

/// A 10 mm cube whose top is a cubic B-spline net with a raised middle (its boundary rows straight
/// at z = 10) and whose front top edge is split 0.0002 mm before its end, the short piece a cubic
/// on the knot range `knots`, its inner control points 0.002 mm above the face.
fn cube_with_short_edge_on_spline_top(knots: (f64, f64)) -> String {
    let l = 10.0_f64;
    let mut w = Entities::default();
    let corner = |i: usize| [(i & 1) as f64 * l, ((i >> 1) & 1) as f64 * l, ((i >> 2) & 1) as f64 * l];
    let verts: Vec<usize> = (0..8).map(|i| w.vertex(corner(i))).collect();
    let q = [l - 2e-4, 0.0, l];
    let vq = w.vertex(q);
    let mut edges = std::collections::HashMap::new();
    let mut edge = |w: &mut Entities, i: usize, j: usize| {
        let (a, b) = (i.min(j), i.max(j));
        let id = *edges.entry((a, b)).or_insert_with(|| step_line_edge(w, (verts[a], corner(a)), (verts[b], corner(b))));
        (id, i == a)
    };
    let e_long = step_line_edge(&mut w, (verts[4], corner(4)), (vq, q));
    let p5 = corner(5);
    // The net's row at y = 0 is straight at z = 10, with x running linearly in the first
    // parameter. The two inner control points lie `LIFT` above it, so the edge runs up to 1.5e-3 mm off
    // the face: further than SMLib tolerates, which is when it gives the edge's trim on [0, 1]
    // whatever the edge's own knot range is.
    const LIFT: f64 = 2e-3;
    let on_row = |t: f64, lift: f64| [q[0] + (p5[0] - q[0]) * t, 0.0, l + lift];
    let pts: Vec<usize> = [(0.0, 0.0), (0.2, LIFT), (0.7, LIFT), (1.0, 0.0)].iter().map(|(t, lift)| step_point(&mut w, on_row(*t, *lift))).collect();
    let curve = w.add(format!(
        "B_SPLINE_CURVE_WITH_KNOTS('',3,(#{},#{},#{},#{}),.UNSPECIFIED.,.F.,.F.,(4,4),({:?},{:?}),.UNSPECIFIED.)",
        pts[0], pts[1], pts[2], pts[3], knots.0, knots.1
    ));
    let e_short = w.add(format!("EDGE_CURVE('',#{vq},#{},#{curve},.T.)", verts[5]));
    // The net: Greville abscissae of each direction's knots, the middle raised 2 mm.
    let greville = |kn: &[f64], mult: &[usize]| -> Vec<f64> {
        let u: Vec<f64> = kn.iter().zip(mult).flat_map(|(k, m)| std::iter::repeat_n(*k, *m)).collect();
        (0..u.len() - 4).map(|i| ((u[i + 1] + u[i + 2] + u[i + 3]) / 3.0 - u[0]) / (u[u.len() - 1] - u[0])).collect()
    };
    let (ku, mu) = ([0.0, 0.2, 0.4, 0.6, 0.8, 1.0], [4usize, 1, 1, 1, 1, 4]);
    let (kv, mv) = ([-6.0, -3.0, 0.0, 7.5, 15.0, 21.0], [4usize, 2, 3, 1, 3, 4]);
    let (gu, gv) = (greville(&ku, &mu), greville(&kv, &mv));
    let rows: Vec<String> = gu
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let row: Vec<String> = gv
                .iter()
                .enumerate()
                .map(|(j, y)| {
                    let inner = i > 0 && i + 1 < gu.len() && j > 0 && j + 1 < gv.len();
                    format!("#{}", step_point(&mut w, [l * x, l * y, l + if inner { 2.0 } else { 0.0 }]))
                })
                .collect();
            format!("({})", row.join(","))
        })
        .collect();
    let list = |a: &[f64]| a.iter().map(|x| format!("{x:?}")).collect::<Vec<_>>().join(",");
    let ints = |a: &[usize]| a.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
    let top = w.add(format!(
        "B_SPLINE_SURFACE_WITH_KNOTS('',3,3,({}),.UNSPECIFIED.,.F.,.F.,.F.,({}),({}),({}),({}),.UNSPECIFIED.)",
        rows.join(","),
        ints(&mu),
        ints(&mv),
        list(&ku),
        list(&kv)
    ));
    let plane = |w: &mut Entities, o: usize, n: [f64; 3], x: [f64; 3]| {
        let a = w.axis(corner(o), n, x);
        w.add(format!("PLANE('',#{a})"))
    };
    let mut faces = Vec::new();
    let planes = [
        (plane(&mut w, 0, [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]), vec![edge(&mut w, 0, 2), edge(&mut w, 2, 3), edge(&mut w, 3, 1), edge(&mut w, 1, 0)]),
        (
            plane(&mut w, 0, [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
            vec![edge(&mut w, 0, 1), edge(&mut w, 1, 5), (e_short, false), (e_long, false), edge(&mut w, 4, 0)],
        ),
        (plane(&mut w, 2, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]), vec![edge(&mut w, 2, 6), edge(&mut w, 6, 7), edge(&mut w, 7, 3), edge(&mut w, 3, 2)]),
        (plane(&mut w, 0, [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]), vec![edge(&mut w, 0, 4), edge(&mut w, 4, 6), edge(&mut w, 6, 2), edge(&mut w, 2, 0)]),
        (plane(&mut w, 1, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), vec![edge(&mut w, 1, 3), edge(&mut w, 3, 7), edge(&mut w, 7, 5), edge(&mut w, 5, 1)]),
    ];
    for (surface, uses) in &planes {
        faces.push(step_face_with_bounds(&mut w, &[uses.as_slice()], *surface, true));
    }
    let top_uses = [(e_long, true), (e_short, true), edge(&mut w, 5, 7), edge(&mut w, 7, 6), edge(&mut w, 6, 4)];
    faces.push(step_face_with_bounds(&mut w, &[&top_uses[..]], top, true));
    with_file_tolerance(w.solid(&faces))
}

/// A short edge on a spline face is kept whatever knot range its curve is written on: the part
/// of the edge SMLib gives its trim for is the same, so the face is not left out because the
/// trim's unit range differs from the edge's parameters (#20530). The raised interior control
/// points add 2 mm · 0.9 · 0.91667 · 100 mm² to the 1000 mm³ cube.
#[test]
fn a_short_edge_on_a_spline_face_imports_closed_on_any_knot_range() {
    let volume = 1000.0 + 2.0 * 0.9 * 0.916_666_666_7 * 100.0;
    for knots in [(0.0, 1.0), (8.17, 8.172_65), (0.0, 0.5)] {
        assert_closed_solid(&cube_with_short_edge_on_spline_top(knots), 6, volume);
    }
}

/// A stepped shaft (radius 6 up to z = 10, then 5.99 to z = 20) whose shoulder is a cone `eps`
/// radians short of flat, falling `0.01 · tan(eps)` over its 0.01 mm width.
fn shaft_with_flat_cone_shoulder(eps: f64) -> String {
    let (r_out, r_in) = (6.0_f64, 5.99_f64);
    let d = (r_out - r_in) * eps.det_tan();
    let mut w = Entities::default();
    let ring = |w: &mut Entities, r: f64, z: f64| {
        let v = w.vertex([r, 0.0, z]);
        let a = w.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let c = w.add(format!("CIRCLE('',#{a},{r:?})"));
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{c},.T.)"))
    };
    let (c0, c1, c2, c3) = (ring(&mut w, r_out, 0.0), ring(&mut w, r_out, 10.0), ring(&mut w, r_in, 10.0 - d), ring(&mut w, r_in, 20.0));
    let place = |w: &mut Entities, z: f64| w.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let down = w.axis([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let bottom_plane = w.add(format!("PLANE('',#{down})"));
    let (a0, a1, a2, a3) = (place(&mut w, 0.0), place(&mut w, 10.0), place(&mut w, 10.0 - d), place(&mut w, 20.0));
    let cyl_out = w.add(format!("CYLINDRICAL_SURFACE('',#{a0},{r_out:?})"));
    let cone = w.add(format!("CONICAL_SURFACE('',#{a1},{r_out:?},{:?})", std::f64::consts::FRAC_PI_2 - eps));
    let cyl_in = w.add(format!("CYLINDRICAL_SURFACE('',#{a2},{r_in:?})"));
    let top_plane = w.add(format!("PLANE('',#{a3})"));
    let faces = [
        step_face_with_bounds(&mut w, &[&[(c0, false)]], bottom_plane, true),
        step_face_with_bounds(&mut w, &[&[(c0, true)], &[(c1, false)]], cyl_out, true),
        step_face_with_bounds(&mut w, &[&[(c1, true)], &[(c2, false)]], cone, false),
        step_face_with_bounds(&mut w, &[&[(c2, true)], &[(c3, false)]], cyl_in, true),
        step_face_with_bounds(&mut w, &[&[(c3, true)]], top_plane, true),
    ];
    with_file_tolerance(w.solid(&faces))
}

/// A shoulder whose cone is flatter and narrower than SMLib names a cone (a drop of 5e-7 mm over
/// 0.01 mm) is kept, as its exact NURBS form: the shaft closes with its volume of revolution
/// (the two cylinders; the shoulder's sliver is below the check's accuracy) (#20530).
#[test]
fn a_shoulder_cone_flatter_than_smlib_names_a_cone_imports_closed() {
    let pi = std::f64::consts::PI;
    let volume = pi * (36.0 * 10.0 + 5.99 * 5.99 * 10.0);
    assert_closed_solid(&shaft_with_flat_cone_shoulder(1e-3), 5, volume);
    assert_closed_solid(&shaft_with_flat_cone_shoulder(5e-5), 5, volume);
}

/// A shoulder whose cone's semi-angle is a rounding error from zero — the 3.49E-14 rad a
/// leadscrew file writes, and the 6.9e-13 of SolidCraft's own export (#33823) — is read as the
/// cylinder it is but for that rounding, and the shaft closes with its volume of
/// revolution.
#[test]
fn a_shaft_shoulder_cone_rounding_error_from_a_cylinder_imports_closed() {
    let r = 6.0_f64;
    let volume = std::f64::consts::PI * r * r * 20.0;
    let shaft = |semi_angle: f64| {
        // The top ring exactly on the cone as written: r plus 10 mm of tan(semi-angle).
        let r_top = r + 10.0 * semi_angle.det_tan();
        let mut w = Entities::default();
        let ring = |w: &mut Entities, r: f64, z: f64| {
            let v = w.vertex([r, 0.0, z]);
            let a = w.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
            let c = w.add(format!("CIRCLE('',#{a},{r:?})"));
            w.add(format!("EDGE_CURVE('',#{v},#{v},#{c},.T.)"))
        };
        let (c0, c1, c2) = (ring(&mut w, r, 0.0), ring(&mut w, r, 10.0), ring(&mut w, r_top, 20.0));
        let place = |w: &mut Entities, z: f64| w.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let down = w.axis([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        let bottom_plane = w.add(format!("PLANE('',#{down})"));
        let (a0, a1, a2) = (place(&mut w, 0.0), place(&mut w, 10.0), place(&mut w, 20.0));
        let cyl_out = w.add(format!("CYLINDRICAL_SURFACE('',#{a0},{r:?})"));
        let cone = w.add(format!("CONICAL_SURFACE('',#{a1},{r:?},{semi_angle:?})"));
        let top_plane = w.add(format!("PLANE('',#{a2})"));
        let faces = [
            step_face_with_bounds(&mut w, &[&[(c0, false)]], bottom_plane, true),
            step_face_with_bounds(&mut w, &[&[(c0, true)], &[(c1, false)]], cyl_out, true),
            step_face_with_bounds(&mut w, &[&[(c1, true)], &[(c2, false)]], cone, true),
            step_face_with_bounds(&mut w, &[&[(c2, true)]], top_plane, true),
        ];
        with_file_tolerance(w.solid(&faces))
    };
    assert_closed_solid(&shaft(3.49e-14), 4, volume);
    assert_closed_solid(&shaft(6.9e-13), 4, volume);
}

/// The same shoulder written as two faces instead of one band: each half wall is a face of one
/// loop — the lower half circle, the ruling up at one split, the upper half circle back and the
/// ruling down at the other — so the cone is two one-loop faces that wind nothing round the
/// axis. Both read as the cylinders they are but for a rounding, and the shaft closes
/// with its volume of revolution (#33823).
#[test]
fn a_shaft_shoulder_cone_split_in_two_imports_closed() {
    let r = 6.0_f64;
    let volume = std::f64::consts::PI * r * r * 20.0;
    let shaft = |semi_angle: f64| {
        // The top ring exactly on the cone as written: r plus 10 mm of tan(semi-angle).
        let r_top = r + 10.0 * semi_angle.det_tan();
        let mut w = Entities::default();
        // The bottom ring, closed as one edge: the bottom face and the wall share it.
        let v0 = w.vertex([r, 0.0, 0.0]);
        let a0 = w.axis([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let ring0 = w.add(format!("CIRCLE('',#{a0},{r:?})"));
        let c0 = w.add(format!("EDGE_CURVE('',#{v0},#{v0},#{ring0},.T.)"));
        // The shoulder's two rings, each split at angles 0 and π into a half circle each way.
        let split = |w: &mut Entities, r: f64, z: f64| {
            let (ve, vw) = (w.vertex([r, 0.0, z]), w.vertex([-r, 0.0, z]));
            let a = w.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
            let c = w.add(format!("CIRCLE('',#{a},{r:?})"));
            let (arc_e, arc_w) = (w.add(format!("EDGE_CURVE('',#{ve},#{vw},#{c},.T.)")), w.add(format!("EDGE_CURVE('',#{vw},#{ve},#{c},.T.)")));
            ((ve, [r, 0.0, z]), (vw, [-r, 0.0, z]), arc_e, arc_w)
        };
        let ((e1, p1), (w1, q1), arc1_e, arc1_w) = split(&mut w, r, 10.0);
        let ((e2, p2), (w2, q2), arc2_e, arc2_w) = split(&mut w, r_top, 20.0);
        // The two rulings between the splits: straight lines on the cone at angles 0 and π.
        let rule_e = step_line_edge(&mut w, (e1, p1), (e2, p2));
        let rule_w = step_line_edge(&mut w, (w1, q1), (w2, q2));
        let down = w.axis([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        let bottom_plane = w.add(format!("PLANE('',#{down})"));
        let a_wall = w.axis([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let cyl_out = w.add(format!("CYLINDRICAL_SURFACE('',#{a_wall},{r:?})"));
        let cone = |w: &mut Entities| {
            let a = w.axis([0.0, 0.0, 10.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
            w.add(format!("CONICAL_SURFACE('',#{a},{r:?},{semi_angle:?})"))
        };
        let (cone_a, cone_b) = (cone(&mut w), cone(&mut w));
        let a_top = w.axis([0.0, 0.0, 20.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let top_plane = w.add(format!("PLANE('',#{a_top})"));
        let faces = [
            step_face_with_bounds(&mut w, &[&[(c0, false)]], bottom_plane, true),
            // The wall: the closed bottom ring, then the shoulder's lower ring run backwards
            // as one loop (its two halves in reverse, as the band's upper loop was).
            step_face_with_bounds(&mut w, &[&[(c0, true)], &[(arc1_w, false), (arc1_e, false)]], cyl_out, true),
            // Each shoulder half: one loop of the lower half circle, the ruling up, the upper
            // half circle back and the ruling down.
            step_face_with_bounds(&mut w, &[&[(arc1_e, true), (rule_w, true), (arc2_e, false), (rule_e, false)]], cone_a, true),
            step_face_with_bounds(&mut w, &[&[(arc1_w, true), (rule_e, true), (arc2_w, false), (rule_w, false)]], cone_b, true),
            step_face_with_bounds(&mut w, &[&[(arc2_e, true), (arc2_w, true)]], top_plane, true),
        ];
        with_file_tolerance(w.solid(&faces))
    };
    assert_closed_solid(&shaft(3.49e-14), 5, volume);
    assert_closed_solid(&shaft(6.9e-13), 5, volume);
}

type P3 = [f64; 3];

fn cross3(a: P3, b: P3) -> P3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The knots of a clamped cubic spline of `n` control points, its spans equal over `[a, b]`.
fn clamped_knots(n: usize, a: f64, b: f64) -> Vec<f64> {
    let spans = n - 3;
    let mut knots = vec![a; 4];
    knots.extend((1..spans).map(|i| a + (b - a) * i as f64 / spans as f64));
    knots.extend([b; 4]);
    knots
}

/// The cubic B-spline basis function `i` of the knots `k` at `t`, the last knot included.
fn spline_basis(k: &[f64], i: usize, p: usize, t: f64) -> f64 {
    if p == 0 {
        let last = k[k.len() - 1];
        let inside = (k[i] <= t && t < k[i + 1]) || (t == last && k[i] < t && t == k[i + 1] && k[i + 1] == last);
        return if inside { 1.0 } else { 0.0 };
    }
    let mut v = 0.0;
    let d = k[i + p] - k[i];
    if d > 0.0 {
        v += (t - k[i]) / d * spline_basis(k, i, p - 1, t);
    }
    let d = k[i + p + 1] - k[i + 1];
    if d > 0.0 {
        v += (k[i + p + 1] - t) / d * spline_basis(k, i + 1, p - 1, t);
    }
    v
}

/// The control points of the cubic spline on `knots` that passes through `through` at the knots'
/// Greville abscissae (the average of three knots in a row), one per control point.
fn spline_through(knots: &[f64], through: impl Fn(f64) -> P3) -> Vec<P3> {
    let n = knots.len() - 4;
    let at: Vec<f64> = (0..n).map(|i| (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0).collect();
    let basis: Vec<Vec<f64>> = at.iter().map(|&t| (0..n).map(|i| spline_basis(knots, i, 3, t)).collect()).collect();
    let rhs: Vec<P3> = at.iter().map(|&t| through(t)).collect();
    solve_points(basis, rhs)
}

/// `a x = b` for points, by elimination with the largest pivot of the column.
fn solve_points(mut a: Vec<Vec<f64>>, mut b: Vec<P3>) -> Vec<P3> {
    for c in 0..a.len() {
        let p = (c + 1..a.len()).fold(c, |best, r| if a[r][c].abs() > a[best][c].abs() { r } else { best });
        a.swap(c, p);
        b.swap(c, p);
        let d = a[c][c];
        a[c].iter_mut().for_each(|x| *x /= d);
        b[c].iter_mut().for_each(|x| *x /= d);
        let (pivot_row, pivot_point) = (a[c].clone(), b[c]);
        for (r, (row, point)) in a.iter_mut().zip(b.iter_mut()).enumerate() {
            if r != c && row[c] != 0.0 {
                let f = row[c];
                row.iter_mut().zip(&pivot_row).for_each(|(x, y)| *x -= f * y);
                point.iter_mut().zip(&pivot_point).for_each(|(x, y)| *x -= f * y);
            }
        }
    }
    b
}

/// A spline edge's `B_SPLINE_CURVE_WITH_KNOTS`, its points written first.
fn spline_curve(w: &mut Entities, points: &[P3], knots: &[f64]) -> usize {
    let ids: Vec<String> = points.iter().map(|p| format!("#{}", w.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2])))).collect();
    let (distinct, mults) = distinct_knots(knots);
    let list = |v: Vec<String>| v.join(",");
    w.add(format!(
        "B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.)",
        ids.join(","),
        list(mults.iter().map(|m| m.to_string()).collect()),
        list(distinct.iter().map(|k| format!("{k:?}")).collect())
    ))
}

/// The knots without repeats, and how often each came.
fn distinct_knots(knots: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let (mut distinct, mut mults): (Vec<f64>, Vec<usize>) = (Vec::new(), Vec::new());
    for &k in knots {
        if distinct.last() == Some(&k) {
            if let Some(m) = mults.last_mut() {
                *m += 1;
            }
        } else {
            distinct.push(k);
            mults.push(1);
        }
    }
    (distinct, mults)
}

/// The file of a piece of coil spring wire, as a cad system writes one (#20575): a tube of radius
/// 0.55 mm round two turns of a helix of radius 7.5 mm about the z axis, one closed cubic
/// B-spline surface of `spans` spans along it (fitted through points on a tube `scale` times the
/// wire's radius, so a little off its edges when `scale` is not 1), a flat cap square to the wire at
/// its start, and a flat end `z = const` that cuts the wire where its helix angle is `cut`. The
/// edges lie on the wire's exact tube: the seam, the cap's circle and the two pieces of the cut.
fn coil_wire_file(pitch: f64, spans: usize, scale: f64, cut: f64) -> String {
    use std::f64::consts::PI;
    const R: f64 = 7.5;
    const TUBE: f64 = 0.55;
    let c = pitch / (2.0 * PI);
    let l = R.det_hypot(c);
    let top = 4.0 * PI;
    // The tangent, the outward normal and the binormal of the helix at the angle `a`.
    let frame = |a: f64| -> (P3, P3, P3) {
        let t = [-R * a.det_sin() / l, R * a.det_cos() / l, c / l];
        let n = [a.det_cos(), a.det_sin(), 0.0];
        (t, n, cross3(t, n))
    };
    // The point at angle `phi` round the wire's centre line at the helix angle `a`, `rho` out.
    let tube = |a: f64, phi: f64, rho: f64| -> P3 {
        let (_, n, b) = frame(a);
        let h = [R * a.det_cos(), R * a.det_sin(), c * a];
        [0, 1, 2].map(|i| h[i] + (n[i] * phi.det_cos() + b[i] * phi.det_sin()) * rho)
    };
    // The cut: the plane through the wire's centre line at the helix angle `cut`, where the
    // wire's tube meets it at helix angle `angle_at(phi)`.
    let cut_z = c * cut;
    let angle_at = |phi: f64| (cut_z + TUBE * phi.det_sin() * R / l) / c;
    // Its pieces run the other way round the wire from `phi`: `t = -phi`.
    let cut_point = |t: f64| tube(angle_at(-t), -t, TUBE);
    let cut_slope = |t: f64| -> P3 {
        let phi = -t;
        let a = angle_at(phi);
        let (tangent, n, b) = frame(a);
        let da = TUBE * phi.det_cos() * R / (l * c);
        let hp = [-R * a.det_sin(), R * a.det_cos(), c];
        let np = [-a.det_sin(), a.det_cos(), 0.0];
        let tp = [-R * a.det_cos() / l, -R * a.det_sin() / l, 0.0];
        let (bc, bd) = (cross3(tp, n), cross3(tangent, np));
        let bp = [0, 1, 2].map(|i| bc[i] + bd[i]);
        [0, 1, 2].map(|i| {
            -(hp[i] * da + (n[i] * (-phi.det_sin()) + b[i] * phi.det_cos()) * TUBE + (np[i] * phi.det_cos() + bp[i] * phi.det_sin()) * (TUBE * da))
        })
    };
    // A piece of the cut over `t` in `[a, b]`: cubic pieces through its points and slopes.
    let hermite = |a: f64, b: f64, pieces: usize| -> (Vec<P3>, Vec<f64>) {
        let h = (b - a) / pieces as f64;
        let mut points = Vec::new();
        for k in 0..=pieces {
            let t = a + k as f64 * h;
            let (p, d) = (cut_point(t), cut_slope(t));
            let lo = [0, 1, 2].map(|i| p[i] - d[i] * h / 3.0);
            let hi = [0, 1, 2].map(|i| p[i] + d[i] * h / 3.0);
            if k == 0 {
                points.extend([p, hi]);
            } else if k == pieces {
                points.extend([lo, p]);
            } else {
                points.extend([lo, hi]);
            }
        }
        let mut knots = vec![a; 4];
        for k in 1..pieces {
            knots.extend([a + k as f64 * h; 2]);
        }
        knots.extend([b; 4]);
        (points, knots)
    };

    // The surface: fitted through its Greville points on the tube `scale` times the radius, closed
    // by making its last row its first.
    let (nu, nv) = (9, spans + 3);
    let (ku, kv) = (clamped_knots(nu, -PI, PI), clamped_knots(nv, 0.0, top));
    let greville = |k: &[f64], n: usize| -> Vec<f64> { (0..n).map(|i| (k[i + 1] + k[i + 2] + k[i + 3]) / 3.0).collect() };
    let (gu, gv) = (greville(&ku, nu), greville(&kv, nv));
    let collocation =
        |k: &[f64], n: usize, at: &[f64]| -> Vec<Vec<f64>> { at.iter().map(|&t| (0..n).map(|i| spline_basis(k, i, 3, t)).collect()).collect() };
    let (au, av) = (collocation(&ku, nu, &gu), collocation(&kv, nv, &gv));
    let mut net: Vec<Vec<P3>> = (0..nu).map(|i| (0..nv).map(|j| tube(gv[j], gu[i], TUBE * scale)).collect()).collect();
    for j in 0..nv {
        let column = solve_points(au.clone(), net.iter().map(|row| row[j]).collect());
        for (row, value) in net.iter_mut().zip(column) {
            row[j] = value;
        }
    }
    for row in net.iter_mut() {
        *row = solve_points(av.clone(), row.clone());
    }
    net[nu - 1] = net[0].clone();

    // The edges.
    let mut w = Entities::default();
    let seam_knots = clamped_knots(19, 0.0, cut);
    let seam_points = spline_through(&seam_knots, |t| tube(t, PI, TUBE));
    let (piece_a, piece_b) = (hermite(-PI, -0.5 * PI, 8), hermite(-0.5 * PI, PI, 24));
    let v_seam0 = w.vertex(tube(0.0, PI, TUBE));
    let v_ring = w.vertex(tube(0.0, 0.0, TUBE));
    let v_seam1 = w.vertex(tube(cut, PI, TUBE));
    let v_cut = w.vertex(cut_point(-0.5 * PI));
    let (tangent, _, _) = frame(0.0);
    let ring_axis = w.axis([R, 0.0, 0.0], tangent, [1.0, 0.0, 0.0]);
    let ring = w.add(format!("CIRCLE('',#{ring_axis},{TUBE:?})"));
    let edge = |w: &mut Entities, from: usize, to: usize, curve: usize| w.add(format!("EDGE_CURVE('',#{from},#{to},#{curve},.T.)"));
    let e_a = edge(&mut w, v_seam0, v_ring, ring);
    let e_b = edge(&mut w, v_ring, v_seam0, ring);
    let seam = spline_curve(&mut w, &seam_points, &seam_knots);
    let e_seam = edge(&mut w, v_seam0, v_seam1, seam);
    let curve_a = spline_curve(&mut w, &piece_a.0, &piece_a.1);
    let curve_b = spline_curve(&mut w, &piece_b.0, &piece_b.1);
    let e_c1 = edge(&mut w, v_seam1, v_cut, curve_a);
    let e_c2 = edge(&mut w, v_cut, v_seam1, curve_b);

    // The faces: the wire, the cap and the cut end.
    let rows: Vec<String> = net
        .iter()
        .map(|row| {
            let ids: Vec<String> =
                row.iter().map(|p| format!("#{}", w.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2])))).collect();
            format!("({})", ids.join(","))
        })
        .collect();
    let (u_knots, u_mults) = distinct_knots(&ku);
    let (v_knots, v_mults) = distinct_knots(&kv);
    let join = |v: Vec<String>| v.join(",");
    let surface = w.add(format!(
        "B_SPLINE_SURFACE_WITH_KNOTS('',3,3,({}),.UNSPECIFIED.,.T.,.F.,.F.,({}),({}),({}),({}),.UNSPECIFIED.)",
        rows.join(","),
        join(u_mults.iter().map(|m| m.to_string()).collect()),
        join(v_mults.iter().map(|m| m.to_string()).collect()),
        join(u_knots.iter().map(|k| format!("{k:?}")).collect()),
        join(v_knots.iter().map(|k| format!("{k:?}")).collect())
    ));
    let wire = w.face(&[(e_a, true), (e_b, true), (e_seam, true), (e_c1, true), (e_c2, true), (e_seam, false)], surface);
    let cap_axis = w.axis([R, 0.0, 0.0], [-tangent[0], -tangent[1], -tangent[2]], [1.0, 0.0, 0.0]);
    let cap_plane = w.add(format!("PLANE('',#{cap_axis})"));
    let cap = w.face(&[(e_b, false), (e_a, false)], cap_plane);
    let end_axis = w.axis([0.0, 0.0, cut_z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let end_plane = w.add(format!("PLANE('',#{end_axis})"));
    let end = w.face(&[(e_c2, false), (e_c1, false)], end_plane);
    // The file states a distance accuracy of 1e-5 mm, as cad systems do.
    w.solid(&[end, wire, cap]).replace("LENGTH_MEASURE(1.E-3)", "LENGTH_MEASURE(1.E-5)")
}

/// #20575: a wire of a coil spring whose B-spline surface lies a little off its edges (as a fitted
/// surface does) imports in bounded work. Its edges are dropped onto the surface by a walk that
/// halves a span until the drop is within the tolerance, and for some cuts of the wire a drop
/// never gets there: the import ran for twenty minutes without returning. Which cuts do is as
/// fine-grained as the last bits of the file's numbers, so this reads several; each returns, as
/// a body or as a refusal that says why, and the control (the surface on its edges) is closed and
/// measures the volume of the wire.
#[test]
fn a_coil_spring_wire_with_its_surface_a_little_off_its_edges_imports_in_bounded_work() {
    // The wire on its own surface is closed and measures about what a tube of its length does
    // (the fitted surface is a little smaller than the tube).
    let (pitch, cut) = (3.0_f64, 11.41677050908295_f64);
    let length = 7.5_f64.det_hypot(pitch / (2.0 * std::f64::consts::PI)) * cut;
    let control = step_import(&coil_wire_file(pitch, 16, 1.0, cut)).unwrap();
    assert_eq!(control.bodies.len(), 1, "{:?}", control.warnings);
    assert!(control.bodies[0].closed, "{:?}", control.warnings);
    let volume = measure(&control.bodies[0].body).unwrap().volume;
    assert!(rel(volume, std::f64::consts::PI * 0.55 * 0.55 * length) < 0.02, "{volume}");
    // Then the wire closely wound, its surface 0.2 % small, cut at several angles.
    for cut in [9.0233, 9.2425, 9.2973, 9.0096, 9.1, 9.15, 9.2, 9.25] {
        let text = coil_wire_file(1.125, 22, 0.998, cut);
        let imported = step_import(&text);
        // Returning is the test: a body, or an error that says why.
        if let Ok(imp) = imported {
            assert!(imp.bodies.len() <= 1, "{:?}", imp.warnings);
        }
    }
}

/// The volume of the closely wound coil wire of [`coil_wire_file`] (two turns of a tube of radius
/// 0.55 mm round a helix of radius 7.5 mm) below the plane `z = z_end`: the wire's tube integrated
/// over the helix angle, the radius and the angle round the wire, with the wire's own
/// `(R + s cos f) s` measure.
fn coil_wire_volume_below(pitch: f64, z_end: f64) -> f64 {
    use std::f64::consts::PI;
    let (radius, tube) = (7.5_f64, 0.55_f64);
    let c = pitch / (2.0 * PI);
    let (nt, ns, nf) = (800_usize, 16_usize, 48_usize);
    let mut sum = 0.0;
    for i in 0..nt {
        let z0 = c * (i as f64 + 0.5) / nt as f64 * 4.0 * PI;
        for j in 0..ns {
            let s = (j as f64 + 0.5) / ns as f64 * tube;
            for k in 0..nf {
                let f = (k as f64 + 0.5) / nf as f64 * 2.0 * PI;
                if z0 + s * f.det_sin() < z_end {
                    sum += (radius + s * f.det_cos()) * s;
                }
            }
        }
    }
    sum * (4.0 * PI / nt as f64) * (tube / ns as f64) * (2.0 * PI / nf as f64)
}

/// #20686: the closely wound wire whose surface lies 0.2 % outside its edges, cut by the flat end
/// at the bottom of its second turn, measures the volume of the wire below that plane, not more
/// and not less: about 67.7 mm³ (the control with another pitch and cut is a different wire, so
/// its 81 mm³ is not this one's).
#[test]
fn a_coil_spring_wire_with_a_surface_off_its_edges_measures_the_wire_below_its_end_plane() {
    let (pitch, z_end) = (1.125_f64, 1.7_f64);
    let c = pitch / (2.0 * std::f64::consts::PI);
    let expected = coil_wire_volume_below(pitch, z_end);
    let imported = step_import(&coil_wire_file(pitch, 22, 1.002, z_end / c)).unwrap();
    assert!(imported.bodies.len() <= 1, "{:?}", imported.warnings);
    if let Some(body) = imported.bodies.first() {
        // A body must be the right one (the surface's 0.2 % makes it 0.4 % larger); a refusal
        // that says why is the other answer.
        assert!(body.closed, "{:?}", imported.warnings);
        let volume = measure(&body.body).unwrap().volume;
        assert!(rel(volume, expected) < 0.01, "{volume} against {expected}");
    }
}

/// #20575 (`17-step-spring-wire-hang-b.step`): the closely wound wire cut where its flat end
/// stands all but tangent to the tube of the turn above (the end plane touches the tube at the
/// cut's last vertex) comes in as one closed body of the volume of the wire below that plane, about
/// 64 mm³ (the plane is at z = 1.61 mm), not as surfaces with the wire's wall left out for an edge
/// "4.78 mm off the face's surface". The kernel's drop of the cut's second piece onto the surface settled on another
/// part of the surface for stretches of the edge; the trim is followed along the surface instead.
/// The surface on the tube, 0.2 % inside it and 0.2 % outside it all read, their seams completed:
/// off the tube, the file's seam on the exact tube is projected a sliver across the surface's
/// boundary line, and the seam completion took it for a seam to put back; putting it back
/// projected the cut afresh onto the turn it almost touches and left the loop a period short, so
/// the body kept its imported trims with a warning that it had not been tidied.
#[test]
fn a_coil_spring_wire_cut_by_a_plane_tangent_to_its_tube_imports_closed() {
    let (pitch, cut) = (1.125_f64, 8.995_466_109_045_587_f64);
    let expected = coil_wire_volume_below(pitch, pitch / (2.0 * std::f64::consts::PI) * cut);
    for scale in [1.0, 0.998, 1.002] {
        let imported = step_import(&coil_wire_file(pitch, 22, scale, cut)).unwrap();
        assert_eq!(imported.bodies.len(), 1, "{scale}: {:?}", imported.warnings);
        let body = &imported.bodies[0];
        assert!(body.closed && body.refused.is_none(), "{scale}: {:?}", imported.warnings);
        assert!(!imported.warnings.iter().any(|w| w.contains("were not completed")), "{scale}: {:?}", imported.warnings);
        let volume = measure(&body.body).unwrap().volume;
        assert!(rel(volume, expected) < 0.01, "{scale}: {volume} against {expected}");
        assert_face_domains_hold_their_trims(&body.body);
    }
}

/// Every face's stored domain is around the control points of all its loops' pcurves (the
/// positive-weight hull holds the whole trim), as `Face::domain` says: seating a seam's trims on
/// the boundary lines must not leave a box taken before it.
fn assert_face_domains_hold_their_trims(body: &Body) {
    use solidcore_record::brep::{Curve2, Loop};

    for (fi, face) in body.record().faces.iter().enumerate() {
        for l in &face.loops {
            let Loop::Edges { edges } = l else { continue };
            for u in edges {
                let points: Vec<[f64; 2]> = match &*u.pcurve {
                    Curve2::Spline { points, .. } => points.clone(),
                    Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().map(|h| [h[0] / h[2], h[1] / h[2]]).collect(),
                };
                for p in points {
                    for (d, range) in face.domain.iter().enumerate() {
                        assert!(p[d] >= range[0] - 1e-9 && p[d] <= range[1] + 1e-9, "face {fi}, edge {}: {p:?} outside {:?}", u.edge, face.domain);
                    }
                }
            }
        }
    }
}

/// The knots of a uniform periodic cubic of `n` spans: from -3 to `n + 3`, one apart.
fn periodic_knots(n: usize) -> Vec<f64> {
    (0..n + 7).map(|i| i as f64 - 3.0).collect()
}

/// The `n + 3` control points (the last three the first three again) of the uniform periodic
/// cubic on [`periodic_knots`] that passes through `through(k)` at each whole parameter `k` of
/// `0..n`.
fn periodic_through(n: usize, through: impl Fn(usize) -> P3) -> Vec<P3> {
    let knots = periodic_knots(n);
    let mut basis = vec![vec![0.0; n]; n];
    for (k, row) in basis.iter_mut().enumerate() {
        for j in 0..n + 3 {
            row[j % n] += spline_basis(&knots, j, 3, k as f64);
        }
    }
    let mut points = solve_points(basis, (0..n).map(through).collect());
    points.extend_from_within(0..3);
    points
}

/// The file of a coil spring wire written as one face with two bounds and no seam (#20575, the
/// layout of the extra files there): a tube of radius 0.55 mm round two turns of a helix of radius
/// 7.5 mm about the z axis, one B-spline surface closed round the wire on uniform periodic knots
/// (6 spans round, `spans` along it, through points on a tube `scale` times the wire's radius), a
/// flat cap square to the wire at its start and a flat end at `z = z_cut`. The wire's face is
/// bounded by the cap's circle and the cut, each one closed edge round the wire on its exact tube,
/// and nothing joins the two.
fn two_bound_coil_wire_file(pitch: f64, spans: usize, scale: f64, z_cut: f64) -> String {
    use std::f64::consts::TAU;
    const R: f64 = 7.5;
    const TUBE: f64 = 0.55;
    const ROUND: usize = 6;
    const CUT_POINTS: usize = 96;
    let c = pitch / TAU;
    let l = R.det_hypot(c);
    // The tangent, the normal towards the axis and the binormal of the helix at the angle `a`.
    let frame = |a: f64| -> (P3, P3, P3) {
        let t = [-R * a.det_sin() / l, R * a.det_cos() / l, c / l];
        let n = [-a.det_cos(), -a.det_sin(), 0.0];
        (t, n, cross3(t, n))
    };
    let tube = |a: f64, phi: f64, rho: f64| -> P3 {
        let (_, n, b) = frame(a);
        let h = [R * a.det_cos(), R * a.det_sin(), c * a];
        [0, 1, 2].map(|i| h[i] + (n[i] * phi.det_cos() + b[i] * phi.det_sin()) * rho)
    };

    // The surface: round the wire through 6 points of each of its Greville rows along it, then
    // along it through those.
    let nv = spans + 3;
    let kv = clamped_knots(nv, 0.0, 2.0 * TAU);
    let gv: Vec<f64> = (0..nv).map(|i| (kv[i + 1] + kv[i + 2] + kv[i + 3]) / 3.0).collect();
    let av: Vec<Vec<f64>> = gv.iter().map(|&t| (0..nv).map(|i| spline_basis(&kv, i, 3, t)).collect()).collect();
    let rows: Vec<Vec<P3>> = gv.iter().map(|&a| periodic_through(ROUND, |k| tube(a, TAU * k as f64 / ROUND as f64, TUBE * scale))).collect();
    let net: Vec<Vec<P3>> = (0..ROUND + 3).map(|k| solve_points(av.clone(), rows.iter().map(|r| r[k]).collect())).collect();

    // The cut: where the tube meets the plane, round the wire, through as many points.
    let cut_at = |phi: f64| tube((z_cut - TUBE * phi.det_sin() * R / l) / c, phi, TUBE);
    let cut = periodic_through(CUT_POINTS, |k| cut_at(TAU * k as f64 / CUT_POINTS as f64));

    let mut w = Entities::default();
    let point = |w: &mut Entities, p: P3| format!("#{}", w.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2])));
    let list = |v: Vec<String>| v.join(",");
    let ones = |n: usize| list(vec!["1".to_string(); n]);
    let knots = |k: &[f64]| list(k.iter().map(|x| format!("{x:?}")).collect());
    let surface_rows: Vec<String> = net.iter().map(|row| format!("({})", list(row.iter().map(|p| point(&mut w, *p)).collect()))).collect();
    let (v_knots, v_mults) = distinct_knots(&kv);
    let surface = w.add(format!(
        "B_SPLINE_SURFACE_WITH_KNOTS('',3,3,({}),.UNSPECIFIED.,.T.,.F.,.F.,({}),({}),({}),({}),.UNSPECIFIED.)",
        list(surface_rows),
        ones(ROUND + 7),
        list(v_mults.iter().map(|m| m.to_string()).collect()),
        knots(&periodic_knots(ROUND)),
        knots(&v_knots)
    ));
    let (t0, n0, _) = frame(0.0);
    let v_ring = w.vertex(tube(0.0, 0.0, TUBE));
    let ring_axis = w.axis(tube(0.0, 0.0, 0.0), t0, n0);
    let ring = w.add(format!("CIRCLE('',#{ring_axis},{TUBE:?})"));
    let e_ring = w.add(format!("EDGE_CURVE('',#{v_ring},#{v_ring},#{ring},.T.)"));
    let cut_ids: Vec<String> = cut.iter().map(|p| point(&mut w, *p)).collect();
    let cut_curve = w.add(format!(
        "B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.T.,.F.,({}),({}),.UNSPECIFIED.)",
        list(cut_ids),
        ones(CUT_POINTS + 7),
        knots(&periodic_knots(CUT_POINTS))
    ));
    let v_cut = w.vertex(cut_at(0.0));
    let e_cut = w.add(format!("EDGE_CURVE('',#{v_cut},#{v_cut},#{cut_curve},.T.)"));
    let bound = |w: &mut Entities, e: usize, forward: bool| {
        let oe = w.add(format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if forward { "T" } else { "F" }));
        let l = w.add(format!("EDGE_LOOP('',(#{oe}))"));
        w.add(format!("FACE_BOUND('',#{l},.T.)"))
    };
    // The surface's normal points out of the wire: round it (u) then along it (v).
    let (start, end) = (bound(&mut w, e_ring, true), bound(&mut w, e_cut, false));
    let wire = w.add(format!("ADVANCED_FACE('',(#{start},#{end}),#{surface},.T.)"));
    let cap_axis = w.axis(tube(0.0, 0.0, 0.0), [-t0[0], -t0[1], -t0[2]], n0);
    let cap_plane = w.add(format!("PLANE('',#{cap_axis})"));
    let cap = w.face(&[(e_ring, false)], cap_plane);
    let end_axis = w.axis([0.0, 0.0, z_cut], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let end_plane = w.add(format!("PLANE('',#{end_axis})"));
    let end_face = w.face(&[(e_cut, true)], end_plane);
    w.solid(&[wire, cap, end_face]).replace("LENGTH_MEASURE(1.E-3)", "LENGTH_MEASURE(1.E-5)")
}

/// #20575 (the extra files there): a coil spring wire written as one face bounded by the cap's
/// circle and the cut, each a closed edge once round the wire, with no seam edge between them,
/// comes in as one closed body of the volume of the wire below its end plane, its surface on the
/// wire's tube or a little off it. Two loops that each go once round a closed surface bound a band
/// of it; the import joins them by a seam along the surface's own boundary line. It refused the
/// face ("a loop around a closed surface that never reaches the line its seam runs on") where the
/// surface lies off the loops' vertices by more than the tolerance, and with the surface on them
/// the face's trims were left crossing the surface's period.
#[test]
fn a_coil_spring_wire_bounded_by_two_closed_edges_and_no_seam_imports_closed() {
    let mut failed = Vec::new();
    for (pitch, spans, scale, z_cut) in
        [(3.0, 16, 1.0, 4.98), (3.0, 16, 0.998, 4.98), (3.0, 22, 0.998, 4.98), (1.125, 22, 0.996, 1.62), (1.125, 22, 1.002, 1.62)]
    {
        let expected = coil_wire_volume_below(pitch, z_cut) * scale * scale;
        let case = format!("pitch {pitch}, {spans} spans, scale {scale}");
        match step_import(&two_bound_coil_wire_file(pitch, spans, scale, z_cut)) {
            Err(e) => failed.push(format!("{case}: {e}")),
            Ok(imported) => {
                let body = imported.bodies.first();
                let closed = imported.bodies.len() == 1 && body.is_some_and(|b| b.closed && b.refused.is_none());
                let volume = body.and_then(|b| measure(&b.body).ok()).map(|m| m.volume);
                if !closed || !volume.is_some_and(|v| rel(v, expected) < 0.01) {
                    failed.push(format!("{case}: closed {closed}, volume {volume:?} against {expected}: {:?}", imported.warnings));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// #20534: a bore that touches a flat face along a line, so four faces meet there. The bore's
/// loop at the line is written either as one edge out and back (a slit) or as two coincident
/// edges, each shared with the floor on its side. Both pairings are the same closed solid; the
/// second was refused as a shell with contradictory edge orientations.
#[test]
fn a_bore_tangent_to_a_floor_imports_whichever_way_its_line_edges_are_paired() {
    let (zc, big, small) = (0.5_f64, 8.0_f64, 5.0_f64);
    let dy = |z: f64| (big * big - (z - zc) * (z - zc)).sqrt();
    let (top, bottom, mid) = (dy(6.0), dy(-6.0), dy(0.0));
    let expected = 30.0 * 30.0 * 12.0
        - std::f64::consts::PI * small * small * 30.0
        - 10.0 * {
            // The slot's cross-section inside the block, from its circle's area up to each cut.
            let seg = |t: f64| 0.5 * (t * (big * big - t * t).sqrt() + big * big * (t / big).det_asin());
            2.0 * (seg(6.0 - zc) - seg(-6.0 - zc))
        };
    for per_side in [true, false] {
        let mut w = Entities::default();
        let vertex = |w: &mut Entities, p: [f64; 3]| (p, w.vertex(p));
        let c = [
            vertex(&mut w, [-15.0, 0.0, -6.0]),
            vertex(&mut w, [-15.0, 0.0, 6.0]),
            vertex(&mut w, [-15.0, 30.0, -6.0]),
            vertex(&mut w, [-15.0, 30.0, 6.0]),
            vertex(&mut w, [15.0, 0.0, -6.0]),
            vertex(&mut w, [15.0, 0.0, 6.0]),
            vertex(&mut w, [15.0, 30.0, -6.0]),
            vertex(&mut w, [15.0, 30.0, 6.0]),
        ];
        let (p2, p4, p6, p8, p10, p12, p14, p16) = (c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]);
        let p18 = vertex(&mut w, [5.0, 15.0 - bottom, -6.0]);
        let p20 = vertex(&mut w, [5.0, 15.0 - top, 6.0]);
        let p22 = vertex(&mut w, [5.0, 15.0 + bottom, -6.0]);
        let p24 = vertex(&mut w, [5.0, 15.0 + top, 6.0]);
        let p26 = vertex(&mut w, [15.0, 15.0 - bottom, -6.0]);
        let p28 = vertex(&mut w, [15.0, 15.0 - top, 6.0]);
        let p30 = vertex(&mut w, [15.0, 15.0 + bottom, -6.0]);
        let p32 = vertex(&mut w, [15.0, 15.0 + top, 6.0]);
        let p34 = vertex(&mut w, [5.0, 15.0 - mid, 0.0]);
        let p36 = vertex(&mut w, [5.0, 15.0 + mid, 0.0]);
        let b0 = vertex(&mut w, [0.0, 0.0, -5.0]);
        let b30 = vertex(&mut w, [0.0, 30.0, -5.0]);
        let line = |w: &mut Entities, a: ([f64; 3], usize), b: ([f64; 3], usize)| {
            let d = [b.0[0] - a.0[0], b.0[1] - a.0[1], b.0[2] - a.0[2]];
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let p = w.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", a.0[0], a.0[1], a.0[2]));
            let dir = w.add(format!("DIRECTION('',({:?},{:?},{:?}))", d[0] / len, d[1] / len, d[2] / len));
            let vec = w.add(format!("VECTOR('',#{dir},{len:?})"));
            let curve = w.add(format!("LINE('',#{p},#{vec})"));
            w.add(format!("EDGE_CURVE('',#{},#{},#{curve},.T.)", a.1, b.1))
        };
        let arc_axis = |w: &mut Entities, x: f64| {
            let a = w.axis([x, 15.0, zc], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
            w.add(format!("CIRCLE('',#{a},{big:?})"))
        };
        let (arc5, arc15) = (arc_axis(&mut w, 5.0), arc_axis(&mut w, 15.0));
        let arc = |w: &mut Entities, a: usize, b: usize, circle: usize| w.add(format!("EDGE_CURVE('',#{a},#{b},#{circle},.T.)"));
        let bore_circle = |w: &mut Entities, y: f64| {
            let a = w.axis([0.0, y, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]);
            w.add(format!("CIRCLE('',#{a},{small:?})"))
        };
        let (bc0, bc30) = (bore_circle(&mut w, 0.0), bore_circle(&mut w, 30.0));
        let e65 = line(&mut w, p34, p36);
        let e70 = line(&mut w, p34, p36);
        let e75 = line(&mut w, p24, p20);
        let e81 = arc(&mut w, p36.1, p24.1, arc5);
        let e82 = arc(&mut w, p20.1, p34.1, arc5);
        let e94 = line(&mut w, p22, p18);
        let e100 = arc(&mut w, p34.1, p18.1, arc5);
        let e101 = arc(&mut w, p22.1, p36.1, arc5);
        let e113 = line(&mut w, p4, p12);
        let e118 = line(&mut w, p12, p28);
        let e123 = line(&mut w, p28, p20);
        let e128 = line(&mut w, p32, p24);
        let e133 = line(&mut w, p16, p32);
        let e138 = line(&mut w, p8, p16);
        let e143 = line(&mut w, p4, p8);
        let e164 = line(&mut w, p2, p10);
        let e169 = line(&mut w, p10, p26);
        let e174 = line(&mut w, p26, p18);
        let e179 = line(&mut w, p30, p22);
        let e184 = line(&mut w, p14, p30);
        let e189 = line(&mut w, p6, p14);
        let e194 = line(&mut w, p2, p6);
        let e215 = line(&mut w, p10, p12);
        let e221 = arc(&mut w, p28.1, p26.1, arc15);
        let e233 = line(&mut w, p14, p16);
        let e239 = arc(&mut w, p30.1, p32.1, arc15);
        let e251 = line(&mut w, p6, p8);
        let e256 = line(&mut w, p2, p4);
        let e280 = arc(&mut w, b0.1, b0.1, bc0);
        let e296 = arc(&mut w, b30.1, b30.1, bc30);
        let plane = |w: &mut Entities, o: [f64; 3], z: [f64; 3], x: [f64; 3]| {
            let a = w.axis(o, z, x);
            w.add(format!("PLANE('',#{a})"))
        };
        let face = |w: &mut Entities, bounds: &[&[(usize, bool)]], surface: usize, sense: bool| {
            let mut ids = Vec::new();
            for uses in bounds {
                let oes: Vec<String> =
                    uses.iter().map(|&(e, o)| format!("#{}", w.add(format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if o { "T" } else { "F" })))).collect();
                let l = w.add(format!("EDGE_LOOP('',({}))", oes.join(",")));
                ids.push(format!("#{}", w.add(format!("FACE_BOUND('',#{l},.T.)"))));
            }
            w.add(format!("ADVANCED_FACE('',({}),#{surface},.{}.)", ids.join(","), if sense { "T" } else { "F" }))
        };
        let floor = plane(&mut w, [5.0, 15.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        // The line at the tangent: per side, the upper floor and the bore above it share one edge
        // and the lower floor and the bore below the other; otherwise the floors share one and the
        // bore's loop runs out and back on the other.
        let (upper_edge, lower_edge, bore_loop): (usize, usize, [(usize, bool); 2]) =
            if per_side { (e65, e70, [(e65, false), (e70, true)]) } else { (e65, e65, [(e70, true), (e70, false)]) };
        let upper = face(&mut w, &[&[(upper_edge, true), (e81, true), (e75, true), (e82, true)]], floor, true);
        let lower = face(&mut w, &[&[(lower_edge, false), (e100, true), (e94, false), (e101, true)]], floor, true);
        let top_plane = plane(&mut w, [0.0, 0.0, 6.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let top_face = face(
            &mut w,
            &[&[(e113, true), (e118, true), (e123, true), (e75, false), (e128, false), (e133, false), (e138, false), (e143, false)]],
            top_plane,
            true,
        );
        let bottom_plane = plane(&mut w, [0.0, 0.0, -6.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        let bottom_face = face(
            &mut w,
            &[&[(e194, true), (e189, true), (e184, true), (e179, true), (e94, true), (e174, false), (e169, false), (e164, false)]],
            bottom_plane,
            true,
        );
        let right = plane(&mut w, [15.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let right_front = face(&mut w, &[&[(e169, true), (e221, false), (e118, false), (e215, false)]], right, true);
        let right_back_plane = plane(&mut w, [15.0, 30.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let right_back = face(&mut w, &[&[(e233, true), (e133, true), (e239, false), (e184, false)]], right_back_plane, true);
        let left_plane = plane(&mut w, [-15.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let left = face(&mut w, &[&[(e256, true), (e143, true), (e251, false), (e194, false)]], left_plane, true);
        let front_plane = plane(&mut w, [0.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
        let front = face(&mut w, &[&[(e164, true), (e215, true), (e113, false), (e256, false)], &[(e280, true)]], front_plane, true);
        let back_plane = plane(&mut w, [0.0, 30.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        let back = face(&mut w, &[&[(e251, true), (e138, true), (e233, false), (e189, false)], &[(e296, false)]], back_plane, true);
        let slot_axis = |w: &mut Entities| {
            let a = w.axis([5.0, 15.0, zc], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
            w.add(format!("CYLINDRICAL_SURFACE('',#{a},{big:?})"))
        };
        let slot_a = slot_axis(&mut w);
        let wall_a = face(&mut w, &[&[(e101, false), (e179, false), (e239, true), (e128, true), (e81, false)]], slot_a, false);
        let slot_b = slot_axis(&mut w);
        let wall_b = face(&mut w, &[&[(e82, false), (e123, false), (e221, true), (e174, true), (e100, false)]], slot_b, false);
        let bore_axis = w.axis([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]);
        let bore_surface = w.add(format!("CYLINDRICAL_SURFACE('',#{bore_axis},{small:?})"));
        let bore = face(&mut w, &[&[(e280, false)], &bore_loop, &[(e296, true)]], bore_surface, false);
        let text = w.solid(&[upper, lower, top_face, bottom_face, right_front, right_back, left, front, back, wall_a, wall_b, bore]);
        let imp = step_import(&text).unwrap();
        assert_eq!(imp.bodies.len(), 1, "per side {per_side}: {:?}", imp.warnings);
        let body = &imp.bodies[0];
        assert!(body.closed && body.refused.is_none(), "per side {per_side}: {:?} {:?}", body.refused, imp.warnings);
        let m = measure(&body.body).unwrap();
        assert!(rel(m.volume, expected) < 1e-4, "per side {per_side}: volume {} vs {expected}", m.volume);
    }
}

/// #20527: a collar of a cylinder (axis written pointing down, opposite its two boundary circles)
/// with three pockets cut into it, one across the seam. The order a file lists the cylinder
/// face's bounds in (the pockets before the circles, or after), and the order of the faces in the
/// shell, say nothing of the part: every order reads as the same closed solid. Read before the
/// fix, the pockets first left the cylinder face out (an edge "off the face's surface") or read
/// a closed solid of the wrong volume.
#[test]
fn a_pocketed_cylinder_imports_the_same_whatever_order_its_bounds_are_listed_in() {
    use std::f64::consts::PI;
    let (radius, floor, half) = (30.0_f64, 26.0_f64, 4.0_f64.to_radians());
    let (top, bottom, z_low, z_high) = (-3.0_f64, -12.0_f64, -15.0_f64, 0.0_f64);
    let build = |bound_order: &[usize], cylinder_first: bool| -> String {
        let mut e = Entities::default();
        let ring = |e: &mut Entities, z: f64, r: f64| {
            let a = e.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
            let c = e.add(format!("CIRCLE('',#{a},{r:?})"));
            let v = e.vertex([0.0, r, z]);
            e.add(format!("EDGE_CURVE('',#{v},#{v},#{c},.T.)"))
        };
        let bound = |e: &mut Entities, uses: &[(usize, bool)]| -> usize {
            let oes: Vec<String> =
                uses.iter().map(|&(x, o)| format!("#{}", e.add(format!("ORIENTED_EDGE('',*,*,#{x},.{}.)", if o { "T" } else { "F" })))).collect();
            let l = e.add(format!("EDGE_LOOP('',({}))", oes.join(",")));
            e.add(format!("FACE_BOUND('',#{l},.T.)"))
        };
        let face = |e: &mut Entities, bounds: &[usize], surface: usize| -> usize {
            let list: Vec<String> = bounds.iter().map(|b| format!("#{b}")).collect();
            e.add(format!("ADVANCED_FACE('',({}),#{surface},.T.)", list.join(",")))
        };
        let (c_low, c_high, c_rim) = (ring(&mut e, z_low, radius), ring(&mut e, z_high, radius), ring(&mut e, 4.0, 40.0));
        let mut faces = Vec::new();
        // The flat bottom and top, and the cone between the collar's top circle and the rim.
        let a = e.axis([0.0, 0.0, z_low], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        let plane = e.add(format!("PLANE('',#{a})"));
        let b = bound(&mut e, &[(c_low, false)]);
        let bottom_face = face(&mut e, &[b], plane);
        let a = e.axis([0.0, 0.0, 4.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let plane = e.add(format!("PLANE('',#{a})"));
        let b = bound(&mut e, &[(c_rim, true)]);
        let top_face = face(&mut e, &[b], plane);
        let a = e.axis([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
        let cone = e.add(format!("CONICAL_SURFACE('',#{a},{radius:?},{:?})", (10.0_f64 / 4.0).det_atan()));
        let (b0, b1) = (bound(&mut e, &[(c_high, true)]), bound(&mut e, &[(c_rim, false)]));
        let cone_face = face(&mut e, &[b0, b1], cone);
        // Each pocket: its four walls and floor, and its loop on the cylinder.
        let mut pocket_bounds = Vec::new();
        for centre in [90.0_f64, 210.0, 330.0] {
            let phi = centre.to_radians();
            let (ca, cb) = (phi - half, phi + half);
            let at = |r: f64, t: f64, z: f64| [r * t.det_cos(), r * t.det_sin(), z];
            let radial = [phi.det_cos(), phi.det_sin(), 0.0];
            // One vertex at each corner of the pocket, shared by the edges that meet there.
            let corner = |e: &mut Entities, r: f64, t: f64, z: f64| e.vertex(at(r, t, z));
            let mut vs = std::collections::HashMap::new();
            for (si, t) in [ca, cb].into_iter().enumerate() {
                for (ri, r) in [floor, radius].into_iter().enumerate() {
                    for (zi, z) in [bottom, top].into_iter().enumerate() {
                        vs.insert((si, ri, zi), corner(&mut e, r, t, z));
                    }
                }
            }
            let vx = |side: usize, outer: bool, high: bool| vs[&(side, usize::from(outer), usize::from(high))];
            let arc = |e: &mut Entities, outer: bool, high: bool| {
                let (r, z) = (if outer { radius } else { floor }, if high { top } else { bottom });
                let ax = e.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], radial);
                let c = e.add(format!("CIRCLE('',#{ax},{r:?})"));
                let (v0, v1) = (vx(0, outer, high), vx(1, outer, high));
                e.add(format!("EDGE_CURVE('',#{v0},#{v1},#{c},.T.)"))
            };
            let line = |e: &mut Entities, from: ([f64; 3], usize), to: ([f64; 3], usize)| {
                let d = [to.0[0] - from.0[0], to.0[1] - from.0[1], to.0[2] - from.0[2]];
                let n = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                let p = e.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", from.0[0], from.0[1], from.0[2]));
                let dir = e.add(format!("DIRECTION('',({:?},{:?},{:?}))", d[0] / n, d[1] / n, d[2] / n));
                let v = e.add(format!("VECTOR('',#{dir},1.)"));
                let l = e.add(format!("LINE('',#{p},#{v})"));
                e.add(format!("EDGE_CURVE('',#{},#{},#{l},.T.)", from.1, to.1))
            };
            let (arc_top, arc_bottom) = (arc(&mut e, true, true), arc(&mut e, true, false));
            let (floor_top, floor_bottom) = (arc(&mut e, false, true), arc(&mut e, false, false));
            let p = |side: usize, outer: bool, high: bool| {
                let t = if side == 0 { ca } else { cb };
                (at(if outer { radius } else { floor }, t, if high { top } else { bottom }), vx(side, outer, high))
            };
            let rise_a = line(&mut e, p(0, true, false), p(0, true, true));
            let rise_b = line(&mut e, p(1, true, false), p(1, true, true));
            let floor_rise_a = line(&mut e, p(0, false, false), p(0, false, true));
            let floor_rise_b = line(&mut e, p(1, false, false), p(1, false, true));
            let out_bottom_a = line(&mut e, p(0, false, false), p(0, true, false));
            let out_bottom_b = line(&mut e, p(1, false, false), p(1, true, false));
            let out_top_a = line(&mut e, p(0, false, true), p(0, true, true));
            let out_top_b = line(&mut e, p(1, false, true), p(1, true, true));
            pocket_bounds.push(bound(&mut e, &[(arc_top, true), (rise_b, false), (arc_bottom, false), (rise_a, true)]));
            let ax = e.axis([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], radial);
            let s = e.add(format!("CYLINDRICAL_SURFACE('',#{ax},{floor:?})"));
            let b = bound(&mut e, &[(floor_rise_a, false), (floor_bottom, true), (floor_rise_b, true), (floor_top, false)]);
            faces.push(face(&mut e, &[b], s));
            let ax = e.axis(at(radius, phi, bottom), [0.0, 0.0, 1.0], radial);
            let s = e.add(format!("PLANE('',#{ax})"));
            let b = bound(&mut e, &[(arc_bottom, true), (out_bottom_b, false), (floor_bottom, false), (out_bottom_a, true)]);
            faces.push(face(&mut e, &[b], s));
            let ax = e.axis(at(radius, phi, top), [0.0, 0.0, -1.0], radial);
            let s = e.add(format!("PLANE('',#{ax})"));
            let b = bound(&mut e, &[(out_top_a, false), (floor_top, true), (out_top_b, true), (arc_top, false)]);
            faces.push(face(&mut e, &[b], s));
            let ax = e.axis(at(radius, ca, bottom), [-ca.det_sin(), ca.det_cos(), 0.0], [ca.det_cos(), ca.det_sin(), 0.0]);
            let s = e.add(format!("PLANE('',#{ax})"));
            let b = bound(&mut e, &[(out_bottom_a, false), (floor_rise_a, true), (out_top_a, true), (rise_a, false)]);
            faces.push(face(&mut e, &[b], s));
            let ax = e.axis(at(radius, cb, bottom), [cb.det_sin(), -cb.det_cos(), 0.0], [cb.det_cos(), cb.det_sin(), 0.0]);
            let s = e.add(format!("PLANE('',#{ax})"));
            let b = bound(&mut e, &[(rise_b, true), (out_top_b, false), (floor_rise_b, false), (out_bottom_b, true)]);
            faces.push(face(&mut e, &[b], s));
        }
        // The collar's cylinder, its axis opposite its circles', bounded by the pockets and the
        // two circles, listed in `bound_order` (0-2 the pockets, 3 and 4 the circles).
        let (b_low, b_high) = (bound(&mut e, &[(c_low, true)]), bound(&mut e, &[(c_high, false)]));
        let all = [pocket_bounds[0], pocket_bounds[1], pocket_bounds[2], b_low, b_high];
        let listed: Vec<usize> = bound_order.iter().map(|&i| all[i]).collect();
        let ax = e.axis([0.0, 0.0, -7.5], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]);
        let s = e.add(format!("CYLINDRICAL_SURFACE('',#{ax},{radius:?})"));
        let collar = face(&mut e, &listed, s);
        let mut shell = vec![cone_face, bottom_face, top_face];
        shell.extend(&faces);
        if cylinder_first {
            shell.insert(0, collar);
        } else {
            shell.insert(1, collar);
        }
        e.solid(&shell)
    };
    // The cylinder pi r^2 h and the cone's frustum, less three pockets of
    // (angle / 2) (R^2 - r^2) (depth).
    let want = PI * radius * radius * 15.0 + PI * 4.0 / 3.0 * (radius * radius + radius * 40.0 + 40.0 * 40.0)
        - 3.0 * half * (radius * radius - floor * floor) * (top - bottom);
    for (order, cylinder_first) in
        [([0, 1, 2, 3, 4], false), ([3, 4, 0, 1, 2], false), ([0, 1, 2, 3, 4], true), ([0, 1, 2, 4, 3], false), ([1, 3, 0, 4, 2], true)]
    {
        assert_closed_solid(&build(&order, cylinder_first), 19, want);
    }
}

/// #20514: a thin tube (rings 0.1 mm wide) whose circles are each one closed edge, the inner top
/// circle's vertex on the far side. The two circles of a ring are told apart by size, and a
/// coarse polygon of the outer one came out smaller than one of the inner, so a ring was read as
/// its own hole and its face turned over: the volume was right and the area short by both rings.
#[test]
fn a_thin_ring_with_a_far_side_vertex_keeps_both_rings_in_its_area() {
    thin_ring(15.5, 15.4, false);
}

/// The same tube 3.1 m across with rings 0.05 mm wide, its inner circles written as two arcs
/// each: a polygon of a fixed number of chords per edge misses a one-edge circle by four times
/// what it misses a two-arc circle by, more than the ring's whole area here, so loops must be
/// compared on areas with the sampling error taken out, not on finer polygons.
#[test]
fn a_wide_thin_ring_whose_inner_circles_are_two_arcs_keeps_both_rings_in_its_area() {
    thin_ring(1550.0, 1549.95, true);
}

/// A thin tube of height 10 between radii `ro` and `ri`, imported and measured whole. Each outer
/// circle is one closed edge; each inner circle is one closed edge (the top one's vertex on the far
/// side), or two arcs when `split_inner`.
fn thin_ring(ro: f64, ri: f64, split_inner: bool) {
    let h = 10.0_f64;
    let mut w = Entities::default();
    // A circle at height `z` of radius `r` as its edges in order: one closed edge with its vertex at
    // `x` on the x axis, or two arcs from `x` to `-x` and back.
    let circle = |w: &mut Entities, z: f64, r: f64, x: f64, split: bool| -> Vec<usize> {
        let a = w.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let c = w.add(format!("CIRCLE('',#{a},{r:?})"));
        let v = w.vertex([x, 0.0, z]);
        if split {
            let u = w.vertex([-x, 0.0, z]);
            vec![w.add(format!("EDGE_CURVE('',#{v},#{u},#{c},.T.)")), w.add(format!("EDGE_CURVE('',#{u},#{v},#{c},.T.)"))]
        } else {
            vec![w.add(format!("EDGE_CURVE('',#{v},#{v},#{c},.T.)"))]
        }
    };
    let bottom_outer = circle(&mut w, 0.0, ro, ro, false);
    let top_outer = circle(&mut w, h, ro, ro, false);
    let bottom_inner = circle(&mut w, 0.0, ri, ri, split_inner);
    let top_inner = circle(&mut w, h, ri, -ri, split_inner);
    // A face of several bounds: `(edges in order, orientation, outer)`; a bound used against its
    // edges' direction runs them backwards.
    let face = |w: &mut Entities, bounds: &[(&Vec<usize>, bool, bool)], surface: usize, same_sense: bool| {
        let mut ids = Vec::new();
        for &(edges, o, outer) in bounds {
            let ordered: Vec<usize> = if o { edges.clone() } else { edges.iter().rev().copied().collect() };
            let oes: Vec<String> =
                ordered.iter().map(|e| format!("#{}", w.add(format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if o { "T" } else { "F" })))).collect();
            let l = w.add(format!("EDGE_LOOP('',({}))", oes.join(",")));
            let kind = if outer { "FACE_OUTER_BOUND" } else { "FACE_BOUND" };
            ids.push(format!("#{}", w.add(format!("{kind}('',#{l},.T.)"))));
        }
        w.add(format!("ADVANCED_FACE('',({}),#{surface},.{}.)", ids.join(","), if same_sense { "T" } else { "F" }))
    };
    let plane_top = {
        let a = w.axis([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        w.add(format!("PLANE('',#{a})"))
    };
    let plane_bottom = {
        let a = w.axis([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        w.add(format!("PLANE('',#{a})"))
    };
    let cyl_outer = {
        let a = w.axis([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        w.add(format!("CYLINDRICAL_SURFACE('',#{a},{ro:?})"))
    };
    let cyl_inner = {
        let a = w.axis([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        w.add(format!("CYLINDRICAL_SURFACE('',#{a},{ri:?})"))
    };
    let top = face(&mut w, &[(&top_outer, true, true), (&top_inner, false, false)], plane_top, true);
    let bottom = face(&mut w, &[(&bottom_outer, false, true), (&bottom_inner, true, false)], plane_bottom, false);
    let outside = face(&mut w, &[(&bottom_outer, true, false), (&top_outer, false, false)], cyl_outer, true);
    let inside = face(&mut w, &[(&bottom_inner, false, false), (&top_inner, true, false)], cyl_inner, false);
    let text = w.solid(&[top, bottom, outside, inside]);
    let pi = std::f64::consts::PI;
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed && imp.bodies[0].refused.is_none(), "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("turned over")), "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, pi * (ro * ro - ri * ri) * h) < 1e-4, "volume {}", m.volume);
    // The two walls, and a ring at each end.
    let area = 2.0 * pi * (ro + ri) * h + 2.0 * pi * (ro * ro - ri * ri);
    assert!(rel(m.area, area) < 1e-4, "area {} vs {area}", m.area);
}

fn mapped_cube_row(extra: &str) -> String {
    // A unit cube in its own representation (#60), placed at x = 0, 30 and 60 by three mapped
    // items of the part's representation (#70); #5033 repeats the placement at x = 30.
    let mut mapped = String::new();
    for (i, x) in [0, 30, 60, 30].iter().enumerate() {
        let b = 5000 + i * 10;
        mapped += &format!("#{}=CARTESIAN_POINT('',({x}.,0.,0.));\n#{}=AXIS2_PLACEMENT_3D('',#{},$,$);\n", b, b + 1, b);
        mapped += &format!("#{}=REPRESENTATION_MAP(#4000,#60);\n#{}=MAPPED_ITEM('',#{},#{});\n", b + 2, b + 3, b + 2, b + 1);
    }
    format!(
        "{HEAD}{}#4001=CARTESIAN_POINT('',(0.,0.,0.));\n#4000=AXIS2_PLACEMENT_3D('',#4001,$,$);\n#60=SHAPE_REPRESENTATION('cube',(#101,#4000),$);\n{mapped}#70=SHAPE_REPRESENTATION('row',(#5003,#5013,#5023,#5033,#4000),$);\n#80=PRODUCT_CONTEXT('',#81,'mechanical');\n#81=APPLICATION_CONTEXT('x');\n#82=PRODUCT_DEFINITION_CONTEXT('part definition',#81,'design');\n#83=PRODUCT('row','row','',(#80));\n#84=PRODUCT_DEFINITION_FORMATION('','',#83);\n#85=PRODUCT_DEFINITION('design','',#84,#82);\n#86=PRODUCT_DEFINITION_SHAPE('','',#85);\n#87=SHAPE_DEFINITION_REPRESENTATION(#86,#70);\n{extra}{TAIL}",
        cube_entities()
    )
}

#[test]
fn one_solid_mapped_several_times_in_a_part_comes_in_at_each_placement() {
    let text = mapped_cube_row("");
    let imp = step_import(&text).unwrap();
    let mut xs: Vec<f64> = imp.bodies.iter().map(|b| measure(&b.body).unwrap().bbox.min.x).collect();
    xs.sort_by(f64::total_cmp);
    assert_eq!(xs.len(), 3, "{xs:?} {:?}", imp.warnings);
    for (x, want) in xs.iter().zip([0.0, 30.0, 60.0]) {
        assert!((x - want).abs() < 1e-6, "{xs:?}");
    }
}

/// #2340: some writers leave a CARTESIAN_TRANSFORMATION_OPERATOR_3D's description out. A mapped
/// item placed by an operator comes in at the operator's origin, whichever way it is written
/// (the cube at x = 60, the one placement the row does not repeat).
#[test]
fn a_mapped_item_placed_by_an_operator_without_its_description_comes_in() {
    for op in ["('','',$,$,#5020,1.,$)", "('',$,$,#5020,1.,$)", "('','',#5090,$,#5020,1.,$)", "('',#5090,$,#5020,1.,$)"] {
        let text = mapped_cube_row("#5090=DIRECTION('',(1.,0.,0.));\n")
            .replace("#5021=AXIS2_PLACEMENT_3D('',#5020,$,$)", &format!("#5021=CARTESIAN_TRANSFORMATION_OPERATOR_3D{op}"));
        let imp = step_import(&text).unwrap();
        let mut xs: Vec<f64> = imp.bodies.iter().map(|b| measure(&b.body).unwrap().bbox.min.x).collect();
        xs.sort_by(f64::total_cmp);
        assert_eq!(xs.len(), 3, "{op}: {xs:?} {:?}", imp.warnings);
        for (x, want) in xs.iter().zip([0.0, 30.0, 60.0]) {
            assert!((x - want).abs() < 1e-6, "{op}: {xs:?}");
        }
    }
}

/// An operator that leaves `axis2` out takes +Y for it, made orthogonal to `axis3` and `axis1`
/// (ISO 10303-42 `second_proj_axis`), not `axis3` x `axis1`: `axis1` = -X, `axis3` = +Z keeps
/// +Y (a mirror), so the cube at x = 60 spans x 59..60 and y 0..1, as `axis1` = +Y with
/// `axis2` = -X (a quarter turn about Z) places it. `axis1` = +Y with no `axis2` leaves nothing of
/// +Y, where the standard derives no Y: it stays `axis3` x `axis1`, the same quarter turn.
#[test]
fn a_mapped_item_placed_by_an_operator_without_axis2_takes_the_standard_y() {
    let axes = "#5091=DIRECTION('',(0.,1.,0.));\n#5092=DIRECTION('',(0.,0.,1.));\n#5093=DIRECTION('',(-1.,0.,0.));\n";
    let ops =
        ["('','',#5093,$,#5020,1.,#5092)", "('',#5093,$,#5020,1.,#5092)", "('','',#5091,#5093,#5020,1.,#5092)", "('','',#5091,$,#5020,1.,#5092)"];
    for op in ops {
        let text =
            mapped_cube_row(axes).replace("#5021=AXIS2_PLACEMENT_3D('',#5020,$,$)", &format!("#5021=CARTESIAN_TRANSFORMATION_OPERATOR_3D{op}"));
        let imp = step_import(&text).unwrap();
        let mut boxes: Vec<_> = imp.bodies.iter().map(|b| measure(&b.body).unwrap().bbox).collect();
        boxes.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
        assert_eq!(boxes.len(), 3, "{op}: {boxes:?} {:?}", imp.warnings);
        let placed = &boxes[2];
        assert!((placed.min.x - 59.0).abs() < 1e-6 && (placed.max.x - 60.0).abs() < 1e-6, "{op}: {placed:?}");
        assert!(placed.min.y.abs() < 1e-6 && (placed.max.y - 1.0).abs() < 1e-6, "{op}: {placed:?}");
    }
}

/// ISO 10303-42 derives an operator's axes orthonormal (`base_axis`): `axis1` and `axis2` given
/// off the right angle place the item on `axis3`, `axis1` made orthogonal to it and their cross
/// product, never sheared. Here they derive the global axes, so the cube at x = 60 is not turned,
/// and a non-uniform operator scales it along those axes (2 x 3 x 4).
#[test]
fn a_mapped_item_placed_by_an_operator_with_skew_axes_is_placed_on_their_orthonormal_frame() {
    let axes = "#5091=DIRECTION('',(1.,0.,1.));\n#5092=DIRECTION('',(1.,1.,0.));\n#5093=DIRECTION('',(0.,0.,1.));\n";
    for (op, size) in
        [("_3D('','',#5091,#5092,#5020,1.,#5093)", [1.0, 1.0, 1.0]), ("_3D_NON_UNIFORM('','',#5091,#5092,#5020,2.,#5093,3.,4.)", [2.0, 3.0, 4.0])]
    {
        let text = mapped_cube_row(axes).replace("#5021=AXIS2_PLACEMENT_3D('',#5020,$,$)", &format!("#5021=CARTESIAN_TRANSFORMATION_OPERATOR{op}"));
        let imp = step_import(&text).unwrap();
        let mut boxes: Vec<_> = imp.bodies.iter().map(|b| measure(&b.body).unwrap().bbox).collect();
        boxes.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
        assert_eq!(boxes.len(), 3, "{op}: {boxes:?} {:?}", imp.warnings);
        let placed = &boxes[2];
        assert!(placed.min.dist(Vec3::new(60.0, 0.0, 0.0)) < 1e-6, "{op}: {placed:?}");
        assert!(placed.max.dist(Vec3::new(60.0 + size[0], size[1], size[2])) < 1e-6, "{op}: {placed:?}");
    }
}

// A second product owns the mapped shape. It is the source of the copies in "row".
const MAPPED_CUBE_PRODUCT: &str = "\
#91=PRODUCT('cube','cube','',(#80));\n\
#92=PRODUCT_DEFINITION_FORMATION('','',#91);\n\
#93=PRODUCT_DEFINITION('design','',#92,#82);\n\
#94=PRODUCT_DEFINITION_SHAPE('','',#93);\n\
#95=SHAPE_DEFINITION_REPRESENTATION(#94,#60);\n";

#[test]
fn mapped_template_product_adds_no_standalone_cube() {
    let text = mapped_cube_row(MAPPED_CUBE_PRODUCT);
    let imp = step_import(&text).unwrap();
    let mut xs: Vec<f64> = imp.bodies.iter().map(|b| measure(&b.body).unwrap().bbox.min.x).collect();
    xs.sort_by(f64::total_cmp);
    assert_eq!(xs.len(), 3, "{xs:?} {:?}", imp.warnings);
    for (x, want) in xs.iter().zip([0.0, 30.0, 60.0]) {
        assert!((x - want).abs() < 1e-6, "{xs:?}");
    }
    assert_eq!(imp.tree.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["row"]);
}

#[test]
fn repeated_mapped_placements_count_toward_the_discovery_limit() {
    let text = mapped_cube_row(MAPPED_CUBE_PRODUCT);
    let ex = Arc::new(p21::parse(&text).unwrap());
    let mut reader = Reader::new(ex, 1);
    reader.index();
    // The row lists five items, then visits the two items of the cube four times.
    // The four visits cost four more. The repeated placement still needs work.
    let mut work = MAX_CLOSURE_WORK - 16;
    assert!(reader.mapped_shapes(std::iter::once(70), &mut work).is_none());
}

#[test]
fn roots_follow_nested_mappings_and_linked_representations() {
    // "row" places a module three times. The module's linked shape places the cube.
    let extra = format!(
        "{MAPPED_CUBE_PRODUCT}\
         #51=PRODUCT('module','module','',(#80));\n\
         #52=PRODUCT_DEFINITION_FORMATION('','',#51);\n\
         #53=PRODUCT_DEFINITION('design','',#52,#82);\n\
         #54=PRODUCT_DEFINITION_SHAPE('','',#53);\n\
         #55=SHAPE_REPRESENTATION('module shape',(#5103),$);\n\
         #56=SHAPE_REPRESENTATION('module',(#4000),$);\n\
         #57=SHAPE_REPRESENTATION_RELATIONSHIP('','',#56,#55);\n\
         #58=SHAPE_DEFINITION_REPRESENTATION(#54,#56);\n\
         #5102=REPRESENTATION_MAP(#5001,#60);\n\
         #5103=MAPPED_ITEM('',#5102,#5001);\n"
    );
    let text = mapped_cube_row(&extra).replace("REPRESENTATION_MAP(#4000,#60)", "REPRESENTATION_MAP(#4000,#55)");
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 3, "{:?}", imp.warnings);
    assert_eq!(imp.tree.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["row"]);
}

fn nested_scaled_cube(mapped_items: &str) -> String {
    let row = mapped_cube_row(MAPPED_CUBE_PRODUCT)
        .replace("REPRESENTATION_MAP(#4000,#60)", "REPRESENTATION_MAP(#4000,#55)")
        .replace("#5003,#5013,#5023,#5033,#4000", mapped_items)
        .replace(
            "#5001=AXIS2_PLACEMENT_3D('',#5000,$,$)",
            "#5001=CARTESIAN_TRANSFORMATION_OPERATOR_3D_NON_UNIFORM('','',$,$,#4001,1.E160,$,1.E-80,1.E-80)",
        )
        .replace(
            "#5011=AXIS2_PLACEMENT_3D('',#5010,$,$)",
            "#5011=CARTESIAN_TRANSFORMATION_OPERATOR_3D_NON_UNIFORM('','',$,$,#4001,1.E-160,$,1.E80,1.E80)",
        );
    let nested = "\
        #55=SHAPE_REPRESENTATION('module',(#5103),$);\n\
        #5102=REPRESENTATION_MAP(#4000,#60);\n\
        #5103=MAPPED_ITEM('',#5102,#5001);\n";
    row.replace(TAIL, &format!("{nested}{TAIL}"))
}

#[test]
fn a_later_placement_can_reach_the_cube_when_the_first_overflows() {
    // The first outer scale and the nested scale multiply to a non-finite X scale.
    // The second outer scale is the inverse of the nested one and leaves a unit cube.
    let imp = step_import(&nested_scaled_cube("#5003,#5013")).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert_eq!(imp.bodies[0].path, ["row"]);
    assert!((measure(&imp.bodies[0].body).unwrap().volume - 1.0).abs() < 1e-6);
    assert!(imp.warnings.iter().any(|w| w.contains("mapped item #5103")));
}

#[test]
fn a_product_with_an_unmapped_shape_stays_in_the_import() {
    let extra = format!(
        "{MAPPED_CUBE_PRODUCT}#102=MANIFOLD_SOLID_BREP('Spare',#100);\n\
         #62=SHAPE_REPRESENTATION('spare',(#102),$);\n\
         #96=SHAPE_DEFINITION_REPRESENTATION(#94,#62);\n"
    );
    let imp = step_import(&mapped_cube_row(&extra)).unwrap();
    assert_eq!(imp.bodies.len(), 5, "{:?}", imp.warnings);
    assert!(imp.bodies.iter().any(|b| b.name == "Spare" && b.path == ["cube"]));
}

#[test]
fn failed_mappings_keep_the_source_product() {
    let missing = mapped_cube_row(MAPPED_CUBE_PRODUCT).replace("REPRESENTATION_MAP(#4000,#60)", "REPRESENTATION_MAP(#99999,#60)");
    for text in [missing, nested_scaled_cube("#5003")] {
        let imp = step_import(&text).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        assert_eq!(imp.bodies[0].path, ["cube"]);
        assert!(imp.warnings.iter().any(|w| w.contains("mapped item")));
    }
}

/// A cylinder (radius 2, height 3) whose top is one circle starting at angle 0 and whose bottom is
/// four quarter arcs starting `shift` radians on from it, as a file written to its own rounding
/// has them. The side face winds round its axis, so a seam is added between the two start vertices.
fn cylinder_with_bottom_vertices_shifted(shift: f64) -> String {
    let (r, h) = (2.0_f64, 3.0_f64);
    let f = |x: f64| format!("{x:.17E}");
    let mut t = String::from(HEAD);
    t += "#10=CARTESIAN_POINT('',(0.,0.,0.));\n#11=CARTESIAN_POINT('',(0.,0.,3.));\n#12=DIRECTION('',(0.,0.,1.));\n#13=DIRECTION('',(1.,0.,0.));\n";
    t += "#14=AXIS2_PLACEMENT_3D('',#10,#12,#13);\n#15=AXIS2_PLACEMENT_3D('',#11,#12,#13);\n";
    t += &format!("#16=CYLINDRICAL_SURFACE('',#14,{});\n#17=PLANE('',#14);\n#18=PLANE('',#15);\n", f(r));
    // The top's one vertex, then the bottom's four.
    t += &format!("#20=CARTESIAN_POINT('',({},0.,{}));\n#21=VERTEX_POINT('',#20);\n", f(r), f(h));
    t += &format!("#22=CIRCLE('',#15,{});\n#23=EDGE_CURVE('',#21,#21,#22,.T.);\n", f(r));
    for k in 0..4 {
        let a = shift + f64::from(k) * std::f64::consts::FRAC_PI_2;
        t += &format!(
            "#{}=CARTESIAN_POINT('',({},{},0.));\n#{}=VERTEX_POINT('',#{});\n",
            30 + k,
            f(r * a.det_cos()),
            f(r * a.det_sin()),
            40 + k,
            30 + k
        );
        t += &format!("#{}=CIRCLE('',#14,{});\n#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n", 50 + k, f(r), 60 + k, 40 + k, 40 + (k + 1) % 4, 50 + k);
    }
    let bottom = |sense: &str| (0..4).map(|k| format!("#{}=ORIENTED_EDGE('',*,*,#{},{});\n", 70 + k, 60 + k, sense)).collect::<String>();
    t += "#80=ORIENTED_EDGE('',*,*,#23,.F.);\n#81=EDGE_LOOP('',(#80));\n#82=FACE_OUTER_BOUND('',#81,.T.);\n";
    t += &bottom(".T.");
    t += "#83=EDGE_LOOP('',(#70,#71,#72,#73));\n#84=FACE_BOUND('',#83,.T.);\n#85=ADVANCED_FACE('',(#82,#84),#16,.T.);\n";
    t += "#86=ORIENTED_EDGE('',*,*,#23,.T.);\n#87=EDGE_LOOP('',(#86));\n#88=FACE_OUTER_BOUND('',#87,.T.);\n#89=ADVANCED_FACE('',(#88),#18,.T.);\n";
    t += "#90=ORIENTED_EDGE('',*,*,#63,.F.);\n#91=ORIENTED_EDGE('',*,*,#62,.F.);\n#92=ORIENTED_EDGE('',*,*,#61,.F.);\n#93=ORIENTED_EDGE('',*,*,#60,.F.);\n";
    t += "#94=EDGE_LOOP('',(#90,#91,#92,#93));\n#95=FACE_OUTER_BOUND('',#94,.T.);\n#96=ADVANCED_FACE('',(#95),#17,.F.);\n";
    t += "#97=CLOSED_SHELL('',(#85,#89,#96));\n#98=MANIFOLD_SOLID_BREP('Cyl',#97);\n#99=SHAPE_REPRESENTATION('',(#98),#100);\n";
    t += &context(100, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    t
}

/// A cylinder whose bottom circle's start vertices sit 7e-8 mm round the axis from the top
/// circle's: the seam between them is the ruling through the top's vertex, and the bottom's
/// vertex is put on it. Run between the two points, the seam slanted across the surface's seam by
/// that hair, and SMLib's check failed the solid ("Face Near missing Seam"), so every boolean on
/// it was refused (a salad fork from a public corpus did this).
#[test]
fn a_cylinder_whose_circles_start_a_hair_apart_gets_a_seam_that_passes_the_check() {
    for shift in [0.0, 3.5e-8] {
        let imp = step_import(&cylinder_with_bottom_vertices_shifted(shift)).unwrap();
        assert_eq!(imp.bodies.len(), 1, "shift {shift}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "shift {shift}");
        assert!(!imp.warnings.iter().any(|w| w.contains("needs repair")), "shift {shift}: {:?}", imp.warnings);
        let body = &imp.bodies[0].body;
        assert_eq!(crate::validation::failing_check(body).unwrap(), crate::validation::Checked::Passed, "shift {shift}");
        let m = measure(body).unwrap();
        assert!(rel(m.volume, 12.0 * std::f64::consts::PI) < 1e-6, "shift {shift}: volume {}", m.volume);
    }
}

#[test]
fn a_failed_step_import_names_each_rejected_solid_despite_a_property_warning() {
    let text = format!(
        "{HEAD}#1=MANIFOLD_SOLID_BREP('First',#2);\n\
         #2=CLOSED_SHELL('',());\n\
         #3=PROPERTY_DEFINITION('finish','',#1);\n\
         #4=PROPERTY_DEFINITION_REPRESENTATION(#3,#5);\n\
         #5=REPRESENTATION('',(),$);\n\
         #6=MANIFOLD_SOLID_BREP('Second',#7);\n\
         #7=CLOSED_SHELL('',());\n\
         #8=SHAPE_REPRESENTATION('',(#1,#6),$);\n{TAIL}"
    );
    let error = step_import_shared(&text).expect_err("both shells are empty").to_string();
    assert!(error.contains("STEP import: no bodies"), "{error}");
    assert!(error.contains("solid 'First': not imported: shell #2 has no faces"), "{error}");
    assert!(error.contains("solid 'Second': not imported: shell #7 has no faces"), "{error}");

    let selected = step_import_selection_shared(&text, Some(1)).expect_err("the second shell is empty").to_string();
    assert!(selected.contains("body_index 1"), "{selected}");
    assert!(selected.contains("solid 'Second': not imported: shell #7 has no faces"), "{selected}");
    assert!(!selected.contains("solid 'First'"), "{selected}");
}

/// `body_index` selects one body occurrence: an index past the last is refused, a selection is
/// cached apart from the whole read, and the selected body is the one the whole read has there.
#[test]
fn a_selected_step_body_is_read_alone_and_cached_apart() {
    let text = step_export(
        &[&box_solid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)).unwrap(), &box_solid(Vec3::new(5.0, 0.0, 0.0), Vec3::new(9.0, 2.0, 3.0)).unwrap()],
        "pair",
    )
    .unwrap();
    assert_ne!(text_key(&text, None), text_key(&text, Some(1)));
    let whole = step_import_shared(&text).unwrap();
    assert_eq!(whole.bodies.len(), 2);
    let second = step_import_selection_shared(&text, Some(1)).unwrap();
    assert_eq!(second.bodies.len(), 1);
    let (a, b) = (measure(&whole.bodies[1].body).unwrap(), measure(&second.bodies[0].body).unwrap());
    assert!((a.volume - b.volume).abs() < 1e-9, "{} {}", a.volume, b.volume);
    assert!((b.volume - 4.0 * 2.0 * 3.0).abs() < 1e-6, "{}", b.volume);
    let error = step_import_selection_shared(&text, Some(2)).expect_err("past the last body").to_string();
    assert!(error.contains("body_index 2") && error.contains("out of range"), "{error}");
}

/// #21738: a closed shell written consistently, but facing inward (every face's sense and its
/// bound's orientation reversed, so the loops stay counter-clockwise on the faces and none is
/// turned over), is an inside-out solid (negative volume). It was imported as it came, and
/// Repair Part said nothing was to repair. The import certifies the shell's side and turns it
/// outward.
#[test]
fn an_inside_out_closed_solid_is_imported_facing_out() {
    let block = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let text = step_export(&[&block], "box").unwrap();
    let mut turned = 0;
    let swap = |line: &str, from: &str, to: &str| line.strip_suffix(from).map(|head| format!("{head}{to}"));
    let mut inverted: Vec<String> = Vec::new();
    for line in text.lines() {
        let faces = line.contains("ADVANCED_FACE") || line.contains("FACE_OUTER_BOUND") || line.contains("FACE_BOUND(");
        let swapped = if faces { swap(line, ".T.);", ".F.);").or_else(|| swap(line, ".F.);", ".T.);")) } else { None };
        turned += usize::from(swapped.is_some());
        inverted.push(swapped.unwrap_or_else(|| line.to_owned()));
    }
    assert_eq!(turned, 12, "every face's sense and its bound were turned");
    let inverted = inverted.join("\n") + "\n";
    for t in [&text, &inverted] {
        let imp = step_import(t).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("faces turned over")), "{:?}", imp.warnings);
        let body = &imp.bodies[0];
        assert!(body.closed && !body.body.is_surface());
        let m = measure(&body.body).unwrap();
        assert!(rel(m.volume, 6000.0) < 1e-6, "volume {}", m.volume);
        assert_eq!(body.body.classify_point(Vec3::new(5.0, 10.0, 15.0)).unwrap(), crate::PointClass::Inside);
        assert_eq!(body.body.classify_point(Vec3::new(50.0, 10.0, 15.0)).unwrap(), crate::PointClass::Outside);
    }
}

/// #8270: a DEGENERATE_TOROIDAL_SURFACE (a spindle torus, minor radius above the major) was
/// unsupported, so its face was dropped and the body came in open. Here the outer ("apple") part
/// of the spindle torus of major radius 2 and minor 3 about Z, between z = -1 and z = 1, closed
/// by two flat caps; each face is bounded by circles of radius 2 + √8 (the band at z = ±1). One
/// closed body of three faces:
/// - volume π∫₋₁¹ (2 + √(9 - z²))² dz = π (2 (13 - 1/3) + 4 (√8 + 9 asin(1/3))) ≈ 153.56 mm³;
/// - area: the band 2π∫ (2 + 3 cos v) 3 dv over |v| ≤ asin(1/3), 6π (4 asin(1/3) + 2), plus
///   the two caps π (2 + √8)² each.
#[test]
fn a_degenerate_toroidal_band_imports_as_a_closed_body() {
    use std::f64::consts::PI;
    let a = (1.0f64 / 3.0).det_asin();
    let rim = 2.0 + 8f64.sqrt();
    let volume = PI * (2.0 * (13.0 - 1.0 / 3.0) + 4.0 * (8f64.sqrt() + 9.0 * a));
    let area = 6.0 * PI * (4.0 * a + 2.0) + 2.0 * PI * rim * rim;
    let mut t = String::from(HEAD);
    t += "#1=DIRECTION('',(0.,0.,1.));\n#2=DIRECTION('',(1.,0.,0.));\n#3=DIRECTION('',(0.,0.,-1.));\n";
    t += "#4=CARTESIAN_POINT('',(0.,0.,0.));\n#5=AXIS2_PLACEMENT_3D('',#4,#1,#2);\n#6=DEGENERATE_TOROIDAL_SURFACE('',#5,2.,3.,.T.);\n";
    // The rims, each a circle about Z with one vertex at x = rim, and the caps' planes.
    for (n, z, normal) in [(10, 1.0, 1), (20, -1.0, 3)] {
        t += &format!("#{n}=CARTESIAN_POINT('',(0.,0.,{z:.1}));\n#{}=AXIS2_PLACEMENT_3D('',#{n},#1,#2);\n", n + 1);
        t += &format!("#{}=CIRCLE('',#{},{rim:.16});\n#{}=CARTESIAN_POINT('',({rim:.16},0.,{z:.1}));\n", n + 2, n + 1, n + 3);
        t += &format!("#{}=VERTEX_POINT('',#{});\n#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n", n + 4, n + 3, n + 5, n + 4, n + 4, n + 2);
        t += &format!("#{}=AXIS2_PLACEMENT_3D('',#{n},#{normal},#2);\n#{}=PLANE('',#{});\n", n + 6, n + 7, n + 6);
    }
    // The band: its upper rim against the circle's sense, its lower rim with it. Each cap: its rim
    // in the sense that runs counterclockwise seen from outside.
    t += "#30=ORIENTED_EDGE('',*,*,#15,.F.);\n#31=EDGE_LOOP('',(#30));\n#32=FACE_OUTER_BOUND('',#31,.T.);\n";
    t += "#33=ORIENTED_EDGE('',*,*,#25,.T.);\n#34=EDGE_LOOP('',(#33));\n#35=FACE_BOUND('',#34,.T.);\n#36=ADVANCED_FACE('',(#32,#35),#6,.T.);\n";
    t += "#40=ORIENTED_EDGE('',*,*,#15,.T.);\n#41=EDGE_LOOP('',(#40));\n#42=FACE_OUTER_BOUND('',#41,.T.);\n#43=ADVANCED_FACE('',(#42),#17,.T.);\n";
    t += "#44=ORIENTED_EDGE('',*,*,#25,.F.);\n#45=EDGE_LOOP('',(#44));\n#46=FACE_OUTER_BOUND('',#45,.T.);\n#47=ADVANCED_FACE('',(#46),#27,.T.);\n";
    t += "#50=CLOSED_SHELL('',(#36,#43,#47));\n#51=MANIFOLD_SOLID_BREP('Band',#50);\n#52=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#51),#70);\n";
    t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    let imp = step_import(&t).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("unsupported") || w.contains("open")), "{:?}", imp.warnings);
    let body = &imp.bodies[0];
    assert!(body.closed && !body.body.is_surface(), "{:?}", imp.warnings);
    assert_eq!(body.body.face_count(), 3);
    let m = measure(&body.body).unwrap();
    assert!(rel(m.volume, volume) < 1e-4, "volume {} vs {volume}", m.volume);
    assert!(rel(m.area, area) < 1e-4, "area {} vs {area}", m.area);
}

/// #14406: a B-spline face whose side shrinks to a point was left out, "face boundary is not a
/// closed loop". The face is ruled (degree 2 x 1) between two quadratic curves that start at the
/// origin: its first row of control points is the origin twice. Its loop has three edges, the
/// side of no length not written, and starts and ends on two different vertex entities at the
/// origin. It comes in as one open surface body of one face, with the face's area: the surface
/// S(u, v) = (1 - v) A(u) + v C(u) integrated, |S_u x S_v| over [0, 1]², by Gauss-Legendre
/// quadrature (the integrand is smooth; 2 x 16 x 16 points are far within the tolerance).
#[test]
fn a_ruled_spline_face_whose_side_shrinks_to_a_point_imports() {
    let (a, c) = ([[0.0, 0.0, 0.0], [40.0, 35.0, 5.0], [100.0, 40.0, 10.0]], [[0.0, 0.0, 0.0], [50.0, -10.0, -20.0], [100.0, -20.0, -20.0]]);
    let mut t = String::from(HEAD);
    let point = |n: u64, p: [f64; 3]| format!("#{n}=CARTESIAN_POINT('',({:.6},{:.6},{:.6}));\n", p[0], p[1], p[2]);
    // Vertices: the origin twice (#3 and #4), A's end and C's end.
    t += &(point(1, a[0]) + &point(2, a[2]) + &point(5, c[2]) + &point(6, c[0]));
    t += "#3=VERTEX_POINT('',#1);\n#4=VERTEX_POINT('',#6);\n#7=VERTEX_POINT('',#2);\n#8=VERTEX_POINT('',#5);\n";
    // A from #3 to #7, the straight side from #7 to #8, C from #4 to #8 (used backwards).
    t += &(point(10, a[0]) + &point(11, a[1]) + &point(12, a[2]));
    t += "#13=B_SPLINE_CURVE_WITH_KNOTS('',2,(#10,#11,#12),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.PIECEWISE_BEZIER_KNOTS.);\n";
    t += &(point(14, a[2]) + &point(15, c[2]));
    t += "#16=B_SPLINE_CURVE_WITH_KNOTS('',1,(#14,#15),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.PIECEWISE_BEZIER_KNOTS.);\n";
    t += &(point(17, c[0]) + &point(18, c[1]) + &point(19, c[2]));
    t += "#20=B_SPLINE_CURVE_WITH_KNOTS('',2,(#17,#18,#19),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.PIECEWISE_BEZIER_KNOTS.);\n";
    t += "#21=EDGE_CURVE('',#3,#7,#13,.T.);\n#22=EDGE_CURVE('',#7,#8,#16,.T.);\n#23=EDGE_CURVE('',#4,#8,#20,.T.);\n";
    t += "#24=ORIENTED_EDGE('',*,*,#21,.T.);\n#25=ORIENTED_EDGE('',*,*,#22,.T.);\n#26=ORIENTED_EDGE('',*,*,#23,.F.);\n";
    t += "#27=EDGE_LOOP('',(#24,#25,#26));\n#28=FACE_BOUND('',#27,.T.);\n";
    // The surface: rows along u (A's and C's control points side by side), v from A to C.
    for (i, (p, q)) in a.iter().zip(&c).enumerate() {
        t += &(point(30 + 2 * i as u64, *p) + &point(31 + 2 * i as u64, *q));
    }
    t += "#40=B_SPLINE_SURFACE_WITH_KNOTS('',2,1,((#30,#31),(#32,#33),(#34,#35)),.UNSPECIFIED.,.F.,.F.,.F.,(3,3),(2,2),(0.,1.),(0.,1.),.PIECEWISE_BEZIER_KNOTS.);\n";
    t += "#41=ADVANCED_FACE('',(#28),#40,.T.);\n#42=OPEN_SHELL('',(#41));\n#43=SHELL_BASED_SURFACE_MODEL('Panel',(#42));\n";
    t += "#44=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#43),#70);\n";
    t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += TAIL;
    let imp = step_import(&t).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let body = &imp.bodies[0];
    assert!(!body.closed && body.body.is_surface() && body.body.face_count() == 1, "{:?}", imp.warnings);

    // The area of the ruled surface, by Gauss-Legendre over [0, 1]² in two halves of u.
    let bez = |p: &[[f64; 3]; 3], u: f64, k: usize| (1.0 - u) * (1.0 - u) * p[0][k] + 2.0 * u * (1.0 - u) * p[1][k] + u * u * p[2][k];
    let dbez = |p: &[[f64; 3]; 3], u: f64, k: usize| 2.0 * (1.0 - u) * (p[1][k] - p[0][k]) + 2.0 * u * (p[2][k] - p[1][k]);
    let (nodes, weights) = gauss_legendre_16();
    let mut expected = 0.0;
    for half in [0.0, 0.5] {
        for (&xu, &wu) in nodes.iter().zip(&weights) {
            let u = half + 0.25 * (xu + 1.0);
            for (&xv, &wv) in nodes.iter().zip(&weights) {
                let v = 0.5 * (xv + 1.0);
                let su: [f64; 3] = std::array::from_fn(|k| (1.0 - v) * dbez(&a, u, k) + v * dbez(&c, u, k));
                let sv: [f64; 3] = std::array::from_fn(|k| bez(&c, u, k) - bez(&a, u, k));
                let n = [su[1] * sv[2] - su[2] * sv[1], su[2] * sv[0] - su[0] * sv[2], su[0] * sv[1] - su[1] * sv[0]];
                expected += 0.25 * 0.5 * wu * wv * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            }
        }
    }
    let m = measure(&body.body).unwrap();
    assert!(rel(m.area, expected) < 1e-4, "area {} vs {expected}", m.area);
}

/// The 16-point Gauss-Legendre nodes and weights on [-1, 1].
fn gauss_legendre_16() -> ([f64; 16], [f64; 16]) {
    let half = [
        (0.0950125098376374, 0.1894506104550685),
        (0.2816035507792589, 0.1826034150449236),
        (0.4580167776572274, 0.1691565193950025),
        (0.6178762444026438, 0.1495959888165767),
        (0.755404408355003, 0.1246289712555339),
        (0.8656312023878318, 0.0951585116824928),
        (0.9445750230732326, 0.0622535239386479),
        (0.9894009349916499, 0.0271524594117541),
    ];
    let mut nodes = [0.0; 16];
    let mut weights = [0.0; 16];
    for (i, (x, w)) in half.into_iter().enumerate() {
        (nodes[2 * i], weights[2 * i]) = (x, w);
        (nodes[2 * i + 1], weights[2 * i + 1]) = (-x, w);
    }
    (nodes, weights)
}

/// #20528 (its file a): a tube whose side is one closed cubic B-spline surface (four Bezier
/// quarter arcs of radius 10 round Z, handle 0.5522847498 x 10, seam at (10, 0); linear in z),
/// bounded by a closed spline edge at z = 0, a seam line, and a closed spline edge on the tilted
/// top plane z = 20 + 0.05 x; the two caps are planes. The top vertex is written 0.0001 mm off the
/// seam, at (10, 0.0001, 20.5), in a file of precision 1e-5 mm. The side face was left out, "a
/// loop across a closed spline surface's seam without a seam edge", and the body came in open.
/// It is one closed body of three faces. With A the section's area and L its length (both from
/// the Bezier arcs: Green's theorem and the arc length, by Gauss-Legendre quadrature), and the
/// section's centroid on the axis (so the tilted top averages to height 20):
/// volume 20 A; area A (bottom) + A √(1 + 0.05²) (top) + 20 L (side).
#[test]
fn a_spline_tube_whose_top_vertex_is_a_hair_off_its_seam_imports_closed() {
    let k = 0.5522847498 * 10.0;
    let section: [[f64; 2]; 13] = [
        [10.0, 0.0],
        [10.0, k],
        [k, 10.0],
        [0.0, 10.0],
        [-k, 10.0],
        [-10.0, k],
        [-10.0, 0.0],
        [-10.0, -k],
        [-k, -10.0],
        [0.0, -10.0],
        [k, -10.0],
        [10.0, -k],
        [10.0, 0.0],
    ];
    let point = |n: usize, x: f64, y: f64, z: f64| format!("#{n}=CARTESIAN_POINT('',({x:.12},{y:.12},{z:.12}));\n");
    let list = |from: usize, count: usize, step: usize| (0..count).map(|i| format!("#{}", from + i * step)).collect::<Vec<_>>().join(",");
    let mut t = String::from(HEAD);
    // The surface: rows of the section at z = 0 and z = 25 (#100.. in pairs).
    for (i, [x, y]) in section.iter().enumerate() {
        t += &(point(100 + 2 * i, *x, *y, 0.0) + &point(101 + 2 * i, *x, *y, 25.0));
    }
    let rows = (0..13).map(|i| format!("(#{},#{})", 100 + 2 * i, 101 + 2 * i)).collect::<Vec<_>>().join(",");
    t += &format!(
        "#130=B_SPLINE_SURFACE_WITH_KNOTS('',3,1,({rows}),.UNSPECIFIED.,.T.,.F.,.F.,(4,3,3,3,4),(2,2),(0.,1.,2.,3.,4.),(0.,1.),.UNSPECIFIED.);\n"
    );
    // The bottom curve (#200..) and the top curve on z = 20 + 0.05 x (#220..).
    for (i, [x, y]) in section.iter().enumerate() {
        t += &(point(200 + i, *x, *y, 0.0) + &point(220 + i, *x, *y, 20.0 + 0.05 * x));
    }
    for (curve, from) in [(240, 200), (241, 220)] {
        t += &format!(
            "#{curve}=B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,3,3,3,4),(0.,1.,2.,3.,4.),.UNSPECIFIED.);\n",
            list(from, 13, 1)
        );
    }
    // Vertices: the bottom one on the seam, the top one 0.0001 mm off it.
    t += &(point(250, 10.0, 0.0, 0.0) + &point(251, 10.0, 0.0001, 20.5));
    t += "#252=VERTEX_POINT('',#250);\n#253=VERTEX_POINT('',#251);\n";
    t += "#254=DIRECTION('',(0.,0.,1.));\n#255=VECTOR('',#254,1.);\n#256=LINE('',#250,#255);\n";
    t += "#260=EDGE_CURVE('',#252,#252,#240,.T.);\n#261=EDGE_CURVE('',#253,#253,#241,.T.);\n#262=EDGE_CURVE('',#252,#253,#256,.T.);\n";
    // The side: the bottom along u, up the seam, the top back, down the seam.
    t += "#270=ORIENTED_EDGE('',*,*,#260,.T.);\n#271=ORIENTED_EDGE('',*,*,#262,.T.);\n#272=ORIENTED_EDGE('',*,*,#261,.F.);\n#273=ORIENTED_EDGE('',*,*,#262,.F.);\n";
    t += "#274=EDGE_LOOP('',(#270,#271,#272,#273));\n#275=FACE_OUTER_BOUND('',#274,.T.);\n#276=ADVANCED_FACE('',(#275),#130,.T.);\n";
    // The bottom cap (its plane facing +z, used against it) and the tilted top.
    t += "#280=CARTESIAN_POINT('',(0.,0.,0.));\n#281=DIRECTION('',(1.,0.,0.));\n#282=AXIS2_PLACEMENT_3D('',#280,#254,#281);\n#283=PLANE('',#282);\n";
    t += "#284=ORIENTED_EDGE('',*,*,#260,.F.);\n#285=EDGE_LOOP('',(#284));\n#286=FACE_OUTER_BOUND('',#285,.T.);\n#287=ADVANCED_FACE('',(#286),#283,.F.);\n";
    let n = 1.0 / (1.0f64 + 0.0025).sqrt();
    t += &format!(
        "#290=CARTESIAN_POINT('',(0.,0.,20.));\n#291=DIRECTION('',({:.15},0.,{:.15}));\n#292=DIRECTION('',({:.15},0.,{:.15}));\n",
        -0.05 * n,
        n,
        n,
        0.05 * n
    );
    t += "#293=AXIS2_PLACEMENT_3D('',#290,#291,#292);\n#294=PLANE('',#293);\n";
    t += "#295=ORIENTED_EDGE('',*,*,#261,.T.);\n#296=EDGE_LOOP('',(#295));\n#297=FACE_OUTER_BOUND('',#296,.T.);\n#298=ADVANCED_FACE('',(#297),#294,.T.);\n";
    t += "#300=CLOSED_SHELL('',(#276,#287,#298));\n#301=MANIFOLD_SOLID_BREP('seam-tube',#300);\n#302=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#301),#70);\n";
    t += &context(70, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))").replace("LENGTH_MEASURE(1.E-6)", "LENGTH_MEASURE(1.E-5)");
    t += TAIL;

    // The section's area (½∮ x dy - y dx) and length, arc by arc.
    let (nodes, weights) = gauss_legendre_16();
    let (mut area, mut length) = (0.0, 0.0);
    for arc in section[..13].windows(4).step_by(3) {
        let at = |u: f64, k: usize| {
            let b = [(1.0 - u).det_powi(3), 3.0 * u * (1.0 - u).det_powi(2), 3.0 * u * u * (1.0 - u), u.det_powi(3)];
            (0..4).map(|i| b[i] * arc[i][k]).sum::<f64>()
        };
        let d = |u: f64, k: usize| {
            let b = [-3.0 * (1.0 - u).det_powi(2), 3.0 * (1.0 - u) * (1.0 - 3.0 * u), 3.0 * u * (2.0 - 3.0 * u), 3.0 * u * u];
            (0..4).map(|i| b[i] * arc[i][k]).sum::<f64>()
        };
        for (&x, &w) in nodes.iter().zip(&weights) {
            let u = 0.5 * (x + 1.0);
            area += 0.5 * w * 0.5 * (at(u, 0) * d(u, 1) - at(u, 1) * d(u, 0));
            length += 0.5 * w * d(u, 0).det_hypot(d(u, 1));
        }
    }
    assert!((area - 314.2472).abs() < 1e-3 && (length - 62.8407).abs() < 1e-3, "{area} {length}");
    let (volume, surface) = (20.0 * area, area + area * (1.0f64 + 0.0025).sqrt() + 20.0 * length);
    let imp = step_import(&t).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    // The vertex's gap is kept as its tolerance (a warning says so); nothing is left out.
    assert!(
        !imp.warnings.iter().any(|w| w.contains("left out") || w.contains("imported as surfaces") || w.contains("not supported")),
        "{:?}",
        imp.warnings
    );
    let body = &imp.bodies[0];
    assert!(body.closed && body.body.face_count() == 3, "{:?}", imp.warnings);
    let m = measure(&body.body).unwrap();
    assert!(rel(m.volume, volume) < 1e-5, "volume {} vs {volume}", m.volume);
    assert!(rel(m.area, surface) < 1e-5, "area {} vs {surface}", m.area);
}

// The CAx-IF geometric validation properties a file states for its parts (volume, surface area,
// centre), checked against the bodies our reader built. Expected figures come from the parts'
// own dimensions: the washer of `tests/step-conformance` is a ring 20 mm out, 5 mm in and 3 mm
// thick standing on z = 0 (volume 1125π mm³, area 900π mm², centre (0, 0, 1.5) mm), and the
// placed cylinder is 10 mm round and 30 mm high (centre (0, 0, 15) mm in its own coordinates).

const WASHER: &str = include_str!("../../../../tests/step-conformance/washer.step");

/// `text` with `entities` added at the end of its data section.
fn stating(text: &str, entities: &str) -> String {
    let at = text.rfind("ENDSEC;").unwrap();
    format!("{}{entities}{}", &text[..at], &text[at..])
}

/// A validation property on `target` (a `PRODUCT_DEFINITION_SHAPE` or a `SHAPE_ASPECT`) stating
/// a volume of `volume` mm³ and a centre at `centre` mm, numbered from #300.
fn volume_and_centre(target: u64, volume: f64, centre: [f64; 3]) -> String {
    let [x, y, z] = centre;
    format!(
        "#300=PROPERTY_DEFINITION('geometric validation property','volume and centre',#{target});\n\
         #301=REPRESENTATION('',(#302,#303),#5);\n\
         #302=MEASURE_REPRESENTATION_ITEM('volume measure',VOLUME_MEASURE({volume:?}),#304);\n\
         #303=CARTESIAN_POINT('centre point',({x:?},{y:?},{z:?}));\n\
         #304=DERIVED_UNIT((#305));\n#305=DERIVED_UNIT_ELEMENT(#1,3.);\n\
         #306=PROPERTY_DEFINITION_REPRESENTATION(#300,#301);\n"
    )
}

/// What the import says about the figures its file states for its parts, in the order of its
/// warnings (sorted by their words).
fn stated_issues(text: &str) -> Vec<String> {
    let imp = step_import(text).unwrap();
    let about = |w: &str| w.contains("the file states") || w.contains("was not checked");
    let issues: Vec<String> = imp.report.issues.iter().filter(|i| i.kind == IssueKind::File && about(&i.detail)).map(|i| i.detail.clone()).collect();
    let warned: Vec<&String> = imp.warnings.iter().filter(|w| about(w)).collect();
    assert_eq!(warned, issues.iter().collect::<Vec<_>>(), "the import's warnings say each once");
    issues
}

/// A part whose body measures what its file states imports with no warning about it; one whose
/// file states another volume, surface area or centre is named, with both figures and how far
/// they are apart.
#[test]
fn a_part_that_measures_other_than_its_file_says_is_named() {
    let pi = std::f64::consts::PI;
    let (v, c) = (1125.0 * pi, [0.0, 0.0, 1.5]);
    assert_eq!(stated_issues(&stating(WASHER, &volume_and_centre(13, v, c))), Vec::<String>::new(), "the washer as its file states it");
    let volume = stated_issues(&stating(WASHER, &volume_and_centre(13, v * 1.1, c)));
    assert!(
        volume.len() == 1 && volume[0].contains("part 'washer'") && volume[0].contains("volume") && volume[0].contains("9.091% off"),
        "{volume:?}"
    );
    let centre = stated_issues(&stating(WASHER, &volume_and_centre(13, v, [5.0, 0.0, 1.5])));
    assert!(
        centre.len() == 1 && centre[0].contains("part 'washer'") && centre[0].contains("centre") && centre[0].contains("5.0000 mm away"),
        "{centre:?}"
    );
    // The surface area, stated in square centimetres: 900π mm² is 9π cm².
    let area = |cm2: f64| {
        format!(
            "#300=PROPERTY_DEFINITION('geometric validation property','surface area',#13);\n\
             #301=REPRESENTATION('',(#302),#5);\n\
             #302=MEASURE_REPRESENTATION_ITEM('surface area measure',AREA_MEASURE({cm2:?}),#304);\n\
             #304=DERIVED_UNIT((#305));\n#305=DERIVED_UNIT_ELEMENT(#307,2.);\n\
             #306=PROPERTY_DEFINITION_REPRESENTATION(#300,#301);\n\
             #307=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.) );\n"
        )
    };
    assert_eq!(stated_issues(&stating(WASHER, &area(9.0 * pi))), Vec::<String>::new(), "the area in cm²");
    let off = stated_issues(&stating(WASHER, &area(9.9 * pi)));
    assert!(off.len() == 1 && off[0].contains("surface area") && off[0].contains("9.091% off"), "{off:?}");
}

/// In an assembly the file states a part's centre in the part's own coordinates: a part placed
/// turned and moved is checked there, not where the assembly puts it. A figure on the assembly
/// itself is a total over its placed parts, and is not compared with the assembly's own bodies.
#[test]
fn a_placed_parts_centre_is_checked_in_its_own_coordinates() {
    let text = include_str!("../../../../tests/step-conformance/cylinder_placed.step");
    let centre = |target: u64, c: [f64; 3]| {
        let [x, y, z] = c;
        format!(
            "#300=PROPERTY_DEFINITION('geometric validation property','centre',#{target});\n\
             #301=REPRESENTATION('',(#303),#5);\n\
             #303=CARTESIAN_POINT('centre point',({x:?},{y:?},{z:?}));\n\
             #306=PROPERTY_DEFINITION_REPRESENTATION(#300,#301);\n"
        )
    };
    assert_eq!(stated_issues(&stating(text, &centre(21, [0.0, 0.0, 15.0]))), Vec::<String>::new());
    // Where the assembly puts it: #83 sets the part's z axis along (1, 1, 1)/√3 at (40, -25, 10).
    let up = 15.0 / 3f64.sqrt();
    let world = [40.0 + up, -25.0 + up, 10.0 + up];
    let at_world = stated_issues(&stating(text, &centre(21, world)));
    assert!(at_world.len() == 1 && at_world[0].contains("part 'cylinder_placed'") && at_world[0].contains("mm away"), "{at_world:?}");
    let total = "#300=PROPERTY_DEFINITION('geometric validation property','volume',#13);\n\
         #301=REPRESENTATION('',(#302),#5);\n\
         #302=MEASURE_REPRESENTATION_ITEM('volume measure',VOLUME_MEASURE(1.),#304);\n\
         #304=DERIVED_UNIT((#305));\n#305=DERIVED_UNIT_ELEMENT(#1,3.);\n\
         #306=PROPERTY_DEFINITION_REPRESENTATION(#300,#301);\n";
    assert_eq!(stated_issues(&stating(text, total)), Vec::<String>::new());
}

/// A part with a solid the reader could not read is not compared with the figures its file
/// states, as if what did import were the whole part: the warning says it was not checked.
#[test]
fn a_part_with_a_solid_not_imported_is_said_not_checked() {
    let v = 1125.0 * std::f64::consts::PI;
    // A second solid whose shell is a plane: it cannot be read.
    let text = stating(WASHER, &volume_and_centre(13, v, [0.0, 0.0, 1.5])).replace(
        "#100=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#17,#99),#5);",
        "#100=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#17,#99,#320),#5);\n#320=MANIFOLD_SOLID_BREP('',#54);",
    );
    assert_eq!(step_import(&text).unwrap().bodies.len(), 1, "the washer itself comes in");
    let notes = stated_issues(&text);
    assert_eq!(
        notes,
        [
            "part 'washer': its centre the file states was not checked: some of its bodies were not imported",
            "part 'washer': its volume the file states was not checked: some of its bodies were not imported"
        ]
    );
}

/// A part whose solid could not be closed, come in as an open surface of the faces that read, is
/// said not checked against the volume and centre its file states, not left out of them unsaid.
#[test]
fn a_part_whose_solid_came_in_open_is_said_not_checked() {
    let v = 1125.0 * std::f64::consts::PI;
    // The bottom face's plane moved 5 mm off its edges: that face is left out.
    let text = stating(WASHER, &volume_and_centre(13, v, [0.0, 0.0, 1.5]))
        .replace("#50=CARTESIAN_POINT('',(0.0,0.0,0.0));", "#50=CARTESIAN_POINT('',(0.0,0.0,-5.0));");
    assert!(step_import(&text).unwrap().bodies.iter().any(|b| !b.closed));
    let notes = stated_issues(&text);
    assert_eq!(
        notes,
        [
            "part 'washer': its centre the file states was not checked: some of its solids came in as open surfaces",
            "part 'washer': its volume the file states was not checked: some of its solids came in as open surfaces"
        ]
    );
}

/// A part placed by a transformation that scales it is measured in its own coordinates: the
/// placement's scale is undone with its turn and move, so the figures of the part as its file
/// defines it match.
#[test]
fn a_part_placed_scaled_is_measured_in_its_own_coordinates() {
    // The cylinder placed by an operator that doubles it, turned and moved as #83 places it.
    let text = include_str!("../../../../tests/step-conformance/cylinder_placed.step")
        .replace("#88=ITEM_DEFINED_TRANSFORMATION('','',#25,#83);", "#88=CARTESIAN_TRANSFORMATION_OPERATOR_3D('','',#82,$,#80,2.,#81);");
    let imp = step_import(&text).unwrap();
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, 8.0 * 3000.0 * std::f64::consts::PI) < 1e-6, "placed twice as large: {}", m.volume);
    let figures = |volume: f64| {
        format!(
            "#300=PROPERTY_DEFINITION('geometric validation property','volume and centre',#21);\n\
             #301=REPRESENTATION('',(#302,#303),#5);\n\
             #302=MEASURE_REPRESENTATION_ITEM('volume measure',VOLUME_MEASURE({volume:?}),#304);\n\
             #303=CARTESIAN_POINT('centre point',(0.,0.,15.));\n\
             #304=DERIVED_UNIT((#305));\n#305=DERIVED_UNIT_ELEMENT(#1,3.);\n\
             #306=PROPERTY_DEFINITION_REPRESENTATION(#300,#301);\n"
        )
    };
    assert_eq!(stated_issues(&stating(&text, &figures(3000.0 * std::f64::consts::PI))), Vec::<String>::new());
    let placed = stated_issues(&stating(&text, &figures(8.0 * 3000.0 * std::f64::consts::PI)));
    assert!(placed.len() == 1 && placed[0].contains("volume") && placed[0].contains("87.500% off"), "{placed:?}");
}

/// A body the file hides is not counted in its part's figures (here the washer, the part's only
/// body: nothing is compared), and a read of one body occurrence, which brings in a piece of the
/// file, checks nothing.
#[test]
fn hidden_bodies_and_reads_of_one_body_are_not_checked() {
    let off = stating(WASHER, &volume_and_centre(13, 1237.5 * std::f64::consts::PI, [0.0, 0.0, 1.5]));
    assert_eq!(stated_issues(&off).len(), 1, "the washer shown is checked");
    let hidden = stating(&off, "#330=INVISIBILITY((#99));\n");
    let imp = step_import(&hidden).unwrap();
    assert!(imp.bodies.iter().all(|b| b.hidden), "the file hides the washer");
    assert_eq!(stated_issues(&hidden), Vec::<String>::new());
    let one = step_import_selection_shared(&off, Some(0)).unwrap();
    assert_eq!(one.bodies.len(), 1);
    assert!(!one.warnings.iter().any(|w| w.contains("the file states")), "{:?}", one.warnings);
}

/// #25511: a solid whose curved wall is a surface of revolution written as two 180-degree
/// rational B-spline halves (straight cylinder, circular-arc torus, or parabolic barrel) merges
/// both halves as one surface across their seam edges for `seam_flags`, `surface_patch`, and
/// `with_same_surface`, and recognises the analytic cylinder and torus walls.
#[test]
fn rational_bspline_revolution_halves_merge_as_one_surface() {
    use solidcraft_geom::prelude::*;
    let build_step = |profile: [([f64; 2], f64); 3]| -> String {
        let mut lines = Vec::<String>::new();
        let add = |lines: &mut Vec<String>, s: String| -> usize {
            lines.push(s);
            lines.len()
        };
        let pt = |lines: &mut Vec<String>, p: [f64; 3]| -> usize {
            lines.push(format!("CARTESIAN_POINT('',({:.16},{:.16},{:.16}))", p[0], p[1], p[2]));
            lines.len()
        };
        let dr = |lines: &mut Vec<String>, d: [f64; 3]| -> usize {
            lines.push(format!("DIRECTION('',({:.16},{:.16},{:.16}))", d[0], d[1], d[2]));
            lines.len()
        };
        let ax = |lines: &mut Vec<String>, o: [f64; 3], z: [f64; 3], x: [f64; 3]| -> usize {
            let po = pt(lines, o);
            let dz = dr(lines, z);
            let dx = dr(lines, x);
            lines.push(format!("AXIS2_PLACEMENT_3D('',#{po},#{dz},#{dx})"));
            lines.len()
        };
        let vtx = |lines: &mut Vec<String>, p: [f64; 3]| -> usize {
            let po = pt(lines, p);
            lines.push(format!("VERTEX_POINT('',#{po})"));
            lines.len()
        };
        let ([r0, z0], w0) = profile[0];
        let ([r1, z1], w1) = profile[1];
        let ([r2, z2], w2) = profile[2];
        let s2 = std::f64::consts::FRAC_1_SQRT_2;
        let a = vtx(&mut lines, [r0, 0.0, z0]);
        let b = vtx(&mut lines, [-r0, 0.0, z0]);
        let c = vtx(&mut lines, [r2, 0.0, z2]);
        let d = vtx(&mut lines, [-r2, 0.0, z2]);
        let ax_bot = ax(&mut lines, [0.0, 0.0, z0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let cb = add(&mut lines, format!("CIRCLE('',#{ax_bot},{r0:.16})"));
        let ax_top = ax(&mut lines, [0.0, 0.0, z2], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let ct = add(&mut lines, format!("CIRCLE('',#{ax_top},{r2:.16})"));
        let e1 = add(&mut lines, format!("EDGE_CURVE('',#{a},#{b},#{cb},.T.)"));
        let e2 = add(&mut lines, format!("EDGE_CURVE('',#{b},#{a},#{cb},.T.)"));
        let e3 = add(&mut lines, format!("EDGE_CURVE('',#{c},#{d},#{ct},.T.)"));
        let e4 = add(&mut lines, format!("EDGE_CURVE('',#{d},#{c},#{ct},.T.)"));
        let meridian = |lines: &mut Vec<String>, sign: f64| -> usize {
            let p0 = pt(lines, [sign * r0, 0.0, z0]);
            let p1 = pt(lines, [sign * r1, 0.0, z1]);
            let p2 = pt(lines, [sign * r2, 0.0, z2]);
            let s = if (w1 - 1.0).abs() < 1e-12 {
                format!("B_SPLINE_CURVE_WITH_KNOTS('',2,(#{p0},#{p1},#{p2}),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.)")
            } else {
                format!(
                    "(BOUNDED_CURVE()B_SPLINE_CURVE(2,(#{p0},#{p1},#{p2}),.UNSPECIFIED.,.F.,.F.)B_SPLINE_CURVE_WITH_KNOTS((3,3),(0.,1.),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({w0:.16},{w1:.16},{w2:.16}))REPRESENTATION_ITEM(''))"
                )
            };
            lines.push(s);
            lines.len()
        };
        let s0c = meridian(&mut lines, 1.0);
        let s1c = meridian(&mut lines, -1.0);
        let s0 = add(&mut lines, format!("EDGE_CURVE('',#{a},#{c},#{s0c},.T.)"));
        let s1 = add(&mut lines, format!("EDGE_CURVE('',#{b},#{d},#{s1c},.T.)"));
        let half_srf = |lines: &mut Vec<String>, sign: f64| -> usize {
            let dir_xy = [(1.0, 0.0, 1.0), (1.0, 1.0, s2), (0.0, 1.0, 1.0), (-1.0, 1.0, s2), (-1.0, 0.0, 1.0)];
            let mut rows = Vec::new();
            let mut wrows = Vec::new();
            for (ux, uy, wu) in dir_xy {
                let mut rpts = Vec::new();
                let mut rwts = Vec::new();
                for ([r, z], wv) in profile {
                    let pid = pt(lines, [sign * ux * r, sign * uy * r, z]);
                    rpts.push(format!("#{pid}"));
                    rwts.push(format!("{:.16}", wu * wv));
                }
                rows.push(format!("({})", rpts.join(",")));
                wrows.push(format!("({})", rwts.join(",")));
            }
            lines.push(format!(
                "(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,2,({}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS((3,2,3),(3,3),(0.,0.5,1.),(0.,1.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE())",
                rows.join(","),
                wrows.join(",")
            ));
            lines.len()
        };
        let sf0 = half_srf(&mut lines, 1.0);
        let sf1 = half_srf(&mut lines, -1.0);
        let face = |lines: &mut Vec<String>, uses: &[(usize, bool)], surf: usize, sense: bool| -> usize {
            let oes: Vec<String> = uses
                .iter()
                .map(|&(e, o)| {
                    lines.push(format!("ORIENTED_EDGE('',*,*,#{e},{})", if o { ".T." } else { ".F." }));
                    format!("#{}", lines.len())
                })
                .collect();
            lines.push(format!("EDGE_LOOP('',({}))", oes.join(",")));
            let el = lines.len();
            lines.push(format!("FACE_OUTER_BOUND('',#{el},.T.)"));
            let fb = lines.len();
            lines.push(format!("ADVANCED_FACE('',(#{fb}),#{surf},{})", if sense { ".T." } else { ".F." }));
            lines.len()
        };
        let f0 = face(&mut lines, &[(e1, true), (s1, true), (e3, false), (s0, false)], sf0, true);
        let f1 = face(&mut lines, &[(e2, true), (s0, true), (e4, false), (s1, false)], sf1, true);
        let ax_pb = ax(&mut lines, [0.0, 0.0, z0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let pb = add(&mut lines, format!("PLANE('',#{ax_pb})"));
        let ax_pt = ax(&mut lines, [0.0, 0.0, z2], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let ptop = add(&mut lines, format!("PLANE('',#{ax_pt})"));
        let fb = face(&mut lines, &[(e2, false), (e1, false)], pb, false);
        let ft = face(&mut lines, &[(e3, true), (e4, true)], ptop, true);
        let sh = add(&mut lines, format!("CLOSED_SHELL('',(#{f0},#{f1},#{fb},#{ft}))"));
        let sb = add(&mut lines, format!("MANIFOLD_SOLID_BREP('part',#{sh})"));
        let u1 = add(&mut lines, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))".into());
        let u2 = add(&mut lines, "(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))".into());
        let u3 = add(&mut lines, "(NAMED_UNIT(*)SOLID_ANGLE_UNIT()SI_UNIT($,.STERADIAN.))".into());
        let unc =
            add(&mut lines, format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#{u1},'distance_accuracy_value','confusion accuracy')"));
        let ctx = add(
            &mut lines,
            format!(
                "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{u1},#{u2},#{u3}))REPRESENTATION_CONTEXT('c','3D'))"
            ),
        );
        let _sr = add(&mut lines, format!("ADVANCED_BREP_SHAPE_REPRESENTATION('part',(#{sb}),#{ctx})"));
        let body: String = lines.iter().enumerate().map(|(i, s)| format!("#{}={s};\n", i + 1)).collect();
        format!(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('t'),'2;1');\nFILE_NAME('t.step','2026-01-01T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{body}ENDSEC;\nEND-ISO-10303-21;\n"
        )
    };

    let s2 = std::f64::consts::FRAC_1_SQRT_2;
    let cases = [
        ("cyl_bspline_halves", [([20.0, 0.0], 1.0), ([20.0, 15.0], 1.0), ([20.0, 30.0], 1.0)], "cylinder"),
        ("cone_bspline_halves", [([20.0, 0.0], 1.0), ([15.0, 15.0], 1.0), ([10.0, 30.0], 1.0)], "cone"),
        (
            "sphere_bspline_halves",
            [([20.0 * s2, 20.0 - 20.0 * s2], 1.0), ([20.0 * std::f64::consts::SQRT_2, 20.0], s2), ([20.0 * s2, 20.0 + 20.0 * s2], 1.0)],
            "sphere",
        ),
        (
            "torus_bspline_halves",
            [
                ([20.0 + 10.0 * s2, 10.0 - 10.0 * s2], 1.0),
                ([20.0 + 10.0 * std::f64::consts::SQRT_2, 10.0], s2),
                ([20.0 + 10.0 * s2, 10.0 + 10.0 * s2], 1.0),
            ],
            "torus",
        ),
        ("barrel_halves", [([20.0, 0.0], 1.0), ([24.0, 15.0], 1.0), ([20.0, 30.0], 1.0)], "revolution"),
    ];
    for (name, profile, expected_kind) in cases {
        let imp = step_import(&build_step(profile)).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{name}");
        assert!(imp.bodies[0].closed, "{name} must import closed");
        let b = &imp.bodies[0].body;
        let mesh = b.mesh(&crate::MeshTolerance::display(0.1)).unwrap();
        let seams = crate::topo::seam_flags(b, &mesh);
        let non_planar: Vec<usize> = (0..b.face_count())
            .filter(|&f| !matches!(crate::face_surface_kind(b, f), crate::FaceSurfaceKind::Analytic(crate::FaceSurface::Plane { .. })))
            .collect();
        assert_eq!(non_planar.len(), 2, "{name}: expected 2 curved wall faces");
        let rec = b.record();
        let mut wall_edges = [std::collections::BTreeSet::new(), std::collections::BTreeSet::new()];
        for (slot, &fi) in non_planar.iter().enumerate() {
            for l in &rec.faces[fi].loops {
                if let solidcore_record::brep::Loop::Edges { edges } = l {
                    for u in edges {
                        wall_edges[slot].insert(u.edge as usize);
                    }
                }
            }
        }
        let shared_meridians: Vec<usize> = wall_edges[0].intersection(&wall_edges[1]).copied().collect();
        assert_eq!(shared_meridians.len(), 2, "{name}: expected 2 shared meridian edges, got {shared_meridians:?}");
        let flagged: Vec<usize> = seams.iter().enumerate().filter_map(|(i, &s)| s.then_some(i)).collect();
        assert_eq!(flagged, shared_meridians, "{name}: seam_flags must flag exactly the two shared meridian edges");
        let mut patch = mesh.surface_patch(non_planar[0]);
        patch.sort_unstable();
        assert_eq!(patch, non_planar, "{name}: surface_patch must merge exactly the two wall halves");
        let mut same = crate::offset::with_same_surface(b, &[non_planar[0]]);
        same.sort_unstable();
        assert_eq!(same, non_planar, "{name}: with_same_surface must merge exactly the two wall halves");
        for &f in &non_planar {
            let kind = crate::face_surface_kind(b, f);
            match expected_kind {
                "cylinder" => assert!(
                    matches!(kind, crate::FaceSurfaceKind::Analytic(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 20.0).abs() < 1e-6),
                    "{name}: {kind:?}"
                ),
                "cone" => assert!(matches!(kind, crate::FaceSurfaceKind::Analytic(crate::FaceSurface::Cone { .. })), "{name}: {kind:?}"),
                "sphere" => assert!(
                    matches!(kind, crate::FaceSurfaceKind::Analytic(crate::FaceSurface::Sphere { radius, .. }) if (radius - 20.0).abs() < 1e-6),
                    "{name}: {kind:?}"
                ),
                "torus" => assert!(
                    matches!(kind, crate::FaceSurfaceKind::Analytic(crate::FaceSurface::Torus { major, minor, .. }) if (major - 20.0).abs() < 1e-6 && (minor - 10.0).abs() < 1e-6),
                    "{name}: {kind:?}"
                ),
                _ => assert!(matches!(kind, crate::FaceSurfaceKind::Spline | crate::FaceSurfaceKind::Other), "{name}: {kind:?}"),
            }
        }
    }
}

/// A whole torus of major radius 30 and minor radius 8 stretched twice along its axis, as one
/// closed rational B-spline face (9 × 9 net, u round the axis and v round the tube, both
/// starting on the outer equator at angle 0) with its two seam edges, every point turned by
/// `turn` (rows), as SolidCraft writes it.
fn stretched_torus_file(turn: [[f64; 3]; 3]) -> String {
    let s2 = std::f64::consts::FRAC_1_SQRT_2;
    let square = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, s2),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, s2),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, s2),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, s2),
        (1.0, 0.0, 1.0),
    ];
    let at = |p: [f64; 3]| turn.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2]);
    let mut lines = Vec::<String>::new();
    let mut ids = vec![vec![0usize; 9]; 9];
    for (i, &(cx, cy, _)) in square.iter().enumerate().take(8) {
        for (j, &(ax, az, _)) in square.iter().enumerate().take(8) {
            let r = 30.0 + 8.0 * ax;
            let q = at([r * cx, r * cy, 16.0 * az]);
            lines.push(format!("CARTESIAN_POINT('',({:.16},{:.16},{:.16}))", q[0], q[1], q[2]));
            ids[i][j] = lines.len();
        }
        ids[i][8] = ids[i][0];
    }
    ids[8] = ids[0].clone();
    let refs = |row: &[usize]| row.iter().map(|k| format!("#{k}")).collect::<Vec<_>>().join(",");
    let weights = |wu: f64| square.iter().map(|&(_, _, wv)| format!("{:.16}", wu * wv)).collect::<Vec<_>>().join(",");
    let net = ids.iter().map(|row| format!("({})", refs(row))).collect::<Vec<_>>().join(",");
    let net_w = square.iter().map(|&(_, _, wu)| format!("({})", weights(wu))).collect::<Vec<_>>().join(",");
    let knots = "(3,2,2,2,3),(0.,0.25,0.5,0.75,1.)";
    let mut add = |s: String| -> usize {
        lines.push(s);
        lines.len()
    };
    let surface = add(format!(
        "(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,2,({net}),.UNSPECIFIED.,.U.,.U.,.U.)B_SPLINE_SURFACE_WITH_KNOTS((3,2,2,2,3),(3,2,2,2,3),(0.,0.25,0.5,0.75,1.),(0.,0.25,0.5,0.75,1.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({net_w}))REPRESENTATION_ITEM('')SURFACE())"
    ));
    let vertex = add(format!("VERTEX_POINT('',#{})", ids[0][0]));
    let column: Vec<usize> = ids.iter().map(|row| row[0]).collect();
    let curve = |row: &[usize]| {
        format!(
            "(BOUNDED_CURVE()B_SPLINE_CURVE(2,({}),.UNSPECIFIED.,.T.,.U.)B_SPLINE_CURVE_WITH_KNOTS({knots},.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({}))REPRESENTATION_ITEM(''))",
            refs(row),
            weights(1.0)
        )
    };
    let ctx2 = add("(GEOMETRIC_REPRESENTATION_CONTEXT(2)PARAMETRIC_REPRESENTATION_CONTEXT()REPRESENTATION_CONTEXT('2D SPACE',''))".into());
    let uv: Vec<usize> = [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]]
        .iter()
        .map(|p: &[f64; 2]| add(format!("CARTESIAN_POINT('',({:.1},{:.1}))", p[0], p[1])))
        .collect();
    let mut pcurve = |from: usize, to: usize| -> usize {
        let line = add(format!("B_SPLINE_CURVE_WITH_KNOTS('',1,(#{},#{}),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.)", uv[from], uv[to]));
        let rep = add(format!("DEFINITIONAL_REPRESENTATION('',(#{line}),#{ctx2})"));
        add(format!("PCURVE('',#{surface},#{rep})"))
    };
    // the meridian at u = 0 and 1, and the outer equator at v = 0 and 1
    let (m0, m1, e0, e1) = (pcurve(0, 1), pcurve(2, 3), pcurve(0, 2), pcurve(1, 3));
    let meridian_curve = add(curve(&ids[0]));
    let equator_curve = add(curve(&column));
    let meridian_seam = add(format!("SEAM_CURVE('',#{meridian_curve},(#{m0},#{m1}),.CURVE_3D.)"));
    let equator_seam = add(format!("SEAM_CURVE('',#{equator_curve},(#{e0},#{e1}),.CURVE_3D.)"));
    let meridian = add(format!("EDGE_CURVE('',#{vertex},#{vertex},#{meridian_seam},.T.)"));
    let equator = add(format!("EDGE_CURVE('',#{vertex},#{vertex},#{equator_seam},.T.)"));
    let uses: Vec<String> = [(meridian, false), (equator, true), (meridian, true), (equator, false)]
        .iter()
        .map(|&(e, o)| format!("#{}", add(format!("ORIENTED_EDGE('',*,*,#{e},{})", if o { ".T." } else { ".F." }))))
        .collect();
    let edge_loop = add(format!("EDGE_LOOP('',({}))", uses.join(",")));
    let bound = add(format!("FACE_OUTER_BOUND('',#{edge_loop},.T.)"));
    let face = add(format!("ADVANCED_FACE('',(#{bound}),#{surface},.T.)"));
    let shell = add(format!("CLOSED_SHELL('',(#{face}))"));
    let solid = add(format!("MANIFOLD_SOLID_BREP('torus',#{shell})"));
    let u1 = add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))".into());
    let u2 = add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))".into());
    let u3 = add("(NAMED_UNIT(*)SOLID_ANGLE_UNIT()SI_UNIT($,.STERADIAN.))".into());
    let unc = add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(4.E-5),#{u1},'distance_accuracy_value','confusion accuracy')"));
    let ctx = add(format!(
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{u1},#{u2},#{u3}))REPRESENTATION_CONTEXT('c','3D'))"
    ));
    add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('torus',(#{solid}),#{ctx})"));
    let body: String = lines.iter().enumerate().map(|(i, s)| format!("#{}={s};\n", i + 1)).collect();
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('t'),'2;1');\nFILE_NAME('t.step','2026-01-01T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{body}ENDSEC;\nEND-ISO-10303-21;\n"
    )
}

/// #27204: a whole torus stretched along its axis is a surface of revolution whose meridian is
/// an ellipse (semi-axes 8 across and 16 along the axis, centre 30 from it), read as one. Turned
/// so its seam is off the x axis, it reads back whole, its seams completed, with the volume and
/// area it has: 2π·30 times the ellipse's area π·8·16, 7680π², and 2π·30 times its perimeter,
/// here Ramanujan's second formula π(a + b)(1 + 3h / (10 + √(4 − 3h))) with h = ((16 − 8) / 24)²
/// = 1/9, whose error at this h is under 1e-9 of it. Before, the revolution was started on a
/// half-plane fixed by the axis alone, so its seam crossed the face. Where its completion then
/// failed, the face kept its imported trims: the seam turned 0.001° about the axis still read
/// right, but with the warning that its seams were not completed.
#[test]
fn a_stretched_torus_turned_off_its_seam_keeps_its_volume_and_area() {
    use std::f64::consts::PI;
    let (a, b) = (8.0_f64, 16.0_f64);
    let h = ((b - a) / (a + b)).det_powi(2);
    let perimeter = PI * (a + b) * (1.0 + 3.0 * h / (10.0 + (4.0 - 3.0 * h).sqrt()));
    let (area, volume) = (2.0 * PI * 30.0 * perimeter, 7680.0 * PI * PI);
    let s2 = std::f64::consts::FRAC_1_SQRT_2;
    let cases = [
        ("as built", [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
        // cos and sin of 0.001°
        (
            "seam turned 0.001°",
            [
                [0.999_999_999_847_691_3, -1.745_329_251_905_720_2e-5, 0.0],
                [1.745_329_251_905_720_2e-5, 0.999_999_999_847_691_3, 0.0],
                [0.0, 0.0, 1.0],
            ],
        ),
        ("seam turned 53.13°", [[0.6, -0.8, 0.0], [0.8, 0.6, 0.0], [0.0, 0.0, 1.0]]),
        ("seam turned 45°", [[s2, -s2, 0.0], [s2, s2, 0.0], [0.0, 0.0, 1.0]]),
        ("the issue's turn", [[0.6, -0.224, 0.768], [0.8, 0.168, -0.576], [0.0, 0.96, 0.28]]),
    ];
    for (name, turn) in cases {
        let imported = step_import(&stretched_torus_file(turn)).unwrap();
        assert_eq!(imported.bodies.len(), 1, "{name}: {:?}", imported.warnings);
        let body = &imported.bodies[0];
        assert!(body.closed && body.refused.is_none(), "{name}: {:?}", imported.warnings);
        assert!(!imported.warnings.iter().any(|w| w.contains("were not completed")), "{name}: {:?}", imported.warnings);
        let m = measure(&body.body).unwrap();
        assert!(rel(m.volume, volume) < 1e-6, "{name}: volume {} against {volume}", m.volume);
        assert!(rel(m.area, area) < 1e-6, "{name}: area {} against {area}", m.area);
    }
}

/// A ball of radius `r` stretched 1.25 times along z, turned by `turn` (rows) and moved by
/// `shift`, as SolidCraft writes it: one closed rational B-spline face (9 × 5 net, u round
/// the axis from the meridian through +x, v from the south pole to the north), one vertex at
/// each pole and one seam edge between them along the u = 0 meridian.
fn moved_ball_file(r: f64, turn: [[f64; 3]; 3], shift: [f64; 3]) -> String {
    let s2 = std::f64::consts::FRAC_1_SQRT_2;
    let round = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, s2),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, s2),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, s2),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, s2),
        (1.0, 0.0, 1.0),
    ];
    let meridian = [(0.0, -1.0, 1.0), (1.0, -1.0, s2), (1.0, 0.0, 1.0), (1.0, 1.0, s2), (0.0, 1.0, 1.0)];
    let at = |p: [f64; 3]| {
        let mut q = [0.0; 3];
        for (i, row) in turn.iter().enumerate() {
            q[i] = row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + shift[i];
        }
        q
    };
    let mut lines = Vec::<String>::new();
    let mut point = |q: [f64; 3]| {
        lines.push(format!("CARTESIAN_POINT('',({:.17},{:.17},{:.17}))", q[0], q[1], q[2]));
        lines.len()
    };
    let south = point(at([0.0, 0.0, -1.25 * r]));
    let north = point(at([0.0, 0.0, 1.25 * r]));
    let mut ids = vec![vec![0usize; 5]; 9];
    for (i, &(cx, cy, _)) in round.iter().enumerate().take(8) {
        for (j, &(ax, az, _)) in meridian.iter().enumerate() {
            ids[i][j] = match j {
                0 => south,
                4 => north,
                _ => point(at([r * ax * cx, r * ax * cy, 1.25 * r * az])),
            };
        }
    }
    ids[8] = ids[0].clone();
    let refs = |row: &[usize]| row.iter().map(|k| format!("#{k}")).collect::<Vec<_>>().join(",");
    let weights = |wu: f64| meridian.iter().map(|&(_, _, wv)| format!("{:.17}", wu * wv)).collect::<Vec<_>>().join(",");
    let net = ids.iter().map(|row| format!("({})", refs(row))).collect::<Vec<_>>().join(",");
    let net_w = round.iter().map(|&(_, _, wu)| format!("({})", weights(wu))).collect::<Vec<_>>().join(",");
    let meridian_row = ids[0].clone();
    let mut add = |s: String| -> usize {
        lines.push(s);
        lines.len()
    };
    let surface = add(format!(
        "(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,2,({net}),.UNSPECIFIED.,.U.,.U.,.U.)B_SPLINE_SURFACE_WITH_KNOTS((3,2,2,2,3),(3,2,3),(0.,0.25,0.5,0.75,1.),(0.,0.5,1.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({net_w}))REPRESENTATION_ITEM('')SURFACE())"
    ));
    let (v_south, v_north) = (add(format!("VERTEX_POINT('',#{south})")), add(format!("VERTEX_POINT('',#{north})")));
    let curve = add(format!(
        "(BOUNDED_CURVE()B_SPLINE_CURVE(2,({}),.UNSPECIFIED.,.F.,.U.)B_SPLINE_CURVE_WITH_KNOTS((3,2,3),(0.,0.5,1.),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({}))REPRESENTATION_ITEM(''))",
        refs(&meridian_row),
        weights(1.0)
    ));
    let ctx2 = add("(GEOMETRIC_REPRESENTATION_CONTEXT(2)PARAMETRIC_REPRESENTATION_CONTEXT()REPRESENTATION_CONTEXT('2D SPACE',''))".into());
    let mut pcurve = |u: f64| -> usize {
        let a = add(format!("CARTESIAN_POINT('',({u:.1},0.))"));
        let b = add(format!("CARTESIAN_POINT('',({u:.1},1.))"));
        let line = add(format!("B_SPLINE_CURVE_WITH_KNOTS('',1,(#{a},#{b}),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.)"));
        let rep = add(format!("DEFINITIONAL_REPRESENTATION('',(#{line}),#{ctx2})"));
        add(format!("PCURVE('',#{surface},#{rep})"))
    };
    let (p0, p1) = (pcurve(0.0), pcurve(1.0));
    let seam = add(format!("SEAM_CURVE('',#{curve},(#{p0},#{p1}),.CURVE_3D.)"));
    let edge = add(format!("EDGE_CURVE('',#{v_south},#{v_north},#{seam},.T.)"));
    let back = add(format!("ORIENTED_EDGE('',*,*,#{edge},.F.)"));
    let ahead = add(format!("ORIENTED_EDGE('',*,*,#{edge},.T.)"));
    let edge_loop = add(format!("EDGE_LOOP('',(#{back},#{ahead}))"));
    let bound = add(format!("FACE_OUTER_BOUND('',#{edge_loop},.T.)"));
    let face = add(format!("ADVANCED_FACE('',(#{bound}),#{surface},.T.)"));
    let shell = add(format!("CLOSED_SHELL('',(#{face}))"));
    let solid = add(format!("MANIFOLD_SOLID_BREP('ball',#{shell})"));
    let u1 = add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))".into());
    let u2 = add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))".into());
    let u3 = add("(NAMED_UNIT(*)SOLID_ANGLE_UNIT()SI_UNIT($,.STERADIAN.))".into());
    let unc = add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(4.E-5),#{u1},'distance_accuracy_value','confusion accuracy')"));
    let ctx = add(format!(
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{u1},#{u2},#{u3}))REPRESENTATION_CONTEXT('c','3D'))"
    ));
    add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('ball',(#{solid}),#{ctx})"));
    let body: String = lines.iter().enumerate().map(|(i, s)| format!("#{}={s};\n", i + 1)).collect();
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('t'),'2;1');\nFILE_NAME('t.step','2026-01-01T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{body}ENDSEC;\nEND-ISO-10303-21;\n"
    )
}

/// #27204: a ball of radius 10 stretched 1.25 times along z, turned and moved to
/// (1e5, -2e5, 5e4), reads back whole with the volume and area it has, as it does unmoved: the
/// prolate spheroid of semi-axes a = 10 and c = 12.5 has volume 4/3 π a² c = 5000π/3 and area
/// 2π a² (1 + c / (a e) · asin e) with e = √(1 − a²/c²) = 0.6. Before, the revolution's frame was
/// built 206 000 mm along the axis from the ball, its x axis leaned along the axis by about
/// 1e-12, and the whole surface moved about 3e-7 mm towards the axis: both readings fell by
/// about 5e-8 of themselves, and the poles opened into small circles that SMLib's pole check
/// reported as close to singular.
#[test]
fn a_stretched_ball_moved_far_out_keeps_its_volume_and_area() {
    use std::f64::consts::PI;
    let (a, c) = (10.0_f64, 12.5_f64);
    let e = (1.0 - (a / c).det_powi(2)).sqrt();
    let volume = 4.0 / 3.0 * PI * a * a * c;
    let area = 2.0 * PI * a * a * (1.0 + c / (a * e) * e.det_asin());
    let turn = [[0.6, -0.224, 0.768], [0.8, 0.168, -0.576], [0.0, 0.96, 0.28]];
    for (name, shift) in [("turned", [0.0; 3]), ("turned and moved far out", [1.0e5, -2.0e5, 5.0e4])] {
        let imported = step_import(&moved_ball_file(a, turn, shift)).unwrap();
        assert_eq!(imported.bodies.len(), 1, "{name}: {:?}", imported.warnings);
        let body = &imported.bodies[0];
        assert!(body.closed && body.refused.is_none(), "{name}: {:?}", imported.warnings);
        assert!(!imported.warnings.iter().any(|w| w.contains("singular")), "{name}: {:?}", imported.warnings);
        let m = measure(&body.body).unwrap();
        assert!(rel(m.volume, volume) < 1e-9, "{name}: volume {} against {volume}", m.volume);
        assert!(rel(m.area, area) < 1e-9, "{name}: area {} against {area}", m.area);
    }
}

/// The top of a pin of radius 3 rounded by a fillet of radius 2, cut at the fillet's ends, turned
/// by `turn` (rows) and moved by `shift`, as a CAD system writes such a fillet: the fillet a
/// closed rational B-spline face (9 × 3 net, u round the axis from the meridian through +x, v up
/// the quarter circle of radius 2 about (1, 0, 0) from (3, 0, 0) to (1, 0, 2)), a spindle torus
/// of major radius 1 and minor radius 2; a plane disk of radius 3 below and one of radius 1 on
/// top. Three faces, three edges (the two circles and the fillet's seam along the u = 0
/// meridian) and two vertices, one on each circle at the seam.
fn spindle_fillet_cap_file(turn: [[f64; 3]; 3], shift: [f64; 3]) -> String {
    let s2 = std::f64::consts::FRAC_1_SQRT_2;
    let round = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, s2),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, s2),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, s2),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, s2),
        (1.0, 0.0, 1.0),
    ];
    // (distance from the axis, height, weight) of the quarter circle's control points.
    let quarter = [(3.0, 0.0, 1.0), (3.0, 2.0, s2), (1.0, 2.0, 1.0)];
    let at = |p: [f64; 3]| {
        let mut q = [0.0; 3];
        for (i, row) in turn.iter().enumerate() {
            q[i] = row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + shift[i];
        }
        q
    };
    let towards = |p: [f64; 3]| {
        let mut q = [0.0; 3];
        for (i, row) in turn.iter().enumerate() {
            q[i] = row[0] * p[0] + row[1] * p[1] + row[2] * p[2];
        }
        q
    };
    let mut lines = Vec::<String>::new();
    let mut add = |s: String| -> usize {
        lines.push(s);
        lines.len()
    };
    let point = |q: [f64; 3]| format!("CARTESIAN_POINT('',({:.17},{:.17},{:.17}))", q[0], q[1], q[2]);
    let direction = |q: [f64; 3]| format!("DIRECTION('',({:.17},{:.17},{:.17}))", q[0], q[1], q[2]);
    let mut ids = vec![vec![0usize; 3]; 9];
    for (i, &(cx, cy, _)) in round.iter().enumerate().take(8) {
        for (j, &(r, z, _)) in quarter.iter().enumerate() {
            ids[i][j] = add(point(at([r * cx, r * cy, z])));
        }
    }
    ids[8] = ids[0].clone();
    let refs = |row: &[usize]| row.iter().map(|k| format!("#{k}")).collect::<Vec<_>>().join(",");
    let weights = |wu: f64| quarter.iter().map(|&(_, _, wv)| format!("{:.17}", wu * wv)).collect::<Vec<_>>().join(",");
    let net = ids.iter().map(|row| format!("({})", refs(row))).collect::<Vec<_>>().join(",");
    let net_w = round.iter().map(|&(_, _, wu)| format!("({})", weights(wu))).collect::<Vec<_>>().join(",");
    let surface = add(format!(
        "(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,2,({net}),.UNSPECIFIED.,.U.,.F.,.U.)B_SPLINE_SURFACE_WITH_KNOTS((3,2,2,2,3),(3,3),(0.,0.25,0.5,0.75,1.),(0.,1.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({net_w}))REPRESENTATION_ITEM('')SURFACE())"
    ));
    let (z_dir, x_dir) = (add(direction(towards([0.0, 0.0, 1.0]))), add(direction(towards([1.0, 0.0, 0.0]))));
    let mut placement = |height: f64| -> usize {
        let centre = add(point(at([0.0, 0.0, height])));
        add(format!("AXIS2_PLACEMENT_3D('',#{centre},#{z_dir},#{x_dir})"))
    };
    let (low, high) = (placement(0.0), placement(2.0));
    let (bottom_circle, top_circle) = (add(format!("CIRCLE('',#{low},3.)")), add(format!("CIRCLE('',#{high},1.)")));
    let (bottom_plane, top_plane) = (add(format!("PLANE('',#{low})")), add(format!("PLANE('',#{high})")));
    let (v_low, v_high) = (add(format!("VERTEX_POINT('',#{})", ids[0][0])), add(format!("VERTEX_POINT('',#{})", ids[0][2])));
    let bottom_edge = add(format!("EDGE_CURVE('',#{v_low},#{v_low},#{bottom_circle},.T.)"));
    let top_edge = add(format!("EDGE_CURVE('',#{v_high},#{v_high},#{top_circle},.T.)"));
    let meridian = add(format!(
        "(BOUNDED_CURVE()B_SPLINE_CURVE(2,({}),.UNSPECIFIED.,.F.,.U.)B_SPLINE_CURVE_WITH_KNOTS((3,3),(0.,1.),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({}))REPRESENTATION_ITEM(''))",
        refs(&ids[0]),
        weights(1.0)
    ));
    let ctx2 = add("(GEOMETRIC_REPRESENTATION_CONTEXT(2)PARAMETRIC_REPRESENTATION_CONTEXT()REPRESENTATION_CONTEXT('2D SPACE',''))".into());
    let mut pcurve = |u: f64| -> usize {
        let a = add(format!("CARTESIAN_POINT('',({u:.1},0.))"));
        let b = add(format!("CARTESIAN_POINT('',({u:.1},1.))"));
        let line = add(format!("B_SPLINE_CURVE_WITH_KNOTS('',1,(#{a},#{b}),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.)"));
        let rep = add(format!("DEFINITIONAL_REPRESENTATION('',(#{line}),#{ctx2})"));
        add(format!("PCURVE('',#{surface},#{rep})"))
    };
    let (p0, p1) = (pcurve(0.0), pcurve(1.0));
    let seam = add(format!("SEAM_CURVE('',#{meridian},(#{p0},#{p1}),.CURVE_3D.)"));
    let seam_edge = add(format!("EDGE_CURVE('',#{v_low},#{v_high},#{seam},.T.)"));
    // The fillet's loop runs round its parameter square: along the bottom circle, up the seam,
    // back along the top circle and down the seam.
    let fillet_loop = [(bottom_edge, true), (seam_edge, true), (top_edge, false), (seam_edge, false)]
        .map(|(e, forward)| add(format!("ORIENTED_EDGE('',*,*,#{e},{})", if forward { ".T." } else { ".F." })));
    let fillet_loop = add(format!("EDGE_LOOP('',({}))", refs(&fillet_loop)));
    let fillet_bound = add(format!("FACE_OUTER_BOUND('',#{fillet_loop},.T.)"));
    let fillet = add(format!("ADVANCED_FACE('',(#{fillet_bound}),#{surface},.T.)"));
    let mut disk = |edge: usize, plane: usize, up: bool| -> usize {
        let used = add(format!("ORIENTED_EDGE('',*,*,#{edge},{})", if up { ".T." } else { ".F." }));
        let edge_loop = add(format!("EDGE_LOOP('',(#{used}))"));
        let bound = add(format!("FACE_OUTER_BOUND('',#{edge_loop},.T.)"));
        add(format!("ADVANCED_FACE('',(#{bound}),#{plane},{})", if up { ".T." } else { ".F." }))
    };
    let (bottom, top) = (disk(bottom_edge, bottom_plane, false), disk(top_edge, top_plane, true));
    let shell = add(format!("CLOSED_SHELL('',(#{fillet},#{bottom},#{top}))"));
    let solid = add(format!("MANIFOLD_SOLID_BREP('cap',#{shell})"));
    let u1 = add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))".into());
    let u2 = add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))".into());
    let u3 = add("(NAMED_UNIT(*)SOLID_ANGLE_UNIT()SI_UNIT($,.STERADIAN.))".into());
    let unc = add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(4.E-5),#{u1},'distance_accuracy_value','confusion accuracy')"));
    let ctx = add(format!(
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{u1},#{u2},#{u3}))REPRESENTATION_CONTEXT('c','3D'))"
    ));
    add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('cap',(#{solid}),#{ctx})"));
    let body: String = lines.iter().enumerate().map(|(i, s)| format!("#{}={s};\n", i + 1)).collect();
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('t'),'2;1');\nFILE_NAME('t.step','2026-01-01T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{body}ENDSEC;\nEND-ISO-10303-21;\n"
    )
}

/// #30704: a spindle-torus fillet (major radius 1 < minor radius 2) written as a closed rational
/// B-spline face, the kind the 80-hole plate's fillets are, reads back with the file's own
/// topology, three faces, three edges and two vertices, in the body and in the kernel's record,
/// however it is turned or wherever it sits, and with its volume and area. A spindle torus is
/// read as a general revolution, not a torus; before, that revolution started on a half-plane
/// fixed by the axis alone, so seam completion cut the fillet a second time where it crossed
/// that half-plane (one more edge and vertex each, as on the plate's 80 fillets).
///
/// The solid is the quarter circle z = 2 sin t, ρ = 1 + 2 cos t (t from 0 to π/2) turned about
/// the axis, between the planes z = 0 and z = 2. Its volume is π ∫ ρ² dz over z in [0, 2] with
/// ρ = 1 + √(4 − z²): π ∫ (5 − z² + 2√(4 − z²)) dz = π (10 − 8/3) + 2π · π = 22π/3 + 2π², the
/// last integral a quarter of the disk of radius 2. Its area is the fillet's ∫ 2πρ · 2 dt =
/// 4π (π/2 + 2) = 2π² + 8π plus the disks' 9π and π: 2π² + 18π. Only the outer part of the
/// spindle torus is used (t ≤ π/2 < 2π/3, where the tube crosses the axis), so no part of the
/// solid is counted twice.
#[test]
fn a_spindle_torus_fillet_keeps_the_files_edges_and_vertices() {
    use std::f64::consts::PI;
    let (volume, area) = (22.0 * PI / 3.0 + 2.0 * PI * PI, 2.0 * PI * PI + 18.0 * PI);
    let s2 = std::f64::consts::FRAC_1_SQRT_2;
    let none = [0.0; 3];
    let issue = [[0.6, -0.224, 0.768], [0.8, 0.168, -0.576], [0.0, 0.96, 0.28]];
    let cases = [
        ("as built", [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], none),
        ("seam turned 45°", [[s2, -s2, 0.0], [s2, s2, 0.0], [0.0, 0.0, 1.0]], none),
        ("the issue's turn", issue, none),
        ("the issue's turn, moved far out", issue, [1.0e5, -2.0e5, 5.0e4]),
    ];
    for (name, turn, shift) in cases {
        let imported = step_import(&spindle_fillet_cap_file(turn, shift)).unwrap();
        assert_eq!(imported.bodies.len(), 1, "{name}: {:?}", imported.warnings);
        let body = &imported.bodies[0];
        assert!(body.closed && body.refused.is_none(), "{name}: {:?}", imported.warnings);
        let m = measure(&body.body).unwrap();
        let record = body.body.record();
        let kernel = (record.faces.len(), record.edges.len(), record.vertices.len());
        assert_eq!((m.faces, m.edges, m.vertices, kernel), (3, 3, 2, (3, 3, 2)), "{name}: {:?}", imported.warnings);
        assert!(rel(m.volume, volume) < 1e-9, "{name}: volume {} against {volume}", m.volume);
        assert!(rel(m.area, area) < 1e-9, "{name}: area {} against {area}", m.area);
    }
}

/// Oracle `77-fillet-variable-linear`: a linear variable fillet (2 → 5 mm along a 40 mm box edge)
/// exports as a rational B-spline surface whose exact support is a tilted cone trimmed obliquely by
/// the `x = 0` and `x = 40` end planes. Re-importing it recognises the cone cleanly with zero
/// raised-edge warnings because the cone's linear height (`v`) form widens to cover the smooth
/// cubic pcurve's control polygon at the `x = 0` arc's minimum height instead of shifting its joint.
#[test]
fn variable_linear_fillet_step_roundtrip_recognises_cone_without_raising_edges() {
    let bx = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let part = crate::fillet_variable(&bx, Vec3::new(20.0, 0.0, 20.0), Vec3::new(0.0, 0.0, 20.0), 2.0, 5.0).unwrap();
    let orig_vol = measure(&part).unwrap().volume;
    let step =
        crate::step_export_bodies(&[crate::ExportBody { name: "Part".into(), body: &part, color: None }], &crate::StepHeader::default()).unwrap();
    let imp = step_import(&step).unwrap();
    assert!(imp.warnings.is_empty(), "expected clean round-trip, got warnings: {:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    let back = &imp.bodies[0].body;
    assert!(back.validity().is_empty(), "{:?}", back.validity());
    assert_eq!(back.face_count(), 7);
    let cone_faces = (0..back.face_count())
        .filter(|&fi| matches!(crate::face_surface_kind(back, fi), crate::FaceSurfaceKind::Analytic(crate::FaceSurface::Cone { .. })))
        .count();
    assert_eq!(cone_faces, 1, "variable linear fillet face should be recognised as a cone");
    let back_vol = measure(back).unwrap().volume;
    assert!((back_vol - orig_vol).abs() <= 1e-6 * orig_vol, "volume drift: {back_vol} vs {orig_vol}");
}

/// STEP text written entity by entity for the import benchmarks: shells of planes and extruded
/// cubic B-splines, every face's normal out of its material (a void is its shell written `.F.`).
#[derive(Default)]
struct Synthetic {
    text: String,
    next: u64,
}

impl Synthetic {
    fn add(&mut self, body: impl std::fmt::Display) -> u64 {
        use std::fmt::Write as _;
        self.next += 1;
        let _ = writeln!(self.text, "#{}={body};", self.next);
        self.next
    }

    fn point(&mut self, p: [f64; 3]) -> u64 {
        self.add(format_args!("CARTESIAN_POINT('',({:.9},{:.9},{:.9}))", p[0], p[1], p[2]))
    }

    fn direction(&mut self, d: [f64; 3]) -> u64 {
        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        self.add(format_args!("DIRECTION('',({:.12},{:.12},{:.12}))", d[0] / l, d[1] / l, d[2] / l))
    }

    fn plane(&mut self, at: [f64; 3], normal: [f64; 3], x: [f64; 3]) -> u64 {
        let (o, z, x) = (self.point(at), self.direction(normal), self.direction(x));
        let frame = self.add(format_args!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"));
        self.add(format_args!("PLANE('',#{frame})"))
    }

    fn vertex(&mut self, p: [f64; 3]) -> u64 {
        let p = self.point(p);
        self.add(format_args!("VERTEX_POINT('',#{p})"))
    }

    fn line_edge(&mut self, (va, pa): (u64, [f64; 3]), (vb, pb): (u64, [f64; 3])) -> u64 {
        let d = self.direction([pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]]);
        let v = self.add(format_args!("VECTOR('',#{d},1.)"));
        let o = self.point(pa);
        let l = self.add(format_args!("LINE('',#{o},#{v})"));
        self.add(format_args!("EDGE_CURVE('',#{va},#{vb},#{l},.T.)"))
    }

    /// A clamped cubic B-spline through `poles` as its control points, uniform knots.
    fn spline(&mut self, poles: &[[f64; 3]]) -> u64 {
        let ps: Vec<String> = poles.iter().map(|p| format!("#{}", self.point(*p))).collect();
        let spans = poles.len() - 3;
        let mults: Vec<String> = (0..=spans).map(|i| if i == 0 || i == spans { "4" } else { "1" }.to_string()).collect();
        let knots: Vec<String> = (0..=spans).map(|i| format!("{i}.")).collect();
        self.add(format_args!(
            "B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.)",
            ps.join(","),
            mults.join(","),
            knots.join(",")
        ))
    }

    fn face(&mut self, uses: &[(u64, bool)], surface: u64) -> u64 {
        let oes: Vec<String> = uses
            .iter()
            .map(|(e, forward)| format!("#{}", self.add(format_args!("ORIENTED_EDGE('',*,*,#{e},{})", if *forward { ".T." } else { ".F." }))))
            .collect();
        let l = self.add(format_args!("EDGE_LOOP('',({}))", oes.join(",")));
        let b = self.add(format_args!("FACE_OUTER_BOUND('',#{l},.T.)"));
        self.add(format_args!("ADVANCED_FACE('',(#{b}),#{surface},.T.)"))
    }

    /// A closed shell over `sides` pieces round (`cx`, `cy`) from `z0` to `z1`: each side a plane
    /// (`poles` 0) or an extruded cubic B-spline of `poles` control points, its outline `radius`
    /// out with `waves` waves of a tenth of it.
    fn prism(&mut self, [cx, cy]: [f64; 2], radius: f64, sides: usize, poles: usize, waves: f64, [z0, z1]: [f64; 2]) -> u64 {
        let at = |t: f64, z: f64| {
            let r = radius * (1.0 + 0.1 * (waves * t).det_sin());
            [cx + r * t.det_cos(), cy + r * t.det_sin(), z]
        };
        let corner = |i: usize| std::f64::consts::TAU * i as f64 / sides as f64;
        let bottom: Vec<(u64, [f64; 3])> = (0..sides).map(|i| (self.vertex(at(corner(i), z0)), at(corner(i), z0))).collect();
        let top: Vec<(u64, [f64; 3])> = (0..sides).map(|i| (self.vertex(at(corner(i), z1)), at(corner(i), z1))).collect();
        let ring = |s: &mut Self, ends: &[(u64, [f64; 3])], z: f64| -> Vec<(u64, Option<u64>)> {
            (0..sides)
                .map(|i| {
                    let (a, b) = (ends[i], ends[(i + 1) % sides]);
                    if poles == 0 {
                        (s.line_edge(a, b), None)
                    } else {
                        let pts: Vec<[f64; 3]> =
                            (0..poles).map(|m| at(corner(i) + (corner(i + 1) - corner(i)) * m as f64 / (poles - 1) as f64, z)).collect();
                        let c = s.spline(&pts);
                        (s.add(format_args!("EDGE_CURVE('',#{},#{},#{c},.T.)", a.0, b.0)), Some(c))
                    }
                })
                .collect()
        };
        let low = ring(self, &bottom, z0);
        let high = ring(self, &top, z1);
        let up: Vec<u64> = (0..sides).map(|i| self.line_edge(bottom[i], top[i])).collect();
        let mut faces = Vec::new();
        for i in 0..sides {
            let j = (i + 1) % sides;
            let surface = match low[i].1 {
                Some(c) => {
                    let d = self.direction([0.0, 0.0, 1.0]);
                    let v = self.add(format_args!("VECTOR('',#{d},{:.9})", z1 - z0));
                    self.add(format_args!("SURFACE_OF_LINEAR_EXTRUSION('',#{c},#{v})"))
                }
                None => {
                    let (p, q) = (bottom[i].1, bottom[j].1);
                    let mid = [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1]), z0];
                    self.plane(mid, [q[1] - p[1], p[0] - q[0], 0.0], [0.0, 0.0, 1.0])
                }
            };
            faces.push(self.face(&[(low[i].0, true), (up[j], true), (high[i].0, false), (up[i], false)], surface));
        }
        let lid = self.plane([cx, cy, z1], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let uses: Vec<(u64, bool)> = high.iter().map(|e| (e.0, true)).collect();
        faces.push(self.face(&uses, lid));
        let floor = self.plane([cx, cy, z0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        let uses: Vec<(u64, bool)> = low.iter().rev().map(|e| (e.0, false)).collect();
        faces.push(self.face(&uses, floor));
        let list: Vec<String> = faces.iter().map(|f| format!("#{f}")).collect();
        self.add(format_args!("CLOSED_SHELL('',({}))", list.join(",")))
    }

    /// A solid with `n` × `n` cavities 10 mm apart: its outer shell a prism of `outer` sides and
    /// control points per side, `n` × 10 mm out from the grid's middle; each cavity one of
    /// `cavity`'s, 3 mm out ([`Synthetic::prism`]; 0 control points for planes).
    fn voided_block(&mut self, at: [f64; 2], n: usize, outer: [usize; 2], cavity: [usize; 2]) -> u64 {
        let size = 10.0 * n as f64;
        let shell = self.prism([at[0] + 0.5 * size, at[1] + 0.5 * size], size, outer[0], outer[1], 11.0, [0.0, 20.0]);
        let mut voids = Vec::new();
        for i in 0..n {
            for j in 0..n {
                let centre = [at[0] + 10.0 * (i as f64 + 0.5), at[1] + 10.0 * (j as f64 + 0.5)];
                let inner = self.prism(centre, 3.0, cavity[0], cavity[1], 7.0, [5.0, 15.0]);
                voids.push(format!("#{}", self.add(format_args!("ORIENTED_CLOSED_SHELL('',*,#{inner},.F.)"))));
            }
        }
        self.add(format_args!("BREP_WITH_VOIDS('',#{shell},({}))", voids.join(",")))
    }

    /// A clamped B-spline curve of `degree` on `poles`, uniform knots.
    fn spline_of_degree(&mut self, poles: &[[f64; 3]], degree: usize) -> u64 {
        let ps: Vec<String> = poles.iter().map(|p| format!("#{}", self.point(*p))).collect();
        let (mults, knots) = Self::clamped_knots(poles.len(), degree);
        self.add(format_args!("B_SPLINE_CURVE_WITH_KNOTS('',{degree},({}),.UNSPECIFIED.,.F.,.F.,({mults}),({knots}),.UNSPECIFIED.)", ps.join(",")))
    }

    /// A clamped uniform knot vector over `count` control points of `degree`, as STEP writes it:
    /// its multiplicities and its distinct knots.
    fn clamped_knots(count: usize, degree: usize) -> (String, String) {
        let spans = count - degree;
        let mults: Vec<String> = (0..=spans).map(|i| if i == 0 || i == spans { degree + 1 } else { 1 }.to_string()).collect();
        let knots: Vec<String> = (0..=spans).map(|i| format!("{i}.")).collect();
        (mults.join(","), knots.join(","))
    }

    /// A block `length` x 10 x 10 mm from the origin whose top is one B-spline surface of
    /// `poles` x 2 control points (`degree` along x, 1 across), its poles a millimetre apart
    /// along x at height `top(x)`; the other five faces planes, the top's two long edges
    /// B-spline curves on its poles. `length` is `poles - 1`.
    fn spline_lid_block(&mut self, poles: usize, degree: usize, top: impl Fn(f64) -> f64) -> u64 {
        let length = (poles - 1) as f64;
        let (z0, z1) = (top(0.0), top(length));
        let corners = [[0.0, 0.0, 0.0], [length, 0.0, 0.0], [length, 10.0, 0.0], [0.0, 10.0, 0.0]];
        let lids = [[0.0, 0.0, z0], [length, 0.0, z1], [length, 10.0, z1], [0.0, 10.0, z0]];
        let low: Vec<(u64, [f64; 3])> = corners.iter().map(|p| (self.vertex(*p), *p)).collect();
        let high: Vec<(u64, [f64; 3])> = lids.iter().map(|p| (self.vertex(*p), *p)).collect();
        let [a, b, c, d] = [low[0], low[1], low[2], low[3]];
        let [ta, tb, tc, td] = [high[0], high[1], high[2], high[3]];
        let row = |y: f64| -> Vec<[f64; 3]> { (0..poles).map(|i| [i as f64, y, top(i as f64)]).collect() };
        let (front_poles, back_poles) = (row(0.0), row(10.0));
        let front_curve = self.spline_of_degree(&front_poles, degree);
        let back_curve = self.spline_of_degree(&back_poles, degree);
        let front = self.add(format_args!("EDGE_CURVE('',#{},#{},#{front_curve},.T.)", ta.0, tb.0));
        let back = self.add(format_args!("EDGE_CURVE('',#{},#{},#{back_curve},.T.)", td.0, tc.0));
        let (ab, bc, dc, da) = (self.line_edge(a, b), self.line_edge(b, c), self.line_edge(d, c), self.line_edge(d, a));
        let (a_up, b_up, c_up, d_up) = (self.line_edge(a, ta), self.line_edge(b, tb), self.line_edge(c, tc), self.line_edge(d, td));
        let (top_left, top_right) = (self.line_edge(ta, td), self.line_edge(tb, tc));
        let ids = |s: &mut Self, ps: &[[f64; 3]]| -> Vec<String> { ps.iter().map(|p| format!("#{}", s.point(*p))).collect() };
        let rows: Vec<String> = ids(self, &front_poles).iter().zip(ids(self, &back_poles)).map(|(f, k)| format!("({f},{k})")).collect();
        let (mults, knots) = Self::clamped_knots(poles, degree);
        let lid = self.add(format_args!(
            "B_SPLINE_SURFACE_WITH_KNOTS('',{degree},1,({}),.UNSPECIFIED.,.F.,.F.,.F.,({mults}),(2,2),({knots}),(0.,1.),.UNSPECIFIED.)",
            rows.join(",")
        ));
        let mut faces = vec![self.face(&[(front, true), (top_right, true), (back, false), (top_left, false)], lid)];
        let floor = self.plane([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        faces.push(self.face(&[(da, false), (dc, true), (bc, false), (ab, false)], floor));
        let near = self.plane([0.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
        faces.push(self.face(&[(ab, true), (b_up, true), (front, false), (a_up, false)], near));
        let far = self.plane([0.0, 10.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        faces.push(self.face(&[(d_up, true), (back, true), (c_up, false), (dc, false)], far));
        let left = self.plane([0.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        faces.push(self.face(&[(a_up, true), (top_left, true), (d_up, false), (da, true)], left));
        let right = self.plane([length, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        faces.push(self.face(&[(bc, true), (c_up, true), (top_right, false), (b_up, false)], right));
        let list: Vec<String> = faces.iter().map(|f| format!("#{f}")).collect();
        let shell = self.add(format_args!("CLOSED_SHELL('',({}))", list.join(",")));
        self.add(format_args!("MANIFOLD_SOLID_BREP('spline lid',#{shell})"))
    }

    /// A block 100 x 50 mm from the origin under the top z = 10 + 0.003 x², written as one
    /// B-spline surface (degree 2 along x, 1 across, 3 x 2 control points) split into two faces by
    /// one edge from (0, y₀) to (100, y₁) across it: a clamped uniform cubic B-spline of `poles`
    /// control points with x(t) = t and z(t) = 10 + 0.003 t² exactly (control x the Greville
    /// abscissae, control z the blossom of t²), so it lies on the top, and y(t) the spline on
    /// 25 + 10 sin(2π · 2 x / 100) at those abscissae, so its trim on the top is curved. The
    /// bottom and the four walls are planes; the top's edges at y = 0 and 50 quadratic Béziers.
    fn split_top_block(&mut self, poles: usize) -> u64 {
        self.rippled_split_top_block(poles, 0.0)
    }

    /// [`Self::split_top_block`] with every other control point of the splitting edge moved
    /// `ripple` along y. The top runs straight along y, so the edge still lies on it.
    fn rippled_split_top_block(&mut self, poles: usize, ripple: f64) -> u64 {
        let (l, w, h, c) = (100.0_f64, 50.0_f64, 10.0_f64, 0.003_f64);
        let top = |x: f64| h + c * x * x;
        let spans = poles - 3;
        let knot = |i: usize| l * (i.saturating_sub(3).min(spans)) as f64 / spans as f64;
        let wavy: Vec<[f64; 3]> = (0..poles)
            .map(|i| {
                let (a, b, k) = (knot(i + 1), knot(i + 2), knot(i + 3));
                let (x, x2) = ((a + b + k) / 3.0, (a * b + a * k + b * k) / 3.0);
                let side = if i % 2 == 0 { 0.0 } else { ripple };
                [x, 25.0 + 10.0 * (2.0 * std::f64::consts::TAU * x / l).det_sin() + side, h + c * x2]
            })
            .collect();
        let (p, q) = ([0.0, wavy[0][1], top(0.0)], [l, wavy[poles - 1][1], top(l)]);
        let pts = [
            [0.0, 0.0, 0.0],
            [l, 0.0, 0.0],
            [l, w, 0.0],
            [0.0, w, 0.0],
            [0.0, 0.0, top(0.0)],
            [l, 0.0, top(l)],
            [l, w, top(l)],
            [0.0, w, top(0.0)],
            p,
            q,
        ];
        let v: Vec<(u64, [f64; 3])> = pts.iter().map(|p| (self.vertex(*p), *p)).collect();
        let [a0, b0, c0, d0, a, b, cc, d, p, q] = [v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8], v[9]];
        let (a0b0, b0c0, c0d0, d0a0) = (self.line_edge(a0, b0), self.line_edge(b0, c0), self.line_edge(c0, d0), self.line_edge(d0, a0));
        let (a0a, b0b, c0c, d0d) = (self.line_edge(a0, a), self.line_edge(b0, b), self.line_edge(c0, cc), self.line_edge(d0, d));
        let (bq, qc, dp, pa) = (self.line_edge(b, q), self.line_edge(q, cc), self.line_edge(d, p), self.line_edge(p, a));
        let parabola = |s: &mut Self, (va, pa): (u64, [f64; 3]), (vb, _): (u64, [f64; 3])| {
            let y = pa[1];
            let curve = s.spline_of_degree(&[[0.0, y, h], [l / 2.0, y, h], [l, y, top(l)]], 2);
            s.add(format_args!("EDGE_CURVE('',#{va},#{vb},#{curve},.T.)"))
        };
        let (ab, dc) = (parabola(self, a, b), parabola(self, d, cc));
        let wavy_curve = self.spline_of_degree(&wavy, 3);
        let pq = self.add(format_args!("EDGE_CURVE('',#{},#{},#{wavy_curve},.T.)", p.0, q.0));
        let net = [[0.0, 0.0, h], [0.0, w, h], [l / 2.0, 0.0, h], [l / 2.0, w, h], [l, 0.0, top(l)], [l, w, top(l)]].map(|p| self.point(p));
        let lid = self.add(format_args!(
            "B_SPLINE_SURFACE_WITH_KNOTS('',2,1,((#{},#{}),(#{},#{}),(#{},#{})),.UNSPECIFIED.,.F.,.F.,.F.,(3,3),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)",
            net[0], net[1], net[2], net[3], net[4], net[5]
        ));
        let mut faces = vec![
            self.face(&[(bq, true), (pq, false), (pa, true), (ab, true)], lid),
            self.face(&[(dp, true), (pq, true), (qc, true), (dc, false)], lid),
        ];
        let floor = self.plane(a0.1, [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        faces.push(self.face(&[(d0a0, false), (c0d0, false), (b0c0, false), (a0b0, false)], floor));
        let front = self.plane(a0.1, [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
        faces.push(self.face(&[(a0b0, true), (b0b, true), (ab, false), (a0a, false)], front));
        let back = self.plane(d0.1, [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]);
        faces.push(self.face(&[(d0d, true), (dc, true), (c0c, false), (c0d0, true)], back));
        let left = self.plane(a0.1, [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
        faces.push(self.face(&[(a0a, true), (pa, false), (dp, false), (d0d, false), (d0a0, true)], left));
        let right = self.plane(b0.1, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        faces.push(self.face(&[(b0c0, true), (c0c, true), (qc, false), (bq, false), (b0b, false)], right));
        let list: Vec<String> = faces.iter().map(|f| format!("#{f}")).collect();
        let shell = self.add(format_args!("CLOSED_SHELL('',({}))", list.join(",")));
        self.add(format_args!("MANIFOLD_SOLID_BREP('split top',#{shell})"))
    }

    /// Like [`Self::split_top_block`], but the splitting edge is a rational cubic B-spline of
    /// `3 * spans + 1` control points (C0 Bézier spans with alternating Möbius weights
    /// `[1, α, α², α³]` / `[α³, α², α, 1]`, which reparameterise each span without moving it off
    /// the top surface z = 10 + 0.003 x²). `spans = 1_728` gives 5,185 control points (#28105).
    fn rational_split_top_block(&mut self, spans: usize) -> u64 {
        let (l, w, h, c) = (100.0_f64, 50.0_f64, 10.0_f64, 0.003_f64);
        let top = |x: f64| h + c * x * x;
        let alpha = 1.2_f64;
        let even_w = [1.0, alpha, alpha * alpha, alpha * alpha * alpha];
        let odd_w = [even_w[3], even_w[2], even_w[1], even_w[0]];
        let mut poles = Vec::with_capacity(3 * spans + 1);
        let mut weights = Vec::with_capacity(3 * spans + 1);
        for k in 0..spans {
            let (a, b) = (l * k as f64 / spans as f64, l * (k + 1) as f64 / spans as f64);
            let xs = [a, (2.0 * a + b) / 3.0, (a + 2.0 * b) / 3.0, b];
            let x2s = [a * a, (a * a + 2.0 * a * b) / 3.0, (2.0 * a * b + b * b) / 3.0, b * b];
            let ws = if k % 2 == 0 { even_w } else { odd_w };
            let start = usize::from(k > 0);
            for j in start..4 {
                let x = xs[j];
                poles.push([x, 25.0 + 10.0 * (2.0 * std::f64::consts::TAU * x / l).det_sin(), h + c * x2s[j]]);
                weights.push(ws[j]);
            }
        }
        let (p, q) = ([0.0, poles[0][1], top(0.0)], [l, poles[poles.len() - 1][1], top(l)]);
        let pts = [
            [0.0, 0.0, 0.0],
            [l, 0.0, 0.0],
            [l, w, 0.0],
            [0.0, w, 0.0],
            [0.0, 0.0, top(0.0)],
            [l, 0.0, top(l)],
            [l, w, top(l)],
            [0.0, w, top(0.0)],
            p,
            q,
        ];
        let v: Vec<(u64, [f64; 3])> = pts.iter().map(|p| (self.vertex(*p), *p)).collect();
        let [a0, b0, c0, d0, a, b, cc, d, p, q] = [v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8], v[9]];
        let (a0b0, b0c0, c0d0, d0a0) = (self.line_edge(a0, b0), self.line_edge(b0, c0), self.line_edge(c0, d0), self.line_edge(d0, a0));
        let (a0a, b0b, c0c, d0d) = (self.line_edge(a0, a), self.line_edge(b0, b), self.line_edge(c0, cc), self.line_edge(d0, d));
        let (bq, qc, dp, pa) = (self.line_edge(b, q), self.line_edge(q, cc), self.line_edge(d, p), self.line_edge(p, a));
        let parabola = |s: &mut Self, (va, pa): (u64, [f64; 3]), (vb, _): (u64, [f64; 3])| {
            let y = pa[1];
            let curve = s.spline_of_degree(&[[0.0, y, h], [l / 2.0, y, h], [l, y, top(l)]], 2);
            s.add(format_args!("EDGE_CURVE('',#{va},#{vb},#{curve},.T.)"))
        };
        let (ab, dc) = (parabola(self, a, b), parabola(self, d, cc));
        let ps: Vec<String> = poles.iter().map(|pt| format!("#{}", self.point(*pt))).collect();
        let mults: Vec<String> = (0..=spans).map(|i| if i == 0 || i == spans { "4" } else { "3" }.to_string()).collect();
        let knots: Vec<String> = (0..=spans).map(|i| format!("{i}.")).collect();
        let ws: Vec<String> = weights.iter().map(|weight| format!("{weight:.16}")).collect();
        let wavy_curve = self.add(format_args!(
            "(BOUNDED_CURVE()B_SPLINE_CURVE(3,({}),.UNSPECIFIED.,.F.,.F.)B_SPLINE_CURVE_WITH_KNOTS(({}),({}),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({}))REPRESENTATION_ITEM(''))",
            ps.join(","),
            mults.join(","),
            knots.join(","),
            ws.join(","),
        ));
        let pq = self.add(format_args!("EDGE_CURVE('',#{},#{},#{wavy_curve},.T.)", p.0, q.0));
        let net = [[0.0, 0.0, h], [0.0, w, h], [l / 2.0, 0.0, h], [l / 2.0, w, h], [l, 0.0, top(l)], [l, w, top(l)]].map(|p| self.point(p));
        let lid = self.add(format_args!(
            "B_SPLINE_SURFACE_WITH_KNOTS('',2,1,((#{},#{}),(#{},#{}),(#{},#{})),.UNSPECIFIED.,.F.,.F.,.F.,(3,3),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)",
            net[0], net[1], net[2], net[3], net[4], net[5]
        ));
        let mut faces = vec![
            self.face(&[(bq, true), (pq, false), (pa, true), (ab, true)], lid),
            self.face(&[(dp, true), (pq, true), (qc, true), (dc, false)], lid),
        ];
        let floor = self.plane(a0.1, [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        faces.push(self.face(&[(d0a0, false), (c0d0, false), (b0c0, false), (a0b0, false)], floor));
        let front = self.plane(a0.1, [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
        faces.push(self.face(&[(a0b0, true), (b0b, true), (ab, false), (a0a, false)], front));
        let back = self.plane(d0.1, [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]);
        faces.push(self.face(&[(d0d, true), (dc, true), (c0c, false), (c0d0, true)], back));
        let left = self.plane(a0.1, [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
        faces.push(self.face(&[(a0a, true), (pa, false), (dp, false), (d0d, false), (d0a0, true)], left));
        let right = self.plane(b0.1, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        faces.push(self.face(&[(b0c0, true), (c0c, true), (qc, false), (bq, false), (b0b, false)], right));
        let list: Vec<String> = faces.iter().map(|f| format!("#{f}")).collect();
        let shell = self.add(format_args!("CLOSED_SHELL('',({}))", list.join(",")));
        self.add(format_args!("MANIFOLD_SOLID_BREP('rational split top',#{shell})"))
    }

    /// The file: every item in one shape representation, in millimetres.
    fn file(mut self, items: &[u64]) -> String {
        let l = self.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        let a = self.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
        let s = self.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())");
        let u = self.add(format_args!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-05),#{l},'distance_accuracy_value','')"));
        let c = self.add(format_args!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{u}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{l},#{a},#{s}))REPRESENTATION_CONTEXT('',''))"
        ));
        let list: Vec<String> = items.iter().map(|i| format!("#{i}")).collect();
        self.add(format_args!("ADVANCED_BREP_SHAPE_REPRESENTATION('',({}),#{c})", list.join(",")));
        format!(
            "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('synthetic','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;\nDATA;\n{}ENDSEC;\nEND-ISO-10303-21;\n",
            self.text
        )
    }
}

/// The stepped block of #25731 at an uncertainty of 1e-5 mm, written by the issue's CC0 script
/// (`tests/step-regressions/README.md`): the section (0,0) (10,0) (10,2) (5,2) (5,1) (0,1) in
/// (y, z), extruded from x = 0 to 10, 15 mm² × 10 = 150 mm³. `stepped_block_plain.step` has one
/// plain edge where the step face (y = 5) meets the lower top face (z = 1); in the lens files,
/// between x = 4.9999 and 5, that edge is two edges between the same two vertices, a line the top
/// face uses and an arc of radius R (in y = 5, over the top) the step face uses, and a face of the
/// plane y = 5 between them: R = 0.8128 in `stepped_block_lens.step`, and in
/// `stepped_block_wide_lens.step` R = (h² + s²) / 2s = 7.25e-5 for a sagitta s = 2e-5 over the
/// half chord h = 5e-5.
const STEPPED_BLOCK_PLAIN: &str = include_str!("../../../../tests/step-regressions/stepped_block_plain.step");
const STEPPED_BLOCK_LENS: &str = include_str!("../../../../tests/step-regressions/stepped_block_lens.step");
const STEPPED_BLOCK_WIDE_LENS: &str = include_str!("../../../../tests/step-regressions/stepped_block_wide_lens.step");

/// #25731: a face between two edges on the same two vertices that lie within the file's
/// uncertainty of each other (the arc bulges R − √(R² − h²) = 1.54e-9 mm off the line, h the
/// half chord of 5e-5) imported as it was, and SMLib's check failed it (Face tests #33, #34), so
/// every split of the body failed. It is left out as the file is read: the body is the plain
/// block's, 8 faces and 150 mm³, its check passes, and it splits at y = 5 (into 5 × 1 × 10 = 50
/// and 5 × 2 × 10 = 100 mm³), y = 2.5 (25 and 125), x = 2 (15 × 2 = 30 and 15 × 8 = 120),
/// z = 1.5 (10 × 1.5 − 5 × 0.5 = 12.5 mm² × 10 = 125, and 25) and x = 4.99995, across the lens
/// (15 × 4.99995 = 74.99925 and 15 × 5.00005 = 75.00075), as the plain block does. An arc bulging
/// 2e-5, twice the uncertainty, bounds a face the check takes, and it is kept.
#[test]
fn a_face_between_two_coincident_edges_imports_as_the_plain_block_and_splits() {
    let splits: [(Vec3, Vec3, [f64; 2]); 5] = [
        (Vec3::new(0.0, 5.0, 0.0), Vec3::Y, [50.0, 100.0]),
        (Vec3::new(0.0, 2.5, 0.0), Vec3::Y, [25.0, 125.0]),
        (Vec3::new(2.0, 0.0, 0.0), Vec3::X, [30.0, 120.0]),
        (Vec3::new(0.0, 0.0, 1.5), Vec3::Z, [25.0, 125.0]),
        (Vec3::new(4.99995, 0.0, 0.0), Vec3::X, [74.99925, 75.00075]),
    ];
    for (what, text) in [("plain", STEPPED_BLOCK_PLAIN), ("lens", STEPPED_BLOCK_LENS)] {
        let imp = step_import(text).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
        let body = &imp.bodies[0].body;
        let m = measure(body).unwrap();
        assert_eq!(m.faces, 8, "{what}: {:?}", imp.warnings);
        assert!((m.volume - 150.0).abs() < 1e-9, "{what}: {}", m.volume);
        assert_eq!(crate::validation::failing_check(body).unwrap(), crate::validation::Checked::Passed, "{what}");
        for (origin, normal, expected) in &splits {
            let parts =
                crate::split_by_plane(body, &Plane::from_normal(*origin, *normal).unwrap()).unwrap_or_else(|e| panic!("{what} at {origin:?}: {e}"));
            let mut volumes: Vec<f64> = parts.iter().map(|p| measure(p).unwrap().volume).collect();
            volumes.sort_by(f64::total_cmp);
            assert_eq!(volumes.len(), 2, "{what} at {origin:?}");
            for (got, want) in volumes.iter().zip(expected) {
                assert!((got - want).abs() < 1e-9, "{what} at {origin:?}: {volumes:?} vs {expected:?}");
            }
        }
    }
    let wide = step_import(STEPPED_BLOCK_WIDE_LENS).unwrap();
    let body = &wide.bodies[0].body;
    assert_eq!(body.face_count(), 9, "{:?}", wide.warnings);
    assert_eq!(crate::validation::failing_check(body).unwrap(), crate::validation::Checked::Passed);
}

/// An import store held in memory, counting its reads and hits ([`super::store`]).
#[derive(Default)]
struct MemoryStore {
    entries: std::sync::Mutex<HashMap<String, Vec<u8>>>,
    reads: std::sync::atomic::AtomicUsize,
    hits: std::sync::atomic::AtomicUsize,
}

impl super::ImportStore for MemoryStore {
    fn identity(&self) -> &str {
        "tests"
    }

    fn read(&self, key: &str) -> Option<Vec<u8>> {
        use std::sync::atomic::Ordering;
        self.reads.fetch_add(1, Ordering::SeqCst);
        let found = self.entries.lock().unwrap().get(key).cloned();
        if found.is_some() {
            self.hits.fetch_add(1, Ordering::SeqCst);
        }
        found
    }

    fn write(&self, key: &str, bytes: &[u8]) {
        self.entries.lock().unwrap().insert(key.to_owned(), bytes.to_vec());
    }
}

impl MemoryStore {
    /// Wait (at most a minute) until `n` entries are kept: they are written on a thread of their
    /// own once the import's check ends.
    fn wait_for(&self, n: usize) {
        let start = std::time::Instant::now();
        while self.entries.lock().unwrap().len() < n {
            assert!(start.elapsed() < std::time::Duration::from_secs(60), "the checked import was not kept");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// Each body's native encoding, its other fields, and the rest of the import, for comparing two
/// reads of one file (the report without its checks, which are a run, not a result).
fn import_fingerprint(imp: &StepImport) -> serde_json::Value {
    use sha2::Digest as _;
    // Which bodies show one shared display (numbered as first seen), and where each places it.
    let mut shares: Vec<usize> = Vec::new();
    let bodies: Vec<serde_json::Value> = imp
        .bodies
        .iter()
        .map(|b| {
            let share = b.body.display_share().map(|(share, t)| {
                let n = shares.iter().position(|id| *id == share.id()).unwrap_or_else(|| {
                    shares.push(share.id());
                    shares.len() - 1
                });
                let original = format!("{:x}", sha2::Sha256::digest(crate::encode_native_body(share.original()).unwrap()));
                serde_json::json!([n, t.iter().flatten().map(|v| v.to_bits()).collect::<Vec<_>>(), original])
            });
            serde_json::json!({
                "share": share,
                "brep": format!("{:x}", sha2::Sha256::digest(crate::encode_native_body(&b.body).unwrap())),
                "source_item": b.source_item, "face_origin": b.face_origin, "name": b.name,
                "common_face_name": b.common_face_name, "color": b.color, "path": b.path, "instance": b.instance,
                "closed": b.closed, "file_faces": b.file_faces, "refused": b.refused, "hidden": b.hidden, "layer": b.layer,
                "faces": b.body.face_count(),
            })
        })
        .collect();
    serde_json::json!({
        "bodies": bodies, "tree": imp.tree, "warnings": imp.warnings, "report": imp.report,
        "schema": imp.schema, "system": imp.system, "preprocessor": imp.preprocessor, "description": imp.description,
    })
}

/// A kept import reads back as the import its check ended on: every body number for number (the
/// same native encoding and faces), the copies of a part still sharing one display, the same
/// tree, warnings and report, and no check left to run.
#[test]
fn a_kept_import_reads_back_as_the_checked_import() {
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 5.0)).unwrap();
    let post = cylinder(Vec3::new(40.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 4.0, 12.0).unwrap();
    let text = step_export(&[&block, &post], "kept").unwrap();
    // Two files: separate solids, and one part an assembly places twice, whose copies share
    // one display.
    for text in [text, two_instance_assembly()] {
        let read = step_import(&text).unwrap();
        let bytes = super::store::encode(&read).unwrap();
        let kept = super::store::decode(&bytes).unwrap();
        assert_eq!(import_fingerprint(&kept), import_fingerprint(&read));
        assert!(kept.report.checks.is_empty(), "nothing is left to check");
        // Kept again, it is the same bytes.
        assert_eq!(super::store::encode(&kept).unwrap(), bytes);
    }
    let shared = super::store::decode(&super::store::encode(&step_import(&two_instance_assembly()).unwrap()).unwrap()).unwrap();
    let (Some((a, _)), Some((b, _))) = (shared.bodies[0].body.display_share(), shared.bodies[1].body.display_share()) else {
        panic!("both kept instances share a display")
    };
    assert_eq!(a.id(), b.id(), "the copies still show one display");
    let bytes = super::store::encode(&step_import(&step_export(&[&block], "kept").unwrap()).unwrap()).unwrap();
    // Bytes cut short, or of another format, are no import.
    assert!(super::store::decode(&bytes[..bytes.len() - 1]).is_err());
    assert!(super::store::decode(b"SCSTEPI0").is_err());
}

/// A kept import keeps the material the file states for each body (#25169), so a design opened
/// from it gives its bodies their materials as after a fresh read; a body with none keeps none.
#[test]
fn a_kept_import_keeps_each_bodys_material() {
    let block = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0))
        .unwrap()
        .with_material(Some(crate::PhysicalMaterial { name: "Steel".into(), density: 7.85 }));
    let pin = cylinder(Vec3::new(40.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 2.0, 8.0).unwrap();
    let read = step_import(&step_export(&[&block, &pin], "kept materials").unwrap()).unwrap();
    let kept = super::store::decode(&super::store::encode(&read).unwrap()).unwrap();
    let materials = |imp: &StepImport| imp.bodies.iter().map(|b| b.material.clone()).collect::<Vec<_>>();
    assert_eq!(materials(&kept), vec![file_material("Steel", 7.85), None]);
    assert_eq!(materials(&kept), materials(&read));
}

/// A kept import keeps the names the file gives its colours, as a fresh read does: a body
/// colour's, with and without face colours beside it, and a face colour's; a colour with no name
/// keeps none (#33468). So do the parts its check healed.
#[test]
fn a_kept_import_keeps_the_names_of_the_files_colours() {
    let at = |x: f64| box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 10.0, 10.0, 10.0)).unwrap();
    let face = |face, color, name: Option<&str>| crate::FacePaint { face, color, opacity: 1.0, name: name.map(str::to_owned) };
    let paint = |name: Option<&str>, faces| Some(crate::Paint { opacity: 1.0, faces, name: name.map(str::to_owned), layer: None });
    let solid = at(0.0).with_color(Some([0.75, 0.25, 0.125])).with_paint(paint(Some("Brick red"), Vec::new()));
    let mixed = at(20.0)
        .with_color(Some([0.125, 0.25, 0.75]))
        .with_paint(paint(Some("Deep blue"), vec![face(1, [0.875, 0.75, 0.125], Some("Mustard")), face(4, [0.5, 0.5, 0.5], None)]));
    let plain = at(40.0);
    let read = step_import(&step_export(&[&solid, &mixed, &plain], "kept colours").unwrap()).unwrap();
    let paints = |imp: &StepImport| imp.bodies.iter().map(|b| b.body.paint().cloned()).collect::<Vec<_>>();
    let names = |paint: &Option<crate::Paint>| {
        let faces = paint.iter().flat_map(|p| &p.faces).map(|f| f.name.clone()).collect::<Vec<_>>();
        (paint.as_ref().and_then(|p| p.name.clone()), faces)
    };
    let fresh = paints(&read);
    assert_eq!(names(&fresh[0]), (Some("Brick red".into()), Vec::new()));
    assert_eq!(names(&fresh[1]).0, Some("Deep blue".into()));
    assert!(names(&fresh[1]).1.contains(&Some("Mustard".into())) && names(&fresh[1]).1.contains(&None), "{:?}", fresh[1]);
    assert_eq!(names(&fresh[2]), (None, Vec::new()));
    let bytes = super::store::encode(&read).unwrap();
    assert_eq!(paints(&super::store::decode(&bytes).unwrap()), fresh);
    assert_eq!(paints(&super::store::decode_serial(&bytes).unwrap()), fresh);

    let mut healed = read.clone();
    let heal = HealedBody { index: 1, body: read.bodies[1].body.clone(), face_origin: vec![11; 6], face_source: vec![0, 1, 2, 3, 4, 5] };
    healed.report.checks = ImportChecks::ended_for_tests(Vec::new(), vec![heal]);
    let kept = super::store::decode(&super::store::encode(&healed).unwrap()).unwrap();
    let heals = kept.report.checks.heals().expect("the healed part comes back");
    assert_eq!(heals.bodies()[0].body.paint().cloned(), fresh[1]);
}

/// solidcore#3653: what the import found of a part's record (SMLib's check of it, and the heals
/// tried on it that kept nothing) is kept with the import and comes back with it, so Repair Part
/// on a kept import takes it instead of running the same check and heals again.
#[test]
fn a_kept_import_comes_back_knowing_its_parts_check_and_heals() {
    let read = step_import(&lifted_bezier_block(2e-3)).unwrap();
    let _ = read.report.checks.wait();
    let body = &read.bodies[0].body;
    let check = crate::validation::known_check(body).expect("the import checked the part");
    assert!(check.failures > 0, "the lifted block fails the check");
    let kept = super::store::decode(&super::store::encode(&read).unwrap()).unwrap();
    let back = &kept.bodies[0].body;
    assert_eq!(crate::validation::known_check(back), Some(check));
    assert_eq!(crate::validation::tried(back), crate::validation::tried(body));
    assert_eq!(crate::validation::failing_check(back).unwrap(), crate::validation::failing_check(body).unwrap());
}

/// A solid whose faces are sewn because SMLib refuses it whole, and whose sewn body fails SMLib's
/// check, is one import however it is read: outside an evaluation (it was refused there, "no
/// bodies"), inside one under each mode (each feature left the check to its end, where it failed
/// the import), and kept, which sews nothing (it came back without a word of the check). It has
/// its twelve faces, and says it came in as surfaces and needs repair.
#[test]
fn a_solid_sewn_from_its_faces_is_the_same_import_however_it_is_read() {
    let text = include_str!("../../../../tests/step-regressions/two_prisms_overlapping_at_an_edge.step");
    let read = step_import(text).unwrap();
    assert_eq!(read.bodies.len(), 1, "{:?}", read.warnings);
    assert_eq!((read.bodies[0].file_faces, read.bodies[0].body.face_count()), (12, 12), "{:?}", read.warnings);
    let kinds: Vec<IssueKind> = read.report.issues.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, [IssueKind::ImportedAsSurfaces, IssueKind::NeedsRepair], "{:?}", read.warnings);
    let detail = &read.report.issues[1].detail;
    assert!(detail.starts_with("solid 'Two prisms': needs repair before it can be modelled: SMLib's check fails it: "), "{detail}");
    // the corner written 0.005 mm off its edges: their ends do not meet there
    assert!(detail.contains("Gap between edge endPoints exceeds tolerance"), "{detail}");
    let want = import_fingerprint(&read);
    for mode in [crate::Validation::EachFeature, crate::Validation::EachStep, crate::Validation::Off] {
        let (again, left) = crate::validating(mode, || step_import(text));
        assert!(!left, "{mode:?}: the read leaves no check to the end of its feature");
        assert_eq!(import_fingerprint(&again.unwrap()), want, "{mode:?}");
    }
    let kept = super::store::decode(&super::store::encode(&read).unwrap()).unwrap();
    assert_eq!(import_fingerprint(&kept), want, "kept");
}

/// What an import's check found and healed is kept with it, and comes back as the check's run,
/// ended: the same issues, and each healed part number for number with its file faces and the
/// faces of the body as read they came from.
#[test]
fn a_kept_import_comes_back_with_what_its_check_found_and_healed() {
    let mut read = step_import(&two_instance_assembly()).unwrap();
    let healed = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 5.0, 6.0)).unwrap();
    let issue = ImportIssue {
        kind: IssueKind::NeedsRepair,
        item: Some(7),
        part: "Block".into(),
        paths: Vec::new(),
        faces: 0,
        times: 1,
        detail: "solid 'Block': healed".into(),
    };
    let heal = HealedBody { index: 1, body: healed.clone(), face_origin: vec![11; 6], face_source: vec![0, 1, 2, 3, 4, 5] };
    read.report.checks = ImportChecks::ended_for_tests(vec![issue.clone()], vec![heal]);
    let kept = super::store::decode(&super::store::encode(&read).unwrap()).unwrap();
    assert_eq!(kept.report.checks.issues().as_deref(), Some(&vec![issue]));
    let heals = kept.report.checks.heals().expect("the healed part comes back");
    let [h] = heals.bodies() else { panic!("one healed part") };
    assert_eq!((h.index, h.face_origin.clone(), h.face_source.clone()), (1, vec![11; 6], vec![0, 1, 2, 3, 4, 5]));
    assert_eq!(crate::encode_native_body(&h.body).unwrap(), crate::encode_native_body(&healed).unwrap());
    // The import itself is the read, its warnings and report the read's own.
    read.report.checks = ImportChecks::default();
    let mut back = kept;
    back.report.checks = ImportChecks::default();
    assert_eq!(import_fingerprint(&back), import_fingerprint(&read));
}

/// A STEP file read again under the same store is taken as kept once its check has ended, and is
/// the same import, also when the design let go of the read before its check ended (it keeps only
/// the bodies and the check); a file with other bytes is read.
#[test]
fn a_store_gives_back_a_checked_import_only_for_the_same_bytes() {
    use std::sync::atomic::Ordering;
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(30.0, 10.0, 5.0)).unwrap();
    let text = step_export(&[&block], "stored").unwrap();
    let store = Arc::new(MemoryStore::default());
    let first = super::with_import_store(store.clone(), || step_import_shared(&text)).unwrap();
    assert_eq!(store.hits.load(Ordering::SeqCst), 0, "nothing was kept yet");
    first.report.checks.wait();
    store.wait_for(1);
    let checked = import_fingerprint(&step_import(&text).unwrap());
    drop(first);
    super::forget_recent_step_imports();
    let again = super::with_import_store(store.clone(), || step_import_shared(&text)).unwrap();
    assert_eq!(store.hits.load(Ordering::SeqCst), 1, "the second read is the kept import");
    assert!(!again.report.checks.is_empty() && !again.report.checks.is_running(), "it comes with its check run, ended");
    assert_eq!(import_fingerprint(&again), checked);
    drop(again);
    super::forget_recent_step_imports();
    // A design keeps the import's bodies and its check, not the import: let go of while the
    // check still runs, the import is kept all the same once the check ends.
    let wider = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(30.0, 12.0, 5.0)).unwrap();
    let wider = step_export(&[&wider], "stored").unwrap();
    let open = ImportChecks::hold_open_for_tests();
    let read = super::with_import_store(store.clone(), || step_import_shared(&wider)).unwrap();
    let checks = read.report.checks.clone();
    assert!(checks.is_running(), "the check is held open");
    drop(read);
    super::forget_recent_step_imports();
    drop(open);
    checks.wait();
    store.wait_for(2);
    drop(checks);
    // Other bytes (a longer block) are another entry: read, not found.
    let longer = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(31.0, 10.0, 5.0)).unwrap();
    let other = step_export(&[&longer], "stored").unwrap();
    let changed = super::with_import_store(store.clone(), || step_import_shared(&other)).unwrap();
    assert_eq!(store.hits.load(Ordering::SeqCst), 1, "changed bytes are read again");
    assert_ne!(import_fingerprint(&changed), checked);
}

/// Rewrite only the FILE_NAME time stamp of an exported STEP text, as a re-export from
/// another tool does each run.
fn restamp(text: &str, stamp: &str) -> String {
    let start = text.find("FILE_NAME(").expect("the export carries FILE_NAME");
    let bytes = text.as_bytes();
    let mut quotes = Vec::new();
    let mut i = start;
    let mut in_string = false;
    while quotes.len() < 4 && i < bytes.len() {
        match bytes[i] {
            b'\'' => {
                if in_string && bytes.get(i + 1) == Some(&b'\'') {
                    i += 1;
                } else if in_string {
                    in_string = false;
                    quotes.push(i);
                } else {
                    in_string = true;
                    quotes.push(i);
                }
            }
            b')' if !in_string => break,
            _ => {}
        }
        i += 1;
    }
    assert_eq!(quotes.len(), 4, "name and time stamp are plain strings: {quotes:?}");
    let (ts_open, ts_close) = (quotes[2], quotes[3]);
    let mut out = text.as_bytes().to_vec();
    out.splice(ts_open + 1..ts_close, stamp.as_bytes().iter().copied());
    String::from_utf8(out).unwrap()
}

/// The header timestamp of a rewritten STEP file is not part of what the file means, so a kept
/// import is found again after a re-export even though the bytes differ.
#[test]
fn a_store_gives_back_the_import_across_a_header_timestamp_change() {
    use std::sync::atomic::Ordering;
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(30.0, 10.0, 5.0)).unwrap();
    let text = step_export(&[&block], "stored").unwrap();
    let first_text = restamp(&text, "2026-01-02T03:04:05");
    let second_text = restamp(&text, "2027-05-06T07:08:09");
    assert_ne!(first_text, second_text);

    let store = Arc::new(MemoryStore::default());
    let first = super::with_import_store(store.clone(), || step_import_shared(&first_text)).unwrap();
    first.report.checks.wait();
    store.wait_for(1);
    drop(first);
    super::forget_recent_step_imports();
    let _again = super::with_import_store(store.clone(), || step_import_shared(&second_text)).unwrap();
    assert_eq!(store.hits.load(Ordering::SeqCst), 1, "a re-export with a new header timestamp is a cache hit");
    assert_eq!(_again.time_stamp, "2027-05-06T07:08:09", "the hit reports the time stamp of the file it was read from");
}

/// The in-memory import cache serves the import from memory; it must still report the time
/// stamp of the file the caller is reading, not the one that filled the cache.
#[test]
fn a_recent_import_reports_the_timestamp_of_the_file_being_read() {
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(30.0, 10.0, 5.0)).unwrap();
    let text = step_export(&[&block], "recent").unwrap();
    let first_text = restamp(&text, "2026-01-02T03:04:05");
    let second_text = restamp(&text, "2027-05-06T07:08:09");
    let first = step_import_shared(&first_text).unwrap();
    first.report.checks.wait();
    assert_eq!(first.time_stamp, "2026-01-02T03:04:05");
    let second = step_import_shared(&second_text).unwrap();
    assert_eq!(second.time_stamp, "2027-05-06T07:08:09", "a recent-cache hit reports the current file's time stamp");
}

/// A kept STEP import carries each body's exact mass properties and tight bounding box across
/// validation modes, `StepReading`, and synchronous `step_import`; stale identities miss and
/// corrupt or non-finite entries fall back cleanly to a fresh import.
#[test]
fn a_kept_import_reuses_exact_mass_properties_bounds_and_step_reading_across_validation_modes() {
    use std::sync::atomic::Ordering;
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(24.0, 12.0, 6.0)).unwrap();
    let post = cylinder(Vec3::new(40.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 4.0, 10.0).unwrap();
    let text = step_export(&[&block, &post], "cached-measure").unwrap();

    let measure_bits = |imp: &StepImport| -> Vec<([u64; 5], [u64; 6])> {
        imp.bodies
            .iter()
            .map(|b| {
                let m = crate::measure_mass(&b.body).unwrap();
                let bb = b.body.exact_bounds().unwrap();
                (
                    [m.volume.to_bits(), m.area.to_bits(), m.centroid.x.to_bits(), m.centroid.y.to_bits(), m.centroid.z.to_bits()],
                    [bb.min.x.to_bits(), bb.min.y.to_bits(), bb.min.z.to_bits(), bb.max.x.to_bits(), bb.max.y.to_bits(), bb.max.z.to_bits()],
                )
            })
            .collect()
    };

    // Cold reference measured outside any store.
    let reference = step_import(&text).unwrap();
    let want_fp = import_fingerprint(&reference);
    let want_measures = measure_bits(&reference);
    let want_warnings = reference.warnings.clone();

    let store = Arc::new(MemoryStore::default());
    // Cold miss under Validation::EachFeature (as Model::evaluate runs single-import designs).
    let (first, _) =
        crate::validating(crate::Validation::EachFeature, || super::with_import_store(store.clone(), || step_import_shared(&text)).unwrap());
    assert_eq!(store.hits.load(Ordering::SeqCst), 0, "cold miss");
    first.report.checks.wait();
    store.wait_for(1);
    super::wait_for_kept_imports();
    drop(first);
    super::forget_recent_step_imports();

    // Warm hit 1: outside `validating(...)` (as file.insert_step / component_link read STEP files).
    let warm = super::with_import_store(store.clone(), || step_import_shared(&text)).unwrap();
    assert_eq!(store.hits.load(Ordering::SeqCst), 1, "reused across validation modes");
    for b in &warm.bodies {
        assert!(b.body.has_cached_mass(), "warm body must arrive with cached mass properties");
        assert!(b.body.has_cached_exact_bounds(), "warm body must arrive with cached exact bounds");
    }
    assert_eq!(import_fingerprint(&warm), want_fp);
    assert_eq!(measure_bits(&warm), want_measures);
    assert_eq!(warm.warnings, want_warnings);
    drop(warm);
    super::forget_recent_step_imports();

    // Warm hit 2: staged `StepReading::new_selection` (desktop UI import/open path).
    let mut reading = super::with_import_store(store.clone(), || StepReading::new_selection(&text, None)).unwrap();
    assert_eq!(store.hits.load(Ordering::SeqCst), 2, "StepReading reuses kept import");
    assert!(!reading.step(), "cached StepReading has no conversion work left");
    let (done, total) = reading.progress();
    assert_eq!(done, total);
    let from_reading = reading.finish_shared().unwrap();
    for b in &from_reading.bodies {
        assert!(b.body.has_cached_mass());
        assert!(b.body.has_cached_exact_bounds());
    }
    assert_eq!(measure_bits(&from_reading), want_measures);
    drop(from_reading);
    super::forget_recent_step_imports();

    // Warm hit 3: synchronous `step_import`.
    let sync_warm = super::with_import_store(store.clone(), || step_import(&text)).unwrap();
    assert_eq!(store.hits.load(Ordering::SeqCst), 3, "synchronous step_import reuses kept import");
    for b in &sync_warm.bodies {
        assert!(b.body.has_cached_mass());
        assert!(b.body.has_cached_exact_bounds());
    }
    assert_eq!(measure_bits(&sync_warm), want_measures);
    assert_eq!(sync_warm.warnings, want_warnings);
    drop(sync_warm);
    super::forget_recent_step_imports();

    // Different producer / evaluation source identity must miss cleanly.
    struct OtherIdentity(Arc<MemoryStore>);
    impl super::ImportStore for OtherIdentity {
        fn identity(&self) -> &str {
            "other-evaluation-source"
        }
        fn read(&self, key: &str) -> Option<Vec<u8>> {
            self.0.read(key)
        }
        fn write(&self, key: &str, bytes: &[u8]) {
            self.0.write(key, bytes);
        }
    }
    let other = Arc::new(OtherIdentity(store.clone()));
    let hits_before = store.hits.load(Ordering::SeqCst);
    let fresh_other = super::with_import_store(other, || step_import_shared(&text)).unwrap();
    assert_eq!(store.hits.load(Ordering::SeqCst), hits_before, "different evaluation source identity must miss");
    fresh_other.report.checks.wait();
    super::wait_for_kept_imports();
    drop(fresh_other);
    super::forget_recent_step_imports();

    // Corrupt entries (stale magic, NaN mass, inverted bounds) are rejected and fall back safely.
    assert!(super::store::decode(b"SCSTEPI2stale").is_err(), "stale format magic must be rejected");
    let valid = super::store::encode(&reference).unwrap();
    let rec_len = u64::from_le_bytes(valid[8..16].try_into().unwrap()) as usize;
    let mut record: serde_json::Value = serde_json::from_slice(&valid[16..16 + rec_len]).unwrap();
    let tail = &valid[16 + rec_len..];
    let repack = |rec: &serde_json::Value| -> Vec<u8> {
        let json = serde_json::to_vec(rec).unwrap();
        let mut out = Vec::with_capacity(16 + json.len() + tail.len());
        out.extend_from_slice(&valid[..8]);
        out.extend_from_slice(&(json.len() as u64).to_le_bytes());
        out.extend_from_slice(&json);
        out.extend_from_slice(tail);
        out
    };
    let mut bad_mass = record.clone();
    bad_mass["bodies"][0]["measure"]["mass_bits"] = serde_json::json!([f64::NAN.to_bits(), 1.0_f64.to_bits(), 0u64, 0u64, 0u64]);
    assert!(super::store::decode(&repack(&bad_mass)).is_err(), "NaN mass must be rejected");
    record["bodies"][0]["measure"]["bounds_bits"] =
        serde_json::json!([10.0_f64.to_bits(), 0u64, 0u64, 0.0_f64.to_bits(), 1.0_f64.to_bits(), 1.0_f64.to_bits(),]);
    assert!(super::store::decode(&repack(&record)).is_err(), "inverted bounds must be rejected");

    // Corrupting stored bytes in the store falls back cleanly to a fresh import.
    {
        let mut entries = store.entries.lock().unwrap();
        for bytes in entries.values_mut() {
            *bytes = b"SCSTEPI5corrupt".to_vec();
        }
    }
    let recovered = super::with_import_store(store.clone(), || step_import_shared(&text)).unwrap();
    recovered.report.checks.wait();
    super::wait_for_kept_imports();
    assert_eq!(import_fingerprint(&recovered), want_fp);
    assert_eq!(measure_bits(&recovered), want_measures);
    assert_eq!(recovered.warnings, want_warnings);
}

/// A program about to end keeps an import without measuring its bodies: the entry comes back the
/// same, and the bodies are measured when asked for.
#[test]
fn an_import_kept_as_the_program_ends_leaves_its_bodies_to_be_measured_later() {
    struct Ended;
    impl crate::watch::Watch for Ended {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }
    let blocks: Vec<crate::Body> =
        (0..6).map(|i| box_solid(Vec3::new(30.0 * f64::from(i), 0.0, 0.0), Vec3::new(20.0, 10.0, 5.0 + f64::from(i))).unwrap()).collect();
    let text = step_export(&blocks.iter().collect::<Vec<_>>(), "ending").unwrap();
    let want = step_import(&text).unwrap();
    want.report.checks.wait();

    let back = super::store::decode(&super::store::encode_until(&want, Arc::new(Ended)).unwrap()).unwrap();
    assert_eq!(import_fingerprint(&back), import_fingerprint(&want));
    assert!(back.bodies.iter().all(|b| !b.body.has_cached_mass()), "no body is measured as the program ends");
    for (b, w) in back.bodies.iter().zip(&want.bodies) {
        let (b, w) = (crate::measure_mass(&b.body).unwrap(), crate::measure_mass(&w.body).unwrap());
        assert_eq!((b.volume.to_bits(), b.area.to_bits()), (w.volume.to_bits(), w.area.to_bits()));
    }
    // With time left, they are measured first.
    let measured = super::store::decode(&super::store::encode(&want).unwrap()).unwrap();
    assert!(measured.bodies.iter().all(|b| b.body.has_cached_mass()));
}

/// A unit cube whose product definition carries a part number, description, revision and
/// properties (`drawing_number`, `material`).
fn product_with_metadata() -> String {
    let mut t = String::from(HEAD);
    t += "#8=PRODUCT_DEFINITION_CONTEXT('part definition',#9,'design');\n#9=APPLICATION_CONTEXT('');\n";
    t += &cube_entities();
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    t += "#51=PRODUCT('BR-1042','Bracket','Wspornik produktu',(#52));\n";
    t += "#52=PRODUCT_CONTEXT('',#9,'mechanical');\n";
    t += "#53=PRODUCT_DEFINITION_FORMATION('B','formacja',#51);\n";
    t += "#50=PRODUCT_DEFINITION('BR-1042','Wspornik',#53,#8);\n";
    t += "#54=PRODUCT_DEFINITION_SHAPE('','',#50);\n";
    t += "#70=PROPERTY_DEFINITION('drawing_number','numer rysunku',#54);\n";
    t += "#71=REPRESENTATION('',(#72),#20);\n";
    t += "#72=DESCRIPTIVE_REPRESENTATION_ITEM('drawing_number','R-77');\n";
    t += "#73=PROPERTY_DEFINITION_REPRESENTATION(#70,#71);\n";
    t += "#74=PROPERTY_DEFINITION('material','material',#54);\n";
    t += "#75=REPRESENTATION('',(#76),#20);\n";
    t += "#76=DESCRIPTIVE_REPRESENTATION_ITEM('material','1.4301');\n";
    t += "#77=PROPERTY_DEFINITION_REPRESENTATION(#74,#75);\n";
    t += "#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#101),#20);\n";
    t += "#61=SHAPE_DEFINITION_REPRESENTATION(#54,#60);\n";
    t += TAIL;
    t
}

#[test]
fn step_import_reads_product_metadata() {
    let imp = step_import(&product_with_metadata()).unwrap();
    let root = imp.tree.first().expect("a root product");
    assert_eq!(root.metadata.part_number, "BR-1042");
    assert_eq!(root.metadata.description, "Wspornik");
    assert_eq!(root.metadata.revision, "B");
    assert_eq!(root.metadata.material, "1.4301");
    assert_eq!(root.metadata.properties.get("drawing_number").map(String::as_str), Some("R-77"));
    assert_eq!(root.metadata.finish, "");
}

#[test]
fn step_import_header_metadata() {
    let text = product_with_metadata()
        .replace(
            "FILE_NAME('t','',(''),(''),'','hand','')",
            "FILE_NAME('bracket.step','2026-12-03T10:00:00',('Jane Doe','Jan Kowalski'),('ACME','SolidCraft'),'2;1','hand','ACME-1')",
        )
        .replace("FILE_DESCRIPTION((''),'2;1')", "FILE_DESCRIPTION(('A bracket','for a rig'),'2;1')");
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.file_name, "bracket.step");
    assert_eq!(imp.time_stamp, "2026-12-03T10:00:00");
    assert_eq!(imp.authors, ["Jane Doe", "Jan Kowalski"]);
    assert_eq!(imp.organizations, ["ACME", "SolidCraft"]);
    assert_eq!(imp.authorization, "ACME-1");
    assert_eq!(imp.author, "Jane Doe; Jan Kowalski");
    assert_eq!(imp.organization, "ACME; SolidCraft");
    assert_eq!(imp.description, "A bracket for a rig");
}

#[test]
fn step_import_keeps_numeric_part_numbers_and_revisions() {
    let text = product_with_metadata()
        .replace("PRODUCT('BR-1042',", "PRODUCT('1042',")
        .replace("PRODUCT_DEFINITION_FORMATION('B','formacja',", "PRODUCT_DEFINITION_FORMATION('2','formacja',");
    let imp = step_import(&text).unwrap();
    let root = imp.tree.first().expect("a root product");
    assert_eq!(root.metadata.part_number, "1042");
    assert_eq!(root.metadata.revision, "2");
}

#[test]
fn step_import_skips_an_oversized_identifier_for_a_valid_fallback() {
    let long = "x".repeat(5000);
    let text = product_with_metadata().replace("PRODUCT('BR-1042',", &format!("PRODUCT('{long}',"));
    let imp = step_import(&text).unwrap();
    let root = imp.tree.first().expect("a root product");
    assert_eq!(root.metadata.part_number, "R-77", "the drawing number is the fallback when the product id exceeds the metadata limit");
}

/// A tapered tube, radius 4 at z = 0 and 1 at z = 14, its wall one closed cubic B-spline surface
/// (degree 1 up the wall) whose section is the circle of four cubic Bezier quarter arcs (handles
/// `k = 4/3 (sqrt 2 - 1)`), `u` once round from the seam at angle 0. The wall is split in two
/// faces, each with its own copy of the surface: along the ruling `u = 1/2` and along the straight
/// line from the bottom edge at `u = bottom` to the top edge at `u = top` (each modulo 1: a small
/// negative value lies just short of the seam). Two planar caps close it. Every section edge is
/// an exact piece of the wall's bottom or top edge; the near-seam line turns by under a
/// thousandth of the period, so it lies on the wall to the square of that (under 1e-6 mm).
fn seam_split_tube_file(bottom: f64, top: f64) -> String {
    use std::f64::consts::FRAC_PI_2;
    let (r0, r1, h) = (4.0_f64, 1.0_f64, 14.0_f64);
    let k = 4.0 / 3.0 * (2.0_f64.sqrt() - 1.0);
    // One period of the unit section, 13 poles, the last the first.
    let mut unit: Vec<[f64; 2]> = vec![[1.0, 0.0]];
    for q in 0..4 {
        let (a, b) = (q as f64 * FRAC_PI_2, (q + 1) as f64 * FRAC_PI_2);
        let (p0, p3) = ([a.det_cos(), a.det_sin()], [b.det_cos(), b.det_sin()]);
        unit.push([p0[0] - k * a.det_sin(), p0[1] + k * a.det_cos()]);
        unit.push([p3[0] + k * b.det_sin(), p3[1] - k * b.det_cos()]);
        unit.push(p3);
    }
    unit[12] = unit[0];
    // de Casteljau: the part of the cubic Bezier `p` over [0, s].
    let split = |p: &[P3], s: f64| -> Vec<P3> {
        let lerp = |a: P3, b: P3| [0, 1, 2].map(|i| a[i] + s * (b[i] - a[i]));
        let (a, b, c) = (lerp(p[0], p[1]), lerp(p[1], p[2]), lerp(p[2], p[3]));
        let (d, e) = (lerp(a, b), lerp(b, c));
        vec![p[0], a, d, lerp(d, e)]
    };
    let reversed = |p: Vec<P3>| -> Vec<P3> { p.into_iter().rev().collect() };
    let mut w = Entities::default();
    // The section at height z, split at u = 1/2 and at `at`: (vertex at 1/2, its point, vertex
    // at `at`, its point, the edge from 1/2 round to `at`, the edge from `at` round to 1/2).
    let section = |w: &mut Entities, r: f64, z: f64, at: f64| {
        let pts: Vec<P3> = unit.iter().map(|p| [r * p[0], r * p[1], z]).collect();
        let (first, last) = (&pts[0..4], &pts[9..13]);
        let (end, upper, lower): (P3, (Vec<P3>, Vec<f64>), (Vec<P3>, Vec<f64>)) = if at < 0.0 {
            let s = 1.0 + 4.0 * at;
            let piece = split(last, s);
            let rest = reversed(split(&reversed(last.to_vec()), 1.0 - s));
            (
                piece[3],
                ([&pts[6..10], &piece[1..]].concat(), vec![0.5, 0.5, 0.5, 0.5, 0.75, 0.75, 0.75, 1.0 + at, 1.0 + at, 1.0 + at, 1.0 + at]),
                ([&rest[..], &pts[1..7]].concat(), vec![at, at, at, at, 0.0, 0.0, 0.0, 0.25, 0.25, 0.25, 0.5, 0.5, 0.5, 0.5]),
            )
        } else if at > 0.0 {
            let s = 4.0 * at;
            let piece = split(first, s);
            let rest = reversed(split(&reversed(first.to_vec()), 1.0 - s));
            (
                piece[3],
                (
                    [&pts[6..13], &piece[1..]].concat(),
                    vec![0.5, 0.5, 0.5, 0.5, 0.75, 0.75, 0.75, 1.0, 1.0, 1.0, 1.0 + at, 1.0 + at, 1.0 + at, 1.0 + at],
                ),
                ([&rest[..], &pts[4..7]].concat(), vec![at, at, at, at, 0.25, 0.25, 0.25, 0.5, 0.5, 0.5, 0.5]),
            )
        } else {
            (
                pts[0],
                (pts[6..13].to_vec(), vec![0.5, 0.5, 0.5, 0.5, 0.75, 0.75, 0.75, 1.0, 1.0, 1.0, 1.0]),
                (pts[0..7].to_vec(), vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.25, 0.25, 0.5, 0.5, 0.5, 0.5]),
            )
        };
        let (v_half, v_end) = (w.vertex(pts[6]), w.vertex(end));
        let up = spline_curve(w, &upper.0, &upper.1);
        let low = spline_curve(w, &lower.0, &lower.1);
        let e_up = w.add(format!("EDGE_CURVE('',#{v_half},#{v_end},#{up},.T.)"));
        let e_low = w.add(format!("EDGE_CURVE('',#{v_end},#{v_half},#{low},.T.)"));
        (v_half, pts[6], v_end, end, e_up, e_low)
    };
    let (v_bh, b_half, v_bs, b_seam, e_bot_hi, e_bot_lo) = section(&mut w, r0, 0.0, bottom);
    let (v_th, t_half, v_ts, t_seam, e_top_hi, e_top_lo) = section(&mut w, r1, h, top);
    let line = |w: &mut Entities, from: usize, a: P3, to: usize, b: P3| {
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let p = w.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", a[0], a[1], a[2]));
        let dir = w.add(format!("DIRECTION('',({:?},{:?},{:?}))", d[0] / l, d[1] / l, d[2] / l));
        let v = w.add(format!("VECTOR('',#{dir},{l:?})"));
        let c = w.add(format!("LINE('',#{p},#{v})"));
        w.add(format!("EDGE_CURVE('',#{from},#{to},#{c},.T.)"))
    };
    let e_half = line(&mut w, v_bh, b_half, v_th, t_half);
    let e_seam = line(&mut w, v_bs, b_seam, v_ts, t_seam);
    let wall = |w: &mut Entities| {
        let rows: Vec<String> = unit
            .iter()
            .map(|p| {
                let a = w.add(format!("CARTESIAN_POINT('',({:?},{:?},0.0))", r0 * p[0], r0 * p[1]));
                let b = w.add(format!("CARTESIAN_POINT('',({:?},{:?},{h:?}))", r1 * p[0], r1 * p[1]));
                format!("(#{a},#{b})")
            })
            .collect();
        w.add(format!(
            "B_SPLINE_SURFACE_WITH_KNOTS('',3,1,({}),.UNSPECIFIED.,.T.,.F.,.F.,(4,3,3,3,4),(2,2),(0.0,0.25,0.5,0.75,1.0),(0.0,1.0),.UNSPECIFIED.)",
            rows.join(",")
        ))
    };
    // The wall's normal points out, so both faces use it as it is, their loops counter-clockwise
    // in (u, v).
    let s_lo = wall(&mut w);
    let face_lo = w.face(&[(e_bot_lo, true), (e_half, true), (e_top_lo, false), (e_seam, false)], s_lo);
    let s_hi = wall(&mut w);
    let face_hi = w.face(&[(e_bot_hi, true), (e_seam, true), (e_top_hi, false), (e_half, false)], s_hi);
    let bottom_axis = w.axis([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let bottom_plane = w.add(format!("PLANE('',#{bottom_axis})"));
    let bottom_cap = w.face(&[(e_bot_hi, false), (e_bot_lo, false)], bottom_plane);
    let top_axis = w.axis([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let top_plane = w.add(format!("PLANE('',#{top_axis})"));
    let top_cap = w.face(&[(e_top_lo, true), (e_top_hi, true)], top_plane);
    // The file states a distance accuracy of 1e-5 mm.
    w.solid(&[face_lo, face_hi, bottom_cap, top_cap]).replace("LENGTH_MEASURE(1.E-3)", "LENGTH_MEASURE(1.E-5)")
}

/// The volume of [`seam_split_tube_file`]'s tube: each section is the unit four-arc Bezier circle
/// scaled by r(z); one unit quarter arc from (1, 0) to (0, 1), poles (1, k) and (k, 1), encloses
/// `1/2 + 3k/5 - 3k²/20` with the two radii (Green's theorem on the cubic), so the unit section's
/// area is `A = 2 + 12k/5 - 3k²/5`, and r linear in z from 4 to 1 over 14 gives
/// `V = 14 A (16 + 4 + 1) / 3 = 98 A`.
fn seam_split_tube_volume() -> f64 {
    let k = 4.0 / 3.0 * (2.0_f64.sqrt() - 1.0);
    98.0 * (2.0 + 12.0 * k / 5.0 - 3.0 * k * k / 5.0)
}

/// A closed B-spline tube split along a line that sits on the surface's seam at one end and
/// drifts a little off it (short of it) towards the other came in as a closed body of more than
/// three times its volume (1024.6 mm³ for 307.96), with only a note that its seams were not
/// completed: the seam completion's pieces ended a period apart at the vertex on the seam, the
/// body kept its trims as lifted, and the face across the seam lay half a period past its
/// surface's range, measured on the surface's continuation there. Split a millionth of the
/// period inside the seam, the completion left a trim crossing the base period and the face was
/// left out. Every split now imports as the closed tube of the formula volume, both wall faces
/// kept; one already right (1e-4 of the period inside the seam at both ends) stays so.
#[test]
fn a_closed_spline_tube_split_on_or_near_its_seam_imports_closed_at_its_volume() {
    let expected = seam_split_tube_volume();
    assert!(rel(expected, 307.962_288_600_337_7) < 1e-12, "{expected}");
    for (bottom, top) in [
        (0.0, -1e-4),
        (-1e-4, 0.0),
        (0.0, -1e-3),
        (0.0, -1e-6),
        (-1e-6, 0.0),
        (0.0, 1e-6),
        (1e-6, 0.0),
        (0.0, 1e-4),
        (-1e-6, -1e-6),
        (1e-6, 1e-6),
        (-1e-4, -1e-4),
        (0.0, 0.0),
    ] {
        let imported = step_import(&seam_split_tube_file(bottom, top)).unwrap();
        assert_eq!(imported.bodies.len(), 1, "{bottom} {top}: {:?}", imported.warnings);
        let body = &imported.bodies[0];
        assert!(body.closed && body.refused.is_none(), "{bottom} {top}: {:?}", imported.warnings);
        // Both wall faces kept: four faces, or five where the seam completion cuts one at the seam.
        assert!((4..=5).contains(&body.face_origin.len()), "{bottom} {top}: {:?}", imported.warnings);
        assert!(!imported.warnings.iter().any(|w| w.contains("left out")), "{bottom} {top}: {:?}", imported.warnings);
        let volume = measure(&body.body).unwrap().volume;
        assert!(rel(volume, expected) < 1e-6, "{bottom} {top}: {volume} against {expected}: {:?}", imported.warnings);
        assert_face_domains_hold_their_trims(&body.body);
    }
}

/// A kept import decodes its B-reps on threads (#28643): what comes back, and the first error of a
/// damaged entry, are those of the serial decode it replaced (`store::decode_serial`).
mod kept_decode_on_threads {
    use super::*;

    /// Kept bytes of twelve separate solids, and of an assembly placing one part twice (a shared
    /// display) whose check healed a part.
    fn kept_entries() -> Vec<Vec<u8>> {
        let solids: Vec<crate::Body> = (0..12)
            .map(|i| {
                let x = 30.0 * f64::from(i);
                match i % 2 {
                    0 => box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 10.0 + f64::from(i), 8.0, 5.0)).unwrap(),
                    _ => cylinder(Vec3::new(x, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 3.0 + f64::from(i) / 4.0, 9.0).unwrap(),
                }
            })
            .collect();
        let separate = step_import(&step_export(&solids.iter().collect::<Vec<_>>(), "kept").unwrap()).unwrap();
        let mut placed = step_import(&two_instance_assembly()).unwrap();
        let healed = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 5.0, 6.0)).unwrap();
        let heal = HealedBody { index: 1, body: healed, face_origin: vec![11; 6], face_source: vec![0, 1, 2, 3, 4, 5] };
        placed.report.checks = ImportChecks::ended_for_tests(Vec::new(), vec![heal]);
        [separate, placed].iter().map(|imp| crate::step_in::store::encode(imp).unwrap()).collect()
    }

    /// A decode's result to compare: the import, each body's and healed part's measure and
    /// encoding, what the check found; or the error.
    fn outcome(decoded: Result<StepImport>) -> std::result::Result<serde_json::Value, String> {
        use sha2::Digest as _;
        let imp = decoded.map_err(|e| e.to_string())?;
        let brep = |b: &crate::Body| format!("{:x} {:?}", sha2::Sha256::digest(crate::encode_native_body(b).unwrap()), b.cached_measure_bits());
        let heals = imp.report.checks.heals();
        let healed = heals.as_deref().map_or(&[][..], ImportHeals::bodies);
        let healed: Vec<_> = healed.iter().map(|h| (h.index, &h.face_origin, &h.face_source, brep(&h.body))).collect();
        let bodies: Vec<String> = imp.bodies.iter().map(|b| brep(&b.body)).collect();
        Ok(serde_json::json!([import_fingerprint(&imp), bodies, healed, format!("{:?}", imp.report.checks.issues())]))
    }

    /// `bytes` damaged from `seed`: B-reps zeroed or with a byte flipped, share or healed part
    /// indices out of range, then bytes cut off or added at the end.
    fn damaged(bytes: &[u8], seed: u64) -> Vec<u8> {
        let mut state = seed;
        let mut next = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        let len = u64::from_le_bytes(bytes[8..16].try_into().unwrap()) as usize;
        let mut record: serde_json::Value = serde_json::from_slice(&bytes[16..16 + len]).unwrap();
        let mut tail = bytes[16 + len..].to_vec();
        // Each B-rep's length, in the order of the tail: bodies, healed parts, shares.
        let lengths = |r: &serde_json::Value, key: &str, field: Option<&str>| -> Vec<usize> {
            let items = r.pointer(key).and_then(|v| v.as_array()).cloned().unwrap_or_default();
            items.iter().map(|v| field.map_or(v, |f| &v[f]).as_u64().unwrap() as usize).collect()
        };
        let mut sizes = lengths(&record, "/bodies", Some("bytes"));
        sizes.extend(lengths(&record, "/check/healed", Some("bytes")));
        sizes.extend(lengths(&record, "/shares", None));
        let bodies = record["bodies"].as_array().unwrap().len();
        let identity = serde_json::json!([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
        for _ in 0..1 + next(3) {
            match next(5) {
                0 | 1 => {
                    let k = next(sizes.len());
                    let start: usize = sizes[..k].iter().sum();
                    let brep = &mut tail[start..start + sizes[k]];
                    if next(2) == 0 {
                        brep.fill(0);
                    } else {
                        let at = next(brep.len());
                        brep[at] ^= 0x5a;
                    }
                }
                2 => record["bodies"][next(bodies)]["share"] = serde_json::json!([7, identity]),
                3 if record["check"]["healed"].is_array() => record["check"]["healed"][0]["index"] = serde_json::json!(99),
                _ => {}
            }
        }
        match next(4) {
            0 => tail.truncate(tail.len() - 1 - next(tail.len() / 2)),
            1 => tail.push(0),
            _ => {}
        }
        let json = serde_json::to_vec(&record).unwrap();
        [&bytes[..8], &(json.len() as u64).to_le_bytes()[..], &json[..], &tail[..]].concat()
    }

    #[test]
    fn a_kept_import_decoded_on_threads_is_the_serial_decode_to_the_bit() {
        use std::sync::atomic::Ordering;
        let entries = kept_entries();
        let helpers_before = crate::step_in::store::DECODED_ON_HELPERS.load(Ordering::Relaxed);
        for bytes in &entries {
            let serial = outcome(crate::step_in::store::decode_serial(bytes));
            assert!(serial.is_ok(), "{serial:?}");
            assert_eq!(outcome(crate::step_in::store::decode(bytes)), serial);
        }
        // Damaged entries (fixed seeds): the same import, or the same first error.
        let mut errors = std::collections::HashSet::new();
        for seed in 1..=120u64 {
            let bytes = damaged(&entries[(seed % 2) as usize], seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let serial = outcome(crate::step_in::store::decode_serial(&bytes));
            assert_eq!(outcome(crate::step_in::store::decode(&bytes)), serial, "seed {seed}");
            errors.extend(serial.err());
        }
        assert!(errors.len() >= 4, "the damage reaches several checks: {errors:?}");
        // The twelve solids are spread over threads where there are several.
        if std::thread::available_parallelism().map_or(1, usize::from) > 1 {
            for _ in 0..50 {
                if crate::step_in::store::DECODED_ON_HELPERS.load(Ordering::Relaxed) > helpers_before {
                    break;
                }
                crate::step_in::store::decode(&entries[0]).unwrap();
            }
            assert!(crate::step_in::store::DECODED_ON_HELPERS.load(Ordering::Relaxed) > helpers_before, "no B-rep was decoded on a helper thread");
        }
    }
}

/// A spline profile keeps its knot parameter even when the boundary window is
/// unwrapped to another period. A complete ring torus has V=2π²Rr², A=4π²Rr.
#[test]
fn spline_revolution_trim_box_uses_the_retained_profile_domain() {
    use std::f64::consts::PI;
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let points = [(9., 0.), (9., 2.), (7., 2.), (5., 2.), (5., 0.), (5., -2.), (7., -2.), (9., -2.), (9., 0.)];
    let mut text = String::from(HEAD);
    text += "#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=DIRECTION('',(0.,0.,1.));\n#3=DIRECTION('',(1.,0.,0.));\n#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n";
    for (i, (x, z)) in points.iter().enumerate() {
        text += &format!("#{}=CARTESIAN_POINT('',({x},0.,{z}));\n", 101 + i);
    }
    text += "#100=(BOUNDED_CURVE()B_SPLINE_CURVE(2,(#101,#102,#103,#104,#105,#106,#107,#108,#109),.UNSPECIFIED.,.T.,.F.)B_SPLINE_CURVE_WITH_KNOTS((3,2,2,2,3),(10.,11.,12.,13.,14.),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()";
    text += &format!("RATIONAL_B_SPLINE_CURVE((1.,{w:.16},1.,{w:.16},1.,{w:.16},1.,{w:.16},1.))REPRESENTATION_ITEM(''));\n");
    text += "#5=AXIS1_PLACEMENT('',#1,#2);\n#6=SURFACE_OF_REVOLUTION('',#100,#5);\n#7=VERTEX_POINT('',#101);\n#8=CIRCLE('',#4,9.);\n#9=EDGE_CURVE('',#7,#7,#100,.T.);\n#10=EDGE_CURVE('',#7,#7,#8,.T.);\n";
    text += "#11=ORIENTED_EDGE('',*,*,#10,.T.);\n#12=ORIENTED_EDGE('',*,*,#9,.T.);\n#13=ORIENTED_EDGE('',*,*,#10,.F.);\n#14=ORIENTED_EDGE('',*,*,#9,.F.);\n#15=EDGE_LOOP('',(#11,#12,#13,#14));\n#16=FACE_OUTER_BOUND('',#15,.T.);\n#17=ADVANCED_FACE('',(#16),#6,.T.);\n#18=CLOSED_SHELL('',(#17));\n#19=MANIFOLD_SOLID_BREP('Ring',#18);\n#20=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#19),#80);\n";
    text += &context(80, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    text += TAIL;
    assert_closed_measures(&text, 2. * PI * PI * 7. * 4., 4. * PI * PI * 7. * 2., &[], false);
}

/// Recovery must identify an unreadable face even when the rest of the solid imports.
#[test]
fn an_unbuildable_step_face_is_named_in_recovery_warnings() {
    let text = WASHER.replace("#50=CARTESIAN_POINT('',(0.0,0.0,0.0));", "#50=CARTESIAN_POINT('',(0.0,0.0,-5.0));");
    let imported = step_import(&text).unwrap();
    assert!(imported.bodies.iter().any(|b| !b.closed));
    assert!(
        imported.warnings.iter().any(|w| w.contains("face #") && (w.contains("not imported") || w.contains("left out"))),
        "{:?}",
        imported.warnings,
    );
}

/// Exact circular rims on a rational periodic wall exercise seam splitting with
/// the circle's quarter-arc parameter, independently of the wall's parameter.
fn rational_seam_end_tube_file() -> String {
    let mut w = Entities::default();
    let (r0, r1, h) = (4.0, 1.0, 14.0);
    let angle = -1e-6_f64;
    let section = |w: &mut Entities, r: f64, z: f64, a: f64| {
        let half = [-r, 0.0, z];
        let seam = [r * a.det_cos(), r * a.det_sin(), z];
        let (vh, vs) = (w.vertex(half), w.vertex(seam));
        let axis = w.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.0]);
        let circle = w.add(format!("CIRCLE('',#{axis},{r:?})"));
        let upper = w.add(format!("EDGE_CURVE('',#{vh},#{vs},#{circle},.T.)"));
        let lower = w.add(format!("EDGE_CURVE('',#{vs},#{vh},#{circle},.T.)"));
        (vh, vs, half, seam, upper, lower)
    };
    let (bh, bs, bp, bq, bu, bl) = section(&mut w, r0, 0.0, 0.0);
    let (th, ts, tp, tq, tu, tl) = section(&mut w, r1, h, angle);
    let line = |w: &mut Entities, a: P3, b: P3, va: usize, vb: usize| {
        let points = [a, b];
        let ids = points
            .iter()
            .map(|p| format!("#{}", w.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2]))))
            .collect::<Vec<_>>()
            .join(",");
        let c = w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',1,({ids}),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.)"));
        w.add(format!("EDGE_CURVE('',#{va},#{vb},#{c},.T.)"))
    };
    let half = line(&mut w, bp, tp, bh, th);
    let seam = line(&mut w, bq, tq, bs, ts);
    let q = std::f64::consts::FRAC_1_SQRT_2;
    let circle = [(1., 0., 1.), (1., 1., q), (0., 1., 1.), (-1., 1., q), (-1., 0., 1.), (-1., -1., q), (0., -1., 1.), (1., -1., q), (1., 0., 1.)];
    let mut rows = Vec::new();
    let mut weights = Vec::new();
    for (x, y, weight) in circle {
        let a = w.add(format!("CARTESIAN_POINT('',({:?},{:?},0.))", r0 * x, r0 * y));
        let b = w.add(format!("CARTESIAN_POINT('',({:?},{:?},{h:?}))", r1 * x, r1 * y));
        rows.push(format!("(#{a},#{b})"));
        weights.push(format!("({weight:?},{weight:?})"));
    }
    let surface = w.add(format!("(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,1,({}),.UNSPECIFIED.,.T.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS((3,2,2,2,3),(2,2),(0.,1.,2.,3.,4.),(0.,1.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE())",rows.join(","),weights.join(",")));
    let lo = w.face(&[(bl, true), (half, true), (tl, false), (seam, false)], surface);
    let hi = w.face(&[(bu, true), (seam, true), (tu, false), (half, false)], surface);
    let ba = w.axis([0., 0., 0.], [0., 0., -1.], [1., 0., 0.]);
    let bs = w.add(format!("PLANE('',#{ba})"));
    let bottom = w.face(&[(bu, false), (bl, false)], bs);
    let ta = w.axis([0., 0., h], [0., 0., 1.], [1., 0., 0.]);
    let ts = w.add(format!("PLANE('',#{ta})"));
    let top = w.face(&[(tl, true), (tu, true)], ts);
    w.solid(&[lo, hi, bottom, top])
}

#[test]
fn circular_seam_end_cuts_cover_the_edges_parameter_interval() {
    let imported = step_import(&rational_seam_end_tube_file()).unwrap();
    assert_eq!(imported.bodies.len(), 1, "{:?}", imported.warnings);
    let body = &imported.bodies[0];
    assert!(body.closed && body.refused.is_none(), "{:?}", imported.warnings);
    assert!(rel(measure(&body.body).unwrap().volume, 98.0 * std::f64::consts::PI) < 1e-6);
    assert_face_domains_hold_their_trims(&body.body);
    // A fitted trim may start a few ULPs after its edge's interval. Move a rim
    // trim a small distance across the wall seam, so completion must cut its end.
    // The quarter-circle map has speed below 2r, hence this UV displacement moves
    // the rim by less than one fiftieth of its existing tolerance (r <= 4).
    use solidcore_record::brep::{Curve2, Loop};
    let mut record = body.body.record().clone();
    // Recognition crops the cone's NURBS form to each half-face. Restore the
    // full circle from this fixture, retaining each face's trimmed domain.
    let q = std::f64::consts::FRAC_1_SQRT_2;
    let circle = [(1., 0., 1.), (1., -1., q), (0., -1., 1.), (-1., -1., q), (-1., 0., 1.), (-1., 1., q), (0., 1., 1.), (1., 1., q), (1., 0., 1.)];
    let full = solidcore_record::brep::Surface::RationalSpline {
        u_knots: vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
        v_knots: vec![-14., -14., 0., 0.],
        homogeneous: circle.into_iter().map(|(x, y, w)| vec![[x * w, y * w, 14. * w, w], [4. * x * w, 4. * y * w, 0., w]]).collect(),
    };
    for face in &mut record.faces {
        if matches!(face.surface, solidcore_record::brep::Surface::Cone { .. }) {
            face.nurbs = Some(full.clone().into());
        }
    }

    let target = record
        .faces
        .iter()
        .enumerate()
        .find_map(|(fi, face)| {
            if face.nurbs.is_none() && !matches!(face.surface, solidcore_record::brep::Surface::RationalSpline { .. }) {
                return None;
            }
            let domain = solidcore_ops::eval_surface::ExactSurface::new(face.nurbs.as_deref().unwrap_or(&face.surface)).unwrap().domain();
            let dir = domain.period.iter().position(Option::is_some)?;
            let seam = domain.range[dir].unwrap().1;
            face.loops.iter().enumerate().find_map(|(li, l)| {
                let Loop::Edges { edges } = l else { return None };
                edges.iter().enumerate().find_map(|(ui, u)| {
                    let points = match &*u.pcurve {
                        Curve2::Spline { points, .. } => points.clone(),
                        Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().map(|p| [p[0] / p[2], p[1] / p[2]]).collect(),
                    };
                    let (a, b) = (points.first()?, points.last()?);
                    ((a[1 - dir] - b[1 - dir]).abs() < 1e-12 && (a[dir].max(b[dir]) - seam).abs() < 1e-12 && (a[dir] - b[dir]).abs() > 0.1)
                        .then_some((fi, li, ui, u.edge, dir))
                })
            })
        })
        .expect("a circular rim ends at the periodic seam");
    let (fi, li, ui, ei, dir) = target;
    // Translate the edge and all its pcurves' parameters together, preserving
    // their geometry, so the endpoint at issue is the ordinary double 2.
    let edge = &mut record.edges[ei as usize];
    let shift = 2.0 - edge.interval[0];
    let curve = edge.nurbs.as_deref_mut().expect("the circle's rational parameter form");
    let knots = match curve {
        solidcore_record::brep::Curve::Spline { knots, .. } | solidcore_record::brep::Curve::RationalSpline { knots, .. } => knots,
        _ => panic!("a circular NURBS form"),
    };
    for k in knots {
        *k += shift;
    }
    edge.interval.iter_mut().for_each(|t| *t += shift);
    // The reported STEP's edge tolerance, defining this synthetic tolerant input.
    edge.tolerance = 0.005;
    for v in edge.vertices {
        record.vertices[v as usize].tolerance = 0.005;
    }
    let delta = edge.tolerance / 400.0;
    for face in &mut record.faces {
        for l in &mut face.loops {
            let Loop::Edges { edges } = l else { continue };
            for u in edges.iter_mut().filter(|u| u.edge == ei) {
                let knots = match &mut *u.pcurve {
                    Curve2::Spline { knots, .. } | Curve2::RationalSpline { knots, .. } => knots,
                };
                for k in knots {
                    *k += shift;
                }
            }
        }
    }
    let Loop::Edges { edges } = &mut record.faces[fi].loops[li] else { panic!("rim loop") };
    let knots = match &mut *edges[ui].pcurve {
        Curve2::Spline { knots, points } => {
            for p in points {
                p[dir] += delta;
            }
            knots
        }
        Curve2::RationalSpline { knots, homogeneous } => {
            for p in homogeneous {
                p[dir] += delta * p[2];
            }
            knots
        }
    };
    let first = knots[0];
    for k in knots.iter_mut().take_while(|k| **k == first) {
        *k = f64::from_bits(2.0_f64.to_bits() + 4);
    }
    let (completed, note) = solidcore_ops::pcurve::complete_periodic_seams_noted(&record).unwrap();
    assert!(note.is_none(), "{note:?}");
    let (record, _) = completed.expect("the crossing trim is completed");
    let rebuilt = Body::from_record(record).unwrap();
    assert!(rel(measure(&rebuilt).unwrap().volume, 98.0 * std::f64::consts::PI) < 1e-6);
    assert_face_domains_hold_their_trims(&rebuilt);
}

/// A ruled face of a near-circular elliptic cylinder (radii 1 and 0.99, height 0.5), its
/// rational spline surface closed along u with a knot half way round, the face lying across the
/// u seam and its two elliptic arcs written without pcurves. The seam moved off the face goes to
/// the middle of the gap, which came out a rounding off that knot: raised beside it, SMLib held
/// the two as one knot repeated past degree + 1 and the face was refused ("knot multiplicity").
/// The arcs run from -40 to 40 degrees of the ellipse, and from -45 to 45, where the face could
/// not be made at all.
#[test]
fn a_face_across_a_seam_moved_beside_a_knot_is_kept() {
    // The ends' x and y, and the exact area: 0.5 ∫ sqrt(sin²t + 0.99² cos²t) dt over the arc.
    let cases = [
        ("-0.09170093752437841,-0.9916495033150252", "-0.9916495033150252,-0.09170093752437858", 0.6921828811322728),
        ("-0.004999999999999949,-0.9950000000000001", "-0.9950000000000001,-0.005000000000000171", 0.7789761165154028),
    ];
    for (p0, p1, want) in cases {
        let imp = step_import(&elliptic_patch_across_the_seam(p0, p1)).unwrap();
        assert!(!imp.warnings.iter().any(|w| w.contains("knot multiplicity") || w.contains("imported as surfaces")), "{:?}", imp.warnings);
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        let sheet = &imp.bodies[0];
        assert!(!sheet.body.is_mesh() && sheet.refused.is_none(), "{:?}", imp.warnings);
        assert_eq!(sheet.body.face_count(), 1, "{:?}", imp.warnings);
        let area = measure(&sheet.body).unwrap().area;
        assert!(rel(area, want) < 1e-6, "{area} vs {want}");
    }
}

/// The STEP of [`a_face_across_a_seam_moved_beside_a_knot_is_kept`]: made-up round numbers, the
/// ends of its arcs at `p0` and `p1` (x and y).
fn elliptic_patch_across_the_seam(p0: &str, p1: &str) -> String {
    format!(
        r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('synthetic seam-crossing patch'),'2;1');
FILE_NAME('knot-multiplicity','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));
ENDSEC;
DATA;
#1 = DIRECTION('',(0,0,1));
#2 = DIRECTION('',(1,0,0));
#3 = CARTESIAN_POINT('',(-0.7071067811865477,-0.7071067811865475,-0.0005));
#4 = CARTESIAN_POINT('',(-0.7071067811865477,-0.7071067811865475,0.5005));
#5 = CARTESIAN_POINT('',(-1.4071424945612296,-0.007071067811865284,-0.0005));
#6 = CARTESIAN_POINT('',(-1.4071424945612296,-0.007071067811865284,0.5005));
#7 = CARTESIAN_POINT('',(-0.700035713374682,0.7000357133746822,-0.0005));
#8 = CARTESIAN_POINT('',(-0.700035713374682,0.7000357133746822,0.5005));
#9 = CARTESIAN_POINT('',(0.007071067811865728,1.4071424945612296,-0.0005));
#10 = CARTESIAN_POINT('',(0.007071067811865728,1.4071424945612296,0.5005));
#11 = CARTESIAN_POINT('',(0.7071067811865477,0.7071067811865475,-0.0005));
#12 = CARTESIAN_POINT('',(0.7071067811865477,0.7071067811865475,0.5005));
#13 = CARTESIAN_POINT('',(1.4071424945612296,0.007071067811865284,-0.0005));
#14 = CARTESIAN_POINT('',(1.4071424945612296,0.007071067811865284,0.5005));
#15 = CARTESIAN_POINT('',(0.700035713374682,-0.7000357133746822,-0.0005));
#16 = CARTESIAN_POINT('',(0.700035713374682,-0.7000357133746822,0.5005));
#17 = CARTESIAN_POINT('',(-0.007071067811865728,-1.4071424945612296,-0.0005));
#18 = CARTESIAN_POINT('',(-0.007071067811865728,-1.4071424945612296,0.5005));
#19 = CARTESIAN_POINT('',(-0.7071067811865477,-0.7071067811865475,-0.0005));
#20 = CARTESIAN_POINT('',(-0.7071067811865477,-0.7071067811865475,0.5005));
#21 = ( BOUNDED_SURFACE() B_SPLINE_SURFACE(2,1,((#3,#4),(#5,#6),(#7,#8),(#9,#10),(#11,#12),(#13,#14),(#15,#16),(#17,#18),(#19,#20)),.UNSPECIFIED.,.T.,.F.,.U.) B_SPLINE_SURFACE_WITH_KNOTS((3,2,2,2,3),(2,2),(0.,1.5707963267948966,3.141592653589793,4.71238898038469,6.283185307179586),(-0.0005,0.5005),.UNSPECIFIED.) GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_SURFACE(((1.0,1.0),(0.7071067811865476,0.7071067811865476),(1.0,1.0),(0.7071067811865476,0.7071067811865476),(1.0,1.0),(0.7071067811865476,0.7071067811865476),(1.0,1.0),(0.7071067811865476,0.7071067811865476),(1.0,1.0))) REPRESENTATION_ITEM('') SURFACE() );
#22 = CARTESIAN_POINT('',({p0},0));
#23 = VERTEX_POINT('',#22);
#24 = CARTESIAN_POINT('',({p1},0));
#25 = VERTEX_POINT('',#24);
#26 = CARTESIAN_POINT('',({p1},0.5));
#27 = VERTEX_POINT('',#26);
#28 = CARTESIAN_POINT('',({p0},0.5));
#29 = VERTEX_POINT('',#28);
#30 = CARTESIAN_POINT('',(0,0,0));
#31 = DIRECTION('',(-0.7071067811865477,-0.7071067811865475,0.));
#32 = AXIS2_PLACEMENT_3D('',#30,#1,#31);
#33 = ELLIPSE('',#32,1.0,0.99);
#34 = EDGE_CURVE('',#25,#23,#33,.T.);
#35 = CARTESIAN_POINT('',({p1},0));
#36 = DIRECTION('',(0,0,1));
#37 = VECTOR('',#36,1.);
#38 = LINE('',#35,#37);
#39 = EDGE_CURVE('',#25,#27,#38,.T.);
#40 = CARTESIAN_POINT('',(0,0,0.5));
#41 = DIRECTION('',(-0.7071067811865477,-0.7071067811865475,0.));
#42 = AXIS2_PLACEMENT_3D('',#40,#1,#41);
#43 = ELLIPSE('',#42,1.0,0.99);
#44 = EDGE_CURVE('',#27,#29,#43,.T.);
#45 = CARTESIAN_POINT('',({p0},0));
#46 = DIRECTION('',(0,0,1));
#47 = VECTOR('',#46,1.);
#48 = LINE('',#45,#47);
#49 = EDGE_CURVE('',#23,#29,#48,.T.);
#50 = ORIENTED_EDGE('',*,*,#34,.F.);
#51 = ORIENTED_EDGE('',*,*,#39,.T.);
#52 = ORIENTED_EDGE('',*,*,#44,.T.);
#53 = ORIENTED_EDGE('',*,*,#49,.F.);
#54 = EDGE_LOOP('',(#50,#51,#52,#53));
#55 = FACE_OUTER_BOUND('',#54,.T.);
#56 = ADVANCED_FACE('',(#55),#21,.T.);
#57 = OPEN_SHELL('',(#56));
#58 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );
#59 = ( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) );
#60 = ( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() );
#61 = UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.00001),#58,'distance_accuracy_value','maximum model space distance');
#62 = ( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#61)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#58,#59,#60)) REPRESENTATION_CONTEXT('Context','3D') );
#63 = SHELL_BASED_SURFACE_MODEL('',(#57));
#64 = CARTESIAN_POINT('',(0,0,0));
#65 = AXIS2_PLACEMENT_3D('',#64,#1,#2);
#66 = ADVANCED_BREP_SHAPE_REPRESENTATION('synthetic',(#63,#65),#62);
ENDSEC;
END-ISO-10303-21;
"#
    )
}

#[test]
fn step_import_product_identifiers_ignore_view_ids_and_placeholders() {
    for (product, view, revision, pn, rev) in [
        ("PN-P-001", "design", "B", "PN-P-001", "B"),
        ("UNKNOWN", "UNKNOWN", "ANY", "", ""),
        ("", "design", "", "", ""),
        ("B", "design", "B", "B", "B"),
    ] {
        let text = product_with_metadata()
            .replace("PRODUCT('BR-1042',", &format!("PRODUCT('{product}',"))
            .replace("PRODUCT_DEFINITION('BR-1042',", &format!("PRODUCT_DEFINITION('{view}',"))
            .replace("FORMATION('B',", &format!("FORMATION('{revision}',"))
            .replace("'drawing_number','R-77'", "'drawing_number','UNKNOWN'");
        let imp = step_import(&text).unwrap();
        assert_eq!(imp.tree[0].metadata.part_number, pn);
        assert_eq!(imp.tree[0].metadata.revision, rev);
    }
}

/// The read's one walk over the entities also counts the solid and tessellated items its
/// progress reports against, as many as the file holds.
#[test]
fn index_counts_the_solid_items_in_its_walk() {
    let text = tessellated_assembly(TETRAHEDRON);
    let ex = std::sync::Arc::new(p21::parse(&text).unwrap());
    let solid = |e: &Entity| solidcore_step::topology::is_solid_item(e.name()) || tessellated::is_item(e);
    let expected = ex.entities.values().filter(|&e| solid(e)).count();
    let meshes = ex.entities.values().filter(|&e| tessellated::is_item(e)).count();
    assert!(meshes > 0 && expected > meshes, "{expected} items, {meshes} tessellated");
    let mut rd = Reader::new(ex.clone(), 1);
    rd.index();
    assert_eq!(rd.solid_items, expected);
    let reading = LiveReading::with_selection_mode(&text, 1, true, None, None, None).unwrap();
    assert_eq!(reading.rd.solid_items, expected);
}

/// The walk goes in id order whatever order the file writes its entities in: of two styles on
/// one item, the lower id's colour is the item's.
#[test]
fn index_walks_the_entities_in_id_order() {
    let style = |id: u64, rgb: &str| {
        let [a, b, c, d, e, f, g] = [1, 2, 3, 4, 5, 6, 7].map(|i| id + i);
        format!(
            "#{id}=STYLED_ITEM('',(#{a}),#5);\n#{a}=PRESENTATION_STYLE_ASSIGNMENT((#{b}));\n#{b}=SURFACE_STYLE_USAGE(.BOTH.,#{c});\n#{c}=SURFACE_SIDE_STYLE('',(#{d}));\n#{d}=SURFACE_STYLE_FILL_AREA(#{e});\n#{e}=FILL_AREA_STYLE('',(#{f}));\n#{f}=FILL_AREA_STYLE_COLOUR('',#{g});\n#{g}=COLOUR_RGB('',{rgb});\n"
        )
    };
    let text = format!("{HEAD}{}{}#5=CARTESIAN_POINT('',(0.,0.,0.));\n{TAIL}", style(90, "0.,1.,0."), style(70, "1.,0.,0."));
    let ex = std::sync::Arc::new(p21::parse(&text).unwrap());
    let mut rd = Reader::new(ex, 1);
    rd.index();
    assert_eq!(rd.styled_items.len(), 2);
    assert_eq!(rd.colors.get(&5), Some(&[1.0, 0.0, 0.0]));
}

/// Time of a STEP file's structure read less its parse (the index walk and what follows it), on
/// a public part whose geometry is repeated as unlisted copies (about 18 000 entities a copy).
/// Run by hand, without other builds running:
/// `cargo test -p solidcraft-kernel-solidcore --lib -- step_in::tests::benchmark_structure_read --ignored --nocapture`.
#[test]
#[ignore = "benchmark: run by hand"]
fn benchmark_structure_read() {
    const GEOMETRY: [&str; 13] = [
        "CARTESIAN_POINT",
        "DIRECTION",
        "VECTOR",
        "LINE",
        "CIRCLE",
        "AXIS2_PLACEMENT_3D",
        "PLANE",
        "CYLINDRICAL_SURFACE",
        "CONICAL_SURFACE",
        "VERTEX_POINT",
        "EDGE_CURVE",
        "ORIENTED_EDGE",
        "EDGE_LOOP",
    ];
    const FACES: [&str; 3] = ["FACE_OUTER_BOUND", "FACE_BOUND", "ADVANCED_FACE"];
    let copies = solidcraft_geom::env::var("STEP_BENCH_COPIES").map(|s| s.parse::<u64>().unwrap().clamp(1, 200)).unwrap_or(50);
    let part = include_str!("../../../../tests/step-conformance/grooved_shaft.step");
    let (head, rest) = part.split_once("DATA;").unwrap();
    let (data, tail) = rest.split_once("ENDSEC;").unwrap();
    let lines: Vec<(u64, &str, &str)> = data
        .lines()
        .map(str::trim)
        .filter_map(|l| {
            let (id, body) = l.strip_prefix('#')?.split_once('=')?;
            Some((id.trim().parse().ok()?, body.split('(').next()?.trim(), l))
        })
        .collect();
    let top = lines.iter().map(|(id, _, _)| *id).max().unwrap();
    let copied: Vec<&(u64, &str, &str)> = lines.iter().filter(|(_, name, _)| GEOMETRY.contains(name) || FACES.contains(name)).collect();
    let ids: HashSet<u64> = copied.iter().map(|(id, _, _)| *id).collect();
    let mut text = format!("{head}DATA;\n");
    for &(_, _, l) in &lines {
        text.push_str(l);
        text.push('\n');
    }
    for copy in 1..=copies {
        for &&(_, _, l) in &copied {
            let mut rest = l;
            while let Some(at) = rest.find('#') {
                text.push_str(&rest[..=at]);
                rest = &rest[at + 1..];
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                let (number, after) = rest.split_at(digits);
                match number.parse::<u64>() {
                    Ok(id) if ids.contains(&id) => text.push_str(&(id + copy * top).to_string()),
                    _ => text.push_str(number),
                }
                rest = after;
            }
            text.push_str(rest);
            text.push('\n');
        }
    }
    text.push_str("ENDSEC;");
    text.push_str(tail);
    let entities = lines.len() as u64 + copies * copied.len() as u64;
    const { assert!(solidcraft_profile::COMPILED) };
    solidcraft_profile::set_enabled(true);
    let total =
        |report: &solidcraft_profile::Report, name: &str| report.rows.iter().find(|r| r.name == name).map_or(0.0, |r| r.total.as_secs_f64() * 1e3);
    let mut best = f64::INFINITY;
    for run in 0..5 {
        let mark = solidcraft_profile::mark();
        let reading = LiveReading::with_selection_mode(&text, 1, true, None, None, None).unwrap();
        let report = mark.report();
        assert!(!reading.tree.is_empty());
        drop(reading);
        let structure = total(&report, "step.read_structure") - total(&report, "step.parse");
        best = best.min(structure);
        println!(
            "STEP_BENCH structure_read entities={entities} bytes={} run={run} structure_less_parse_ms={structure:.1} index_ms={:.1}",
            text.len(),
            total(&report, "step.index")
        );
    }
    solidcraft_profile::set_enabled(false);
    println!("STEP_BENCH structure_read entities={entities} best_structure_less_parse_ms={best:.1}");
}

/// A solid's read shares its own work out only for a file's one solid, with workers to spare,
/// under a stop that does not count its polls: nothing is worked out ahead for a file of two
/// solids (they share the workers out already), on one worker, or under a counted stop (whose
/// polls on several threads would count in another order).
#[test]
fn only_a_files_one_solid_under_an_uncounted_stop_is_read_with_work_ahead() {
    assert!(alone(4, 1));
    assert!(!alone(4, 2));
    assert!(!alone(1, 1));
    assert!(!parallel::reads_beside(false));
    let (counted, _) = solidcraft_smlib::stop::within_polls(u64::MAX, || parallel::reads_beside(true));
    assert!(!counted);
    assert_eq!(parallel::reads_beside(true), parallel::workers() >= 2);
}

/// `loose_step_part.step`: a 9 x 7.2 x 3.6 mm box with a hole of radius 1.5, two of its corners
/// moved 0.7 mm off their edges. It reads the same whatever the design being evaluated asks for
/// (Certify geometry off or on), and as a design saved before #35269 reads it. With the setting
/// off it was read with an edge tolerance of 1.04 mm, over the 1 mm a body may have.
#[test]
fn a_loose_part_reads_the_same_with_certify_geometry_off() {
    use crate::rigor::{Rigor, with_rigor};
    let text = include_str!("../../tests/fixtures/loose_step_part.step");
    let read = |rigor, closed_surface_models| {
        forget_recent_step_imports();
        let mode = StepReadMode { closed_surface_models, ..Default::default() };
        with_rigor(rigor, || step_import_selection_shared_mode(text, None, mode)).unwrap()
    };
    let want = read(Rigor::Certified, true);
    let [part] = want.bodies.as_slice() else { panic!("{:?}", want.warnings) };
    for (rigor, mode) in [(Rigor::Fast, true), (Rigor::Certified, false), (Rigor::Fast, false)] {
        let got = read(rigor, mode);
        let [body] = got.bodies.as_slice() else { panic!("{rigor:?} {mode}: {:?}", got.warnings) };
        assert_eq!(body.body.record(), part.body.record(), "{rigor:?} {mode}");
        // Measured from its record alone, as a design opened from a file has it.
        let stored = crate::decode_native_body(&crate::encode_native_body(&body.body).unwrap()).unwrap();
        assert_eq!(measure(&stored).unwrap().faces, 5, "{rigor:?} {mode}");
    }
}

/// A bar 20 wide and 10 high from x = 0 into a boss of radius 20 and height 20 about x = 70, whose
/// wall's seam bends as some files write it: from the bar's top corner at 150° round the boss along
/// the circle at z = 10 to angle 0, then straight up, both edges used twice by the wall. The wall
/// came in as a rational spline, and a chamfer that ended on it could be refused. It is a cylinder,
/// and the bar's top edge at y = 10 takes a chamfer that runs out on it.
///
/// Across the bar the wall is at x = 70 − √(400 − y²), and with
/// `F(y) = ∫ √(400 − y²) dy = (y √(400 − y²)) / 2 + 200 asin(y / 20)`:
/// - the bar is `10 ∫ (70 − √(400 − y²)) dy` over −10 to 10, so `10 (1400 − 2 F(10))`, and the
///   boss `8000 π`;
/// - a 1 mm chamfer takes the height `y − 9` over y from 9 to 10 along the bar to the wall:
///   `∫ (y − 9)(70 − √(400 − y²)) dy = 35 − [−(400 − y²)^(3/2) / 3 − 9 F(y)]` from 9 to 10.
#[test]
fn a_boss_with_a_bent_seam_imports_as_a_cylinder_and_takes_a_chamfer_beside_it() {
    let mut w = Entities::default();
    let near = 70.0 - 300.0_f64.sqrt();
    let points = |w: &mut Entities, x: f64, y: f64| [0.0, 10.0].map(|z| (w.vertex([x, y, z]), [x, y, z]));
    let [a, b, p, q] = [(0.0, -10.0), (0.0, 10.0), (near, -10.0), (near, 10.0)].map(|(x, y)| points(&mut w, x, y));
    let [s, t] = [10.0, 20.0].map(|z| (w.vertex([90.0, 0.0, z]), [90.0, 0.0, z]));
    let line = |w: &mut Entities, (from, a): (usize, [f64; 3]), (to, b): (usize, [f64; 3])| {
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let o = w.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", a[0], a[1], a[2]));
        let dir = w.add(format!("DIRECTION('',({:?},{:?},{:?}))", d[0], d[1], d[2]));
        let v = w.add(format!("VECTOR('',#{dir},1.0)"));
        let l = w.add(format!("LINE('',#{o},#{v})"));
        w.add(format!("EDGE_CURVE('',#{from},#{to},#{l},.T.)"))
    };
    // Counter-clockwise about the boss from `from` to `to`.
    let arc = |w: &mut Entities, from: usize, to: usize, z: f64| {
        let axis = w.axis([70.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let c = w.add(format!("CIRCLE('',#{axis},20.0)"));
        w.add(format!("EDGE_CURVE('',#{from},#{to},#{c},.T.)"))
    };
    let [av, bv, pv, qv] = [a, b, p, q].map(|[low, high]| line(&mut w, low, high));
    let [end0, end1] = [0, 1].map(|k| line(&mut w, a[k], b[k]));
    let [ap0, ap1] = [0, 1].map(|k| line(&mut w, a[k], p[k]));
    let [bq0, bq1] = [0, 1].map(|k| line(&mut w, b[k], q[k]));
    let foot = arc(&mut w, p[0].0, q[0].0, 0.0);
    let shoulder = arc(&mut w, q[1].0, p[1].0, 10.0);
    let bend = arc(&mut w, s.0, q[1].0, 10.0);
    let rise = line(&mut w, s, t);
    let rim = arc(&mut w, t.0, t.0, 20.0);
    let plane = |w: &mut Entities, o: [f64; 3], z: [f64; 3], x: [f64; 3]| {
        let axis = w.axis(o, z, x);
        w.add(format!("PLANE('',#{axis})"))
    };
    let (ex, ey, ez) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let bottom = plane(&mut w, [0.0; 3], [0.0, 0.0, -1.0], ex);
    let bottom = w.face(&[(end0, true), (bq0, true), (foot, false), (ap0, false)], bottom);
    let end = plane(&mut w, [0.0; 3], [-1.0, 0.0, 0.0], ey);
    let end = w.face(&[(av, true), (end1, true), (bv, false), (end0, false)], end);
    let right = plane(&mut w, [0.0, -10.0, 0.0], [0.0, -1.0, 0.0], ex);
    let right = w.face(&[(ap0, true), (pv, true), (ap1, false), (av, false)], right);
    let left = plane(&mut w, [0.0, 10.0, 0.0], ey, ex);
    let left = w.face(&[(bv, true), (bq1, true), (qv, false), (bq0, false)], left);
    let top = plane(&mut w, [0.0, 0.0, 10.0], ez, ex);
    let top = w.face(&[(ap1, true), (shoulder, false), (bq1, false), (end1, false)], top);
    let lid = plane(&mut w, [70.0, 0.0, 20.0], ez, ex);
    let lid = w.face(&[(rim, true)], lid);
    let axis = w.axis([70.0, 0.0, 0.0], ez, ex);
    let wall = w.add(format!("CYLINDRICAL_SURFACE('',#{axis},20.0)"));
    let wall = w.face(
        &[(foot, true), (qv, true), (bend, false), (rise, true), (rim, false), (rise, false), (bend, true), (shoulder, true), (pv, false)],
        wall,
    );
    let text = w.solid(&[bottom, end, right, left, top, lid, wall]);

    let area = |y: f64| 0.5 * y * (400.0 - y * y).sqrt() + 200.0 * (y / 20.0).det_asin();
    let volume = 8000.0 * std::f64::consts::PI + 10.0 * (1400.0 - 2.0 * area(10.0));
    let moment = |y: f64| -(400.0 - y * y) * (400.0 - y * y).sqrt() / 3.0 - 9.0 * area(y);
    let taken = 35.0 - (moment(10.0) - moment(9.0));

    let imp = step_import(&text).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    let [body] = imp.bodies.as_slice() else { panic!("{} bodies", imp.bodies.len()) };
    assert!(body.closed && body.refused.is_none());
    let body = &body.body;
    let faces = measure(body).unwrap().faces;
    let round = (0..faces)
        .filter(|&f| matches!(crate::face_surface_kind(body, f), crate::FaceSurfaceKind::Analytic(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 20.0).abs() < 1e-9))
        .count();
    assert_eq!((faces, round), (7, 1), "the boss's wall is its cylinder");
    let got = body.volume_at(1e-4).unwrap();
    assert!(rel(got, volume) < 1e-7, "volume {got} vs {volume}");

    let made = crate::chamfer(body, &[Vec3::new(25.0, 10.0, 10.0)], 1.0).unwrap();
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    assert_eq!(measure(&made).unwrap().faces, 8);
    let got = made.volume_at(1e-4).unwrap();
    assert!((got - (volume - taken)).abs() < 1e-3, "chamfered {got} vs {}", volume - taken);
}

/// The queue's workers read the parts of a design saved before #35269 too: the reader takes what
/// they made and does not read each part a second time.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn parts_of_an_older_design_are_taken_from_the_queue() {
    let text = boxes_step(3 * MAX_WINDOW, "older design");
    let mut reading = StepReading::with_workers(&text, 2).unwrap();
    reading.rd.closed_surface_models = false;
    let ex = reading.rd.ex.clone();
    parallel::with_queue(&ex, 2, 0, |queue| {
        let queue = queue.expect("the STEP worker pool");
        assert!(reading.rd.convert_window(false, Some(queue)));
        let taken: Vec<u64> = reading.rd.plan.iter().take(MAX_WINDOW).map(|p| p.item).collect();
        assert!(taken.iter().all(|item| !queue.pending_contains(*item)), "every part published was taken from the queue");
    });
}

/// Two free curves and the sets listing them: a trimmed line with no name of its own, in a
/// set named "Guides", and a line named "Spine" that two sets list. The set also lists a point.
const FREE_CURVES: &str = "#101=CARTESIAN_POINT('',(0.,0.,0.));\n\
     #102=DIRECTION('',(1.,0.,0.));\n\
     #103=VECTOR('',#102,1.);\n\
     #104=LINE('',#101,#103);\n\
     #105=TRIMMED_CURVE('',#104,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(10.)),.T.,.PARAMETER.);\n\
     #106=LINE('Spine',#101,#103);\n\
     #107=GEOMETRIC_CURVE_SET('Guides',(#101,#105,#106));\n\
     #108=GEOMETRIC_SET('',(#106));\n\
     #109=SHAPE_REPRESENTATION('',(#107,#108),$);\n";

#[test]
fn a_file_of_free_curves_alone_is_refused_saying_so() {
    // Two curves by hand: #105 (its basis #104 is not listed itself) and #106, listed twice and
    // counted once. #101 is a point.
    let text = format!("{HEAD}{FREE_CURVES}{TAIL}");
    let error = step_import(&text).expect_err("nothing to build").to_string();
    assert!(error.contains("STEP import: no bodies (the file holds only free curves"), "{error}");
    assert!(error.contains("2 free curve(s) (\"Guides\", \"Spine\")"), "{error}");
}

#[test]
fn free_curves_beside_a_solid_are_warned_of_and_an_edges_curve_is_not_counted() {
    let ball = seam_sphere_step(Vec3::ZERO, 2.0, Vec3::Z, Vec3::X, 0.0, false, std::f64::consts::PI);
    // #13 is the circle the ball's one edge lies on: listed in a set, it is still the edge's.
    let edges_only = "#110=GEOMETRIC_CURVE_SET('Seam',(#13));\n#111=SHAPE_REPRESENTATION('',(#110),$);\n";
    let plain = step_import(&ball.replace(TAIL, &format!("{edges_only}{TAIL}"))).unwrap();
    assert!(!plain.warnings.iter().any(|w| w.contains("free curve")), "{:?}", plain.warnings);

    let imp = step_import(&ball.replace(TAIL, &format!("{edges_only}{FREE_CURVES}{TAIL}"))).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    // 4/3 pi 2^3
    let volume = measure(&imp.bodies[0].body).unwrap().volume;
    assert!(rel(volume, 32.0 * std::f64::consts::PI / 3.0) < 1e-6, "volume {volume}");
    let said: Vec<&String> = imp.warnings.iter().filter(|w| w.contains("free curve")).collect();
    assert_eq!(said.len(), 1, "{:?}", imp.warnings);
    assert!(said[0].starts_with("2 free curve(s) (\"Guides\", \"Spine\") not imported"), "{said:?}");
}

#[test]
fn free_curves_in_a_complex_set_or_a_bounded_surface_curve_are_counted() {
    // The set of a complex instance keeps its list in the GEOMETRIC_SET record. #121 is one
    // more curve, made from #104, which no set lists itself: #105, #106 and #121 are three.
    let more = "#120=(GEOMETRIC_CURVE_SET()GEOMETRIC_REPRESENTATION_ITEM()GEOMETRIC_SET((#105,#106,#121))REPRESENTATION_ITEM('Rails'));\n\
                #121=BOUNDED_SURFACE_CURVE('',#104,(),.CURVE_3D.);\n\
                #122=SHAPE_REPRESENTATION('',(#120),$);\n";
    let lines = "#101=CARTESIAN_POINT('',(0.,0.,0.));\n#102=DIRECTION('',(1.,0.,0.));\n#103=VECTOR('',#102,1.);\n\
                 #104=LINE('',#101,#103);\n#105=LINE('',#101,#103);\n#106=LINE('Spine',#101,#103);\n";
    let error = step_import(&format!("{HEAD}{lines}{more}{TAIL}")).expect_err("nothing to build").to_string();
    assert!(error.contains("3 free curve(s) (\"Rails\", \"Spine\""), "{error}");
}

#[test]
fn an_edges_curve_under_a_surface_and_a_trimmed_curve_is_not_free() {
    let ball = seam_sphere_step(Vec3::ZERO, 2.0, Vec3::Z, Vec3::X, 0.0, false, std::f64::consts::PI);
    assert!(ball.contains("#13,.T.);"), "{ball}");
    let wrapped = "#120=SURFACE_CURVE('',#121,(),.CURVE_3D.);\n\
                   #121=TRIMMED_CURVE('',#13,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(180.)),.T.,.PARAMETER.);\n\
                   #122=GEOMETRIC_CURVE_SET('Seam',(#13,#121,#120));\n\
                   #123=SHAPE_REPRESENTATION('',(#122),$);\n";
    let text = ball.replace("#13,.T.);", "#120,.T.);").replace(TAIL, &format!("{wrapped}{TAIL}"));
    let imp = step_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("free curve")), "{:?}", imp.warnings);
}

#[test]
fn a_plane_beside_free_curves_keeps_the_reason_the_file_built_nothing() {
    let plane = "#130=AXIS2_PLACEMENT_3D('',#101,$,$);\n#131=PLANE('',#130);\n#132=SHAPE_REPRESENTATION('',(#131),$);\n";
    let error = step_import(&format!("{HEAD}{FREE_CURVES}{plane}{TAIL}")).expect_err("nothing to build").to_string();
    assert!(error.contains("STEP import: no bodies (the file has no solids)"), "{error}");

    // An earlier cause, which sorts after the count, is still the one given.
    let head = HEAD.replace("AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }", "HAND_MADE");
    let error = step_import(&format!("{head}{FREE_CURVES}{plane}{TAIL}")).expect_err("nothing to build").to_string();
    assert!(error.contains("no bodies (the file's schema HAND_MADE"), "{error}");
}

/// Writes the CLOSED_SHELL of a prism to `s`, its entities numbered on from `next`: `corners` is its
/// outline at the bottom, counter-clockwise from above, then at the top, each side a PLANE, but the one
/// from corner `round.0` a quarter round about the point `round.1`.
fn prism_shell(s: &mut String, next: &mut u64, corners: &[[f64; 3]], round: Option<(usize, [f64; 2])>) -> u64 {
    let n = corners.len() / 2;
    let mut add = |line: String| {
        *next += 1;
        *s += &format!("#{next}={line};\n");
        *next
    };
    let xyz = |p: [f64; 3]| format!("({:.17E},{:.17E},{:.17E})", p[0], p[1], p[2]);
    let minus = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let vertices: Vec<u64> = corners
        .iter()
        .map(|&p| {
            let point = add(format!("CARTESIAN_POINT('',{})", xyz(p)));
            add(format!("VERTEX_POINT('',#{point})"))
        })
        .collect();
    let mut edges = std::collections::HashMap::new();
    let mut cycles: Vec<Vec<usize>> = vec![(0..n).rev().collect(), (n..2 * n).collect()];
    cycles.extend((0..n).map(|i| vec![i, (i + 1) % n, (i + 1) % n + n, i + n]));
    let mut faces = Vec::new();
    for (f, cycle) in cycles.iter().enumerate() {
        let mut uses = Vec::new();
        for (k, &a) in cycle.iter().enumerate() {
            let z = cycle[(k + 1) % cycle.len()];
            let (lo, hi) = (a.min(z), a.max(z));
            let edge = *edges.entry((lo, hi)).or_insert_with(|| {
                if let Some((_, [x, y])) = round.filter(|r| lo % n == r.0 && hi == lo + 1) {
                    let r = (corners[lo][0] - x).det_hypot(corners[lo][1] - y);
                    let point = add(format!("CARTESIAN_POINT('',{})", xyz([x, y, corners[lo][2]])));
                    let axis = add(format!("DIRECTION('',{})", xyz([0.0, 0.0, 1.0])));
                    let axes = add(format!("AXIS2_PLACEMENT_3D('',#{point},#{axis},$)"));
                    let circle = add(format!("CIRCLE('',#{axes},{r:.17E})"));
                    return add(format!("EDGE_CURVE('',#{},#{},#{circle},.T.)", vertices[lo], vertices[hi]));
                }
                let point = add(format!("CARTESIAN_POINT('',{})", xyz(corners[lo])));
                let way = add(format!("DIRECTION('',{})", xyz(minus(corners[hi], corners[lo]))));
                let vector = add(format!("VECTOR('',#{way},1.)"));
                let line = add(format!("LINE('',#{point},#{vector})"));
                add(format!("EDGE_CURVE('',#{},#{},#{line},.T.)", vertices[lo], vertices[hi]))
            });
            uses.push(format!("#{}", add(format!("ORIENTED_EDGE('',*,*,#{edge},{})", if a == lo { ".T." } else { ".F." }))));
        }
        let along = minus(corners[cycle[1]], corners[cycle[0]]);
        let (normal, x) = match f {
            0 => ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
            1 => ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            _ => ([along[1], -along[0], 0.0], along),
        };
        let origin = add(format!("CARTESIAN_POINT('',{})", xyz(corners[cycle[0]])));
        let (z, x) = (add(format!("DIRECTION('',{})", xyz(normal))), add(format!("DIRECTION('',{})", xyz(x))));
        let axes = add(format!("AXIS2_PLACEMENT_3D('',#{origin},#{z},#{x})"));
        let plane = match round.filter(|r| f == r.0 + 2) {
            Some((k, [x, y])) => {
                let r = (corners[k][0] - x).det_hypot(corners[k][1] - y);
                let point = add(format!("CARTESIAN_POINT('',{})", xyz([x, y, 0.0])));
                let axis = add(format!("DIRECTION('',{})", xyz([0.0, 0.0, 1.0])));
                let axes = add(format!("AXIS2_PLACEMENT_3D('',#{point},#{axis},$)"));
                add(format!("CYLINDRICAL_SURFACE('',#{axes},{r:.17E})"))
            }
            None => add(format!("PLANE('',#{axes})")),
        };
        let ring = add(format!("EDGE_LOOP('',({}))", uses.join(",")));
        let bound = add(format!("FACE_OUTER_BOUND('',#{ring},.T.)"));
        faces.push(format!("#{}", add(format!("ADVANCED_FACE('',(#{bound}),#{plane},.T.)"))));
    }
    add(format!("CLOSED_SHELL('',({}))", faces.join(",")))
}

/// A 20 x 10 x 5 mm block (volume 1000) in a file stating `accuracy`, with a corner cut by a side for
/// each `(corner, leg, off)`: the corner counted from (0, 0) counter-clockwise, the side `leg` * sqrt(2)
/// wide, its two top corners `off` above the top PLANE. With `wall`, the block has a 1 mm high hollow at
/// half its height, whose upright corner line runs `wall` mm inside both faces at the corner (20, 0).
/// With `round`, the last side is a quarter round of radius `leg` instead of flat.
fn block_with_narrow_sides(sides: &[(usize, f64, f64)], round: bool, wall: Option<f64>, accuracy: f64) -> String {
    let mut outline = Vec::new();
    // each corner with the way its outline comes in and the way it goes on
    let corners = [
        ([0.0, 0.0], [0.0, -1.0], [1.0, 0.0]),
        ([20.0, 0.0], [1.0, 0.0], [0.0, 1.0]),
        ([20.0, 10.0], [0.0, 1.0], [-1.0, 0.0]),
        ([0.0, 10.0], [-1.0, 0.0], [0.0, -1.0]),
    ];
    for (k, &([x, y], came, on)) in corners.iter().enumerate() {
        match sides.iter().find(|s| s.0 == k) {
            Some(&(_, leg, off)) => {
                outline.push(([x - leg * came[0], y - leg * came[1]], off));
                outline.push(([x + leg * on[0], y + leg * on[1]], off));
            }
            None => outline.push(([x, y], 0.0)),
        }
    }
    let mut corners: Vec<[f64; 3]> = outline.iter().map(|&([x, y], _)| [x, y, 0.0]).collect();
    corners.extend(outline.iter().map(|&([x, y], off)| [x, y, 5.0 + off]));
    let (mut s, mut next) = (String::from(HEAD), 200);
    // (only used at the corner (0, 10), whose side is the outline's last)
    let round = sides.last().filter(|_| round).map(|&(_, leg, _)| (outline.len() - 2, [leg, 10.0 - leg]));
    let shell = prism_shell(&mut s, &mut next, &corners, round);
    let solid = if let Some(wall) = wall {
        let (x, y) = ([18.0, 20.0 - wall], [wall, 2.0]);
        let corners: Vec<[f64; 3]> =
            [2.0, 3.0].into_iter().flat_map(|z| [[x[0], y[0], z], [x[1], y[0], z], [x[1], y[1], z], [x[0], y[1], z]]).collect();
        let hollow = prism_shell(&mut s, &mut next, &corners, None);
        s += &format!("#{}=ORIENTED_CLOSED_SHELL('',*,#{hollow},.F.);\n", next + 1);
        s += &format!("#{}=BREP_WITH_VOIDS('Block',#{shell},(#{}));\n", next + 2, next + 1);
        next + 2
    } else {
        s += &format!("#{}=MANIFOLD_SOLID_BREP('Block',#{shell});\n", next + 1);
        next + 1
    };
    s += &format!("#1={MILLIMETRES};\n#2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n");
    s += &format!("#3=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({accuracy:.17E}),#1,'distance_accuracy_value','');\n");
    s += "#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#3))GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2))REPRESENTATION_CONTEXT('',''));\n";
    s += &format!("#5=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{solid}),#4);\n");
    s + TAIL
}

/// [`block_with_narrow_sides`] with one side and no hollow.
fn block_with_a_narrow_side_off_its_top(leg: f64, off: f64, accuracy: f64) -> String {
    block_with_narrow_sides(&[(1, leg, off)], false, None, accuracy)
}

/// The bodies of `text`'s import as its check left them (healed where they are), and what it says.
fn healed_import(text: &str) -> (Vec<ImportedBody>, Vec<ImportIssue>) {
    let imp = step_import(text).unwrap();
    (imp.bodies, imp.report.issues)
}

/// #42563: a part with a side narrower than twice its edge's distance from the top face failed SMLib's
/// check with "Bad UVTrimCurve" and "Edge Length less than Edge tolerance", and nothing could be done
/// to it. It comes in as the plain block now, and the import says so. Only the edges at that side's
/// two ends (five, once it is gone) are wider than the reader left them: every other edge and the body
/// keep theirs.
#[test]
fn a_part_with_a_narrow_side_off_its_top_comes_in_healed() {
    // The last two sides are 1.4 and 1.9 gaps wide (gap 0.008 mm): the check refuses one under two.
    let blocks = [(3e-3, 1e-2, 1e-3), (3e-3, 1e-2, 5e-3), (8e-4, 2e-3, 5e-3), (8e-4, 1e-2, 1e-3), (8e-3, 8e-3, 1e-3), (1.1e-2, 8e-3, 1e-3)];
    for (leg, off, accuracy) in blocks {
        let text = block_with_a_narrow_side_off_its_top(leg, off, accuracy);
        let read = {
            let _off = crate::heal_preference_for_tests(false);
            let (bodies, issues) = healed_import(&text);
            assert!(issues.iter().any(|i| i.kind == IssueKind::NeedsRepair), "{leg} {off} {accuracy}: {issues:?}");
            bodies[0].body.record().clone()
        };
        let (bodies, issues) = healed_import(&text);
        assert!(issues.iter().all(|i| i.kind != IssueKind::NeedsRepair), "{leg} {off} {accuracy}: {issues:?}");
        assert!(issues.iter().any(|i| i.kind == IssueKind::Repaired && i.detail.contains("made one edge")), "{leg} {off} {accuracy}: {issues:?}");
        let body = &bodies[0].body;
        assert_eq!((body.face_count(), body.edge_count(), body.vertex_count()), (6, 12, 8));
        assert_eq!(crate::validation::failing_check(body).unwrap(), crate::validation::Checked::Passed);
        let volume = measure(body).unwrap().volume;
        assert!((volume - 1000.0).abs() < 1e-3, "{leg} {off} {accuracy}: {volume}");
        // four times the gap and how far a corner moves (half the side, at most the gap)
        let record = body.record();
        let widest = record.edges.iter().map(|e| e.tolerance).fold(0.0, f64::max);
        assert!(widest <= 8.0 * off * (1.0 + 1e-6), "{leg} {off} {accuracy}: {widest}");
        assert_eq!(record.tolerance, read.tolerance, "{leg} {off} {accuracy}");
        let as_read = read.edges.iter().map(|e| e.tolerance).fold(f64::INFINITY, f64::min);
        assert!(
            record.edges.iter().filter(|e| e.tolerance > as_read * (1.0 + 1e-9)).count() <= 5,
            "{leg} {off} {accuracy}: {:?}",
            record.edges.iter().map(|e| e.tolerance).collect::<Vec<_>>()
        );
    }
}

/// A block whose narrow side is healed takes a cut, away from that side and across it.
#[test]
fn a_part_healed_of_a_narrow_side_takes_a_cut() {
    let (bodies, _) = healed_import(&block_with_a_narrow_side_off_its_top(3e-3, 1e-2, 1e-3));
    assert_eq!(bodies[0].body.face_count(), 6);
    let v = Vec3::new;
    for (from, to, left) in [(v(8.0, 3.0, -2.0), v(12.0, 7.0, 8.0), 920.0), (v(18.0, -1.0, 2.0), v(22.0, 3.0, 12.0), 982.0)] {
        let tool = box_solid(from, to).unwrap();
        let cut = boolean(&bodies[0].body, &tool, BoolOp::Cut).unwrap().expect("a body is left");
        // (what refuses a feature's result in the program: the cut alone does not check it)
        crate::validation::check_kept(&cut).unwrap();
        let volume = measure(&cut).unwrap().volume;
        assert!((volume - left).abs() < 0.05, "{volume}, not {left}");
    }
}

/// A gap that would take more than 0.1 mm of tolerance to cover, or over 990 times what the file states,
/// stays as it was read: the part comes in with its narrow side, and still needs repair.
#[test]
fn a_part_whose_gap_is_too_wide_for_a_tolerance_still_needs_repair() {
    for (off, accuracy) in [(3e-2, 1e-3), (1e-2, 1e-5)] {
        let (bodies, issues) = healed_import(&block_with_a_narrow_side_off_its_top(3e-3, off, accuracy));
        assert!(issues.iter().any(|i| i.kind == IssueKind::NeedsRepair), "{off} {accuracy}: {issues:?}");
        assert!(issues.iter().all(|i| !i.detail.contains("made one edge")), "{off} {accuracy}: {issues:?}");
        assert_eq!(bodies[0].body.face_count(), 7, "{off} {accuracy}");
    }
}

/// A narrow side whose edges lie on their faces, or off them by less than half its width, passes the
/// check and stays.
#[test]
fn a_sound_narrow_side_stays() {
    for (leg, off) in [(3e-3, 0.0), (1.2e-2, 8e-3)] {
        let (bodies, issues) = healed_import(&block_with_a_narrow_side_off_its_top(leg, off, 1e-3));
        assert!(issues.iter().all(|i| i.kind != IssueKind::NeedsRepair && !i.detail.contains("made one edge")), "{leg} {off}: {issues:?}");
        assert_eq!(bodies[0].body.face_count(), 7, "{leg} {off}");
    }
}

/// A roof of five flat faces, 2 mm and `ridge` by 20 mm and 8 mm high, in a file that states 0.01 mm. Its
/// ridge is an edge `ridge` mm long, on both its faces. The slanted edge from the origin to it is bent: its
/// middle lies 0.99 `bend` mm off the steep end face and a quarter of `bend` off the other, to the side its
/// end moves to when the ridge is made a point where `bend` is positive. A base edge bends 0.003 mm out of
/// its line, 0.0019 mm off its slanted face, so the file is read as stated and not finer.
fn roof_with_a_tiny_ridge(ridge: f64, bend: f64) -> String {
    use std::fmt::Write as _;
    let corners = [[0.0, 0.0, 0.0], [2.0 + ridge, 0.0, 0.0], [2.0 + ridge, 20.0, 0.0], [0.0, 20.0, 0.0], [1.0, 10.0, 8.0], [1.0 + ridge, 10.0, 8.0]];
    let mut s = String::new();
    let mut next = 100u64;
    let mut add = |line: String| {
        next += 1;
        let _ = writeln!(s, "#{next}={line};");
        next
    };
    let xyz = |p: [f64; 3]| format!("({:.17E},{:.17E},{:.17E})", p[0], p[1], p[2]);
    let minus = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let vertices = corners.map(|p| {
        let point = add(format!("CARTESIAN_POINT('',{})", xyz(p)));
        add(format!("VERTEX_POINT('',#{point})"))
    });
    // into the roof from both its faces
    let inwards = [8.0, 0.8, -2.0f64];
    let long = inwards.iter().map(|x| x * x).sum::<f64>().sqrt();
    let mut edges = std::collections::HashMap::new();
    let mut faces = Vec::new();
    for cycle in [vec![0, 3, 2, 1], vec![0, 1, 5, 4], vec![1, 2, 5], vec![2, 3, 4, 5], vec![3, 0, 4]] {
        let mut uses = Vec::new();
        for (k, &a) in cycle.iter().enumerate() {
            let z = cycle[(k + 1) % cycle.len()];
            let (lo, hi) = (a.min(z), a.max(z));
            let edge = *edges.entry((lo, hi)).or_insert_with(|| {
                let (p, d) = (corners[lo], minus(corners[hi], corners[lo]));
                let push = match (lo, hi) {
                    (0, 4) => Some(inwards.map(|x| x / long * bend * 4.0 / 3.0)),
                    (2, 3) => Some([0.0, 4e-3, 0.0]),
                    _ => None,
                };
                let curve = if let Some(push) = push {
                    let at = [(0.0, 0.0), (1.0 / 3.0, 1.0), (2.0 / 3.0, 1.0), (1.0, 0.0)];
                    let poles = at.map(|(t, by)| {
                        let q = [0, 1, 2].map(|i| p[i] + t * d[i] + by * push[i]);
                        format!("#{}", add(format!("CARTESIAN_POINT('',{})", xyz(q))))
                    });
                    add(format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.)", poles.join(",")))
                } else {
                    let point = add(format!("CARTESIAN_POINT('',{})", xyz(p)));
                    let along = add(format!("DIRECTION('',{})", xyz(d)));
                    let vector = add(format!("VECTOR('',#{along},1.)"));
                    add(format!("LINE('',#{point},#{vector})"))
                };
                add(format!("EDGE_CURVE('',#{},#{},#{curve},.T.)", vertices[lo], vertices[hi]))
            });
            uses.push(format!("#{}", add(format!("ORIENTED_EDGE('',*,*,#{edge},{})", if a == lo { ".T." } else { ".F." }))));
        }
        let x = minus(corners[cycle[1]], corners[cycle[0]]);
        let normal = cross(x, minus(corners[cycle[cycle.len() - 1]], corners[cycle[0]]));
        let point = add(format!("CARTESIAN_POINT('',{})", xyz(corners[cycle[0]])));
        let normal = add(format!("DIRECTION('',{})", xyz(normal)));
        let x = add(format!("DIRECTION('',{})", xyz(x)));
        let place = add(format!("AXIS2_PLACEMENT_3D('',#{point},#{normal},#{x})"));
        let plane = add(format!("PLANE('',#{place})"));
        let around = add(format!("EDGE_LOOP('',({}))", uses.join(",")));
        let bound = add(format!("FACE_OUTER_BOUND('',#{around},.T.)"));
        faces.push(format!("#{}", add(format!("ADVANCED_FACE('',(#{bound}),#{plane},.T.)"))));
    }
    let shell = add(format!("CLOSED_SHELL('',({}))", faces.join(",")));
    let solid = add(format!("MANIFOLD_SOLID_BREP('Block',#{shell})"));
    let mut text = format!("{HEAD}{s}#1={MILLIMETRES};\n#2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n");
    text += "#3=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-2),#1,'distance_accuracy_value','');\n";
    text += "#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#3))GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2))REPRESENTATION_CONTEXT('',''));\n";
    text += &format!("#5=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{solid}),#4);\n");
    text + TAIL
}

/// #42664: a part with a tiny edge between two normal faces failed SMLib's check, and every cut that left
/// that edge refused, where an edge beside it lay a little off its faces. It comes in with that edge made a
/// point now, and the import says so; every face stays.
#[test]
fn a_tiny_edge_beside_a_loose_one_is_made_a_point() {
    for (ridge, bend) in [(4.6e-3, 2.2e-3), (4.6e-3, 3e-3), (4.95e-3, 2.2e-3), (3e-3, 2.4e-3), (3e-3, 3e-3)] {
        let text = roof_with_a_tiny_ridge(ridge, bend);
        {
            let _off = crate::heal_preference_for_tests(false);
            let (_, issues) = healed_import(&text);
            assert!(issues.iter().any(|i| i.kind == IssueKind::NeedsRepair), "{ridge} {bend}: {issues:?}");
        }
        let (bodies, issues) = healed_import(&text);
        assert!(issues.iter().all(|i| i.kind != IssueKind::NeedsRepair), "{ridge} {bend}: {issues:?}");
        assert!(issues.iter().any(|i| i.kind == IssueKind::Repaired && i.detail.contains("made a point")), "{ridge} {bend}: {issues:?}");
        let body = &bodies[0].body;
        assert_eq!((body.face_count(), body.edge_count(), body.vertex_count()), (5, 8, 5));
        assert_eq!(crate::validation::failing_check(body).unwrap(), crate::validation::Checked::Passed);
        let volume = measure(body).unwrap().volume;
        assert!((volume - 320.0 / 3.0).abs() < 0.6, "{ridge} {bend}: {volume}");
        let most = body.record().edges.iter().map(|e| e.tolerance).fold(0.0, f64::max);
        assert!(most < 0.03, "{ridge} {bend}: an edge holds {most}");
    }
}

/// The part of #42664 takes a cut far from where its tiny edge was, and one right there.
#[test]
fn a_part_healed_of_a_tiny_edge_takes_a_cut() {
    let (bodies, _) = healed_import(&roof_with_a_tiny_ridge(4.6e-3, 2.2e-3));
    let whole = measure(&bodies[0].body).unwrap().volume;
    let v = Vec3::new;
    for (from, to, gone) in [(v(0.8, 2.0, -1.0), v(1.2, 4.0, 1.0), 0.8), (v(0.5, 9.0, 7.0), v(1.5, 11.0, 9.0), 0.2022)] {
        let tool = box_solid(from, to).unwrap();
        let cut = boolean(&bodies[0].body, &tool, BoolOp::Cut).unwrap().expect("a body is left");
        // (what refuses a feature's result in the program: the cut alone does not check it)
        crate::validation::check_kept(&cut).unwrap();
        let volume = measure(&cut).unwrap().volume;
        assert!((whole - volume - gone).abs() < 2e-3, "{} went, not {gone}", whole - volume);
    }
}

/// Where the edges beside a tiny one hold enough as they are, the heal that grows no tolerance makes it a
/// point, as before.
#[test]
fn a_tiny_edge_whose_neighbours_hold_enough_needs_no_more_tolerance() {
    for bend in [-2.2e-3, 0.0, 1e-3] {
        let (bodies, issues) = healed_import(&roof_with_a_tiny_ridge(4.6e-3, bend));
        assert!(issues.iter().all(|i| i.kind != IssueKind::NeedsRepair && !i.detail.contains("made a point (")), "{bend}: {issues:?}");
        assert_eq!((bodies[0].body.face_count(), bodies[0].body.edge_count()), (5, 8), "{bend}");
    }
}

/// Two corners cut off one block, across from each other: the narrow side that fails the check goes, and
/// the other, 2.1 gaps wide, which passes, stays, though its tolerance is longer than it is wide. Beside
/// each other, one top edge ends at both, and the tolerance it needs would reach across the sound side:
/// then both stay, and the part still needs repair.
#[test]
fn a_sound_narrow_side_stays_beside_one_that_is_healed() {
    for (corner, faces) in [(3, 7), (2, 8)] {
        let (bodies, issues) = healed_import(&block_with_narrow_sides(&[(1, 3e-3, 1e-2), (corner, 1.2e-2, 8e-3)], false, None, 1e-3));
        let healed = issues.iter().any(|i| i.kind == IssueKind::Repaired && i.detail.contains("a side at most 4.24e-3 mm wide"));
        assert_eq!((bodies[0].body.face_count(), healed), (faces, faces == 7), "{corner}: {issues:?}");
        assert_eq!(issues.iter().any(|i| i.kind == IssueKind::NeedsRepair), !healed, "{corner}: {issues:?}");
        let [x, y] = if corner == 3 { [0.0, 10.0] } else { [20.0, 10.0] };
        let there = bodies[0].body.record().vertices.iter().filter(|v| (v.point[0] - x).abs() < 0.1 && (v.point[1] - y).abs() < 0.1).count();
        assert_eq!(there, 4, "the sound side's four corners");
    }
}

/// The heal widens the upright edges at the side along all their 5 mm, to a tube of 0.0042 mm. Where a
/// hollow's wall runs inside that tube at half height, far from every vertex, the side stays and the
/// part still needs repair; with the hollow half a millimetre further in, the side goes.
#[test]
fn a_narrow_side_stays_where_a_widened_edge_would_reach_a_wall() {
    for (wall, faces) in [(0.5, 12), (3.5e-3, 13)] {
        let (bodies, issues) = healed_import(&block_with_narrow_sides(&[(1, 3e-3, 1e-2)], false, Some(wall), 1e-3));
        let healed = issues.iter().any(|i| i.detail.contains("made one edge"));
        assert_eq!((bodies[0].body.face_count(), healed), (faces, faces == 12), "{wall}: {issues:?}");
        assert_eq!(issues.iter().any(|i| i.kind == IssueKind::NeedsRepair), !healed, "{wall}: {issues:?}");
    }
}

/// #43399: the heal of a narrow side is kept only where it takes that side and nothing else. Where the
/// edges at a second side hold more than that side is wide, it would take that side too, and it stops
/// there: it is less work than where they hold less and the heal is kept, though that takes one side.
#[test]
fn the_heal_of_a_narrow_side_stops_where_it_would_take_more_than_the_side() {
    let heal = |held: f64| {
        let body = {
            let _off = crate::heal_preference_for_tests(false);
            let (mut bodies, _) = healed_import(&block_with_narrow_sides(&[(1, 3e-3, 1e-2), (3, 3e-3, 0.0)], false, None, 1e-3));
            bodies.remove(0).body
        };
        let mut record = body.record().clone();
        let second: Vec<bool> = record.vertices.iter().map(|v| v.point[0] < 0.1 && v.point[1] > 9.9).collect();
        for e in record.edges.iter_mut().filter(|e| e.vertices.iter().any(|&v| second[v as usize])) {
            e.tolerance = e.tolerance.max(held);
            for v in e.vertices {
                let v = &mut record.vertices[v as usize];
                v.tolerance = v.tolerance.max(held);
            }
        }
        let body = crate::body::Body::from_record(record).unwrap();
        let own = crate::validation::failing_check(&body).unwrap();
        let own = own.failure().expect("the part fails its check");
        let counted = solidcore_ops::cancel::CancelToken::after_polls(u64::MAX);
        let healed = solidcore_ops::cancel::within(&counted, || crate::tolerance_heal::heal_narrow_sides(&body, own)).unwrap();
        (healed.map(|(healed, _)| healed.face_count()), counted.polls().unwrap())
    };
    let ((kept, whole), (refused, stopped)) = (heal(1e-3), heal(1e-2));
    assert_eq!((kept, refused), (Some(7), None));
    assert!(stopped < whole, "{stopped} polls, {whole} for the heal that is kept");
}

/// A sound quarter round across from the narrow side that is healed stays: its arc is 0.0168 mm long,
/// over twice its 0.008 mm gap, so the check passes it, though its ends are only 0.0151 mm apart.
#[test]
fn a_sound_narrow_round_stays_beside_a_side_that_is_healed() {
    let (bodies, issues) = healed_import(&block_with_narrow_sides(&[(1, 3e-3, 1e-2), (3, 1.07e-2, 8e-3)], true, None, 1e-3));
    assert!(issues.iter().any(|i| i.kind == IssueKind::Repaired && i.detail.contains("a side at most 4.24e-3 mm wide")), "{issues:?}");
    assert!(issues.iter().all(|i| i.kind != IssueKind::NeedsRepair), "{issues:?}");
    let faces = &bodies[0].body.record().faces;
    assert_eq!((faces.len(), faces.iter().filter(|f| matches!(f.surface, solidcore_record::brep::Surface::Cylinder { .. })).count()), (7, 1));
}

/// Two narrow sides that fail the check both go. Where the gap at the second is too wide for a
/// tolerance, the first still goes, and the import says what is left.
#[test]
fn each_narrow_side_goes_whatever_else_the_part_fails() {
    for (off, faces) in [(1e-2, 6), (3e-2, 7)] {
        let (bodies, issues) = healed_import(&block_with_narrow_sides(&[(1, 3e-3, 1e-2), (3, 3e-3, off)], false, None, 1e-3));
        assert!(issues.iter().any(|i| i.kind == IssueKind::Repaired && i.detail.contains("made one edge")), "{off}: {issues:?}");
        assert_eq!(bodies[0].body.face_count(), faces, "{off}");
        assert_eq!(issues.iter().any(|i| i.kind == IssueKind::NeedsRepair), faces == 7, "{off}: {issues:?}");
    }
}

/// A plate 12 x 4 x `height` with a groove through its top side whose floor is an arc of `radius`
/// and `sweep` radians, in a file that states `stated` mm. The wall's frame puts a quarter line of the
/// cylinder `past` mm before the arc's end: the stored wall ends there, the arc that much past it.
fn plate_with_a_groove(radius: f64, sweep: f64, height: f64, past: f64, stated: f64) -> String {
    let entities = std::cell::RefCell::new((String::from(HEAD), 1000u64));
    let e = |text: String| {
        let mut all = entities.borrow_mut();
        all.1 += 1;
        let id = all.1;
        all.0 += &format!("#{id}={text};\n");
        format!("#{id}")
    };
    let three = |p: [f64; 3]| format!("({:.17E},{:.17E},{:.17E})", p[0], p[1], p[2]);
    let pt = |p: [f64; 3]| e(format!("CARTESIAN_POINT('',{})", three(p)));
    let di = |p: [f64; 3]| e(format!("DIRECTION('',{})", three(p)));
    let ax = |o: [f64; 3], z: [f64; 3], x: [f64; 3]| {
        let (o, z, x) = (pt(o), di(z), di(x));
        e(format!("AXIS2_PLACEMENT_3D('',{o},{z},{x})"))
    };
    let half = 0.5 * sweep;
    let (cx, cy, open) = (6.0, 4.0 + radius * half.det_cos(), radius * half.det_sin());
    let outline = [[0.0, 0.0], [12.0, 0.0], [12.0, 4.0], [cx + open, 4.0], [cx - open, 4.0], [0.0, 4.0]];
    // the outline's edge that is the arc
    let (arc, n) = (3, outline.len());
    let levels = [0.0, height];
    let at = |i: usize, k: usize| [outline[i % n][0], outline[i % n][1], levels[k]];
    let line = |a: [f64; 3], b: [f64; 3]| {
        let v = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let (o, u) = (pt(a), di(v.map(|x| x / l)));
        let v = e(format!("VECTOR('',{u},1.)"));
        e(format!("LINE('',{o},{v})"))
    };
    let corner = |i: usize, k: usize| {
        let q = pt(at(i, k));
        e(format!("VERTEX_POINT('',{q})"))
    };
    let v: Vec<Vec<String>> = (0..2).map(|k| (0..n).map(|i| corner(i, k)).collect()).collect();
    let rim_edge = |i: usize, k: usize| {
        let c = if i == arc {
            let a = ax([cx, cy, levels[k]], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
            e(format!("CIRCLE('',{a},{radius:.17E})"))
        } else {
            line(at(i, k), at(i + 1, k))
        };
        e(format!("EDGE_CURVE('',{},{},{c},.T.)", v[k][i], v[k][(i + 1) % n]))
    };
    let rim: Vec<Vec<String>> = (0..2).map(|k| (0..n).map(|i| rim_edge(i, k)).collect()).collect();
    let upright = |i: usize| {
        let c = line(at(i, 0), at(i, 1));
        e(format!("EDGE_CURVE('',{},{},{c},.T.)", v[0][i], v[1][i]))
    };
    let up: Vec<String> = (0..n).map(upright).collect();
    let face = |surface: String, edges: Vec<(&String, char)>, same: char| {
        let uses: Vec<String> = edges.iter().map(|(x, along)| e(format!("ORIENTED_EDGE('',*,*,{x},.{along}.)"))).collect();
        let l = e(format!("EDGE_LOOP('',({}))", uses.join(",")));
        let b = e(format!("FACE_OUTER_BOUND('',{l},.T.)"));
        e(format!("ADVANCED_FACE('',({b}),{surface},.{same}.)"))
    };
    let plane = |o: [f64; 3], z: [f64; 3], x: [f64; 3]| {
        let a = ax(o, z, x);
        e(format!("PLANE('',{a})"))
    };
    let mut faces = vec![
        face(plane([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]), rim[0].iter().rev().map(|x| (x, 'F')).collect(), 'T'),
        face(plane([0.0, 0.0, height], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]), rim[1].iter().map(|x| (x, 'T')).collect(), 'T'),
    ];
    for i in 0..n {
        let around = vec![(&rim[0][i], 'T'), (&up[(i + 1) % n], 'T'), (&rim[1][i], 'F'), (&up[i], 'F')];
        faces.push(if i == arc {
            let quarter = half - past / radius;
            let a = ax([cx, cy, 0.0], [0.0, 0.0, 1.0], [quarter.det_cos(), quarter.det_sin(), 0.0]);
            face(e(format!("CYLINDRICAL_SURFACE('',{a},{radius:.17E})")), around, 'F')
        } else {
            let (a, b) = (at(i, 0), at(i + 1, 0));
            let (x, y) = (b[0] - a[0], b[1] - a[1]);
            let l = (x * x + y * y).sqrt();
            face(plane(a, [y / l, -x / l, 0.0], [0.0, 0.0, 1.0]), around, 'T')
        });
    }
    let shell = e(format!("CLOSED_SHELL('',({}))", faces.join(",")));
    let solid = e(format!("MANIFOLD_SOLID_BREP('Grooved plate',{shell})"));
    let (mut t, _) = entities.into_inner();
    t += &context(20, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))")
        .replace("LENGTH_MEASURE(1.E-6)", &format!("LENGTH_MEASURE({stated:.3E})"));
    t += &format!("#60=ADVANCED_BREP_SHAPE_REPRESENTATION('',({solid}),#20);\n");
    t += TAIL;
    t
}

/// #42762: an arc that runs a little past its cylinder's quarter line lies off the stored wall by
/// nearly the file's accuracy, and the reader raised its edge to exactly that gap. A copy of the part
/// turned and moved has its gap measured again from newly rounded coordinates: 53 of these 72 copies
/// failed the check by the last digits. The part as read always passed.
#[test]
fn a_moved_copy_of_an_arc_off_its_wall_by_nearly_the_files_accuracy_passes_the_check() {
    // (a body the check can't take hasn't passed it either)
    let fails = |b: &Body| {
        let checked = crate::validation::failing_check(b).unwrap();
        (!checked.passed()).then(|| checked.to_string())
    };
    let mut failed = Vec::new();
    for i in 0..12 {
        let x = f64::from(i);
        // (most of the room is needed where the gap is smallest)
        let stated = if i % 2 == 0 { 1e-2 } else { 1e-4 };
        let past = stated * (0.7 + 0.025 * x);
        let text = plate_with_a_groove(0.3 + 0.13 * x, 1.7 + 0.09 * x, 3.0 + 1.3 * x, past, stated);
        let imp = step_import(&text).unwrap();
        assert_eq!(imp.bodies.len(), 1, "part {i}: {:?}", imp.warnings);
        let body = &imp.bodies[0].body;
        assert_eq!(fails(body), None, "part {i} as read");
        // the wall is stored short of the arc's end, so its edges lie off it by about `past`
        if i % 2 == 0 {
            assert!(imp.warnings.iter().any(|w| w.contains("3 edges lie off their faces' surfaces")), "part {i}: {:?}", imp.warnings);
        }
        for k in 0..6 {
            let y = f64::from(k);
            let (a, b) = (0.7 * x + 1.1 * y, 0.4 + 0.9 * y);
            let (sa, ca, sb, cb) = (a.det_sin(), a.det_cos(), b.det_sin(), b.det_cos());
            // by columns: the three turned axes, then the shift
            let to: M4 = [
                [ca, sa, 0.0, 0.0],
                [-sa * cb, ca * cb, sb, 0.0],
                [sa * sb, -ca * sb, cb, 0.0],
                [-19_000.0 + 7_300.0 * y, 17_000.0 - 2_900.0 * x, 1_300.0 * x - 900.0 * y, 1.0],
            ];
            let moved = crate::ops::transform_matrix(body, to).unwrap();
            if let Some(why) = fails(&moved) {
                failed.push(format!("part {i}, copy {k}: {why}"));
            }
        }
    }
    assert!(failed.is_empty(), "{} of 72 moved copies fail:\n{}", failed.len(), failed.join("\n"));
}

/// A pin on z: radius `r` at z = 0, its side a cone of `degrees` half angle, `h` mm long, in a
/// file stating `accuracy`; and its true volume.
fn conical_pin(r: f64, degrees: f64, h: f64, accuracy: f64) -> (String, f64) {
    let angle = degrees.to_radians();
    let top = r + h * angle.det_tan();
    let mut w = Entities::default();
    let ring = |w: &mut Entities, r: f64, z: f64| {
        let v = w.vertex([r, 0.0, z]);
        let a = w.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let c = w.add(format!("CIRCLE('',#{a},{r:?})"));
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{c},.T.)"))
    };
    let (low, high) = (ring(&mut w, r, 0.0), ring(&mut w, top, h));
    let down = w.axis([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let (start, end) = (w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]), w.axis([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]));
    let (bottom, side, lid) =
        (w.add(format!("PLANE('',#{down})")), w.add(format!("CONICAL_SURFACE('',#{start},{r:?},{angle:?})")), w.add(format!("PLANE('',#{end})")));
    let faces = [
        step_face_with_bounds(&mut w, &[&[(low, false)]], bottom, true),
        step_face_with_bounds(&mut w, &[&[(low, true)], &[(high, false)]], side, true),
        step_face_with_bounds(&mut w, &[&[(high, true)]], lid, true),
    ];
    (
        w.solid(&faces).replace("LENGTH_MEASURE(1.E-3)", &format!("LENGTH_MEASURE({accuracy:?})")),
        std::f64::consts::PI * h / 3.0 * (r * r + r * top + top * top),
    )
}

/// #42542: a cone stays a cone however coarse the accuracy its file states, and so does it through
/// our own export, which goes on stating that accuracy: read as the cylinder within it,
/// the pin lost 3.6 % of its volume, and its export stated five times the accuracy.
#[test]
fn a_shallow_cone_stays_a_cone_whatever_accuracy_its_file_states() {
    let cones = |body: &Body| body.record().faces.iter().filter(|f| matches!(f.surface, solidcore_record::brep::Surface::Cone { .. })).count();
    for (r, degrees, h) in [(1.0, 0.107, 5.0), (1.0, 0.107, 20.0), (1.0, 0.107, 50.0), (1.0, 1.0, 1.0)] {
        for accuracy in [1e-3, 0.01, 0.045] {
            let (mut text, volume) = conical_pin(r, degrees, h, accuracy);
            for trip in 0..2 {
                let imp = step_import(&text).unwrap();
                let what = format!("{degrees} deg, {h} mm, {accuracy}, trip {trip}");
                assert_eq!(imp.bodies.len(), 1, "{what}: {:?}", imp.warnings);
                let body = &imp.bodies[0].body;
                assert!(imp.bodies[0].closed, "{what}: {:?}", imp.warnings);
                assert_eq!(cones(body), 1, "{what}");
                let measured = measure(body).unwrap().volume;
                assert!((measured / volume - 1.0).abs() < 1e-6, "{what}: {measured} for {volume}");
                text = crate::step_export(&[body], "pin").unwrap();
                let stated = p21::parse(&text)
                    .unwrap()
                    .entities
                    .values()
                    .filter(|e| e.name() == "UNCERTAINTY_MEASURE_WITH_UNIT")
                    .filter_map(|e| e.params().first().and_then(p21::Param::as_f64))
                    .fold(0.0, f64::max);
                assert!(stated <= accuracy * (1.0 + 1e-9), "{what}: the export states {stated}");
            }
        }
    }
}

/// The plate of #39295: 40 × 24 × 10 mm with a ⌀6 mm bore, 9600 − 90π = 9317.257 mm³, 7 faces.
fn bored_plate() -> String {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 24.0, 10.0)).unwrap();
    let bore = cylinder(Vec3::new(20.0, 12.0, -1.0), Vec3::Z, 3.0, 12.0).unwrap();
    step_export(&[&boolean(&block, &bore, BoolOp::Cut).unwrap().unwrap()], "plate").unwrap()
}

/// The faces an import holds: their STEP numbers and areas.
fn face_areas(imp: &StepImport) -> BTreeMap<u64, f64> {
    let of = |b: &ImportedBody| -> Vec<(u64, f64)> {
        b.face_origin.iter().enumerate().map(|(i, id)| (*id, b.body.face_area(i).unwrap().unwrap())).collect()
    };
    imp.bodies.iter().flat_map(of).collect()
}

/// #39295: only the closing lines are missing. Every face came in, so nothing needs repair.
#[test]
fn a_file_without_its_closing_lines_imports_whole_and_says_so() {
    let text = bored_plate();
    let whole = step_import(&text).unwrap();
    assert_eq!(whole.report.incomplete, None);
    let imp = step_import(text.split("ENDSEC;\nEND-ISO").next().unwrap()).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed);
    let measured = measure(&imp.bodies[0].body).unwrap().volume;
    assert!((measured - (9600.0 - 90.0 * std::f64::consts::PI)).abs() < 1e-6, "{measured}");
    let lost = imp.report.incomplete.clone().unwrap();
    assert!(lost.ends_at_line.is_some() && lost.unreadable.is_empty(), "{lost:?}");
    assert_eq!((lost.faces_read, lost.faces_missing_at_least), (7, 0));
    assert!(imp.report.issues.iter().all(|i| i.kind != IssueKind::NeedsRepair), "{:?}", imp.warnings);
    assert!(imp.warnings[0].starts_with(INCOMPLETE), "{:?}", imp.warnings);
}

/// #39295: cut anywhere, the file gives only faces the whole file has, in one open part, or is
/// refused with a reason.
#[test]
fn a_file_cut_off_anywhere_imports_only_faces_of_the_whole_file() {
    let text = bored_plate();
    let faces = face_areas(&step_import(&text).unwrap());
    assert_eq!(faces.len(), 7);
    let mut most = 0;
    for percent in (5..100).step_by(5) {
        let cut = &text[..text.len() * percent / 100];
        let imp = match step_import(cut) {
            Ok(imp) => imp,
            Err(e) => {
                assert!(!e.to_string().is_empty(), "{percent} %");
                continue;
            }
        };
        let lost = imp.report.incomplete.clone().unwrap();
        assert!(lost.ends_at_line.is_some(), "{percent} %: {lost:?}");
        let read = face_areas(&imp);
        assert_eq!(read.len(), lost.faces_read, "{percent} %");
        assert!(lost.faces_read + lost.faces_missing_at_least <= 7, "{percent} %: {lost:?}");
        for (id, area) in &read {
            assert!((area - faces[id]).abs() < 1e-9, "{percent} %: face #{id} has {area} mm²");
        }
        if lost.faces_read > 1 {
            assert_eq!(imp.bodies.len(), 1, "{percent} %: faces that share edges are one part, {:?}", imp.warnings);
        }
        most = most.max(lost.faces_read);
    }
    assert!(most >= 5, "{most}");
}

/// #39295: a damaged coordinate takes the faces that use it, and no other.
#[test]
fn a_damaged_coordinate_takes_only_the_faces_that_use_it() {
    let text = bored_plate();
    let ex = p21::parse(&text).unwrap();
    // The point of a corner, by its three coordinates: three faces meet there.
    let corner = ex
        .entities
        .iter()
        .filter(|(_, e)| e.name() == "VERTEX_POINT")
        .filter_map(|(_, e)| e.params().get(1)?.as_ref_id())
        .find(|id| {
            let at: Vec<f64> = ex.get(*id).unwrap().params()[1].as_list().unwrap().iter().filter_map(p21::Param::as_f64).collect();
            (at[0] - 40.0).abs() < 1e-9 && (at[1] - 24.0).abs() < 1e-9 && (at[2] - 10.0).abs() < 1e-9
        })
        .unwrap();
    let start = format!("#{corner}=");
    let bad: String = text
        .lines()
        .map(|l| if l.starts_with(&start) { format!("{start}CARTESIAN_POINT('',(4x0.,24.,10.));\n") } else { format!("{l}\n") })
        .collect();
    let imp = step_import(&bad).unwrap();
    let lost = imp.report.incomplete.clone().unwrap();
    assert_eq!((lost.ends_at_line, lost.unreadable_total, lost.unreadable[0].record), (None, 1, corner));
    assert_eq!(bad.lines().nth(lost.unreadable[0].line - 1).map(|l| l.starts_with(&start)), Some(true));
    assert_eq!((lost.faces_read, lost.faces_missing_at_least), (4, 3), "{:?}", imp.warnings);
    let whole = face_areas(&step_import(&text).unwrap());
    assert!(face_areas(&imp).iter().all(|(id, area)| (area - whole[id]).abs() < 1e-9));
    assert!(imp.report.issues.iter().any(|i| i.kind == IssueKind::NeedsRepair && i.item == Some(imp.bodies[0].source_item)));
}

/// #39295: a lost length unit is said before everything else.
#[test]
fn a_damaged_length_unit_is_said_first() {
    let text = bored_plate();
    let unit = text.lines().find(|l| l.contains("LENGTH_UNIT()") && l.contains("SI_UNIT(")).unwrap();
    let imp = step_import(&text.replace(unit, &unit.replace("SI_UNIT(", "SI_UNIT(?"))).unwrap();
    assert_eq!(imp.report.issues[0].kind, IssueKind::UnitAssumed, "{:?}", imp.warnings);
    assert!(imp.warnings[0].contains("length unit"), "{:?}", imp.warnings);
    assert!(imp.warnings[1].starts_with(INCOMPLETE), "{:?}", imp.warnings);
    assert_eq!(imp.report.incomplete.as_ref().unwrap().faces_read, 7);
}

/// #39295: a lost solid or shell leaves its faces: they come in as one part, marked for repair.
#[test]
fn faces_whose_solid_or_shell_is_lost_come_in_as_one_part() {
    let text = bored_plate();
    for lost_record in ["MANIFOLD_SOLID_BREP(", "CLOSED_SHELL("] {
        let imp = step_import(&text.replacen(lost_record, &format!("{lost_record}?"), 1)).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{lost_record}: {:?}", imp.warnings);
        let lost = imp.report.incomplete.as_ref().unwrap();
        assert_eq!((lost.faces_read, lost.faces_missing_at_least), (7, 0), "{lost_record}: a lost shell is no face");
        assert_eq!(face_areas(&imp).len(), 7, "{lost_record}");
        // The part is named by a face of the file, not by a number the reader gave it.
        let marked = imp.report.issues.iter().find(|i| i.kind == IssueKind::NeedsRepair).unwrap();
        let face = marked.detail.strip_prefix("face ").and_then(|rest| rest.split(' ').next()).unwrap();
        assert!(text.contains(&format!("\n{face}=ADVANCED_FACE(")), "{lost_record}: {}", marked.detail);
    }
}

/// #39295: two solids whose shells are lost keep their numbers to themselves. A shell the reader
/// makes for the faces of one must not be the one the other still asks for.
#[test]
fn a_lost_shells_number_is_not_given_to_other_faces() {
    let small = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let large = box_solid(Vec3::new(50.0, 0.0, 0.0), Vec3::new(90.0, 24.0, 10.0)).unwrap();
    let text = step_export(&[&small, &large], "two").unwrap();
    let ex = p21::parse(&text).unwrap();
    let mut solids: Vec<u64> = ex.entities.iter().filter(|(_, e)| e.name() == "MANIFOLD_SOLID_BREP").map(|(id, _)| *id).collect();
    solids.sort_unstable();
    let top = ex.entities.keys().max().unwrap();
    // The shells get the two numbers after the last, the first solid's the higher, and cannot be read.
    let mut bad = text.clone();
    for (solid, moved) in solids.iter().zip([top + 2, top + 1]) {
        let shell = ex.get(*solid).unwrap().params()[1].as_ref_id().unwrap();
        bad = bad.replace(&format!("\n#{shell}=CLOSED_SHELL("), &format!("\n#{moved}=CLOSED_SHELL(?"));
        bad = bad.replace(&format!(",#{shell});"), &format!(",#{moved});"));
    }
    let imp = step_import(&bad).unwrap();
    assert_eq!(imp.report.incomplete.as_ref().unwrap().unreadable_total, 2);
    let mut areas: Vec<f64> = imp.bodies.iter().map(|b| measure(&b.body).unwrap().area).collect();
    areas.sort_by(f64::total_cmp);
    // 6 × 10² and 2 × (40 × 24 + 40 × 10 + 24 × 10).
    assert!(areas.len() == 2 && (areas[0] - 600.0).abs() < 1e-6 && (areas[1] - 3200.0).abs() < 1e-6, "{areas:?} {:?}", imp.warnings);
    for body in &imp.bodies {
        assert!(!solids.contains(&body.source_item), "#{} has faces of another solid: {:?}", body.source_item, imp.warnings);
    }
}

/// #39295: a tolerance or note on a face does not own it: the face comes in with the others when
/// their shell is lost. In a whole file such a record changes nothing.
#[test]
fn a_face_a_pmi_record_names_comes_in_when_its_shell_is_lost() {
    let text = bored_plate();
    let faces: Vec<u64> = face_areas(&step_import(&text).unwrap()).into_keys().collect();
    let usage = format!("#9001=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',$,$,#{});\nENDSEC;\nEND-ISO", faces[2]);
    let noted = text.replace("ENDSEC;\nEND-ISO", &usage);
    let whole = step_import(&noted).unwrap();
    assert!(whole.bodies.len() == 1 && whole.bodies[0].closed && whole.report.incomplete.is_none());
    let imp = step_import(&noted.replacen("CLOSED_SHELL(", "CLOSED_SHELL(?", 1)).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert_eq!(face_areas(&imp).into_keys().collect::<Vec<_>>(), faces);
    assert_eq!(imp.report.incomplete.as_ref().unwrap().faces_read, 7);
}

/// #39295: a face the shell uses through two ORIENTED_FACEs is counted as itself.
#[test]
fn a_face_turned_twice_is_not_counted_as_missing() {
    let text = bored_plate();
    let face = *face_areas(&step_import(&text).unwrap()).keys().next().unwrap();
    let shell = text.lines().find(|l| l.contains("=CLOSED_SHELL(")).unwrap();
    let turned = format!(
        "#9001=ORIENTED_FACE('',*,#{face},.T.);\n#9002=ORIENTED_FACE('',*,#9001,.T.);\n{}",
        shell.replacen(&format!("(#{face},"), "(#9002,", 1)
    );
    let cut = text.replace(shell, &turned);
    let imp = step_import(cut.split("ENDSEC;\nEND-ISO").next().unwrap()).unwrap();
    assert!(cut.contains("(#9002,") && imp.bodies.len() == 1 && imp.bodies[0].closed, "{:?}", imp.warnings);
    let lost = imp.report.incomplete.as_ref().unwrap();
    assert_eq!((lost.faces_read, lost.faces_missing_at_least), (7, 0));
    assert!(imp.report.issues.iter().all(|i| i.kind != IssueKind::NeedsRepair), "{:?}", imp.warnings);
}
