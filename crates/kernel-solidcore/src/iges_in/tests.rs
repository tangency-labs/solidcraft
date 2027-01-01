use super::*;
use crate::{Body, BoolOp, ExportBody, StepHeader, boolean, box_solid, cylinder, fillet, iges_export_bodies, measure, sphere, torus};
use cad_geom::det::DetMath;
use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-9)
}

/// Export a body to IGES and read it back: same volume and area, its name and colour.
fn round_trip(b: &Body) -> crate::StepImport {
    let body = ExportBody { name: "Bracket left 1".into(), body: b, color: Some([1.0, 0.5, 0.0]) };
    let text = iges_export_bodies(&[body], &StepHeader { file_name: "t.igs".into(), ..Default::default() }).unwrap();
    for l in text.lines() {
        assert_eq!(l.chars().count(), 80, "{l}");
    }
    let imp = iges_import(&text).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    let (m0, m1) = (measure(b).unwrap(), measure(&imp.bodies[0].body).unwrap());
    assert!(rel(m1.volume, m0.volume) < 1e-3, "volume {} vs {}", m1.volume, m0.volume);
    assert!(rel(m1.area, m0.area) < 1e-3, "area {} vs {}", m1.area, m0.area);
    assert!(imp.bodies[0].closed);
    assert_eq!(imp.bodies[0].name, "Bracket left 1");
    assert_eq!(imp.bodies[0].color, Some([1.0, 0.5, 0.0]));
    imp
}

#[test]
fn primitives_round_trip_through_iges() {
    round_trip(&box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap());
    round_trip(&cylinder(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 1.0, 1.0), 5.0, 12.0).unwrap());
    round_trip(&sphere(Vec3::new(1.0, 2.0, 3.0), 10.0).unwrap());
    round_trip(&torus(Vec3::ZERO, 20.0, 4.0).unwrap());
}

#[test]
fn features_round_trip_through_iges() {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap();
    let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
    round_trip(&holed);
    round_trip(&fillet(&plate, &[Vec3::new(20.0, 0.0, 10.0)], 3.0).unwrap());
}

/// A surface body is exported as a shell (514) that no solid (186) holds. It comes back as one
/// open body with its area, name and colour, not refused as "nothing to read" (#29769).
#[test]
fn a_surface_body_round_trips_through_iges_as_an_open_body() {
    let sheet = patch_grid_sheet(3);
    let body = ExportBody { name: "Hull skin".into(), body: &sheet, color: Some([0.2, 0.4, 0.8]) };
    let text = iges_export_bodies(&[body], &StepHeader::default()).unwrap();
    let imp = iges_import(&text).unwrap();
    // A surface the file declares as one gets no open-body note, as in STEP (#30058).
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    assert!(!imp.bodies[0].closed);
    assert_eq!(imp.bodies[0].name, "Hull skin");
    assert_eq!(imp.bodies[0].color, Some([0.2, 0.4, 0.8]));
    let (a0, a1) = (measure(&sheet).unwrap().area, imported_area(&imp));
    assert!(rel(a1, a0) < 1e-6, "area {a1} vs {a0}");
}

/// A body colour is written as a Color Definition (314) that IGES 5.3 readers accept: its
/// directory status is subordinate switch 00 and entity use flag 02, "definition"
/// (§2.2.4.4.9, §4.76), and its unnamed CNAME is omitted rather than written as `0H` (a
/// Hollerith count is at least one). Two colours, read back unchanged.
#[test]
fn colour_definitions_are_unnamed_independent_definitions() {
    let a = box_solid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)).unwrap();
    let b = box_solid(Vec3::new(5.0, 0.0, 0.0), Vec3::new(6.0, 1.0, 1.0)).unwrap();
    let text = iges_export_bodies(
        &[
            ExportBody { name: "A".into(), body: &a, color: Some([1.0, 0.5, 0.0]) },
            ExportBody { name: "B".into(), body: &b, color: Some([0.0, 0.25, 1.0]) },
        ],
        &StepHeader::default(),
    )
    .unwrap();
    let section = |c: char| text.lines().filter(move |l| l.as_bytes().get(72) == Some(&(c as u8))).collect::<Vec<_>>();
    let (d, p) = (section('D'), section('P'));
    let mut defs = 0;
    for pair in d.chunks(2) {
        if pair[0][..8].trim() != "314" {
            continue;
        }
        defs += 1;
        assert_eq!(&pair[0][64..72], "00000200", "{}", pair[0]);
        // The parameter data: the lines whose back pointer (columns 65-72) is this entry's sequence.
        let seq = pair[0][73..].trim().to_string();
        let params: String = p.iter().filter(|l| l[64..72].trim() == seq).map(|l| l[..64].trim_end()).collect();
        assert!(!params.contains("0H"), "{params}");
        assert_eq!(params.trim_end_matches(';').split(',').count(), 4, "{params}");
    }
    assert_eq!(defs, 2);
    let imp = iges_import(&text).unwrap();
    let mut colors: Vec<_> = imp.bodies.iter().map(|b| b.color).collect();
    colors.sort_by(|x, y| format!("{x:?}").cmp(&format!("{y:?}")));
    assert_eq!(colors, [Some([0.0, 0.25, 1.0]), Some([1.0, 0.5, 0.0])]);
}

/// Hostile files fail cleanly: garbage, truncation, missing and circular references, huge
/// counts.
#[test]
fn hostile_iges_never_panics() {
    let good = iges_export_bodies(
        &[ExportBody { name: "B".into(), body: &box_solid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)).unwrap(), color: None }],
        &StepHeader::default(),
    )
    .unwrap();
    let mut cases: Vec<String> = vec![String::new(), "garbage".into(), "\u{0}\u{ff}".into(), good[..good.len() / 2].to_string()];
    // Every parameter line with its numbers bumped, scrambled or blown up.
    for (k, f) in [|s: &str| s.replace('1', "9"), |s: &str| s.replace(',', ";"), |s: &str| s.replace("0,", "999999999,")].iter().enumerate() {
        let t: String = good
            .lines()
            .map(|l| if l.as_bytes().get(72) == Some(&b'P') && l.len() >= 64 { format!("{}{}", f(&l[..64]), &l[64..]) } else { l.to_string() })
            .collect::<Vec<_>>()
            .join("\n");
        let _ = k;
        cases.push(t);
    }
    // A transformation and a composite curve that refer to themselves.
    cases.push(
        [
            format!("{:<72}S{:>7}", "", 1),
            format!("{:<72}G{:>7}", "1H,,1H;;", 1),
            format!("{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}D{:>7}", 124, 1, 0, 0, 0, 0, 1, 0, "00000000", 1),
            format!("{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}D{:>7}", 124, 0, 0, 1, 0, 0, 0, "", 0, 2),
            format!("{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}D{:>7}", 102, 2, 0, 0, 0, 0, 1, 0, "00000000", 3),
            format!("{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}D{:>7}", 102, 0, 0, 1, 0, 0, 0, "", 0, 4),
            format!("{:<64}{:>8}P{:>7}", "124,1.,0.,0.,0.,0.,1.,0.,0.,0.,0.,1.,0.;", 1, 1),
            format!("{:<64}{:>8}P{:>7}", "102,1,3;", 3, 2),
            format!("{:<72}T{:>7}", "S      1G      1D      4P      2", 1),
        ]
        .join("\n"),
    );
    for c in cases {
        let r = std::panic::catch_unwind(|| iges_import(&c).map(|i| i.bodies.len()));
        assert!(r.is_ok(), "panicked on a hostile file");
    }
}

/// An edge or a vertex numbered past what a `usize` holds once it is multiplied by its record's
/// width (5 fields per edge, 3 per vertex) is refused as outside its list, not an overflow panic
/// (and, on a 32-bit target such as the browser build, not a wrapped number that names another
/// edge). A declared list length of billions is only a number: the list itself is short.
#[test]
fn an_edge_or_vertex_number_too_large_to_index_is_refused_not_overflowed() {
    let good = iges_export_bodies(
        &[ExportBody { name: "B".into(), body: &box_solid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)).unwrap(), color: None }],
        &StepHeader::default(),
    )
    .unwrap();
    // Replace the first parameter line that starts with `prefix` (the lines are 64 columns of data,
    // then the directory pointer and sequence number).
    let swap_first = |text: &str, prefix: &str, data: &str| {
        let mut done = false;
        text.lines()
            .map(|l| {
                if !done && l.as_bytes().get(72) == Some(&b'P') && l.starts_with(prefix) {
                    done = true;
                    format!("{data:<64}{}", &l[64..])
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    // Edge 4e18 of 4e18: 5 * (4e18 - 1) is more than u64::MAX.
    let edge = swap_first(&swap_first(&good, "504,", "504,4000000000000000000;"), "508,", "508,1,0,27,4000000000000000000,1,0;");
    // Vertex 8e18 of 8e18 (edge 1 of the list): 3 * (8e18 - 1) is more than u64::MAX.
    let vertex =
        swap_first(&swap_first(&good, "504,", "504,1,3,1,8000000000000000000,1,8000000000000000000;"), "502,", "502,8000000000000000000,0.,0.,0.;");
    for (what, text) in [("edge", edge), ("vertex", vertex)] {
        let result = std::panic::catch_unwind(|| iges_import(&text).map(|i| i.bodies.len()));
        let result = result.unwrap_or_else(|_| panic!("a {what} number too large to index panicked"));
        let Err(error) = result else { panic!("{what}: read as {result:?}") };
        assert!(!error.to_string().contains("internal error"), "{what}: {error}");
    }
}

/// An IGES file from (type, form, parameters) entities, in order (pointers are 2k + 1).
fn iges_file(ents: &[(i64, i64, String)]) -> String {
    let placed: Vec<(i64, i64, String, i64)> = ents.iter().map(|(t, f, p)| (*t, *f, p.clone(), 0)).collect();
    iges_file_placed(&placed)
}

/// Like [`iges_file`], with each entity's transformation matrix pointer (0 for none).
fn iges_file_placed(ents: &[(i64, i64, String, i64)]) -> String {
    let mut out = vec![format!("{:<72}S{:>7}", "test", 1), format!("{:<72}G{:>7}", "1H,,1H;,,,,,,,,,,,1.,2,2HMM,,,,1.E-6;", 1)];
    let mut p_lines: Vec<(usize, String)> = Vec::new();
    let mut starts = Vec::new();
    for (k, (t, _, p, _)) in ents.iter().enumerate() {
        starts.push(p_lines.len() + 1);
        let text = format!("{t},{p};");
        let chars: Vec<char> = text.chars().collect();
        for c in chars.chunks(64) {
            p_lines.push((2 * k + 1, c.iter().collect()));
        }
    }
    for (k, (t, form, _, xf)) in ents.iter().enumerate() {
        let count = p_lines.iter().filter(|(d, _)| *d == 2 * k + 1).count();
        out.push(format!("{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}D{:>7}", t, starts[k], 0, 0, 0, 0, xf, 0, "00000000", 2 * k + 1));
        out.push(format!("{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}D{:>7}", t, 0, 0, count, form, 0, 0, "", 0, 2 * k + 2));
    }
    for (i, (d, l)) in p_lines.iter().enumerate() {
        out.push(format!("{l:<64}{d:>8}P{:>7}", i + 1));
    }
    out.push(format!("{:<72}T{:>7}", "", 1));
    out.join("\n")
}

/// A spherical cap written the way analytic IGES exports write one: a surface of revolution
/// (120) whose generatrix is a short circular arc (100) centred on the axis, turned into the
/// meridian plane by its transformation matrix (124), trimmed by a circle round the axis. The arc
/// is only the part of the circle the cap needs; read as the whole circle, the revolution was a
/// whole sphere twice over and the cap meshed as the full ball.
#[test]
fn an_arc_revolved_about_its_centre_is_a_cap_not_a_ball() {
    let (r, polar) = (50.0f64, 30f64.to_radians());
    let (rim_r, rim_z) = (r * polar.det_sin(), r * polar.det_cos());
    let ents: Vec<(i64, i64, String, i64)> = vec![
        // 1: the meridian plane: local x stays x, local y becomes z.
        (124, 0, "1.,0.,0.,0.,0.,0.,-1.,0.,0.,1.,0.,0.".into(), 0),
        // 3: the axis, 5: the arc from the rim (60° in its plane) to the pole (90°).
        (110, 0, "0.,0.,0.,0.,0.,1.".into(), 0),
        (100, 0, format!("0.,0.,0.,{:?},{:?},0.,{r:?}", rim_r, rim_z), 1),
        // 7: the surface, 9: the rim (a full circle at the cap's height), 11: on the surface.
        (120, 0, format!("3,5,0.,{:?}", std::f64::consts::TAU), 0),
        (100, 0, format!("{rim_z:?},0.,0.,{rim_r:?},0.,{rim_r:?},0."), 0),
        (142, 0, "0,7,0,9,2".into(), 0),
        // 13: the cap.
        (144, 0, "7,1,0,11".into(), 0),
    ];
    let imp = iges_import(&iges_file_placed(&ents)).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let mesh = imp.bodies[0].body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in &mesh.positions {
        for (k, x) in [p.x, p.y, p.z].into_iter().enumerate() {
            lo[k] = lo[k].min(x);
            hi[k] = hi[k].max(x);
        }
    }
    for k in 0..2 {
        assert!((lo[k] + rim_r).abs() < 0.1 && (hi[k] - rim_r).abs() < 0.1, "cap is {lo:?} .. {hi:?}");
    }
    assert!((lo[2] - rim_z).abs() < 0.1 && (hi[2] - r).abs() < 0.1, "cap is {lo:?} .. {hi:?}");
    // Area of a cap: 2π r h.
    let area = measure(&imp.bodies[0].body).unwrap().area;
    let cap = std::f64::consts::TAU * r * (r - rim_z);
    assert!(rel(area, cap) < 1e-3, "area {area} vs {cap}");
}

/// A half disc (radius 10) and a half ellipse (10 by 5) above the X axis, each trimmed from a
/// plane by a line along the axis and a curve below it that a mirror (124 form 1, y to -y) turns
/// over. An arc or ellipse runs counter-clockwise in its own plane, so mirrored it runs clockwise:
/// read about the unmirrored normal, its edge went round the other way, and the face was trimmed
/// below the axis and could not be meshed.
#[test]
fn a_mirrored_arc_or_ellipse_trims_the_side_the_mirror_puts_it_on() {
    let half = std::f64::consts::PI / 2.0;
    for (curve, area) in [((100, "0.,0.,0.,-10.,0.,10.,0."), half * 100.0), ((104, "0.01,0.,0.04,0.,0.,-1.,0.,-10.,0.,10.,0."), half * 50.0)] {
        let ents: Vec<(i64, i64, String, i64)> = vec![
            // 1: the mirror; 3: the plane, 10 × 20 above and below the axis.
            (124, 1, "1.,0.,0.,0.,0.,-1.,0.,0.,0.,0.,1.,0.".into(), 0),
            (128, 0, "1,1,1,1,0,0,1,0,0,0.,0.,1.,1.,0.,0.,1.,1.,1.,1.,1.,1.,-10.,-10.,0.,10.,-10.,0.,-10.,10.,0.,10.,10.,0.,0.,1.,0.,1.".into(), 0),
            // 5: the axis; 7: the curve from (-10, 0) through y < 0 to (10, 0), mirrored above.
            (110, 0, "-10.,0.,0.,10.,0.,0.".into(), 0),
            (curve.0, if curve.0 == 104 { 1 } else { 0 }, curve.1.into(), 1),
            // 9: the loop, 11: on the plane, 13: the face.
            (102, 0, "2,5,7".into(), 0),
            (142, 0, "0,3,0,9,2".into(), 0),
            (144, 0, "3,1,0,11".into(), 0),
        ];
        let imp = iges_import(&iges_file_placed(&ents)).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        let mesh = imp.bodies[0].body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
        let (lo, hi) = mesh.positions.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.y), hi.max(p.y)));
        assert!(lo > -1e-6 && hi > 1.0, "curve {}: the face spans y {lo} .. {hi}, not above the axis ({:?})", curve.0, imp.warnings);
        let measured = measure(&imp.bodies[0].body).unwrap().area;
        assert!(rel(measured, area) < 1e-6, "curve {}: area {measured}, want {area}", curve.0);
    }
}

