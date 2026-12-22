//! Local probe (pg-test-frame, never committed): the curved-face bead builder on Test_Frame's
//! upper joint, each root on its own, flat and concave (throat 3, dipped 1, as Run 27 welded
//! it). One failure stops nothing: every root is tried, every solid is checked, and the report
//! ends with one list. Every line of the report starts with CURVED.
//!
//! Run: `cargo test -p solidcraft-engine --test weld_curved_frame_upper -- --ignored --nocapture`
//! (the model from TEST_FRAME).

use std::f64::consts::SQRT_2;
use std::time::Instant;

use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, EdgeCurveKind, FaceSurface, PointClass};
use solidcraft_weld_curved::{Cover, Finish, Joint, Refusal, Size, fillet};

/// Run 27, the brace's branch from its start to its last trim (seconds), and the target: 10,000
/// times faster.
const RUN_27_BRACE: f64 = 1619.2;
/// How deep (mm) a point of a bead lies in a part to count as in it: the weld builder's own
/// clearance check uses the same.
const ENTERS: f64 = 0.02;

fn body_names(records: &serde_json::Value, n: usize) -> Vec<String> {
    fn find(v: &serde_json::Value) -> Option<&Vec<serde_json::Value>> {
        match v {
            serde_json::Value::Object(m) => m.get("model_bodies").and_then(|x| x.as_array()).or_else(|| m.values().find_map(find)),
            serde_json::Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    let mut out: Vec<String> = (0..n).map(|i| format!("body{i}")).collect();
    for e in find(records).into_iter().flatten() {
        if let (Some(i), Some(name)) = (e["body"].as_u64(), e["name"].as_str())
            && (i as usize) < n
        {
            out[i as usize] = name.to_owned();
        }
    }
    out
}

/// Member `number` of Test_Frame, as test_frame_probe.rs numbers them.
fn member<'a>(names: &'a [String], bodies: &'a [Body], number: usize) -> Option<(&'a str, &'a Body)> {
    let (stock, suffix) = if (11..=14).contains(&number) { ("Round Tube 38x1", number - 10) } else { ("Rect Tube 40x40x3", number) };
    let name = if suffix == 1 { stock.to_owned() } else { format!("{stock} ({suffix})") };
    let i = names.iter().position(|n| n == &name)?;
    Some((names[i].as_str(), bodies.get(i)?))
}

fn surface(body: &Body, face: usize) -> String {
    match solidcraft_kernel::face_surface(body, face) {
        Some(FaceSurface::Plane { .. }) => "plane".to_string(),
        Some(FaceSurface::Cylinder { radius, .. }) => format!("cylinder r{radius:.1}"),
        Some(FaceSurface::Cone { .. }) => "cone".to_string(),
        Some(_) => "sphere or torus".to_string(),
        None => "spline surface".to_string(),
    }
}

/// A bead solid's vertices and edge middles.
fn boundary_points(bead: &Body) -> Vec<Vec3> {
    let mut points: Vec<Vec3> = (0..bead.topology().vertex_count()).filter_map(|i| bead.vertex_point(i)).collect();
    points.extend((0..bead.edge_count()).filter_map(|i| {
        let curve = bead.edge_curve(i)?;
        let [a, b] = curve.interval();
        curve.point(0.5 * (a + b))
    }));
    points
}

/// What is wrong with a built solid, if anything: the kernel's check, its lumps, its volume, and
/// each part it enters by more than [`ENTERS`].
fn faults(body: &Body, parts: &[(&str, &Body)]) -> Vec<String> {
    let mut out = Vec::new();
    if let Err(e) = solidcraft_kernel::check_kept(body) {
        // The kernel's check names each test that failed on its own line: all of them.
        out.push(format!("check: {}", e.to_string().lines().take(14).collect::<Vec<_>>().join(" | ")));
    }
    match body.lumps() {
        Ok(lumps) if lumps.len() == 1 => {}
        Ok(lumps) => out.push(format!("{} lumps", lumps.len())),
        Err(e) => out.push(format!("lumps: {e}")),
    }
    if !body.volume_at(1e-6).is_some_and(|v| v.is_finite() && v > 0.0) {
        out.push("no volume".to_string());
    }
    let points = boundary_points(body);
    for &(name, part) in parts {
        let Ok(classes) = part.classify_points(&points) else {
            out.push(format!("{name} could not be asked"));
            continue;
        };
        let inside: Vec<Vec3> = points.iter().copied().zip(classes).filter_map(|(p, class)| (class == PointClass::Inside).then_some(p)).collect();
        let Ok(near) = part.points_within_faces(&inside, ENTERS) else {
            out.push(format!("{name} could not be asked"));
            continue;
        };
        let deep: Vec<Vec3> = inside.iter().copied().zip(near).filter_map(|(p, near)| (!near).then_some(p)).collect();
        if let Some(&first) = deep.first() {
            // (The nearest face costs the kernel milliseconds a point: the first few say how deep.)
            let depth = deep.iter().take(4).filter_map(|p| part.nearest_face(*p)).map(|(d, _)| d).fold(0.0, f64::max);
            out.push(format!(
                "enters {name} at {} of {} points, {depth:.3} mm deep near [{:.2}, {:.2}, {:.2}]",
                deep.len(),
                points.len(),
                first.x,
                first.y,
                first.z
            ));
        }
    }
    out
}

/// Writes what solidcore-diag draws: `<name>.smb` (the parts cut to a box 20 mm round the beads,
/// then the beads, as one body of several pieces), `<name>.hl` (the beads' face numbers, drawn
/// weld blue) and `<name>.st` (the parts', for a see-through picture). Gives the beads' faces.
fn write_scene(out: &std::path::Path, name: &str, parts: &[(&str, &Body)], beads: &[Body], refused: &[Body]) -> Result<usize, String> {
    use solidcraft_kernel::{BoolOp, boolean, box_solid, ops::join_pieces};
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for bead in beads.iter().chain(refused) {
        let Ok(bb) = bead.exact_bounds() else { continue };
        for (k, (l, h)) in [(bb.min.x, bb.max.x), (bb.min.y, bb.max.y), (bb.min.z, bb.max.z)].into_iter().enumerate() {
            lo[k] = lo[k].min(l - 20.0);
            hi[k] = hi[k].max(h + 20.0);
        }
    }
    if beads.is_empty() {
        return Err("no sound bead to draw".to_string());
    }
    let window = box_solid(lo.into(), hi.into()).map_err(|e| e.to_string())?;
    let cut: Vec<Body> = parts.iter().filter_map(|(_, part)| boolean(part, &window, BoolOp::Intersect).ok().flatten()).collect();
    let part_faces: usize = cut.iter().map(Body::face_count).sum();
    let bead_faces: usize = beads.iter().map(Body::face_count).sum();
    let numbers = |from: usize, count: usize| (from..from + count).map(|f| f.to_string()).collect::<Vec<_>>().join(",");
    // The beads the kernel's check refuses come last: `<name>.un` has their faces, drawn pale and
    // see-through, so a picture shows that a bead was built there and that it is not sound.
    // (Should the refused ones not join into the scene, it is written without them.)
    let pieces = |all: bool| -> Vec<Body> { cut.iter().chain(beads).chain(refused.iter().filter(|_| all)).cloned().collect() };
    let (scene, refused_faces) = match join_pieces(pieces(true)) {
        Ok(Some(scene)) => (scene, refused.iter().map(Body::face_count).sum::<usize>()),
        _ => (join_pieces(pieces(false)).map_err(|e| e.to_string())?.ok_or("nothing to draw")?, 0),
    };
    scene.smlib().map_err(|e| e.to_string())?.write(&out.join(format!("{name}.smb")), false).map_err(|e| e.to_string())?;
    std::fs::write(out.join(format!("{name}.un")), numbers(part_faces + bead_faces, refused_faces)).map_err(|e| e.to_string())?;
    std::fs::write(out.join(format!("{name}.hl")), numbers(part_faces, bead_faces)).map_err(|e| e.to_string())?;
    std::fs::write(out.join(format!("{name}.st")), numbers(0, part_faces)).map_err(|e| e.to_string())?;
    Ok(bead_faces)
}

/// Writes the close-up of one place: the parts and the sound beads cut to a box of `half` mm each
/// way about `centre`, as `<name>.smb` with `.hl` and `.st`, and `<name>.beads` with a line to
/// each bead left in the box (its root, its faces' first number, how many), so a picture can
/// draw one bead blue and the others pale. Gives how many beads are in the box.
fn write_corner(
    out: &std::path::Path,
    name: &str,
    parts: &[(&str, &Body)],
    beads: &[(usize, &Body)],
    centre: [f64; 3],
    half: f64,
) -> Result<usize, String> {
    use solidcraft_kernel::{BoolOp, boolean, box_solid, ops::join_pieces};
    let (lo, hi) = (centre.map(|x| x - half), centre.map(|x| x + half));
    let window = box_solid(lo.into(), hi.into()).map_err(|e| e.to_string())?;
    let within = |body: &Body| boolean(body, &window, BoolOp::Intersect).ok().flatten();
    let cut_parts: Vec<Body> = parts.iter().filter_map(|(_, part)| within(part)).collect();
    let cut_beads: Vec<(usize, Body)> = beads.iter().filter_map(|(root, bead)| Some((*root, within(bead)?))).collect();
    if cut_beads.is_empty() {
        return Err("no bead in the box".to_string());
    }
    let part_faces: usize = cut_parts.iter().map(Body::face_count).sum();
    let mut first = part_faces;
    let mut lines = Vec::new();
    for (root, bead) in &cut_beads {
        lines.push(format!("{root} {first} {}", bead.face_count()));
        first += bead.face_count();
    }
    let numbers = |from: usize, count: usize| (from..from + count).map(|f| f.to_string()).collect::<Vec<_>>().join(",");
    let scene = join_pieces(cut_parts.iter().cloned().chain(cut_beads.iter().map(|(_, bead)| bead.clone())).collect())
        .map_err(|e| e.to_string())?
        .ok_or("nothing to draw")?;
    scene.smlib().map_err(|e| e.to_string())?.write(&out.join(format!("{name}.smb")), false).map_err(|e| e.to_string())?;
    std::fs::write(out.join(format!("{name}.hl")), numbers(part_faces, first - part_faces)).map_err(|e| e.to_string())?;
    std::fs::write(out.join(format!("{name}.st")), numbers(0, part_faces)).map_err(|e| e.to_string())?;
    std::fs::write(out.join(format!("{name}.beads")), lines.join("\n")).map_err(|e| e.to_string())?;
    Ok(cut_beads.len())
}

/// Whether a refusal is the builder's rule (no bead belongs there) or its shortfall.
fn by_rule(refusal: &Refusal) -> bool {
    matches!(refusal, Refusal::Size | Refusal::Edge | Refusal::Short(_) | Refusal::Face(_) | Refusal::Nowhere(_))
}

#[test]
#[ignore = "local probe: needs Test_Frame.sc (TEST_FRAME)"]
fn frame_upper_roots_each_on_its_own() {
    let path = std::env::var("TEST_FRAME").expect("TEST_FRAME names the model");
    let file = solidcraft_io::read_design_file_once(&path, None::<fn(solidcraft_io::DesignPreview)>, false).expect("the model reads");
    let model = file.model.or(file.stale).expect("the model has geometry");
    let names = body_names(&model.records, model.bodies.len());
    // brace 17, post 12, rails 9 and 10, then the members crossing the brace's bead
    let parts: Vec<(&str, &Body)> =
        [17, 12, 9, 10, 15, 16, 18].iter().map(|&n| member(&names, &model.bodies, n).expect("a Test_Frame member")).collect();
    let reading = Instant::now();
    let roots = solidcraft_doc::weld_build::fillet_joint_roots(&parts, [80.5, -137.18, 420.0], 85.0);
    println!(
        "CURVED upper joint: {} members, {} roots, read in {:.2} s (the joint read is not the builder's)",
        parts.len(),
        roots.len(),
        reading.elapsed().as_secs_f64()
    );
    assert!(!roots.is_empty(), "no roots at the upper joint");

    // What each root is.
    for (i, r) in roots.iter().enumerate() {
        let (owner, below) = (parts[r.rest], parts[r.below]);
        let (kind, long) = match owner.1.edge_curve(r.edge) {
            Some(curve) => {
                let [a, b] = curve.interval();
                let points: Vec<Vec3> = (0..=32).filter_map(|k| curve.point(a + (b - a) * f64::from(k) / 32.0)).collect();
                let kind = match curve.kind() {
                    EdgeCurveKind::Line => "line",
                    EdgeCurveKind::Circle { .. } => "circle arc",
                    EdgeCurveKind::Ellipse => "ellipse arc",
                    EdgeCurveKind::Spline => "spline",
                    _ => "traced or other curve",
                };
                (kind, points.windows(2).map(|w| (w[1] - w[0]).len()).sum::<f64>())
            }
            None => ("no curve", 0.0),
        };
        println!(
            "CURVED root {i:02}: {} edge {} ({kind}, {long:.1} mm), wall face {} ({}), on {} face {} ({})",
            owner.0,
            r.edge,
            r.wall,
            surface(owner.1, r.wall),
            below.0,
            r.support_face,
            surface(below.1, r.support_face)
        );
        // Where it runs: for telling which roots meet at a place.
        let ends = owner.1.edge_curve(r.edge).and_then(|curve| {
            let [a, b] = curve.interval();
            Some((curve.point(a)?, curve.point(b)?))
        });
        if let Some((p, q)) = ends {
            println!("CURVED   root {i:02} runs from [{:.2}, {:.2}, {:.2}] to [{:.2}, {:.2}, {:.2}]", p.x, p.y, p.z, q.x, q.y, q.z);
        }
    }

    let leg = |throat: f64| throat * SQRT_2;
    let sizes = [
        ("flat a3", Size { legs: [leg(3.0); 2], finish: Finish::Flat }),
        ("concave a3 h1", Size { legs: [leg(4.0); 2], finish: Finish::Concave { depth: 1.0 } }),
    ];
    let mut list: Vec<String> = Vec::new();
    let mut failed = 0usize;
    // Each part as what cuts a bead off: its hollow is closed the first time a bead comes near
    // it (that root's "cut" time has it), and kept for the roots after.
    let covers: Vec<Cover> = parts.iter().map(|p| Cover::new(p.1)).collect();
    // Read and closed here, once, so each root's time below is the builder's own.
    for (cover, &(name, _)) in covers.iter().zip(&parts) {
        let closing = Instant::now();
        let closed = cover.prepare();
        let took = closing.elapsed().as_secs_f64() * 1e3;
        match closed {
            Ok(()) => println!("CURVED part {name}: read, its hollow closed, in {took:.1} ms"),
            Err(why) => println!("CURVED part {name}: read in {took:.1} ms, its hollow NOT closed: {}", why.lines().next().unwrap_or("")),
        }
    }
    for (label, size) in sizes {
        let (mut built, mut refused, mut short, mut unsound) = (0usize, 0usize, 0usize, 0usize);
        let (mut seconds, mut slowest, mut faces, mut covered, mut length) = (0.0_f64, (0.0_f64, 0usize), 0usize, 0.0_f64, 0.0_f64);
        // Roots with nothing left outside the other parts, the seconds spent reading, sewing and
        // cutting at other parts, and the solids the kernel's check passes (for the pictures).
        let (mut hidden, mut spent, mut sound) = (0usize, [0.0_f64; 3], Vec::<Body>::new());
        // The solids the check refuses: drawn too, pale, so a picture has no hole where one is.
        let mut refused_solids: Vec<Body> = Vec::new();
        // The root each sound solid is of, in `sound`'s order.
        let mut sound_roots: Vec<usize> = Vec::new();
        for (i, r) in roots.iter().enumerate() {
            let (owner, below) = (parts[r.rest], parts[r.below]);
            let others: Vec<&Cover> = covers.iter().enumerate().filter(|(k, _)| *k != r.rest && *k != r.below).map(|(_, c)| c).collect();
            let joint = Joint { wall: owner.1, wall_face: r.wall, edge: r.edge, seat: below.1, seat_face: r.support_face, others: &others };
            let started = Instant::now();
            let got = fillet(&joint, size);
            let took = started.elapsed().as_secs_f64();
            seconds += took;
            if took > slowest.0 {
                slowest = (took, i);
            }
            match got {
                Ok(bead) => {
                    let s = bead.stats;
                    let checking = Instant::now();
                    let wrong: Vec<String> = bead.bodies.iter().flat_map(|b| faults(b, &parts)).collect();
                    let volume: f64 = bead.bodies.iter().filter_map(|b| b.volume_at(1e-6)).sum();
                    for (sum, part) in spent.iter_mut().zip([s.trace, s.sew, s.trim]) {
                        *sum += part;
                    }
                    if !bead.bodies.is_empty() {
                        faces += s.faces;
                        covered += s.covered;
                        length += s.length;
                    }
                    let verdict = if bead.bodies.is_empty() {
                        // Nothing left of it outside the other parts: no bead belongs there.
                        hidden += 1;
                        "hidden"
                    } else if wrong.is_empty() {
                        built += 1;
                        sound.extend(bead.bodies.iter().cloned());
                        sound_roots.extend(bead.bodies.iter().map(|_| i));
                        "ok"
                    } else {
                        unsound += 1;
                        refused_solids.extend(bead.bodies.iter().cloned());
                        "UNSOUND"
                    };
                    println!(
                        "CURVED   {label} root {i:02}: {verdict}, {} solids, {} faces, {} segments, {} pieces, {:.1} of {:.1} mm, open {:.0}..{:.0} deg, {volume:.1} mm3 | {:.1} ms: read {:.1} ({} sections), sew {:.1}, cut {:.1} | checks {:.1} ms",
                        bead.bodies.len(),
                        s.faces,
                        s.segments,
                        s.pieces,
                        s.covered,
                        s.length,
                        s.open[0],
                        s.open[1],
                        took * 1e3,
                        s.trace * 1e3,
                        s.sections,
                        s.sew * 1e3,
                        s.trim * 1e3,
                        checking.elapsed().as_secs_f64() * 1e3
                    );
                    for notice in &bead.notices {
                        println!("CURVED     notice: {notice}");
                    }
                    for w in &wrong {
                        println!("CURVED     wrong: {w}");
                    }
                    list.push(format!(
                        "{verdict:8} {label} root {i:02} {} edge {} on {}{}",
                        owner.0,
                        r.edge,
                        below.0,
                        if wrong.is_empty() { String::new() } else { format!(": {}", wrong.join("; ")) }
                    ));
                }
                Err(refusal) => {
                    let verdict = if by_rule(&refusal) {
                        refused += 1;
                        "refused"
                    } else {
                        short += 1;
                        "FAILED"
                    };
                    println!("CURVED   {label} root {i:02}: {verdict} after {:.1} ms: {refusal}", took * 1e3);
                    list.push(format!("{verdict:8} {label} root {i:02} {} edge {} on {}: {refusal}", owner.0, r.edge, below.0));
                }
            }
        }
        failed += short + unsound;
        // (Run 1 measured joining one member's beads by kernel union: it works, at 0.3 s a union
        // flat and 0.9 s concave. Runs are to be sewn as one shell instead.)
        println!(
            "CURVED {label}: {} roots: {built} built and sound, {unsound} built but unsound, {hidden} wholly under another part, {refused} refused by rule, {short} the builder could not do; {covered:.1} of {length:.1} mm of the built roots carry bead, {faces} faces in all",
            roots.len()
        );
        println!(
            "CURVED {label}: of the time, reading and fitting {:.1} ms, sewing {:.1} ms, cutting at other parts {:.1} ms",
            spent[0] * 1e3,
            spent[1] * 1e3,
            spent[2] * 1e3
        );
        if let Ok(dir) = std::env::var("CURVED_OUT") {
            let name = label.replace(' ', "-");
            match write_scene(std::path::Path::new(&dir), &name, &parts, &sound, &[]) {
                Ok(bead_faces) => {
                    println!("CURVED {label}: {} sound solids ({bead_faces} faces) written for the pictures as {name}.smb", sound.len())
                }
                Err(why) => println!("CURVED {label}: the pictures' scene was NOT written: {why}"),
            }
            // The place Alexander marked in rounds 3 to 8's concave pictures, close up: tube 16
            // over rail 10's rounded corner (root 50), where 5 mm carried no concave bead. (Up
            // to round 8 this box sat at the brace's corner by mistake: his circle, put through
            // the picture's own projection, lies here.) Each bead in the box can be drawn on
            // its own.
            let near: Vec<(usize, &Body)> = sound_roots.iter().copied().zip(&sound).collect();
            match write_corner(std::path::Path::new(&dir), &format!("{name}-corner"), &parts, &near, [58.8, -155.9, 422.3], 12.0) {
                Ok(count) => println!(
                    "CURVED {label}: the marked place (tube 16 over rail 10's corner) written close up with {count} beads as {name}-corner.smb"
                ),
                Err(why) => println!("CURVED {label}: the close-up of the marked place was NOT written: {why}"),
            }
            // A second scene with the solids the check refuses in it too, for pictures with
            // no hole where a bead was built: the first stays, should this one not draw.
            if !refused_solids.is_empty() {
                match write_scene(std::path::Path::new(&dir), &format!("{name}-all"), &parts, &sound, &refused_solids) {
                    Ok(_) => {
                        println!("CURVED {label}: and with the {} solids the check refuses, drawn pale, as {name}-all.smb", refused_solids.len())
                    }
                    Err(why) => println!("CURVED {label}: the scene with the refused solids was NOT written: {why}"),
                }
            }
        }
        println!(
            "CURVED {label}: {:.1} ms for every root together (slowest root {:02}, {:.1} ms); 10,000 times faster than Run 27's brace branch ({RUN_27_BRACE} s) is {:.1} ms a branch",
            seconds * 1e3,
            slowest.1,
            slowest.0 * 1e3,
            RUN_27_BRACE * 0.1
        );
    }
    println!("CURVED list:");
    for line in &list {
        println!("CURVED   {line}");
    }
    // A report, not a check: the test passes when every root was tried. The list says the rest.
    println!("CURVED end: {failed} of {} tries were not built soundly", list.len());
    assert_eq!(list.len(), 2 * roots.len(), "every root is tried in both sizes");
}