/// An exported box inside a named group and nested subfigures, placed twice. The second
/// placement composes its translation and scale with a directory transformation.
fn assembly_file(form: i64, scale: f64) -> String {
    let body = box_solid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0)).unwrap();
    let text = iges_export_bodies(&[ExportBody { name: "Body1".into(), body: &body, color: None }], &StepHeader::default()).unwrap();
    let f = parse(text.as_bytes(), &utf8_field).unwrap();
    let mut ids: Vec<_> = f.des.keys().copied().collect();
    ids.sort_unstable();
    let solid = *ids.iter().find(|&&s| f.des[&s].typ == 186).unwrap();
    let mut transforms: HashMap<_, _> = f.des.iter().map(|(seq, d)| (*seq, d.xform)).collect();
    let mut ents: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(k, seq)| {
            assert_eq!(*seq, 2 * k + 1);
            let d = &f.des[seq];
            let p = f.params[seq]
                .iter()
                .skip(1)
                .map(|s| if s.is_empty() || num(s).is_some() { s.clone() } else { format!("{}H{s}", s.chars().count()) })
                .collect::<Vec<_>>()
                .join(",");
            (d.typ, d.form, p)
        })
        .collect();
    let definition = 2 * ents.len() + 1;
    ents.push((308, 0, format!("0,8HLead rod,1,{solid}")));
    let first = 2 * ents.len() + 1;
    ents.push((408, 0, format!("{definition},10.,0.,0.,1.")));
    let rotation = 2 * ents.len() + 1;
    ents.push((124, 0, "0.,-1.,0.,100.,1.,0.,0.,0.,0.,0.,1.,0.".into()));
    let second = 2 * ents.len() + 1;
    ents.push((408, 0, format!("{definition},0.,20.,0.,{scale}")));
    transforms.insert(second, rotation as i64);
    let frame = 2 * ents.len() + 1;
    ents.push((308, 0, format!("1,5HFrame,2,{first},{second}")));
    let property = 2 * ents.len() + 1;
    ents.push((406, 15, "1,6HMotion".into()));
    ents.push((402, form, format!("1,{frame},0,1,{property}")));
    iges_file(&ents)
        .lines()
        .map(|line| {
            if line.as_bytes()[72] != b'D' {
                return line.to_string();
            }
            let seq: usize = line[73..80].trim().parse().unwrap();
            match transforms.get(&seq) {
                Some(xf) => format!("{}{:>8}{}", &line[..48], xf, &line[56..]),
                None => line.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn subfigure_name_split_inside_a_multibyte_character_keeps_its_member() {
    // The placeholder's two bytes straddle columns 64 and 1 on successive parameter cards.
    let prefix = "a".repeat(54);
    let params = format!("0,59H{prefix}XX,;z,1,1");
    let text = iges_file(&[(116, 0, "0.,0.,0.,0".into()), (308, 0, params)]);
    let mut bytes = text.into_bytes();
    let mut cards = bytes.split_mut(|b| *b == b'\n').filter(|line| line.get(64..73) == Some(b"       3P"));
    let first = cards.next().unwrap();
    assert_eq!(first[63], b'X');
    first[63] = 0xc3;
    let second = cards.next().unwrap();
    assert_eq!(second[0], b'X');
    second[0] = 0xa9;
    let file = parse(&bytes, &utf8_field).unwrap();
    assert_eq!(file.params[&3], ["308", "0", &format!("{prefix}é,;z"), "1", "1"]);
}

#[test]
fn groups_and_subfigure_instances_keep_names_structure_and_placements() {
    for (form, scale) in [(1, 1.0), (7, 2.0), (14, 1.0), (15, 2.0)] {
        let imp = iges_import(&assembly_file(form, scale)).unwrap();
        assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
        assert_eq!(imp.bodies.len(), 2);
        assert_eq!(imp.tree.len(), 1);
        let motion = &imp.tree[0].children[0];
        assert_eq!(motion.name, "Motion");
        let frame = &motion.children[0];
        assert_eq!(frame.name, "Frame");
        assert_eq!(frame.children.len(), 2);
        assert!(frame.children.iter().all(|n| n.name == "Lead rod"));
        assert!(imp.bodies.iter().all(|b| b.path == ["Import", "Motion", "Frame", "Lead rod"]));
        assert_eq!(imp.bodies[0].source_item, imp.bodies[1].source_item);
        let a = measure(&imp.bodies[0].body).unwrap();
        let b = measure(&imp.bodies[1].body).unwrap();
        assert!(rel(a.volume, 24.0) < 1e-6 && rel(b.volume, 24.0 * scale.det_powi(3)) < 1e-6);
        assert!(a.bbox.min.dist(Vec3::new(10.0, 0.0, 0.0)) < 1e-6 && a.bbox.max.dist(Vec3::new(12.0, 3.0, 4.0)) < 1e-6);
        assert!(b.bbox.min.dist(Vec3::new(80.0 - 3.0 * scale, 0.0, 0.0)) < 1e-6);
        assert!(b.bbox.max.dist(Vec3::new(80.0, 2.0 * scale, 4.0 * scale)) < 1e-6);
    }
}

/// `text` with `status` as the status number of each entity in `seqs`.
fn with_status(text: &str, seqs: &[usize], status: &str) -> String {
    let marked = |line: &str| match line.as_bytes().get(72) {
        Some(b'D') if line[73..80].trim().parse().is_ok_and(|seq| seqs.contains(&seq)) => format!("{}{status}{}", &line[..64], &line[72..]),
        _ => line.to_string(),
    };
    text.lines().map(marked).collect::<Vec<_>>().join("\n")
}

/// The entities of type `typ`, in file order.
fn entities(text: &str, typ: i64) -> Vec<usize> {
    let f = parse(text.as_bytes(), &utf8_field).unwrap();
    let mut seqs: Vec<usize> = f.des.iter().filter(|(_, d)| d.typ == typ).map(|(s, _)| *s).collect();
    seqs.sort_unstable();
    seqs
}

/// #39407: a solid or a sheet the file marks as blanked is read hidden, and is still there; a body
/// sewn from surfaces is hidden when all of them are.
#[test]
fn a_blanked_body_is_read_hidden() {
    let hidden = |text: &str| {
        let imp = iges_import(text).unwrap();
        assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
        assert!(imp.bodies.iter().all(|b| measure(&b.body).unwrap().volume > 1.0));
        imp.bodies.iter().map(|b| (b.name.clone(), b.hidden)).collect::<Vec<_>>()
    };
    let (a, b) = (box_solid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0)).unwrap(), box_solid(Vec3::new(9.0, 0.0, 0.0), Vec3::new(12.0, 3.0, 4.0)).unwrap());
    let bodies = [ExportBody { name: "BoxA".into(), body: &a, color: None }, ExportBody { name: "BoxB".into(), body: &b, color: None }];
    let text = iges_export_bodies(&bodies, &StepHeader::default()).unwrap();
    let solids = entities(&text, 186);
    let both = |a: bool, b: bool| vec![("BoxA".to_string(), a), ("BoxB".to_string(), b)];
    assert_eq!(hidden(&text), both(false, false));
    assert_eq!(hidden(&with_status(&text, &solids[1..], "01000000")), both(false, true));
    // Leading zeros left blank, as some systems write them.
    assert_eq!(hidden(&with_status(&text, &solids[..1], " 1 0 0 0")), both(true, false));

    let mut ents = Vec::new();
    let faces = trimmed_box(&mut ents, 0.0);
    let text = iges_file(&ents);
    let sewn = |seqs: &[usize]| hidden(&with_status(&text, seqs, "01000000")).into_iter().map(|b| b.1).collect::<Vec<_>>();
    assert_eq!(sewn(&faces), [true]);
    assert_eq!(sewn(&faces[..1]), [false]);
}

/// #39407: a hidden group or subfigure hides what belongs to it, unless its status leaves that to
/// its members. The two copies of a part share a body, so hiding one of them hides neither and says so.
#[test]
fn a_blanked_group_hides_its_bodies() {
    let text = assembly_file(1, 1.0);
    let read = |seqs: &[usize], status: &str| {
        let imp = iges_import(&with_status(&text, seqs, status)).unwrap();
        assert_eq!(imp.bodies.len(), 2);
        (imp.bodies.iter().map(|b| b.hidden).collect::<Vec<_>>(), imp.warnings)
    };
    let (group, copies, definitions) = (entities(&text, 402), entities(&text, 408), entities(&text, 308));
    for seqs in [&group, &copies, &definitions] {
        assert_eq!(read(seqs, "01000000"), (vec![true, true], vec![]), "{seqs:?}");
    }
    assert_eq!(read(&group, "01000001"), (vec![false, false], vec![]));
    let (hidden, warnings) = read(&copies[..1], "01000000");
    assert_eq!(hidden, [false, false]);
    assert!(warnings.len() == 1 && warnings[0].contains("another copy of the same part is shown"), "{warnings:?}");
}

#[test]
fn invalid_assembly_references_and_counts_fail_before_geometry() {
    for (params, message) in [
        ("0,4HLoop,1,1".into(), "cyclic"),
        ("0,4HPart,1,999".into(), "missing entity"),
        ("0,4HPart,-1".into(), "negative IGES group size"),
        (format!("0,4HPart,{}", MAX_LIST + 1), "work limit"),
    ] {
        let error = iges_import(&iges_file(&[(308, 0, params)])).unwrap_err();
        assert!(matches!(&error, crate::KernelError::Invalid(text) if text.contains(message)), "{error}");
    }
    let mut chain = Vec::new();
    for k in 0..=MAX_DEPTH {
        chain.push((308, 0, if k == MAX_DEPTH { "0,4HPart,0".into() } else { format!("0,4HPart,1,{}", 2 * k + 3) }));
    }
    let error = iges_import(&iges_file(&chain)).unwrap_err();
    assert!(matches!(&error, crate::KernelError::Invalid(text) if text.contains("nesting is too deep")), "{error}");
    let members = "1,".repeat(100_000);
    let many = [(308, 0, "0,4HPart,0".into()), (308, 0, format!("1,5HFrame,100001,{members}1"))];
    let error = iges_import(&iges_file(&many)).unwrap_err();
    assert!(matches!(&error, crate::KernelError::Invalid(text) if text.contains("too many IGES assembly placements")), "{error}");
}

/// Six trimmed bilinear patches with line boundaries, forming a 10 × 20 × 30 box.
fn trimmed_box(ents: &mut Vec<(i64, i64, String)>, x: f64) -> Vec<usize> {
    let c = |i: usize| -> [f64; 3] {
        [x + if i & 1 != 0 { 10.0 } else { 0.0 }, if i & 2 != 0 { 20.0 } else { 0.0 }, if i & 4 != 0 { 30.0 } else { 0.0 }]
    };
    // Faces as corner quads (counter-clockwise seen from outside).
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let mut faces = Vec::new();
    let fmt = |p: [f64; 3]| format!("{:?},{:?},{:?}", p[0], p[1], p[2]);
    for q in quads {
        let (a, b, cc, d) = (c(q[0]), c(q[1]), c(q[2]), c(q[3]));
        // Patch: u from a to b, v from a to d (normal (b - a) × (d - a) outward).
        let surf = format!("1,1,1,1,0,0,1,0,0,0.,0.,1.,1.,0.,0.,1.,1.,1.,1.,1.,1.,{},{},{},{},0.,1.,0.,1.", fmt(a), fmt(b), fmt(d), fmt(cc));
        ents.push((128, 0, surf));
        let s_de = 2 * ents.len() - 1;
        let mut lines = Vec::new();
        for (p0, p1) in [(a, b), (b, cc), (cc, d), (d, a)] {
            ents.push((110, 0, format!("{},{}", fmt(p0), fmt(p1))));
            lines.push(2 * ents.len() - 1);
        }
        ents.push((102, 0, format!("4,{}", lines.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","))));
        let comp = 2 * ents.len() - 1;
        ents.push((142, 0, format!("0,{s_de},0,{comp},2")));
        let cos = 2 * ents.len() - 1;
        ents.push((144, 0, format!("{s_de},1,0,{cos}")));
        faces.push(2 * ents.len() - 1);
    }
    faces
}

#[test]
fn trimmed_surfaces_sew_into_a_solid() {
    let mut ents = Vec::new();
    trimmed_box(&mut ents, 0.0);
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, 6000.0) < 1e-6 && rel(m.area, 2200.0) < 1e-6, "{} {}", m.volume, m.area);
}

/// One part whose surfaces make two separate boxes: two solids, not one shell of two lumps
/// (closed edge by edge, but not connected, so it was read as an open body).
#[test]
fn separate_lumps_of_one_part_are_separate_solids() {
    let mut ents = Vec::new();
    let mut faces = trimmed_box(&mut ents, 0.0);
    faces.extend(trimmed_box(&mut ents, 100.0));
    let members = faces.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(",");
    ents.push((308, 0, format!("0,5HFrame,{},{members}", faces.len())));
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 2);
    for (body, x) in imp.bodies.iter().zip([0.0, 100.0]) {
        let m = measure(&body.body).unwrap();
        assert!(body.closed && rel(m.volume, 6000.0) < 1e-6, "{} {}", body.name, m.volume);
        assert!(m.bbox.min.dist(Vec3::new(x, 0.0, 0.0)) < 1e-6, "{} at {:?}", body.name, m.bbox.min);
    }
}

/// Trim pieces whose ends miss each other by a hundredth of a millimetre, far past the file's
/// stated resolution: the loop is closed and the box sews into a solid. A gap of half a
/// millimetre is no corner written loosely, and stays open.
#[test]
fn trim_loops_with_small_gaps_still_close() {
    let with_gap = |gap: f64| {
        let mut ents = Vec::new();
        trimmed_box(&mut ents, 0.0);
        // The edge from (0, 0, 0) towards (0, 20, 0) stops `gap` short of that corner, in both
        // faces that run along it (the first face's first line, the fifth face's last).
        ents[1].2 = format!("0.,0.,0.,0.,{:?},0.", 20.0 - gap);
        ents[36].2 = format!("0.,{:?},0.,0.,0.,0.", 20.0 - gap);
        iges_import(&iges_file(&ents))
    };
    let imp = with_gap(0.01).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, 6000.0) < 1e-3 && rel(m.area, 2200.0) < 1e-3, "{} {}", m.volume, m.area);
    if let Ok(imp) = with_gap(0.5) {
        assert!(imp.bodies.iter().all(|b| !b.closed), "a 0.5 mm gap was closed");
        // What is left open is named, with its size.
        assert!(imp.warnings.iter().any(|w| w.contains("trim-loop joins stay open") && w.contains("0.500 mm")), "{:?}", imp.warnings);
    }
}

#[test]
fn surfaces_in_separate_groups_remain_separate_parts() {
    let mut ents = Vec::new();
    for (name, x) in [("Left", 0.0), ("Right", 100.0)] {
        let faces = trimmed_box(&mut ents, x);
        let members = faces.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(",");
        ents.push((308, 0, format!("0,{}H{name},{},{members}", name.len(), faces.len())));
    }
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 2);
    assert_eq!(imp.tree[0].children.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["Left", "Right"]);
    for (body, x) in imp.bodies.iter().zip([0.0, 100.0]) {
        let m = measure(&body.body).unwrap();
        assert!(body.closed && rel(m.volume, 6000.0) < 1e-6 && rel(m.area, 2200.0) < 1e-6);
        assert!(m.bbox.min.dist(Vec3::new(x, 0.0, 0.0)) < 1e-6 && m.bbox.max.dist(Vec3::new(x + 10.0, 20.0, 30.0)) < 1e-6);
    }
}

/// The box of [`trimmed_surfaces_sew_into_a_solid`] with its edge (0, 0, 0)–(0, 20, 0) stopping
/// 0.01 mm short of its corner in both faces that use it, its next pieces starting at the
/// corner. The pieces of a trim curve run on from one another, so the edge ends at the corner the
/// other three edges there agree on, exactly: a closed box SMLib finds valid. The edge was left
/// short with the gap on the vertex's tolerance, 2000 times the file's resolution (#3845).
#[test]
fn trim_pieces_that_miss_their_corner_are_closed_onto_it() {
    let c =
        |i: usize| -> [f64; 3] { [if i & 1 != 0 { 10.0 } else { 0.0 }, if i & 2 != 0 { 20.0 } else { 0.0 }, if i & 4 != 0 { 30.0 } else { 0.0 }] };
    let short = [0.0, 19.99, 0.0];
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let mut ents: Vec<(i64, i64, String)> = Vec::new();
    let fmt = |p: [f64; 3]| format!("{:?},{:?},{:?}", p[0], p[1], p[2]);
    for q in quads {
        let (a, b, cc, d) = (c(q[0]), c(q[1]), c(q[2]), c(q[3]));
        let surf = format!("1,1,1,1,0,0,1,0,0,0.,0.,1.,1.,0.,0.,1.,1.,1.,1.,1.,1.,{},{},{},{},0.,1.,0.,1.", fmt(a), fmt(b), fmt(d), fmt(cc));
        ents.push((128, 0, surf));
        let s_de = 2 * ents.len() - 1;
        let mut lines = Vec::new();
        for (p0, p1) in [(a, b), (b, cc), (cc, d), (d, a)] {
            // The short edge: its end at (0, 20, 0) is 0.01 short.
            let (p0, p1) = match (p0, p1) {
                ([0.0, 0.0, 0.0], [0.0, 20.0, 0.0]) => (p0, short),
                ([0.0, 20.0, 0.0], [0.0, 0.0, 0.0]) => (short, p1),
                x => x,
            };
            ents.push((110, 0, format!("{},{}", fmt(p0), fmt(p1))));
            lines.push(2 * ents.len() - 1);
        }
        ents.push((102, 0, format!("4,{}", lines.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","))));
        let comp = 2 * ents.len() - 1;
        ents.push((142, 0, format!("0,{s_de},0,{comp},2")));
        let cos = 2 * ents.len() - 1;
        ents.push((144, 0, format!("{s_de},1,0,{cos}")));
    }
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed);
    let body = &imp.bodies[0].body;
    let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
    for v in &body.record().vertices {
        assert!(v.tolerance <= body.record().tolerance, "a vertex {:?} kept a gap in its tolerance {}", v.point, v.tolerance);
    }
    let m = measure(body).unwrap();
    assert!(rel(m.volume, 6000.0) < 1e-6 && rel(m.area, 2200.0) < 1e-6, "{} {}", m.volume, m.area);
}

#[test]
fn a_drill_point_round_trips_through_iges() {
    // A blind hole with a cone tip: the tip's face closes at its apex (its seam runs out to the
    // apex and straight back).
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let plate = box_solid(Vec3::new(-20.0, -15.0, 0.0), Vec3::new(20.0, 15.0, 10.0)).unwrap();
    let profile =
        Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 2.0), Vec2::new(4.0, 5.0), Vec2::new(4.0, 11.0), Vec2::new(0.0, 11.0)]), holes: vec![] };
    let plane = Plane { y: Vec3::Z, ..Plane::XZ }; // Positive profile heights are world +Z.
    let hole = crate::revolve(&plane, &[profile], Vec2::ZERO, Vec2::new(0.0, 1.0), std::f64::consts::TAU).unwrap().pop().unwrap();
    let drilled = boolean(&plate, &hole, BoolOp::Cut).unwrap().unwrap();
    let v = 12000.0 - std::f64::consts::PI * 16.0 * (5.0 + 1.0);
    assert!(rel(measure(&drilled).unwrap().volume, v) < 1e-3);
    round_trip(&drilled);
}

/// A turned solid with a spline profile, whole and with a round cut across its side that leaves a
/// face on a part of its surface: its edges are B-splines with start and end values of their own
/// (#39396), and it comes back closed and the same size, with nothing said.
#[test]
fn a_revolved_spline_cut_across_its_side_round_trips_through_iges() {
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    let q = Vec2::new;
    let segs = vec![
        Seg2::Line { a: q(0.0, 0.0), b: q(10.0, 0.0) },
        Seg2::Cubic { p0: q(10.0, 0.0), p1: q(14.0, 10.0), p2: q(6.0, 20.0), p3: q(8.0, 30.0) },
        Seg2::Line { a: q(8.0, 30.0), b: q(0.0, 30.0) },
        Seg2::Line { a: q(0.0, 30.0), b: q(0.0, 0.0) },
    ];
    let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
    let turned = crate::revolve(&Plane::XY, &[region], Vec2::ZERO, Vec2::new(0.0, 1.0), std::f64::consts::TAU).unwrap().pop().unwrap();
    round_trip(&turned);
    let across = cylinder(Vec3::new(0.0, 35.0, -30.0), Vec3::Z, 20.0, 60.0).unwrap();
    let cut = boolean(&turned, &across, BoolOp::Cut).unwrap().unwrap();
    round_trip(&cut);
}

/// A composite curve (102) names its children by pointer, and nothing stops a tree whose every
/// node names the same child twice. Twenty levels under the depth cap is a million leaf visits
/// and thirty is 2^30; only counting the work sees that, because the depth never grows past the
/// cap and a node that yields no segment trips no bound on the output.
#[test]
fn composite_curve_fan_out_is_bounded() {
    let quad = |z: f64| {
        let c = [[0.0, 0.0, z], [10.0, 0.0, z], [10.0, 20.0, z], [0.0, 20.0, z]];
        let fmt = |p: [f64; 3]| format!("{:?},{:?},{:?}", p[0], p[1], p[2]);
        format!("1,1,1,1,0,0,1,0,0,0.,0.,1.,1.,0.,0.,1.,1.,1.,1.,1.,1.,{},{},{},{},0.,1.,0.,1.", fmt(c[0]), fmt(c[1]), fmt(c[3]), fmt(c[2]))
    };
    let mut ents: Vec<(i64, i64, String)> = vec![(128, 0, quad(0.0)), (110, 0, "0.,0.,0.,10.,0.,0.".into())];
    let (surface, mut child) = (1, 3);
    // Twenty composites, each naming the one below it twice.
    for _ in 0..20 {
        ents.push((102, 0, format!("2,{child},{child}")));
        child = 2 * ents.len() - 1;
    }
    ents.push((142, 0, format!("0,{surface},0,{child},2")));
    let cos = 2 * ents.len() - 1;
    ents.push((144, 0, format!("{surface},1,0,{cos}")));

    let reported = match iges_to_step(&iges_file(&ents)) {
        Ok((_, warnings)) => warnings.join(" "),
        Err(error) => error,
    };
    // Check the work-budget rejection, not elapsed time: CI runs test binaries concurrently.
    assert!(reported.contains("too complex") || reported.contains("too many segments"), "{reported}");
}

/// Nothing stops directory entries from all naming the same parameter range, and each one
/// materialises it as its own string and token list. Ten thousand entries over a million
/// shared lines retained about a gigabyte each.
#[test]
fn directory_entries_cannot_share_their_way_past_the_file_size() {
    let mut out = vec![format!("{:<72}S{:>7}", "test", 1), format!("{:<72}G{:>7}", "1H,,1H;,,,,,,,,,,,1.,2,2HMM,,,,1.E-6;", 1)];
    // 1,000 entries, each claiming the same 2,000 parameter lines.
    for k in 0..1_000 {
        out.push(format!("{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}D{:>7}", 110, 1, 0, 0, 0, 0, 0, 0, "00000000", 2 * k + 1));
        out.push(format!("{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}D{:>7}", 110, 0, 0, 2_000, 0, 0, 0, "", 0, 2 * k + 2));
    }
    for i in 0..2_000 {
        out.push(format!("{:<64}{:>8}P{:>7}", "0.,0.,0.,1.,0.,0.;", 1, i + 1));
    }
    out.push(format!("{:<72}T{:>7}", "", 1));

    let t = std::time::Instant::now();
    let error = iges_to_step(&out.join("\n")).unwrap_err();
    assert!(error.contains("parameter data is too large"), "{error}");
    assert!(t.elapsed() < std::time::Duration::from_secs(10), "took {:?}", t.elapsed());
}

/// A curve on a surface (142) for a trimmed patch: model-space lines through `corners` with the
/// pieces `reversed` written end to start (as some exporters write composite trim curves), and
/// the same loop in the patch's parameter space through `uv`. Returns the 142's pointer.
fn trim_loop(ents: &mut Vec<(i64, i64, String)>, surface: usize, corners: &[[f64; 3]], uv: &[[f64; 2]], reversed: &[usize]) -> usize {
    let fmt = |p: [f64; 3]| format!("{:?},{:?},{:?}", p[0], p[1], p[2]);
    let mut model = Vec::new();
    let mut param = Vec::new();
    for k in 0..corners.len() {
        let (p0, p1) = (corners[k], corners[(k + 1) % corners.len()]);
        let (p0, p1) = if reversed.contains(&k) { (p1, p0) } else { (p0, p1) };
        ents.push((110, 0, format!("{},{}", fmt(p0), fmt(p1))));
        model.push(2 * ents.len() - 1);
        let (q0, q1) = (uv[k], uv[(k + 1) % uv.len()]);
        ents.push((110, 0, format!("{},{}", fmt([q0[0], q0[1], 0.0]), fmt([q1[0], q1[1], 0.0]))));
        param.push(2 * ents.len() - 1);
    }
    let list = |v: &[usize]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    ents.push((102, 0, format!("{},{}", model.len(), list(&model))));
    let c = 2 * ents.len() - 1;
    ents.push((102, 0, format!("{},{}", param.len(), list(&param))));
    let b = 2 * ents.len() - 1;
    // Created by projection, preferring the parameter-space curve (PREF 1).
    ents.push((142, 0, format!("0,{surface},{b},{c},1")));
    2 * ents.len() - 1
}

/// A bilinear B-spline patch through corners `a` (u, v = 0), `b` (u = 1), `c` (u, v = 1) and
/// `d` (v = 1).
fn bilinear_patch(a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]) -> (i64, i64, String) {
    let fmt = |p: [f64; 3]| format!("{:?},{:?},{:?}", p[0], p[1], p[2]);
    (128, 0, format!("1,1,1,1,0,0,1,0,0,0.,0.,1.,1.,0.,0.,1.,1.,1.,1.,1.,1.,{},{},{},{},0.,1.,0.,1.", fmt(a), fmt(b), fmt(d), fmt(c)))
}

/// Total surface area of every body of an import.
fn imported_area(imp: &crate::StepImport) -> f64 {
    imp.bodies.iter().map(|b| measure(&b.body).unwrap().area).sum()
}

/// A bare B-spline surface is a root unless another entity points at it. The patches here have
/// degree and index 1, the DE number of the first patch: that integer is no pointer, and the first
/// patch (at DE 1) is imported with the second, not dropped as "referenced".
#[test]
fn a_bare_surface_whose_de_number_is_another_surfaces_index_is_still_imported() {
    let ents = vec![
        bilinear_patch([0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]),
        bilinear_patch([20.0, 0.0, 0.0], [30.0, 0.0, 0.0], [30.0, 10.0, 0.0], [20.0, 10.0, 0.0]),
    ];
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(rel(imported_area(&imp), 200.0) < 1e-6, "area {}", imported_area(&imp));
}

/// A curve (126) whose degree equals the DE number of a bare surface is no reference to it either.
#[test]
fn a_bare_surface_whose_de_number_is_a_curves_degree_is_still_imported() {
    let ents = vec![
        bilinear_patch([0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]),
        (126, 0, "1,1,0,0,1,0,0.,0.,1.,1.,1.,1.,0.,0.,0.,10.,0.,0.,0.,1.,0.,0.,1".into()),
    ];
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(rel(imported_area(&imp), 100.0) < 1e-6, "area {}", imported_area(&imp));
}

/// A surface a trimmed surface (144) points at is part of that face, not a second one.
#[test]
fn a_surface_a_trimmed_surface_points_at_is_not_a_root() {
    let mut ents: Vec<(i64, i64, String)> = vec![bilinear_patch([0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0])];
    let outer = trim_loop(
        &mut ents,
        1,
        &[[0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]],
        &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        &[],
    );
    ents.push((144, 0, format!("1,1,0,{outer}")));
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(rel(imported_area(&imp), 100.0) < 1e-6, "area {}", imported_area(&imp));
}

/// A B-spline that is only the base of an offset surface (140, SURFACE in parameter 5) is not a
/// root: it is not imported as an untrimmed face of its own.
#[test]
fn a_surface_an_offset_surface_points_at_is_not_a_root() {
    let ents = vec![bilinear_patch([0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]), (140, 0, "0,0,1,2,1".into())];
    if let Ok(imp) = iges_import(&iges_file(&ents)) {
        assert!(imported_area(&imp) < 1e-9, "the offset's base was imported: area {}", imported_area(&imp));
    }
}

/// A root surface of a kind the reader cannot take on its own is named in a warning.
#[test]
fn a_root_surface_that_cannot_be_read_is_named_in_a_warning() {
    let ents = vec![bilinear_patch([0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]), (114, 0, "1,1,1,1".into())];
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(imp.warnings.iter().any(|w| w.contains("DE 3 (type 114 form 0)")), "{:?}", imp.warnings);
}

fn line_entity(a: [f64; 3], b: [f64; 3]) -> (i64, i64, String) {
    (110, 0, format!("{:?},{:?},{:?},{:?},{:?},{:?}", a[0], a[1], a[2], b[0], b[1], b[2]))
}

/// A quadratic Bezier curve (126, K = 2, M = 2) through `p`.
fn bezier_entity(p: [[f64; 3]; 3]) -> (i64, i64, String) {
    let pts: Vec<String> = p.iter().map(|q| format!("{:?},{:?},{:?}", q[0], q[1], q[2])).collect();
    (126, 0, format!("2,2,0,0,1,0,0.,0.,0.,1.,1.,1.,1.,1.,1.,{},0.,1.,0.,0.,1.", pts.join(",")))
}

/// The one body of an import: its area and its z extent.
fn area_and_z(imp: &crate::StepImport) -> (f64, f64, f64) {
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    (m.area, m.bbox.min.z, m.bbox.max.z)
}

/// A ruled surface (118) between two parallel 20 mm lines 20 mm apart is one 400 mm² face at
/// z = 0, read the same by equal parameter (form 1) and by equal arc length (form 0): on lines
/// the two agree (#34069).
#[test]
fn a_ruled_surface_between_two_lines_is_one_face() {
    for form in [0, 1] {
        let ents = vec![line_entity([0.0; 3], [20.0, 0.0, 0.0]), line_entity([0.0, 20.0, 0.0], [20.0, 20.0, 0.0]), (118, form, "1,3,0,0".into())];
        let imp = iges_import(&iges_file(&ents)).unwrap();
        assert!(!imp.warnings.iter().any(|w| w.contains("not read")), "form {form}: {:?}", imp.warnings);
        let (area, z0, z1) = area_and_z(&imp);
        assert!(rel(area, 400.0) < 1e-9, "form {form}: area {area}");
        assert!(z0.abs() < 1e-9 && z1.abs() < 1e-9, "form {form}: z from {z0} to {z1}");
    }
}

/// DIRFLG 1 joins the first curve's start to the second curve's end: the second line written the
/// other way round gives the same flat square, not a twisted one.
#[test]
fn a_ruled_surface_with_dirflg_joins_start_to_end() {
    let ents = vec![line_entity([0.0; 3], [20.0, 0.0, 0.0]), line_entity([20.0, 20.0, 0.0], [0.0, 20.0, 0.0]), (118, 1, "1,3,1,0".into())];
    let imp = iges_import(&iges_file(&ents)).unwrap();
    let (area, ..) = area_and_z(&imp);
    assert!(rel(area, 400.0) < 1e-9, "area {area}");
}

/// A ruled surface between a curved B-spline (126) and the same curve 20 mm above it is that
/// curve's straight extrusion: its area is the curve's length times 20. The length is summed
/// over a fine polyline (error below 1e-8 of it). By arc length (form 0) the same curves are
/// refused with a warning naming the entity: between curved B-splines that surface is in
/// general no B-spline, and it is not approximated.
#[test]
fn a_ruled_surface_between_b_splines_is_exact_and_form_0_is_refused() {
    let p = [[0.0, 0.0, 0.0], [10.0, 10.0, 0.0], [20.0, 0.0, 0.0]];
    let up = p.map(|q| [q[0], q[1], 20.0]);
    let at = |t: f64| [0, 1].map(|c| (1.0 - t) * (1.0 - t) * p[0][c] + 2.0 * t * (1.0 - t) * p[1][c] + t * t * p[2][c]);
    let n = 100_000;
    let length: f64 = (0..n)
        .map(|k| {
            let (a, b) = (at(k as f64 / n as f64), at((k + 1) as f64 / n as f64));
            (b[0] - a[0]).det_hypot(b[1] - a[1])
        })
        .sum();
    let ents = vec![bezier_entity(p), bezier_entity(up), (118, 1, "1,3,0,0".into())];
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(!imp.warnings.iter().any(|w| w.contains("not read")), "{:?}", imp.warnings);
    let (area, z0, z1) = area_and_z(&imp);
    assert!(rel(area, 20.0 * length) < 1e-6, "area {area} vs {}", 20.0 * length);
    assert!(z0.abs() < 1e-9 && (z1 - 20.0).abs() < 1e-9, "z from {z0} to {z1}");

    let ents = vec![bezier_entity(p), bezier_entity(up), (118, 0, "1,3,0,0".into())];
    let r = iges_import(&iges_file(&ents));
    let warnings = match &r {
        Ok(imp) => imp.warnings.clone(),
        Err(e) => vec![e.to_string()],
    };
    assert!(warnings.iter().any(|w| w.contains("DE 5 (type 118 form 0)") && w.contains("form 0")), "{warnings:?}");
}

/// A trimmed surface (144) with no outer curve over a ruled surface is the whole ruled surface,
/// and the ruled surface is not imported a second time as a face of its own.
#[test]
fn a_trimmed_surface_over_a_ruled_surface_is_bounded_by_its_curves() {
    let ents = vec![
        line_entity([0.0; 3], [20.0, 0.0, 0.0]),
        line_entity([0.0, 20.0, 0.0], [20.0, 20.0, 0.0]),
        (118, 1, "1,3,0,0".into()),
        (144, 0, "5,0,0,0".into()),
    ];
    let imp = iges_import(&iges_file(&ents)).unwrap();
    let (area, ..) = area_and_z(&imp);
    assert!(rel(area, 400.0) < 1e-9, "area {area}");
}

/// A ruled surface whose curves are missing, are itself, are not curves or are not pointers at
/// all is refused with a warning that names it, never a panic.
#[test]
fn a_ruled_surface_with_bad_curves_is_refused() {
    for params in ["999,1,0,0", "-1,1,0,0", "3,1,0,0", "1,3,0,0", "1,1e308,0,0", "1,0,0,0"] {
        let ents = vec![line_entity([0.0; 3], [20.0, 0.0, 0.0]), (118, 1, params.to_string())];
        let r = std::panic::catch_unwind(|| iges_import(&iges_file(&ents)));
        let Ok(r) = r else { panic!("panicked on {params}") };
        let warnings = match r {
            Ok(imp) => {
                assert!(imp.bodies.is_empty(), "{params}: {:?}", imp.warnings);
                imp.warnings
            }
            Err(e) => vec![e.to_string()],
        };
        assert!(warnings.iter().any(|w| w.contains("DE 3 (type 118 form 1)")), "{params}: {warnings:?}");
    }
}

/// A ruled surface whose B-spline curve is only part of its knot range (V(0) = 0.25, V(1) =
/// 0.75 of a line from (0, 0, 0) to (20, 0, 0)) is refused with a warning that names it, not
/// read over the whole curve: read right it is 10 mm by 10 mm, 100 mm², and read whole 150 mm².
#[test]
fn a_ruled_surface_over_part_of_a_b_spline_is_refused() {
    let part = (126, 0, "1,1,0,0,1,0,0.,0.,1.,1.,1.,1.,0.,0.,0.,20.,0.,0.,0.25,0.75,0.,0.,1.".to_string());
    let ents = vec![part, line_entity([5.0, 10.0, 0.0], [15.0, 10.0, 0.0]), (118, 1, "1,3,0,0".into())];
    let warnings = match iges_import(&iges_file(&ents)) {
        Ok(imp) => {
            assert!(imp.bodies.is_empty(), "{:?}", imp.warnings);
            imp.warnings
        }
        Err(e) => vec![e.to_string()],
    };
    assert!(warnings.iter().any(|w| w.contains("DE 5 (type 118 form 1)") && w.contains("V(0)")), "{warnings:?}");
    // Over the whole curve it is read: V(0) = 0, V(1) = 1.
    let whole = (126, 0, "1,1,0,0,1,0,0.,0.,1.,1.,1.,1.,0.,0.,0.,20.,0.,0.,0.,1.,0.,0.,1.".to_string());
    let ents = vec![whole, line_entity([0.0, 10.0, 0.0], [20.0, 10.0, 0.0]), (118, 1, "1,3,0,0".into())];
    let imp = iges_import(&iges_file(&ents)).unwrap();
    let (area, ..) = area_and_z(&imp);
    assert!(rel(area, 200.0) < 1e-9, "area {area}");
}

/// Between rational curves of unequal weights, the net solidcore makes is the ruled surface,
/// but its v is not the file's: a point given by the file's (u, v) (as a 142 curve's start is)
/// is `(1 - v) C1(u) + v C2(u)` (IGES §4.17). C1 is a rational quadratic with middle weight 2,
/// whose middle point is (10, 0, 20/3); C2 a straight quadratic, whose middle point is
/// (10, 20, 0); halfway across lies (10, 10, 10/3).
#[test]
fn a_ruled_surface_point_between_curves_of_unequal_weights_is_the_files() {
    let rational = (126, 0, "2,2,0,0,0,0,0.,0.,0.,1.,1.,1.,1.,2.,1.,0.,0.,0.,10.,0.,10.,20.,0.,0.,0.,1.,0.,1.,0.".to_string());
    let ents = vec![rational, bezier_entity([[0.0, 20.0, 0.0], [10.0, 20.0, 0.0], [20.0, 20.0, 0.0]]), (118, 1, "1,3,0,0".into())];
    let text = iges_file(&ents);
    let f = parse(text.as_bytes(), &|bytes| String::from_utf8_lossy(bytes).into_owned()).unwrap();
    let t = Tr {
        f: &f,
        o: Out { lines: Vec::new() },
        warnings: Vec::new(),
        tol: 1e-5,
        surf_cache: HashMap::new(),
        curve_work: 0,
        composites: Vec::new(),
        splines: Vec::new(),
        curves: HashMap::new(),
        whole: false,
        unclear: RefCell::default(),
    };
    let near = |p: V3, q: V3| norm(sub(p, q)) < 1e-9;
    let x = Xf::ID;
    let p = t.surface_point(5, &x, 0.5, 0.0).unwrap();
    assert!(near(p, [10.0, 0.0, 20.0 / 3.0]), "{p:?}");
    let p = t.surface_point(5, &x, 0.5, 1.0).unwrap();
    assert!(near(p, [10.0, 20.0, 0.0]), "{p:?}");
    let p = t.surface_point(5, &x, 0.5, 0.5).unwrap();
    assert!(near(p, [10.0, 10.0, 10.0 / 3.0]), "{p:?}");
}

/// Curves, points and notes that nothing points at are not read: the import says how many and
/// where the first is. The curves a trimmed surface's boundary uses are in use and are not counted.
#[test]
fn free_wireframe_geometry_is_counted_in_a_warning() {
    let mut ents = Vec::new();
    trimmed_box(&mut ents, 0.0);
    let used = ents.len();
    ents.push((110, 0, "0.,0.,0.,50.,0.,0.".into()));
    ents.push((100, 0, "0.,0.,0.,5.,0.,-5.,0.".into()));
    ents.push((116, 0, "1.,2.,3.,0".into()));
    ents.push((212, 0, "1,1,1.,1.,1,0.,0,0,0.,0.,0.,5HHello".into()));
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert_eq!(imp.bodies.len(), 1);
    let first = 2 * used + 1;
    let want = format!(
        "2 free curves, 1 free point, 1 annotation not read: IGES import reads solids and surfaces (the first is DE {first} (type 110 form 0))"
    );
    assert_eq!(imp.warnings, [want]);
}

/// Copious data (106) is an annotation where its form draws on a view (centre lines, section
/// hatching, witness lines) and a free curve where it is points or a path.
#[test]
fn copious_data_drawn_on_a_view_is_counted_as_an_annotation() {
    // No whole number here but 0, 1 and 2: another would count as a pointer to that entity.
    let points = "1,2,0.,0.,0.,0.5,0.5";
    let mut ents = vec![bilinear_patch([0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0])];
    ents.extend([11, 63, 20, 21, 31, 38, 40].map(|form| (106, form, points.into())));
    let imp = iges_import(&iges_file(&ents)).unwrap();
    let want = "2 free curves, 5 annotations not read: IGES import reads solids and surfaces (the first is DE 3 (type 106 form 11))";
    assert!(imp.warnings.iter().any(|w| w == want), "{:?}", imp.warnings);
}

/// The count of what was left out is said even where the file already has as many warnings as are
/// kept.
#[test]
fn the_free_wireframe_count_is_kept_past_the_cap_on_warnings() {
    let mut ents = vec![bilinear_patch([0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0])];
    ents.extend((0..205).map(|_| (118, 1, "1,1,0,0,0".into())));
    ents.push((110, 0, "0.,0.,0.,50.,0.,0.".into()));
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert_eq!(imp.warnings.iter().filter(|w| w.contains("(type 118 form 1)")).count(), 200);
    assert!(imp.warnings.iter().any(|w| w.starts_with("1 free curve not read")), "{:?}", imp.warnings.last());
}

/// A B-spline surface whose u or v knots decrease (0, 9.8, 9.3, 1) is refused with a warning that
/// names it, as a curve is, and the good patch beside it still comes in. It used to panic on an
/// inverted clamp while its natural boundary was evaluated (#30880).
#[test]
fn a_surface_whose_knots_decrease_is_refused_not_a_panic() {
    let good = bilinear_patch([20.0, 0.0, 0.0], [30.0, 0.0, 0.0], [30.0, 10.0, 0.0], [20.0, 10.0, 0.0]);
    let net = "0.,0.,0.,10.,0.,0.,0.,10.,0.,10.,10.,0.";
    for (u, v) in [("0.,9.8,9.3,1.", "0.,0.,1.,1."), ("0.,0.,1.,1.", "0.,9.8,9.3,1.")] {
        let bad = (128, 0, format!("1,1,1,1,0,0,1,0,0,{u},{v},1.,1.,1.,1.,{net},0.,1.,0.,1."));
        let imp = iges_import(&iges_file(&[bad, good.clone()])).unwrap();
        assert!(imp.warnings.iter().any(|w| w.contains("DE 1 (type 128") && w.contains("knots out of order")), "{u} / {v}: {:?}", imp.warnings);
        assert!((imported_area(&imp) - 100.0).abs() < 1e-6, "{u} / {v}: area {}", imported_area(&imp));
    }
}

/// A flat 20 × 20 patch (400 mm²) whose start and end values are `range` (u0, u1, v0, v1), written
/// as they stand in the file: a part of it is the rectangle between them.
fn flat_patch(range: &str) -> (i64, i64, String) {
    (128, 0, format!("1,1,1,1,0,0,1,0,0,0.,0.,1.,1.,0.,0.,1.,1.,1.,1.,1.,1.,0.,0.,0.,20.,0.,0.,0.,20.,0.,20.,20.,0.{range}"))
}

/// The box round the display mesh of an import's only body.
fn mesh_box(imp: &crate::StepImport) -> ([f64; 3], [f64; 3]) {
    let mesh = imp.bodies[0].body.mesh(&crate::MeshTolerance::chord(0.001)).unwrap();
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in &mesh.positions {
        for (k, x) in [p.x, p.y, p.z].into_iter().enumerate() {
            lo[k] = lo[k].min(x);
            hi[k] = hi[k].max(x);
        }
    }
    (lo, hi)
}

/// A B-spline surface (128) ends with the start and end values of the part of it that is used
/// (#39396): a bare one is that part, not the whole of its spline.
#[test]
fn a_bare_surface_is_the_part_between_its_start_and_end_values() {
    for (range, area, lo, hi) in [
        (",0.,1.,0.,1.", 400.0, [0.0, 0.0], [20.0, 20.0]),
        (",0.,0.5,0.,1.", 200.0, [0.0, 0.0], [10.0, 20.0]),
        (",0.,1.,0.25,1.", 300.0, [0.0, 5.0], [20.0, 20.0]),
        (",0.25,0.75,0.5,1.", 100.0, [5.0, 10.0], [15.0, 20.0]),
    ] {
        let imp = iges_import(&iges_file(&[flat_patch(range)])).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{range}: {:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("start and end")), "{range}: {:?}", imp.warnings);
        assert!(rel(imported_area(&imp), area) < 1e-9, "{range}: area {}", imported_area(&imp));
        let (l, h) = mesh_box(&imp);
        for k in 0..2 {
            assert!((l[k] - lo[k]).abs() < 1e-9 && (h[k] - hi[k]).abs() < 1e-9, "{range}: {l:?} .. {h:?}");
        }
    }
}

/// The part is exact on a curved, weighted surface: a quarter cylinder of radius 10 and height 20
/// as a rational quadratic, of which the first half in u (45 degrees, by the arc's symmetry) and
/// the lower quarter in v are used: 10 · π/4 · 5 mm². A trimmed surface (144) that names no outer
/// curve takes the surface's own edges, so it is the same part.
#[test]
fn a_part_of_a_rational_surface_is_exact() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let surface = format!(
        "2,1,2,1,0,0,0,0,0,0.,0.,0.,1.,1.,1.,0.,0.,1.,1.,1.,{w:?},1.,1.,{w:?},1.,\
         10.,0.,0.,10.,10.,0.,0.,10.,0.,10.,0.,20.,10.,10.,20.,0.,10.,20.,0.,0.5,0.,0.25"
    );
    let want = 10.0 * std::f64::consts::FRAC_PI_4 * 5.0;
    let bare = vec![(128, 0, surface)];
    let mut trimmed = bare.clone();
    trimmed.push((144, 0, "1,0,0,0".into()));
    for (what, ents) in [("bare", bare), ("trimmed by nothing", trimmed)] {
        let imp = iges_import(&iges_file(&ents)).unwrap();
        assert!(rel(imported_area(&imp), want) < 1e-6, "{what}: area {} vs {want}, {:?}", imported_area(&imp), imp.warnings);
        let (lo, hi) = mesh_box(&imp);
        assert!((lo[0] - 10.0 * w).abs() < 1e-6 && (hi[1] - 10.0 * w).abs() < 1e-6 && (hi[2] - 5.0).abs() < 1e-6, "{what}: {lo:?} .. {hi:?}");
    }
}

/// A 10 × 10 face of a flat patch trimmed by four B-spline curves (126), each running `over` past
/// its corners at both ends, with start and end values `range` at the corners (0 and 10).
fn face_with_long_trim_curves(over: f64, range: &str) -> String {
    let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let mut ents = vec![flat_patch(",0.,1.,0.,1.")];
    for k in 0..4 {
        let (a, b): ([f64; 2], [f64; 2]) = (corners[k], corners[(k + 1) % 4]);
        let at = |t: f64| format!("{:?},{:?},0.", a[0] + (b[0] - a[0]) * t / 10.0, a[1] + (b[1] - a[1]) * t / 10.0);
        let (lo, hi) = (-over, 10.0 + over);
        ents.push((126, 0, format!("1,1,1,0,1,0,{lo:?},{lo:?},{hi:?},{hi:?},1.,1.,{},{}{range}", at(lo), at(hi))));
    }
    ents.push((102, 0, "4,3,5,7,9".into()));
    ents.push((142, 0, "0,1,0,11,2".into()));
    ents.push((144, 0, "1,1,0,13".into()));
    iges_file(&ents)
}

/// Trim curves that use a part of their B-spline (#39396) bound the face at the ends of that part:
/// 1 mm too much at each end lost the face, and 0.002 mm too much made it 100.04 mm².
#[test]
fn trim_curves_are_the_part_between_their_start_and_end_values() {
    for over in [0.0, 0.002, 1.0] {
        let imp = iges_import(&face_with_long_trim_curves(over, ",0.,10.,0.,0.,1.")).unwrap_or_else(|e| panic!("{over}: {e}"));
        assert!(rel(imported_area(&imp), 100.0) < 1e-9, "{over}: area {}, {:?}", imported_area(&imp), imp.warnings);
    }
}

/// A surface swept from a part of a B-spline starts at the start of that part: an extrusion (122)
/// goes from there to the end point it gives. Here the spline runs from x = -10 to 30 of which
/// 0 to 20 is used, swept 5 up: a 20 × 5 face, trimmed by lines.
#[test]
fn an_extrusion_of_a_part_of_a_spline_goes_straight_up() {
    let line = |a: [f64; 3], b: [f64; 3]| (110, 0, format!("{:?},{:?},{:?},{:?},{:?},{:?}", a[0], a[1], a[2], b[0], b[1], b[2]));
    let c = [[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 0.0, 5.0], [0.0, 0.0, 5.0]];
    let ents = vec![
        (126, 0, "1,1,1,0,1,0,-10.,-10.,30.,30.,1.,1.,-10.,0.,0.,30.,0.,0.,0.,20.,0.,1.,0.".into()),
        (122, 0, "1,0.,0.,5.".into()),
        line(c[0], c[1]),
        line(c[1], c[2]),
        line(c[2], c[3]),
        line(c[3], c[0]),
        (102, 0, "4,5,7,9,11".into()),
        (142, 0, "0,3,0,13,2".into()),
        (144, 0, "3,1,0,15".into()),
    ];
    let (step, _) = iges_to_step(&iges_file(&ents)).unwrap();
    let sweep = step.lines().find(|l| l.contains("SURFACE_OF_LINEAR_EXTRUSION")).unwrap();
    let vector = sweep.rsplit('#').next().unwrap().trim_end_matches([')', ';']);
    let vector = step.lines().find(|l| l.starts_with(&format!("#{vector}="))).unwrap();
    let direction = vector.split('#').nth(2).unwrap().split(',').next().unwrap();
    let direction = step.lines().find(|l| l.starts_with(&format!("#{direction}="))).unwrap();
    assert!(direction.contains("(0.0,0.0,1.0)") && vector.contains(",5.0)"), "{direction} {vector}");
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(rel(imported_area(&imp), 100.0) < 1e-9, "area {}", imported_area(&imp));
}

/// A revolution (120) of a part of a B-spline: the first half of a cubic profile turned 90 degrees,
/// trimmed by that half on both sides and by an arc below and above. The surface ends exactly at
/// its upper edge. The area is that of the half's own control points, (10, 0) (12, 5) (11, 10)
/// (9.75, 15), turned.
#[test]
fn a_revolution_of_a_part_of_a_spline_ends_where_its_profile_does() {
    let profile = |at: fn(f64, f64) -> [f64; 3]| {
        let points = [(10.0, 0.0), (14.0, 10.0), (6.0, 20.0), (8.0, 30.0)].map(|(r, h)| at(r, h));
        let points = points.as_flattened().iter().map(|c| format!("{c:?}")).collect::<Vec<_>>().join(",");
        (126, 0, format!("3,3,1,0,1,0,0.,0.,0.,0.,1.,1.,1.,1.,1.,1.,1.,1.,{points},0.,0.5,0.,0.,1."))
    };
    let ents = vec![
        (110, 0, "0.,0.,0.,0.,0.,1.".into()),
        profile(|r, h| [r, 0.0, h]),
        (120, 0, "1,3,0.,6.283185307179586".into()),
        (100, 0, "0.,0.,0.,10.,0.,0.,10.".into()),
        profile(|r, h| [0.0, r, h]),
        (100, 0, "15.,0.,0.,9.75,0.,0.,9.75".into()),
        profile(|r, h| [r, 0.0, h]),
        (102, 0, "4,7,9,11,13".into()),
        (142, 0, "0,5,0,15,2".into()),
        (144, 0, "5,1,0,17".into()),
    ];
    let half = |t: f64, c: [f64; 4]| {
        let s = 1.0 - t;
        let at = s * s * s * c[0] + 3.0 * s * s * t * c[1] + 3.0 * s * t * t * c[2] + t * t * t * c[3];
        (at, 3.0 * (s * s * (c[1] - c[0]) + 2.0 * s * t * (c[2] - c[1]) + t * t * (c[3] - c[2])))
    };
    let ring = |t: f64| {
        let ((r, dr), (_, dh)) = (half(t, [10.0, 12.0, 11.0, 9.75]), half(t, [0.0, 5.0, 10.0, 15.0]));
        r * (dr * dr + dh * dh).sqrt()
    };
    // Simpson's rule: 256.2943 mm².
    let sum: f64 = (0..=200).map(|i| ring(f64::from(i) / 200.0) * [2.0, 4.0][i as usize % 2]).sum::<f64>() - ring(0.0) - ring(1.0);
    let want = std::f64::consts::FRAC_PI_2 * sum / 600.0;
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(rel(imported_area(&imp), want) < 1e-6, "area {} vs {want}, {:?}", imported_area(&imp), imp.warnings);
}

/// Start and end values that are missing or name no part of the spline leave it whole, as before
/// they were read, with one line for the file saying so. Values a rounding off the ends are the
/// ends: nothing is cut and nothing is said.
#[test]
fn start_and_end_values_that_name_no_part_leave_the_spline_whole() {
    let said = |imp: &crate::StepImport| imp.warnings.iter().filter(|w| w.contains("start and end")).count();
    let whole = iges_to_step(&iges_file(&[flat_patch(",0.,1.,0.,1.")])).unwrap().0;
    for (range, warned) in [
        ("", 1),
        (",,,,", 1),
        (",0.,0.,0.,0.", 1),
        (",0.5,0.,0.,1.", 1),
        (",-3.,0.5,0.,1.", 1),
        (",0.,1.,4.,9.", 1),
        (",0.,1.00000001,-1.E-9,1.", 0),
        (",0.000000001,1.,0.,0.99999999", 0),
    ] {
        let file = iges_file(&[flat_patch(range)]);
        let imp = iges_import(&file).unwrap();
        assert!(rel(imported_area(&imp), 400.0) < 1e-9, "{range}: area {}", imported_area(&imp));
        assert_eq!(said(&imp), warned, "{range}: {:?}", imp.warnings);
        assert_eq!(iges_to_step(&file).unwrap().0, whole, "{range}");
    }
    // Four curves of one file, one line.
    let imp = iges_import(&face_with_long_trim_curves(0.0, ",7.,7.,0.,0.,1.")).unwrap();
    assert!(rel(imported_area(&imp), 100.0) < 1e-9 && said(&imp) == 1, "area {}, {:?}", imported_area(&imp), imp.warnings);
    assert!(imp.warnings.iter().any(|w| w.starts_with("4 B-splines")), "{:?}", imp.warnings);
}

/// The box of `trimmed_surfaces_sew_into_a_solid` with some pieces of every trim curve written
/// end to start (the first piece on half the faces): each face's loop still closes and the box
/// is a solid.
#[test]
fn trim_curves_with_reversed_pieces_still_close_their_faces() {
    let c =
        |i: usize| -> [f64; 3] { [if i & 1 != 0 { 10.0 } else { 0.0 }, if i & 2 != 0 { 20.0 } else { 0.0 }, if i & 4 != 0 { 30.0 } else { 0.0 }] };
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let mut ents: Vec<(i64, i64, String)> = Vec::new();
    for (fi, q) in quads.iter().enumerate() {
        let corners = q.map(c);
        ents.push(bilinear_patch(corners[0], corners[1], corners[2], corners[3]));
        let surface = 2 * ents.len() - 1;
        let reversed: &[usize] = if fi % 2 == 0 { &[0, 2] } else { &[1, 3] };
        let cos = trim_loop(&mut ents, surface, &corners, &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], reversed);
        ents.push((144, 0, format!("{surface},1,0,{cos}")));
    }
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, 6000.0) < 1e-6 && rel(m.area, 2200.0) < 1e-6, "{} {}", m.volume, m.area);
}

/// A plate with a square hole whose trim curve starts with a reversed piece: where the
/// parameter-space curve starts decides which way the hole runs, so it stays a hole.
#[test]
fn a_hole_whose_first_trim_piece_is_reversed_stays_a_hole() {
    let mut ents: Vec<(i64, i64, String)> = vec![bilinear_patch([0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0])];
    let outer = trim_loop(
        &mut ents,
        1,
        &[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]],
        &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        &[],
    );
    // Clockwise about the patch's normal, as a hole runs.
    let hole = trim_loop(
        &mut ents,
        1,
        &[[3.0, 3.0, 0.0], [3.0, 7.0, 0.0], [7.0, 7.0, 0.0], [7.0, 3.0, 0.0]],
        &[[0.3, 0.3], [0.3, 0.7], [0.7, 0.7], [0.7, 0.3]],
        &[0],
    );
    ents.push((144, 0, format!("1,1,1,{outer},{hole}")));
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert_eq!(imp.bodies.len(), 1);
    assert!(!imp.warnings.iter().any(|w| w.contains("not read") || w.contains("face #")), "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.area, 84.0) < 1e-6, "area {}", m.area);
}

/// A plate with a square hole whose trim curves list their pieces from the last to the first, in
/// both the model-space and the parameter-space curve: read from the end of the list the pieces
/// run on, so the face is kept and its hole stays a hole.
#[test]
fn trim_pieces_listed_from_the_last_to_the_first_keep_the_face_and_its_hole() {
    let mut ents: Vec<(i64, i64, String)> = vec![bilinear_patch([0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0])];
    let mut backwards = |corners: [[f64; 2]; 4]| {
        // `trim_loop` round the corners the other way, then each line end to start.
        let mut corners = corners;
        corners.reverse();
        let first = ents.len();
        let on = trim_loop(&mut ents, 1, &corners.map(|[x, y]| [x, y, 0.0]), &corners.map(|[x, y]| [x / 10.0, y / 10.0]), &[]);
        for line in ents.iter_mut().skip(first).filter(|e| e.0 == 110) {
            let v: Vec<&str> = line.2.split(',').collect();
            line.2 = [&v[3..], &v[..3]].concat().join(",");
        }
        on
    };
    let outer = backwards([[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    let hole = backwards([[3.0, 3.0], [3.0, 7.0], [7.0, 7.0], [7.0, 3.0]]);
    ents.push((144, 0, format!("1,1,1,{outer},{hole}")));
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("not read") || w.contains("face #")), "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.area, 84.0) < 1e-6, "area {}", m.area);
}

/// A round shank whose side is one B-spline face, trimmed by a seam line, a full circle, the seam
/// again and the other circle, listed from the last to the first (a bolt's shank in #12194). A full
/// circle can't be turned by its ends, so the loop only closes read from the end of the list. The
/// side was left out; now the shank is one solid.
#[test]
fn a_shank_whose_trim_pieces_are_listed_from_the_last_to_the_first_is_a_solid() {
    let (r, h) = (4.0, 25.0);
    let fmt = |p: [f64; 3]| format!("{:?},{:?},{:?}", p[0], p[1], p[2]);
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let knots = "0.,0.,0.,0.25,0.25,0.5,0.5,0.75,0.75,1.,1.,1.";
    let weights = ["1.".to_string(), format!("{half:?}")];
    let weights = (0..9).map(|i| weights[i % 2].clone()).collect::<Vec<_>>().join(",");
    // The nine poles of a full circle at height z, counter-clockwise from (r, 0).
    let poles =
        |z: f64| [[1, 0], [1, 1], [0, 1], [-1, 1], [-1, 0], [-1, -1], [0, -1], [1, -1], [1, 0]].map(|[x, y]| [r * f64::from(x), r * f64::from(y), z]);
    let list = |p: &[[f64; 3]]| p.iter().map(|&p| fmt(p)).collect::<Vec<_>>().join(",");
    let circle = |p: &[[f64; 3]]| (126, 0, format!("8,2,1,1,0,0,{knots},{weights},{},0.,1.,0.,0.,1.", list(p)));
    let (low, high) = (poles(0.0), poles(h));
    let mut high_back = high;
    high_back.reverse();
    let mut ents: Vec<(i64, i64, String)> = vec![
        // The side: u once round, v up.
        (128, 0, format!("8,1,2,1,1,0,0,0,0,{knots},0.,0.,1.,1.,{weights},{weights},{},{},0.,1.,0.,1.", list(&low), list(&high))),
        // The seam down, the upper circle clockwise, the seam up, the lower circle.
        line_entity([r, 0.0, h], [r, 0.0, 0.0]),
        circle(&high_back),
        line_entity([r, 0.0, 0.0], [r, 0.0, h]),
        circle(&low),
        (102, 0, "4,3,5,7,9".into()),
        // The same four in the side's (u, v).
        line_entity([0.0, 1.0, 0.0], [0.0, 0.0, 0.0]),
        line_entity([1.0, 1.0, 0.0], [0.0, 1.0, 0.0]),
        line_entity([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]),
        line_entity([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        (102, 0, "4,13,15,17,19".into()),
        (142, 0, "0,1,21,11,1".into()),
        (144, 0, "1,1,0,23".into()),
    ];
    // The ends, each on a plane whose normal its circle runs counter-clockwise about.
    for (plane, edge) in [("0.,0.,1.,0.".to_string(), 9), (format!("0.,0.,-1.,{:?}", -h), 5)] {
        ents.push((108, 0, plane));
        let plane = 2 * ents.len() - 1;
        ents.push((142, 0, format!("0,{plane},0,{edge},2")));
        ents.push((144, 0, format!("{plane},1,0,{}", plane + 2)));
    }
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    assert!(imp.bodies[0].closed);
    let m = measure(&imp.bodies[0].body).unwrap();
    // V = pi r² h = 400 pi mm³; A = 2 pi r h + 2 pi r² = 232 pi mm².
    let (volume, area) = (400.0 * std::f64::consts::PI, 232.0 * std::f64::consts::PI);
    assert!(rel(m.volume, volume) < 1e-6 && rel(m.area, area) < 1e-6, "{} {} vs {volume} {area}", m.volume, m.area);
}

/// The box of `trimmed_surfaces_sew_into_a_solid` with one edge written as a B-spline (126)
/// over a knot span of 1e-7 or less, as some exporters write short curves: the STEP side read
/// that span as a single value and refused the curve, and both faces it bounds were lost.
#[test]
fn a_curve_over_a_tiny_knot_span_still_bounds_its_faces() {
    let c =
        |i: usize| -> [f64; 3] { [if i & 1 != 0 { 10.0 } else { 0.0 }, if i & 2 != 0 { 20.0 } else { 0.0 }, if i & 4 != 0 { 30.0 } else { 0.0 }] };
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let fmt = |p: [f64; 3]| format!("{:?},{:?},{:?}", p[0], p[1], p[2]);
    for span in [1e-7f64, 1e-9, 1e-13] {
        let mut ents: Vec<(i64, i64, String)> = Vec::new();
        for (fi, q) in quads.iter().enumerate() {
            let (a, b, cc, d) = (c(q[0]), c(q[1]), c(q[2]), c(q[3]));
            let surf = format!("1,1,1,1,0,0,1,0,0,0.,0.,1.,1.,0.,0.,1.,1.,1.,1.,1.,1.,{},{},{},{},0.,1.,0.,1.", fmt(a), fmt(b), fmt(d), fmt(cc));
            ents.push((128, 0, surf));
            let s_de = 2 * ents.len() - 1;
            let mut lines = Vec::new();
            for (k, (p0, p1)) in [(a, b), (b, cc), (cc, d), (d, a)].into_iter().enumerate() {
                if fi == 0 && k == 0 {
                    ents.push((126, 0, format!("1,1,0,0,1,0,0.,0.,{span:E},{span:E},1.,1.,{},{},0.,{span:E},0.,0.,1.", fmt(p0), fmt(p1))));
                } else {
                    ents.push((110, 0, format!("{},{}", fmt(p0), fmt(p1))));
                }
                lines.push(2 * ents.len() - 1);
            }
            ents.push((102, 0, format!("4,{}", lines.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","))));
            let comp = 2 * ents.len() - 1;
            ents.push((142, 0, format!("0,{s_de},0,{comp},2")));
            let cos = 2 * ents.len() - 1;
            ents.push((144, 0, format!("{s_de},1,0,{cos}")));
        }
        let imp = iges_import(&iges_file(&ents)).unwrap();
        assert!(imp.warnings.is_empty(), "span {span}: {:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "span {span}");
        let m = measure(&imp.bodies[0].body).unwrap();
        assert!(rel(m.volume, 6000.0) < 1e-6 && rel(m.area, 2200.0) < 1e-6, "span {span}: {} {}", m.volume, m.area);
    }
}

/// A patch trimmed by a curve on a surface with only its model-space curve (no B curve), a
/// composite whose first line is written end to start: the first piece is turned to run on into
/// the second, so the loop closes and the face is kept.
#[test]
fn a_trim_without_a_parameter_curve_whose_first_piece_is_reversed_keeps_its_face() {
    let corners = [[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 20.0, 0.0], [0.0, 20.0, 0.0]];
    let mut ents: Vec<(i64, i64, String)> = vec![bilinear_patch(corners[0], corners[1], corners[2], corners[3])];
    let fmt = |p: [f64; 3]| format!("{:?},{:?},{:?}", p[0], p[1], p[2]);
    let mut pieces = Vec::new();
    for k in 0..4 {
        let (p0, p1) = (corners[k], corners[(k + 1) % 4]);
        let (p0, p1) = if k == 0 { (p1, p0) } else { (p0, p1) };
        ents.push((110, 0, format!("{},{}", fmt(p0), fmt(p1))));
        pieces.push((2 * ents.len() - 1).to_string());
    }
    ents.push((102, 0, format!("4,{}", pieces.join(","))));
    let c = 2 * ents.len() - 1;
    // Created by projection, preferring the model-space curve (PREF 2), with no B curve.
    ents.push((142, 0, format!("0,1,0,{c},2")));
    let cos = 2 * ents.len() - 1;
    ents.push((144, 0, format!("1,1,0,{cos}")));
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(!imp.warnings.iter().any(|w| w.contains("closed loop") || w.contains("face #")), "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.area, 400.0) < 1e-6, "area {}", m.area);
}

#[test]
fn the_global_sections_native_system_becomes_the_originating_system() {
    let imp = round_trip(&box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap());
    assert_eq!(imp.system, "SolidCraft");
}

#[test]
fn iges_max_bytes_follows_set_max_bytes() {
    let initial = max_bytes();
    assert_eq!(initial, MAX_IGES_BYTES);
    set_max_bytes(1 << 30);
    assert_eq!(max_bytes(), 1 << 30);
    set_max_bytes(100);
    assert_eq!(max_bytes(), MAX_IGES_BYTES);
    set_max_bytes(initial);
}

/// An open sheet of `n` × `n` trimmed bilinear patches, 10 mm square in plan, lifted onto a
/// shallow bowl so no patch is flat, sewn into one open body on import.
pub(crate) fn patch_grid_sheet(n: usize) -> Body {
    let corner = |i: usize, j: usize| -> [f64; 3] {
        let (x, y) = (i as f64 * 10.0, j as f64 * 10.0);
        [x, y, 0.002 * (x - 5.0 * n as f64).det_powi(2) + 0.001 * (y - 3.0 * n as f64).det_powi(2) + 0.0001 * x * y]
    };
    let mut ents: Vec<(i64, i64, String)> = Vec::new();
    let mut faces = Vec::new();
    let fmt = |p: [f64; 3]| format!("{:?},{:?},{:?}", p[0], p[1], p[2]);
    for i in 0..n {
        for j in 0..n {
            let (a, b, c, d) = (corner(i, j), corner(i + 1, j), corner(i + 1, j + 1), corner(i, j + 1));
            ents.push(bilinear_patch(a, b, c, d));
            let s_de = 2 * ents.len() - 1;
            let mut lines = Vec::new();
            for (p0, p1) in [(a, b), (b, c), (c, d), (d, a)] {
                ents.push((110, 0, format!("{},{}", fmt(p0), fmt(p1))));
                lines.push(2 * ents.len() - 1);
            }
            ents.push((102, 0, format!("4,{}", lines.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","))));
            let comp = 2 * ents.len() - 1;
            ents.push((142, 0, format!("0,{s_de},0,{comp},2")));
            let cos = 2 * ents.len() - 1;
            ents.push((144, 0, format!("{s_de},1,0,{cos}")));
            faces.push(2 * ents.len() - 1);
        }
    }
    let members = faces.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(",");
    ents.push((308, 0, format!("0,5HSheet,{},{members}", faces.len())));
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    imp.bodies.into_iter().next().unwrap().body
}

/// A box exported as IGES with its Global section replaced by `global` (cut into 72-column cards).
fn with_global(global: &str) -> String {
    let box_text = iges_export_bodies(
        &[ExportBody { name: "Box".into(), body: &box_solid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0)).unwrap(), color: None }],
        &StepHeader::default(),
    )
    .unwrap();
    let cards: Vec<String> =
        global.as_bytes().chunks(72).enumerate().map(|(k, c)| format!("{:<72}G{:>7}", String::from_utf8_lossy(c), k + 1)).collect();
    let mut out = Vec::new();
    let mut put = false;
    for l in box_text.lines() {
        if l.as_bytes().get(72) == Some(&b'G') {
            if !std::mem::replace(&mut put, true) {
                out.extend(cards.iter().cloned());
            }
        } else {
            out.push(l.to_string());
        }
    }
    out.join("\n") + "\n"
}

/// A Global section with `name` as its file name (field 4) and `units` as fields 13 to 15.
fn global_with(name: &str, units: &str) -> String {
    format!(",,8HSendProd,{name},5HSolid,3H1.0,32,38,6,308,15,6HRecvrr,{units},1,0.5,13H20260101.0000,1E-6,100.,4HAuth,3HOrg,11,0,;")
}

fn read_units(global: &str) -> (f64, Vec<String>) {
    let f = parse(with_global(global).as_bytes(), &utf8_field).unwrap();
    (f.unit, f.warnings)
}

/// A file name that claims more characters than it has used to swallow the fields after it,
/// units flag and label included: a part in metres read 1000 times too small.
#[test]
fn a_short_hollerith_in_the_global_section_does_not_swallow_the_units() {
    let text = with_global(&global_with("99Hshort_name.igs", "1.0,6,1HM"));
    let f = parse(text.as_bytes(), &utf8_field).unwrap();
    assert_eq!(f.unit, 1000.0, "{:?}", f.warnings);
    let w = f.warnings.iter().find(|w| w.contains("field 4")).unwrap_or_else(|| panic!("{:?}", f.warnings));
    assert!(w.contains("declares 99") && w.contains("has 14"), "{w}");
    assert!(f.warnings.iter().any(|w| w.contains("1000 mm per unit")), "{:?}", f.warnings);
    let imp = iges_import(&text).unwrap();
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(rel(m.volume, 24.0e9) < 1e-6, "volume {}", m.volume);
}

/// A well-formed string may hold the delimiters, and the count is believed.
#[test]
fn a_well_formed_global_hollerith_with_a_comma_keeps_its_count() {
    let g = global_with("11Ha,b;c,d.igs", "1.0,6,1HM");
    let mut warnings = Vec::new();
    let (_, _, fields) = global_fields(g.as_bytes(), &utf8_field, &mut warnings);
    assert_eq!(fields[1], "a,b;c,d.igs");
    assert_eq!(fields[2], "Solid");
    assert!(warnings.is_empty(), "{warnings:?}");
    let (unit, w) = read_units(&g);
    assert_eq!(unit, 1000.0);
    assert!(!w.iter().any(|w| w.contains("field 4")), "{w:?}");
}

/// A hostile Global section of many short counted strings ahead of a long blank run is read
/// only as far as the fields IGES defines: its scans and its warnings stay bounded.
#[test]
fn a_global_section_of_endless_short_strings_stops_after_its_fields() {
    let g = format!(",,{}{}X;", "200000Ha,".repeat(20_000), " ".repeat(200_000));
    let mut warnings = Vec::new();
    let started = std::time::Instant::now();
    let (_, _, fields) = global_fields(g.as_bytes(), &utf8_field, &mut warnings);
    assert!(fields.len() <= 64, "{} fields", fields.len());
    assert!(warnings.len() <= 64, "{} warnings", warnings.len());
    assert!(started.elapsed().as_secs() < 5, "took {:?}", started.elapsed());
}

#[test]
fn a_blank_unit_flag_takes_a_known_label_with_a_warning() {
    for (label, mm) in [("2HMM", 1.0), ("1HM", 1000.0), ("2HIN", 25.4)] {
        let (unit, w) = read_units(&global_with("4Hname", &format!("1.0,,{label}")));
        assert_eq!(unit, mm, "{label}");
        assert!(w.iter().any(|w| w.contains("flag is blank or invalid; using the label")), "{label}: {w:?}");
    }
    let (unit, w) = read_units(&global_with("4Hname", "1.0,,"));
    assert_eq!(unit, 1.0);
    assert!(w.iter().any(|w| w.contains("no usable unit")), "{w:?}");
}

/// The flag wins over a label that disagrees (as before); agreeing ones are not mentioned.
#[test]
fn a_unit_flag_and_label_that_disagree_keep_the_flag_and_warn() {
    let (unit, w) = read_units(&global_with("4Hname", "1.0,2,1HM"));
    assert_eq!(unit, 1.0);
    assert!(w.iter().any(|w| w.contains("disagree")), "{w:?}");
    let (unit, w) = read_units(&global_with("4Hname", "1.0,6,1HM"));
    assert_eq!(unit, 1000.0);
    assert!(!w.iter().any(|w| w.contains("disagree")), "{w:?}");
    let (unit, w) = read_units(&global_with("4Hname", "2.0,2,2HMM"));
    assert_eq!(unit, 1.0);
    assert!(w.iter().any(|w| w.contains("model scale is 2")), "{w:?}");
}

/// Separate surfaces, each with its own name, come in as bodies with those names, as a solid
/// does: the entity label, or a name property (406 form 15), which wins over the label. Surfaces
/// sewn into one body name it only when they all carry the same name (#30372).
#[test]
fn separate_named_surfaces_keep_their_names() {
    // The issue's file: two flat B-spline surfaces labelled PLATEA and PLATEB.
    let labelled = [
        "two labelled surfaces                                                   S      1",
        "1H,,1H;,3Htwo,7Htwo.igs,4Htest,4Htest,32,38,6,308,15,3Htwo,1.,2,2HMM,1,1G      1",
        "15H20261210.120000,1E-06,100.,4Htest,4Htest,11,0,15H20261210.120000;    G      2",
        "     128       1       0       0       0       0       0       000000000D      1",
        "     128       0       0       2       0                  PLATEA       0D      2",
        "     128       3       0       0       0       0       0       000000000D      3",
        "     128       0       0       2       0                  PLATEB       0D      4",
        "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0.,0.,0.,10.,0.,0.       1P      1",
        ",0.,10.,0.,10.,10.,0.,0.,1.,0.,1.;                                     1P      2",
        "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,30.,0.,0.,40.,0.,0       3P      3",
        ".,30.,10.,0.,40.,10.,0.,0.,1.,0.,1.;                                   3P      4",
        "S      1G      2D      4P      4                                        T      1",
    ]
    .join("\n");
    let imp = iges_import(&labelled).unwrap();
    let mut names: Vec<&str> = imp.bodies.iter().map(|b| b.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["PLATEA", "PLATEB"]);
    // A name property after the surface's own parameters (no further pointers, one property).
    let (t, form, p) = bilinear_patch([0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]);
    let ents = vec![(t, form, format!("{p},0,1,3")), (406, 15, "1,9HHull side".into())];
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert_eq!(imp.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Hull side"]);
    // Two surfaces sharing an edge sew into one body; with different names it keeps the
    // group's name, as before.
    let (t, form, a) = bilinear_patch([0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]);
    let (_, _, b) = bilinear_patch([10.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 10.0, 0.0], [10.0, 10.0, 0.0]);
    let ents = vec![(t, form, format!("{a},0,1,5")), (t, form, format!("{b},0,1,7")), (406, 15, "1,4HLeft".into()), (406, 15, "1,5HRight".into())];
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert_eq!(imp.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Body1"]);
    // A ruled surface named by a property after its two curves and flags.
    let ents = vec![
        line_entity([0.0; 3], [20.0, 0.0, 0.0]),
        line_entity([0.0, 20.0, 0.0], [20.0, 20.0, 0.0]),
        (118, 1, "1,3,0,0,0,1,7".into()),
        (406, 15, "1,5HSheer".into()),
    ];
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert_eq!(imp.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Sheer"]);
    // The same two named alike take that name.
    let ents = vec![(t, form, format!("{a},0,1,5")), (t, form, format!("{b},0,1,5")), (406, 15, "1,5HPanel".into())];
    let imp = iges_import(&iges_file(&ents)).unwrap();
    assert_eq!(imp.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Panel"]);
}

/// The net solidcore makes for a ruled surface runs u along the curves and v from the first to
/// the second, as a ruled surface's (u, v) do in IGES: a 142 curve's parameters on it find their
/// points (`surface_point`).
#[test]
fn a_ruled_net_runs_u_along_its_curves_and_v_across() {
    use solidcore_record::brep::Curve;
    let a = Curve::Line { start: [0.0; 3], end: [20.0, 0.0, 0.0] };
    let b = Curve::Line { start: [0.0, 20.0, 5.0], end: [20.0, 20.0, 5.0] };
    let made = solidcore_ops::surface::ruled(&a, &b, false).unwrap();
    let face = &made.faces[0];
    let net = Net::of_record(face.nurbs.as_deref().unwrap_or(&face.surface)).unwrap();
    let ((u0, u1), (v0, v1)) = (net.u_range(), net.v_range());
    let near = |p: V3, q: V3| norm(sub(p, q)) < 1e-9;
    assert!(near(net.point(u0, v0).unwrap(), [0.0; 3]));
    assert!(near(net.point(u1, v0).unwrap(), [20.0, 0.0, 0.0]));
    assert!(near(net.point(u0, v1).unwrap(), [0.0, 20.0, 5.0]));
    assert!(near(net.point(u1, v1).unwrap(), [20.0, 20.0, 5.0]));
}

/// A cylinder of radius `r` and height `h` on the z axis as separate trimmed surfaces: its side
/// in two halves (y > 0 and y < 0, a cylinder surface each) and two caps (planes), every
/// boundary a composite of lines and arcs written again for each face that uses it. With
/// `respaced`, the seam lines of the second half are written as quadratic B-splines whose
/// control point is a quarter of the way up: the same straight line, but its middle parameter
/// is at 3/8 of the height, not 1/2.
fn split_cylinder(ents: &mut Vec<(i64, i64, String)>, r: f64, h: f64, respaced: bool) {
    fn push(ents: &mut Vec<(i64, i64, String)>, e: (i64, i64, String)) -> usize {
        ents.push(e);
        2 * ents.len() - 1
    }
    let origin = push(ents, (116, 0, "0.,0.,0.".into()));
    let axis = push(ents, (123, 0, "0.,0.,1.".into()));
    let side = push(ents, (192, 0, format!("{origin},{axis},{r:?}")));
    let floor = push(ents, (108, 0, "0.,0.,1.,0.".into()));
    let roof = push(ents, (108, 0, format!("0.,0.,1.,{h:?}")));
    // An arc round the axis at height z, from (x0, 0) to (x1, 0) counter-clockwise.
    let arc = |ents: &mut Vec<(i64, i64, String)>, z: f64, x0: f64, x1: f64| push(ents, (100, 0, format!("{z:?},0.,0.,{x0:?},0.,{x1:?},0.")));
    let seam = |ents: &mut Vec<(i64, i64, String)>, x: f64, spline: bool| {
        if spline {
            let quarter = h / 4.0;
            let p = format!("2,2,0,0,1,0,0.,0.,0.,1.,1.,1.,1.,1.,1.,{x:?},0.,0.,{x:?},0.,{quarter:?},{x:?},0.,{h:?},0.,1.,0.,0.,1.");
            push(ents, (126, 0, p))
        } else {
            push(ents, (110, 0, format!("{x:?},0.,0.,{x:?},0.,{h:?}")))
        }
    };
    let face = |ents: &mut Vec<(i64, i64, String)>, surface: usize, pieces: &[usize]| {
        let list = pieces.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(",");
        let comp = push(ents, (102, 0, format!("{},{list}", pieces.len())));
        let on = push(ents, (142, 0, format!("0,{surface},0,{comp},2")));
        push(ents, (144, 0, format!("{surface},1,0,{on}")));
    };
    // The half with y > 0, then the half with y < 0.
    for (upper, spline) in [(true, false), (false, respaced)] {
        let (x0, x1) = if upper { (r, -r) } else { (-r, r) };
        let (bottom, top) = (arc(ents, 0.0, x0, x1), arc(ents, h, x0, x1));
        let (near, far) = (seam(ents, x1, spline), seam(ents, x0, spline));
        face(ents, side, &[bottom, near, top, far]);
    }
    for (surface, z) in [(floor, 0.0), (roof, h)] {
        let (up, down) = (arc(ents, z, r, -r), arc(ents, z, -r, r));
        face(ents, surface, &[up, down]);
    }
}

/// Faces that write one shared edge with different parameters sew along it. A cylinder from
/// four trimmed surfaces, the second half of its side with its seam lines written as
/// respaced splines, imports as one closed solid of volume pi r^2 h, not as an open body of
/// faces whose middle points miss each other (the edge was matched by its curve's middle
/// parameter, and a trimmed surface from another exporter has its own).
#[test]
fn a_cylinder_of_split_trimmed_surfaces_is_one_closed_solid() {
    let (r, h) = (5.0, 10.0);
    for respaced in [false, true] {
        let mut ents = Vec::new();
        split_cylinder(&mut ents, r, h, respaced);
        let imp = iges_import(&iges_file(&ents)).unwrap();
        assert!(imp.warnings.is_empty(), "respaced {respaced}: {:?}", imp.warnings);
        assert_eq!(imp.bodies.len(), 1, "respaced {respaced}");
        assert!(imp.bodies[0].closed, "respaced {respaced}: the cylinder stayed an open body");
        let m = measure(&imp.bodies[0].body).unwrap();
        // V = integral_0^h pi r² dz = 250 pi mm³; A = 2 pi r h + 2 pi r² = 150 pi mm².
        let (volume, area) = (250.0 * std::f64::consts::PI, 150.0 * std::f64::consts::PI);
        assert!(rel(m.volume, volume) < 1e-5 && rel(m.area, area) < 1e-5, "respaced {respaced}: {} {} vs {volume} {area}", m.volume, m.area);
    }
}

/// The same edge written twice with a different parameter run is one edge only when it is one
/// curve: a straight seam and an arc between the same two corners stay apart.
#[test]
fn different_curves_between_the_same_corners_do_not_sew() {
    let line = |a: V3, b: V3| Seg::along(0, |t| add(a, mul(sub(b, a), t)));
    let (a, b) = ([5.0, 0.0, 0.0], [-5.0, 0.0, 0.0]);
    let half = Seg::along(0, |t| [5.0 * (t * std::f64::consts::PI).det_cos(), 5.0 * (t * std::f64::consts::PI).det_sin(), 0.0]);
    let straight = (Curve::Line { start: a, end: b }, [0.0, 1.0]);
    let circle = (
        Curve::Circle { frame: Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 5.0 },
        [0.0, std::f64::consts::PI],
    );
    assert!(same_curve(&line(a, b).pts, &straight, &line(a, b).reversed().pts, &straight, 1e-4));
    assert!(!same_curve(&line(a, b).pts, &straight, &half.pts, &circle, 1e-4));
    // A half circle written with its parameter run unevenly is still that half circle.
    let uneven = Seg::along(0, |t| {
        let u = t * t * (3.0 - 2.0 * t);
        [5.0 * (u * std::f64::consts::PI).det_cos(), 5.0 * (u * std::f64::consts::PI).det_sin(), 0.0]
    });
    assert!(same_curve(&half.pts, &circle, &uneven.pts, &circle, 1e-6));
    // Same endpoints and almost the same arc, but outside the file resolution.
    let ellipse = (
        Curve::Ellipse { frame: Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radii: [5.0, 5.001] },
        [0.0, std::f64::consts::PI],
    );
    let bowed = Seg::along(0, |t| [5.0 * (t * std::f64::consts::PI).det_cos(), 5.001 * (t * std::f64::consts::PI).det_sin(), 0.0]);
    assert!(!same_curve(&half.pts, &circle, &bowed.pts, &ellipse, 1e-6));
    // Projection onto the full circle must not merge complementary half arcs.
    let lower = Seg::along(0, |t| [5.0 * (t * std::f64::consts::PI).det_cos(), -5.0 * (t * std::f64::consts::PI).det_sin(), 0.0]);
    let lower_curve = (circle.0.clone(), [std::f64::consts::PI, std::f64::consts::TAU]);
    assert!(!same_curve(&half.pts, &circle, &lower.pts, &lower_curve, 1e-6));
}

#[test]
fn open_edge_diagnostics_bound_work_and_describe_invalid_uses() {
    let mut sw = Sewer { tol: 1e-6, verts: Vec::new(), grid: HashMap::new(), edges: Vec::new(), by_ends: HashMap::new() };
    let mut face = FaceB { surface: 0, sense: true, loops: vec![Vec::new()], color: None, name: None, hidden: false };
    for k in 0..1025 {
        sw.verts.push([k as f64, 0., 0.]);
        sw.edges.push(Edge { curve: 0, rev: false, v: [k, (k + 1) % 1025], pts: [[0.; 3]; SAMPLES] });
        face.loops[0].push((k, true));
    }
    let text = open_edges_text(&sw, &[face]);
    assert!(text.contains("1025 edges"));
    assert!(text.contains("distances omitted"));
    let face = FaceB { surface: 0, sense: true, loops: vec![vec![(0, true), (0, true), (0, false)]], color: None, name: None, hidden: false };
    let text = open_edges_text(&sw, &[face]);
    assert!(text.contains("without one face use in each direction"));
    assert!(!text.contains("one face only"));
}

#[test]
fn trim_gap_closed_by_later_unions_is_not_reported_open() {
    // Parsing requires at least one entity. This line only supplies a valid file;
    // the drafts below define all geometry used by the sewing assertion.
    let text = iges_file(&[(110, 0, "0.,0.,0.,0.,0.,1.".into())]);
    let f = parse(text.as_bytes(), &|bytes| String::from_utf8_lossy(bytes).into_owned()).unwrap();
    let mut t = Tr {
        f: &f,
        o: Out { lines: Vec::new() },
        warnings: Vec::new(),
        tol: 1e-5,
        surf_cache: HashMap::new(),
        curve_work: 0,
        composites: Vec::new(),
        splines: Vec::new(),
        curves: HashMap::new(),
        whole: false,
        unclear: Default::default(),
    };
    let mut sw = Sewer { tol: t.tol, verts: Vec::new(), grid: HashMap::new(), edges: Vec::new(), by_ends: HashMap::new() };
    // A--B is 0.150 mm; A--C and C--B are each 0.075 mm. All incident
    // pieces exceed 3 mm, so the two short joins unite all three vertices.
    let mut drafts = Vec::new();
    for (a, b) in [(0., 0.15), (0., 0.075), (0.075, 0.15)] {
        let p = [a, 0., 0.];
        let q = [b, 0., 0.];
        let far = [0., 10., 0.];
        let line = |a, b| Seg::along(0, |u| add(a, mul(sub(b, a), u))).with(Shape::Line);
        drafts.push(Draft { surface: 0, loops: vec![vec![line(p, far), line(far, q)]], color: None, name: None, hidden: false });
    }
    sew(&mut t, &mut sw, drafts);
    assert!(!t.warnings.iter().any(|w| w.contains("trim-loop joins stay open")), "{:?}", t.warnings);
}

/// A 10 mm box written by our IGES export, with the first 504 edge line along x on y = z = 0
/// (from x = `v[0]` to `v[3]`) rewritten as `edit(v)` gives it.
fn box_with_edge_line_rewritten(edit: impl Fn(&[f64]) -> String) -> String {
    let good = iges_export_bodies(
        &[ExportBody { name: "B".into(), body: &box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap(), color: None }],
        &StepHeader::default(),
    )
    .unwrap();
    // Parameter data by directory pointer (columns 65 to 72), continuation lines joined.
    let mut data: Vec<(String, String)> = Vec::new();
    for l in good.lines().filter(|l| l.as_bytes().get(72) == Some(&b'P') && l.len() >= 72) {
        let de = l[64..72].trim().to_string();
        match data.last_mut() {
            Some((d, text)) if *d == de => text.push_str(&l[..64]),
            _ => data.push((de, l[..64].to_string())),
        }
    }
    // The 3D curves of the edge list: `504,n,` then five fields per edge, the curve first.
    let (_, list) = data.iter().find(|(_, t)| t.starts_with("504,")).expect("an edge list");
    let fields: Vec<&str> = list.trim_end().trim_end_matches(';').split(',').map(str::trim).collect();
    let curves: Vec<&str> = fields.iter().skip(2).step_by(5).copied().collect();
    let mut changed = false;
    let text = good
        .lines()
        .map(|l| {
            let edge_line = l.as_bytes().get(72) == Some(&b'P') && l.starts_with("110,") && curves.contains(&l[64..72].trim());
            if changed || !edge_line {
                return l.to_string();
            }
            let v: Vec<f64> = l[4..64].trim_end().trim_end_matches(';').split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if !(v.len() == 6 && [v[1], v[2], v[4], v[5]].iter().all(|c| c.abs() < 1e-9) && (v[3] - v[0]).abs() > 9.0) {
                return l.to_string();
            }
            changed = true;
            format!("{:<64}{}", edit(&v), &l[64..])
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(changed, "no edge line along x on y = z = 0");
    text
}

/// A 504 edge's line may run past its vertices: here one runs from x = -1 to 11 between vertices
/// at 0 and 10. The edge is the part between its vertices, so the 10 mm box still sews into one
/// closed solid of 10 × 10 × 10 = 1000 mm³, as it did when copies were matched by midpoint.
#[test]
fn iges_box_with_an_edge_line_past_its_vertices_imports_closed() {
    let text = box_with_edge_line_rewritten(|v| {
        let s = (v[3] - v[0]).signum();
        format!("110,{:?},0.,0.,{:?},0.,0.;", v[0] - s, v[3] + s)
    });
    let imp = iges_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(imp.bodies[0].closed && rel(m.volume, 1000.0) < 1e-6, "volume {} {:?}", m.volume, imp.warnings);
}

/// A 504 edge is the part of its curve between its vertices, whatever start and end values the
/// curve gives (#39396): a B-spline edge whose values name only 0.4 to 0.6 of it still closes the
/// 10 mm box, as it did before they were read.
#[test]
fn iges_box_with_an_edge_spline_of_a_shorter_part_imports_closed() {
    let text = box_with_edge_line_rewritten(|v| format!("126,1,1,0,0,1,0,0,0,1,1,1,1,{:?},0,0,{:?},0,0,.4,.6;", v[0], v[3]));
    let entry = text.lines().find(|l| l.starts_with("126,")).unwrap()[64..72].trim().parse::<usize>().unwrap();
    let text: Vec<String> = text
        .lines()
        .map(|l| match l.get(72..73).zip(l.get(73..)).map(|(s, n)| (s, n.trim().parse::<usize>())) {
            Some(("D", Ok(n))) if n == entry || n == entry + 1 => format!("     126{}", &l[8..]),
            _ => l.to_string(),
        })
        .collect();
    let imp = iges_import(&text.join("\n")).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(imp.bodies[0].closed && rel(m.volume, 1000.0) < 1e-6, "volume {} {:?}", m.volume, imp.warnings);
}

/// A 504 edge whose vertices sit just off its curve still imports. The export writes a
/// resolution of 1e-6 mm, so the reader's tolerance is its floor of 1e-5 mm; here one edge
/// line is moved 2e-5 mm (twice that) off its vertices in y. Its vertices cannot bound the
/// curve within tolerance, so the edge keeps the curve's own samples and still sews by its
/// ends: one closed box. The faces are the planes x, y, z = 0 and 10, untouched, so the
/// volume stays 10 × 10 × 10 = 1000 mm³.
#[test]
fn iges_box_with_a_vertex_just_off_its_edge_curve_imports_closed() {
    let text = box_with_edge_line_rewritten(|v| format!("110,{:?},0.00002,0.,{:?},0.00002,0.;", v[0], v[3]));
    let imp = iges_import(&text).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(imp.bodies[0].closed && rel(m.volume, 1000.0) < 1e-6, "volume {} {:?}", m.volume, imp.warnings);
}

/// A box drawn in file units, written as IGES with its length unit swapped for `flag` and `label`.
fn box_in_unit(size: Vec3, flag: u32, label: &str) -> String {
    let b = box_solid(Vec3::ZERO, size).unwrap();
    let body = ExportBody { name: "B".into(), body: &b, color: None };
    let text = iges_export_bodies(&[body], &StepHeader { file_name: "t.igs".into(), ..Default::default() }).unwrap();
    assert!(text.contains("1.0,2,2HMM,"), "the exporter's unit field moved");
    text.replace("1.0,2,2HMM,", &format!("1.0,{flag},2H{label},"))
}

#[test]
fn a_part_in_miles_or_kilometres_too_large_to_measure_is_said_so_at_import() {
    for (flag, label, mm_per_unit) in [(5, "MI", 1_609_344.0), (7, "KM", 1e6)] {
        let imp = iges_import(&box_in_unit(Vec3::new(20.0, 10.0, 5.0), flag, label)).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{label}");
        let max = imp.bodies[0].body.exact_bounds().unwrap().max;
        assert!(rel(max.x, 20.0 * mm_per_unit) < 1e-9, "{label}: {max:?}");
        // The kernel refuses to measure it (an error, never a NaN), and the import says why.
        assert!(measure(&imp.bodies[0].body).is_err(), "{label}");
        let said = imp.warnings.iter().find(|w| w.contains("too large to measure")).unwrap_or_else(|| panic!("{label}: {:?}", imp.warnings));
        assert!(said.contains("solid 'B'") && said.contains("length unit") && said.contains("mm"), "{said}");
    }
}

#[test]
fn a_part_in_metres_that_can_be_measured_gets_no_size_warning() {
    let imp = iges_import(&box_in_unit(Vec3::new(20.0, 10.0, 5.0), 6, "M ")).unwrap();
    let m = measure(&imp.bodies[0].body).unwrap();
    assert!(m.volume.is_finite() && rel(m.volume, 1e12) < 1e-6, "{}", m.volume);
    assert!(!imp.warnings.iter().any(|w| w.contains("too large")), "{:?}", imp.warnings);
}
