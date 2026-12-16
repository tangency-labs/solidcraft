//! Local probe (pg-test-frame, never committed): every place two parts of Test_Frame meet, welded
//! with a fillet (throat 3) and with an edge weld, each built as the weld playground builds it.
//! Flat joints come from the joint finder (as "weld all found joints"); curved contacts (round
//! tubes, the rect tubes' rounded corners) are the edges of one part lying on the other, picked
//! together per pair of parts as a user picks them. Every line of the report starts with PROBE.
//!
//! Run: `cargo test -p solidcraft-io --test test_frame_probe -- --ignored --nocapture`
//! (the file from TEST_FRAME, else Alexander's Downloads).

use std::time::Instant;

use solidcraft_doc::weld::{WeldPick, WeldSettings};
use solidcraft_doc::weld_build::build_weld;
use solidcraft_doc::weld_joints::{DEFAULT_REACH_MM, JointKind, PickedJoint, find_joints_among, welds_on_joints};
use solidcraft_kernel::Body;

type Bbox = [[f64; 3]; 2];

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

fn bbox(edges: &[(Vec<u32>, Vec<[f64; 3]>)]) -> Bbox {
    let mut b = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    for p in edges.iter().flat_map(|(_, pts)| pts) {
        for k in 0..3 {
            b[0][k] = b[0][k].min(p[k]);
            b[1][k] = b[1][k].max(p[k]);
        }
    }
    b
}

fn near(a: &Bbox, b: &Bbox) -> bool {
    (0..3).all(|k| a[0][k] <= b[1][k] + 1.0 && b[0][k] <= a[1][k] + 1.0)
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn to_segment(p: [f64; 3], [a, b]: [[f64; 3]; 2]) -> f64 {
    let ab = sub(b, a);
    let t = (dot(sub(p, a), ab) / dot(ab, ab).max(1e-12)).clamp(0.0, 1.0);
    let q = [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t];
    dot(sub(p, q), sub(p, q)).sqrt()
}

fn template(weld_type: &str) -> WeldSettings {
    let mut s = WeldSettings { weld_type: weld_type.into(), ..WeldSettings::default() };
    if weld_type == "fillet" {
        s.size.insert("a".into(), 3.0);
    }
    s
}

/// Builds `s`; one PROBE line. `flat` = (inside angle, the root's middle, the corner's air) for a
/// flat fillet: its throat measured from the root along the air to the bead's face (a ray).
fn report(label: &str, s: &WeldSettings, parts: &[(&str, &Body)], flat: Option<(f64, [f64; 3], [f64; 3])>) -> bool {
    let t = Instant::now();
    let got = build_weld(s, parts);
    let secs = t.elapsed().as_secs_f64();
    match got {
        Ok(w) => {
            let volume: f64 = w.bodies.iter().filter_map(|b| b.volume_at(1e-3)).sum();
            let throat = flat.map(|(angle, root, air)| {
                let len = dot(air, air).sqrt().max(1e-12);
                let dir = air.map(|v| v / len);
                // from just behind the root, so the ray enters the bead at the root
                let from = [0, 1, 2].map(|k| root[k] - 0.5 * dir[k]);
                let far = w
                    .bodies
                    .iter()
                    .filter_map(|b| b.face_hits_by_ray(from, dir).ok())
                    .flatten()
                    .map(|h| h.distance - 0.5)
                    .fold(f64::NAN, f64::max);
                format!(" throat={far:.2} (asked 3) at {:.1} deg", angle.to_degrees())
            });
            let notices: Vec<String> = w.notices.iter().map(|n| format!("{n:?}")).collect();
            println!("PROBE OK   {label} [{secs:.1}s] bodies={} vol={volume:.1}{} notices={notices:?}", w.bodies.len(), throat.unwrap_or_default());
            true
        }
        Err(e) => {
            println!("PROBE FAIL {label} [{secs:.1}s] {e}");
            false
        }
    }
}

#[test]
#[ignore = "local probe: needs Test_Frame.sc"]
fn every_joint_of_test_frame_welds() {
    let path = std::env::var("TEST_FRAME").unwrap_or_else(|_| r"C:\Users\Alexander\Downloads\Test_Frame.sc".into());
    let file = solidcraft_io::read_design_file_once(&path, None::<fn(solidcraft_io::DesignPreview)>, false).unwrap_or_else(|e| panic!("{path}: {e}"));
    let model = file.model.or(file.stale).expect("Test_Frame keeps no model cache: open and save it once");
    let bodies = &model.bodies;
    let names = body_names(&model.records, bodies.len());
    let refs: Vec<&Body> = bodies.iter().collect();
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let edges: Vec<Vec<(Vec<u32>, Vec<[f64; 3]>)>> =
        bodies.iter().map(|b| b.edge_faces_and_points().into_iter().map(|(f, pts)| (f, pts.iter().map(|p| [p.x, p.y, p.z]).collect())).collect()).collect();
    let boxes: Vec<Bbox> = edges.iter().map(|e| bbox(e)).collect();
    for (i, n) in names.iter().enumerate() {
        println!("PROBE BODY {i} {n} faces={} bbox={:?}", bodies[i].face_count(), boxes[i]);
    }
    let (mut ok, mut fail) = (0, 0);
    let mut tally = |b: bool| if b { ok += 1 } else { fail += 1 };

    // flat joints, as "weld all found joints" makes them
    let joints: Vec<PickedJoint> = match find_joints_among(&refs, DEFAULT_REACH_MM) {
        Ok(joints) => joints,
        Err(e) => {
            // the whole frame at once failed: pair by pair, each failing pair named
            println!("PROBE FAIL joints of the whole frame: {e}");
            let mut all = Vec::new();
            for a in 0..refs.len() {
                for b in a + 1..refs.len() {
                    if !near(&boxes[a], &boxes[b]) {
                        continue;
                    }
                    match find_joints_among(&[refs[a], refs[b]], DEFAULT_REACH_MM) {
                        Ok(found) => all.extend(found.into_iter().map(|mut j| {
                            j.parts = j.parts.map(|p| if p == 0 { a } else { b });
                            j
                        })),
                        Err(e) => println!("PROBE FAIL joints {} / {}: {e}", names[a], names[b]),
                    }
                }
            }
            all
        }
    };
    println!("PROBE JOINTS {} flat joints found", joints.len());
    for weld_type in ["fillet", "edge"] {
        let made = welds_on_joints(&template(weld_type), &joints, &refs, &name_refs);
        for (i, s) in &made.welds {
            let j = &joints[*i];
            let [a, b] = j.parts;
            let pair = [(name_refs[a], refs[a]), (name_refs[b], refs[b])];
            let length = dot(sub(j.joint.path[1], j.joint.path[0]), sub(j.joint.path[1], j.joint.path[0])).sqrt();
            let flat = (j.joint.kind == JointKind::InsideCorner).then(|| {
                let n = |p: usize, f: usize| refs[j.parts[p]].face_plane_normal(f).ok().flatten().map(|n| n.value);
                let [f0, f1] = j.joint.faces;
                let angle = match (n(f0.part, f0.face), n(f1.part, f1.face)) {
                    (Some(n0), Some(n1)) => std::f64::consts::PI - dot(n0, n1).clamp(-1.0, 1.0).acos(),
                    _ => std::f64::consts::FRAC_PI_2,
                };
                let [p, q] = j.joint.path;
                (angle, [0, 1, 2].map(|k| 0.5 * (p[k] + q[k])), j.joint.air)
            });
            // an edge more than a millimetre inside the other part: a run through a tube's wall
            // (its hollow), no place a weld goes
            let wall = if j.joint.gap.iter().any(|g| *g < -1.0) { " WALL" } else { "" };
            let label = format!("{weld_type} flat#{i}{wall} {} / {} {:?} len={length:.1} gap={:?}", names[a], names[b], j.joint.kind, j.joint.gap);
            tally(report(&label, s, &pair, if weld_type == "fillet" { flat } else { None }));
        }
        for (i, why) in &made.not_applied {
            println!("PROBE SKIP {weld_type} flat#{i} {why:?}");
        }
    }

    // curved contacts: the edges of part a lying on part b, not on a flat joint already found
    for a in 0..bodies.len() {
        for b in 0..bodies.len() {
            if a == b || !near(&boxes[a], &boxes[b]) {
                continue;
            }
            let faces_b: Vec<usize> = (0..bodies[b].face_count()).collect();
            let found: Vec<[[f64; 3]; 2]> = joints.iter().filter(|j| j.parts.contains(&a) && j.parts.contains(&b)).map(|j| j.joint.path).collect();
            let mut picks = Vec::new();
            for (e, (_, pts)) in edges[a].iter().enumerate() {
                let Some(&m) = pts.get(pts.len() / 2) else { continue };
                let m = if pts.len() == 2 { [0, 1, 2].map(|k| 0.5 * (pts[0][k] + pts[1][k])) } else { m };
                if found.iter().any(|&seg| to_segment(m, seg) < 0.1) {
                    continue;
                }
                if let Ok(Some(c)) = bodies[b].closest_to_point(&faces_b, &[], m)
                    && c.distance < 0.05
                {
                    picks.push(WeldPick { point: None, edge: Some(m), face: None, body: Some(names[a].clone()), index: Some(e) });
                }
            }
            if picks.is_empty() {
                continue;
            }
            let pair = [(name_refs[a], refs[a]), (name_refs[b], refs[b])];
            let edges_named: Vec<usize> = picks.iter().filter_map(|p| p.index).collect();
            for weld_type in ["fillet", "edge"] {
                let mut s = template(weld_type);
                s.picks.insert("line".into(), picks.clone());
                let label = format!("{weld_type} curved {} on {} edges={edges_named:?}", names[a], names[b]);
                tally(report(&label, &s, &pair, None));
            }
        }
    }
    println!("PROBE TOTAL ok={ok} fail={fail}");
}

/// No building: the joints whose edge sits more than 1 mm behind its face (WALL), a few of each
/// pair: the joint, both faces (part, index, normal, the edge's own faces), and where points off
/// the run's middle lie in each part (`IN`/`OUT`/`ON`), along the air and along each face's normal.
#[test]
#[ignore = "local probe: needs Test_Frame.sc"]
fn wall_joints() {
    let path = std::env::var("TEST_FRAME").unwrap_or_else(|_| r"C:\Users\Alexander\Downloads\Test_Frame.sc".into());
    let file = solidcraft_io::read_design_file_once(&path, None::<fn(solidcraft_io::DesignPreview)>, false).unwrap_or_else(|e| panic!("{path}: {e}"));
    let model = file.model.or(file.stale).expect("Test_Frame keeps no model cache: open and save it once");
    let bodies = &model.bodies;
    let names = body_names(&model.records, bodies.len());
    let refs: Vec<&Body> = bodies.iter().collect();
    let joints = find_joints_among(&refs, DEFAULT_REACH_MM).unwrap_or_else(|e| panic!("joints of the whole frame: {e}"));
    let mut seen: Vec<([usize; 2], i64)> = Vec::new();
    for (i, j) in joints.iter().enumerate() {
        if !j.joint.gap.iter().any(|g| *g < -1.0) {
            continue;
        }
        let [p, q] = j.joint.path;
        let len = dot(sub(q, p), sub(q, p)).sqrt();
        // one of each pair and length
        let key = (j.parts, (len * 10.0).round() as i64);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        println!(
            "PROBE WALL flat#{i} {:?} {} / {} len={len:.2} gap={:?} p={p:?} q={q:?} air={:?} edge={:?} stretch={:?}",
            j.joint.kind, names[j.parts[0]], names[j.parts[1]], j.joint.gap, j.joint.air, j.joint.edge, j.stretch
        );
        for (role, f) in ["on", "rising"].into_iter().zip(j.joint.faces) {
            let body = refs[j.parts[f.part]];
            let n = body.face_plane_normal(f.face).ok().flatten().map(|n| n.value.map(|c| (c * 1000.0).round() / 1000.0));
            println!("PROBE WALLFACE {role} {} face {} n={n:?}", names[j.parts[f.part]], f.face);
        }
        let mid = [0, 1, 2].map(|k| 0.5 * (p[k] + q[k]));
        let class = |x: [f64; 3]| -> String {
            j.parts
                .iter()
                .map(|&b| match refs[b].classify_point(x.into()) {
                    Ok(solidcraft_kernel::PointClass::Inside) => "IN",
                    Ok(solidcraft_kernel::PointClass::Outside) => "OUT",
                    Ok(_) => "ON",
                    Err(_) => "ERR",
                })
                .collect::<Vec<_>>()
                .join("/")
        };
        let mut line = Vec::new();
        for (what, dir) in [("air", j.joint.air), ("-air", j.joint.air.map(|c| -c))] {
            for t in [0.05, 0.5, 1.5, 3.0, 4.5] {
                line.push(format!("{what}{t}:{}", class([0, 1, 2].map(|k| mid[k] + t * dir[k]))));
            }
        }
        for (role, f) in ["on", "rising"].into_iter().zip(j.joint.faces) {
            if let Some(n) = refs[j.parts[f.part]].face_plane_normal(f.face).ok().flatten().map(|n| n.value) {
                for t in [-3.5, -1.5, 1.5, 3.5] {
                    line.push(format!("n_{role}{t}:{}", class([0, 1, 2].map(|k| mid[k] + t * n[k]))));
                }
            }
        }
        println!("PROBE WALLPTS (parts {}/{}) {}", names[j.parts[0]], names[j.parts[1]], line.join(" "));
    }
}

/// The flat joints whose fillet ran a leg off its face in run 8 (flat#i of the probe above).
const LEG_OFF: [usize; 33] =
    [0, 13, 14, 15, 16, 21, 22, 23, 26, 27, 28, 29, 30, 31, 55, 56, 60, 61, 143, 146, 147, 148, 149, 151, 155, 156, 158, 159, 160, 161, 162, 165, 166];

/// No building: for each joint of `LEG_OFF`, both faces' spans from the joint line, across it in
/// the face's plane (`across` min..max) and along it (`along`, the joint runs 0..len). One
/// `PROBE FACE` line per face.
#[test]
#[ignore = "local probe: needs Test_Frame.sc"]
fn faces_of_the_leg_off_joints() {
    let path = std::env::var("TEST_FRAME").unwrap_or_else(|_| r"C:\Users\Alexander\Downloads\Test_Frame.sc".into());
    let file = solidcraft_io::read_design_file_once(&path, None::<fn(solidcraft_io::DesignPreview)>, false).unwrap_or_else(|e| panic!("{path}: {e}"));
    let model = file.model.or(file.stale).expect("Test_Frame keeps no model cache: open and save it once");
    let bodies = &model.bodies;
    let names = body_names(&model.records, bodies.len());
    let refs: Vec<&Body> = bodies.iter().collect();
    let edges: Vec<Vec<(Vec<u32>, Vec<[f64; 3]>)>> =
        bodies.iter().map(|b| b.edge_faces_and_points().into_iter().map(|(f, pts)| (f, pts.iter().map(|p| [p.x, p.y, p.z]).collect())).collect()).collect();
    let joints = find_joints_among(&refs, DEFAULT_REACH_MM).unwrap_or_else(|e| panic!("joints of the whole frame: {e}"));
    println!("PROBE JOINTS {}", joints.len());
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let unit = |v: [f64; 3]| {
        let l = dot(v, v).sqrt().max(1e-12);
        v.map(|c| c / l)
    };
    for &i in &LEG_OFF {
        let Some(j) = joints.get(i) else { continue };
        let [p, q] = j.joint.path;
        let e = unit(sub(q, p));
        let len = dot(sub(q, p), sub(q, p)).sqrt();
        println!(
            "PROBE JOINT flat#{i} {} / {} len={len:.2} gap={:?} p={p:?} q={q:?} air={:?} edge={:?}",
            names[j.parts[0]], names[j.parts[1]], j.joint.gap, j.joint.air, j.joint.edge
        );
        // each leg's strip sampled (s along the joint, t across the leg): the points off the face
        let [f0, f1] = j.joint.faces;
        let nrm = |f: solidcraft_doc::weld_joints::PartFace| refs[j.parts[f.part]].face_plane_normal(f.face).ok().flatten().map(|n| n.value);
        if let (Some(n0), Some(n1)) = (nrm(f0), nrm(f1)) {
            let angle = std::f64::consts::PI - dot(n0, n1).clamp(-1.0, 1.0).acos();
            let leg = 3.0 / (angle / 2.0).cos();
            let in_plane = |n: [f64; 3], v: [f64; 3]| {
                let (a, b) = (dot(v, n), dot(v, e));
                unit([0, 1, 2].map(|k| v[k] - a * n[k] - b * e[k]))
            };
            let on_dir = in_plane(n0, j.joint.air);
            let w = unit(cross(n1, e));
            let up_dir = if dot(w, n0) >= 0.0 { w } else { w.map(|c| -c) };
            for (role, f, dir) in [("on", f0, on_dir), ("rising", f1, up_dir)] {
                let body = refs[j.parts[f.part]];
                let mut off = Vec::new();
                for s in [0.0, 0.02, 0.5, 0.98, 1.0] {
                    for t in [0.05, 0.5, 0.95, 1.0] {
                        let x = [0, 1, 2].map(|k| p[k] + s * (q[k] - p[k]) + t * leg * dir[k]);
                        if let Ok(Some(c)) = body.closest_to_point(&[f.face], &[], x)
                            && c.distance > 1e-3
                        {
                            off.push(format!("s{s}t{t}:{:.2}", c.distance));
                        }
                    }
                }
                println!("PROBE STRIP {role} angle={:.1} leg={leg:.2} off={off:?}", angle.to_degrees());
                // under the strip, as the builder's slab reads it: points 0.05 and 0.2 mm into the part not inside it
                let n = if role == "on" { n0 } else { n1 };
                let mut out = Vec::new();
                for s in [0.0005, 0.02, 0.1, 0.5, 0.9, 0.98, 0.9995] {
                    for t in [0.01, 0.05, 0.5, 0.95, 0.999] {
                        for depth in [0.05, 0.2] {
                            let x = [0, 1, 2].map(|k| p[k] + s * (q[k] - p[k]) + t * leg * dir[k] - depth * n[k]);
                            match body.classify_point(x.into()) {
                                Ok(solidcraft_kernel::PointClass::Inside) => {}
                                c => out.push(format!("s{s}t{t}d{depth}:{c:?}")),
                            }
                        }
                    }
                }
                println!("PROBE UNDER {role} out={out:?}");
            }
            // the gap builder on this very joint, and the joint the playground's re-find takes
            let pair = [refs[j.parts[0]], refs[j.parts[1]]];
            let options = solidcraft_kernel::FillOptions { face: solidcraft_kernel::Contour::Convex { height: 1.0 }, second_face: None, depth: None };
            let own = solidcraft_doc::weld_fillet_apart::fillet_weld_between(pair, &j.joint, leg, &options, &template("fillet"), solidcraft_doc::weld_tolerance::Level::C);
            println!("PROBE OWN {}", own.map_or_else(|e| format!("FAIL {e}"), |f| format!("OK legs={:.2}", f.legs)));
            let mid = [0, 1, 2].map(|k| 0.5 * (p[k] + q[k]));
            match solidcraft_doc::weld_joints::find_joints(pair, DEFAULT_REACH_MM) {
                Ok(found) => {
                    let mut corners: Vec<(f64, f64, [[f64; 3]; 2])> = found
                        .iter()
                        // the playground's picks are the joint's two faces: those first (`nearest`)
                        .filter(|f| f.kind == JointKind::InsideCorner && f.faces.iter().all(|x| j.joint.faces.contains(x)))
                        .map(|f| (to_segment(mid, f.path), dot(sub(f.path[1], f.path[0]), sub(f.path[1], f.path[0])).sqrt(), f.path))
                        .collect();
                    corners.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let near: Vec<String> = corners.iter().take(3).map(|(d, l, _)| format!("off={d:.2} len={l:.2}")).collect();
                    let same = corners.first().is_some_and(|c| to_segment(p, c.2) < 1e-3 && to_segment(q, c.2) < 1e-3);
                    println!("PROBE REFIND corners={} nearest_is_own={same} nearest3={near:?}", corners.len());
                }
                Err(e) => println!("PROBE REFIND FAIL {e}"),
            }
        }
        for (role, f) in ["on", "rising"].into_iter().zip(j.joint.faces) {
            let body = j.parts[f.part];
            let normal = refs[body].face_plane_normal(f.face).ok().flatten().map(|n| n.value);
            let Some(n) = normal else {
                println!("PROBE FACE {role} {} face {} not planar", names[body], f.face);
                continue;
            };
            let u = unit(cross(n, e));
            let pts: Vec<[f64; 3]> = edges[body].iter().filter(|(fs, _)| fs.contains(&(f.face as u32))).flat_map(|(_, pts)| pts.iter().copied()).collect();
            let span = |d: [f64; 3]| pts.iter().map(|&x| dot(sub(x, p), d)).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
            let (a0, a1) = span(u);
            let (l0, l1) = span(e);
            let air_side = dot(j.joint.air, u);
            println!(
                "PROBE FACE {role} {} face {} n={:?} across={a0:.2}..{a1:.2} (u.air={air_side:.2}) along={l0:.2}..{l1:.2} edges={} pts={}",
                names[body],
                f.face,
                n.map(|c| (c * 1000.0).round() / 1000.0),
                edges[body].iter().filter(|(fs, _)| fs.contains(&(f.face as u32))).count(),
                pts.len()
            );
            // the face's record edges as `face_ends` reads them: a line or not, how far p and q lie off it
            for edge in solidcraft_kernel::face_edge_indices(refs[body], f.face) {
                match solidcraft_kernel::datum::edge_line(refs[body], edge) {
                    Ok((o, d)) => {
                        let (o, d) = ([o.x, o.y, o.z], [d.x, d.y, d.z]);
                        let off = |x: [f64; 3]| {
                            let r = sub(x, o);
                            let t = dot(r, d);
                            (dot(r, r) - t * t).max(0.0).sqrt()
                        };
                        println!("PROBE EDGE {role} {edge} line d={:?} p_off={:.2e} q_off={:.2e}", d.map(|c| (c * 1000.0).round() / 1000.0), off(p), off(q));
                    }
                    Err(e) => println!("PROBE EDGE {role} {edge} not a line: {e}"),
                }
            }
        }
    }
}

/// Round 25 (no fixes, diagnosis only): every edge of part `a` lying on part `b` that no flat
/// joint covers, one at a time. Per edge one `PROBE EDGE` line: its own two faces' surfaces, the
/// faces of `b` it lies on at 5 points along it (one face, or across several: a round post's top
/// over a tube's flat and its rounded corners), and what the edge is to `a` alone (`inside`,
/// `outside`, `tangent`, from its faces' normals). Edges with the same class signature are built
/// once each, as a fillet (throat 3) and an edge weld, as a user picks one edge; building stops
/// after 15 min, the rest only classified. `PROBE CLASS` lines: each signature, its count, the
/// first edge and the build results.
#[test]
#[ignore = "local probe: needs Test_Frame.sc"]
fn curved_contacts_by_edge() {
    use solidcraft_kernel::face_surface;
    let path = std::env::var("TEST_FRAME").unwrap_or_else(|_| r"C:\Users\Alexander\Downloads\Test_Frame.sc".into());
    let file = solidcraft_io::read_design_file_once(&path, None::<fn(solidcraft_io::DesignPreview)>, false).unwrap_or_else(|e| panic!("{path}: {e}"));
    let model = file.model.or(file.stale).expect("Test_Frame keeps no model cache: open and save it once");
    let bodies = &model.bodies;
    let names = body_names(&model.records, bodies.len());
    let refs: Vec<&Body> = bodies.iter().collect();
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let edges: Vec<Vec<(Vec<u32>, Vec<[f64; 3]>)>> =
        bodies.iter().map(|b| b.edge_faces_and_points().into_iter().map(|(f, pts)| (f, pts.iter().map(|p| [p.x, p.y, p.z]).collect())).collect()).collect();
    let boxes: Vec<Bbox> = edges.iter().map(|e| bbox(e)).collect();
    let joints = find_joints_among(&refs, DEFAULT_REACH_MM).unwrap_or_default();
    let kind = |b: &Body, f: usize| -> String {
        face_surface(b, f).map_or("Spline".into(), |s| format!("{s:?}").split([' ', '{', '(']).next().unwrap_or("?").to_owned())
    };
    let start = Instant::now();
    // signature -> (count, first label, built results)
    let mut classes: Vec<(String, usize, String, String)> = Vec::new();
    for a in 0..bodies.len() {
        for b in 0..bodies.len() {
            if a == b || !near(&boxes[a], &boxes[b]) {
                continue;
            }
            let faces_b: Vec<usize> = (0..bodies[b].face_count()).collect();
            let found: Vec<[[f64; 3]; 2]> = joints.iter().filter(|j| j.parts.contains(&a) && j.parts.contains(&b)).map(|j| j.joint.path).collect();
            for (e, (own, pts)) in edges[a].iter().enumerate() {
                let Some(&m) = pts.get(pts.len() / 2) else { continue };
                let m = if pts.len() == 2 { [0, 1, 2].map(|k| 0.5 * (pts[0][k] + pts[1][k])) } else { m };
                if found.iter().any(|&seg| to_segment(m, seg) < 0.1) {
                    continue;
                }
                let Ok(Some(c)) = bodies[b].closest_to_point(&faces_b, &[], m) else { continue };
                if c.distance >= 0.05 {
                    continue;
                }
                // the faces of b under 5 points along the edge (- where none)
                let n = pts.len();
                let under: Vec<String> = [0.02, 0.25, 0.5, 0.75, 0.98]
                    .iter()
                    .map(|t| {
                        let p = pts[((n - 1) as f64 * t).round() as usize];
                        bodies[b].face_within(p.into(), 0.05).ok().flatten().map_or("-".into(), |f| f.to_string())
                    })
                    .collect();
                let mut distinct: Vec<&String> = under.iter().filter(|s| *s != "-").collect();
                distinct.sort();
                distinct.dedup();
                let b_kinds: Vec<String> = distinct.iter().filter_map(|s| s.parse::<usize>().ok()).map(|f| kind(&bodies[b], f)).collect();
                let a_kinds: Vec<String> = own.iter().map(|&f| kind(&bodies[a], f as usize)).collect();
                // the edge to a alone: its faces' normals at the middle, and which way each runs on
                let to_a = match own[..] {
                    [f, g] => {
                        let nrm = |f: u32| bodies[a].face_normal_at(f as usize, m.into()).ok().flatten().map(|v| [v.x, v.y, v.z]);
                        match (nrm(f), nrm(g)) {
                            (Some(nf), Some(ng)) if dot(nf, ng) > 0.999 => "tangent",
                            (Some(_), Some(_)) => {
                                // a point a little off the edge along both normals' sum, outside a: convex
                                let out = [0, 1, 2].map(|k| m[k] + 0.2 * (nrm(f).unwrap_or_default()[k] + nrm(g).unwrap_or_default()[k]));
                                if bodies[a].closest_to_point(&(0..bodies[a].face_count()).collect::<Vec<_>>(), &[], out).ok().flatten().is_some_and(|c| c.distance > 0.1) {
                                    "outside"
                                } else {
                                    "inside"
                                }
                            }
                            _ => "?",
                        }
                    }
                    _ => "not2faces",
                };
                let len: f64 = pts.windows(2).map(|w| dot(sub(w[1], w[0]), sub(w[1], w[0])).sqrt()).sum();
                let sig = format!("own={a_kinds:?} {to_a} on_b={}x{b_kinds:?}", distinct.len());
                let label = format!("{} e{e} on {} len={len:.1} mid={m:.1?} under={under:?}", names[a], names[b]);
                println!("PROBE EDGE {sig} | {label}");
                let at = classes.iter().position(|c| c.0 == sig);
                let first = match at {
                    Some(i) => {
                        classes[i].1 += 1;
                        false
                    }
                    None => {
                        classes.push((sig.clone(), 1, label.clone(), String::new()));
                        true
                    }
                };
                if !first || start.elapsed().as_secs() > 900 {
                    continue;
                }
                let pair = [(name_refs[a], refs[a]), (name_refs[b], refs[b])];
                let mut results = Vec::new();
                for weld_type in ["fillet", "edge"] {
                    let mut s = template(weld_type);
                    s.picks.insert("line".into(), vec![WeldPick { point: None, edge: Some(m), face: None, body: Some(names[a].clone()), index: Some(e) }]);
                    let t = Instant::now();
                    let got = build_weld(&s, &pair);
                    let r = match got {
                        Ok(w) => format!("{weld_type} OK bodies={} [{:.1}s]", w.bodies.len(), t.elapsed().as_secs_f64()),
                        Err(e) => format!("{weld_type} FAIL [{:.1}s] {e}", t.elapsed().as_secs_f64()),
                    };
                    println!("PROBE BUILD {r} | {label}");
                    // a fillet that fails: why the contact builder took no part in it
                    if weld_type == "fillet" && r.contains(" FAIL ") {
                        let why = solidcraft_doc::weld_contact::contact_fillets(
                            &refs,
                            &[solidcraft_doc::weld_contact::ContactEdge { part: a, edge: e, on: b }],
                            solidcraft_doc::weld_fillet::FilletSize::Throat(3.0),
                            solidcraft_doc::weld_fillet::FilletFace::Flat,
                            false,
                            solidcraft_kernel::bead::End::Square,
                        );
                        println!("PROBE WHY {} | {label}", why.err().unwrap_or_else(|| "the contact builder lays it: the weld did not route to it".into()));
                    }
                    results.push(r);
                }
                if let Some(c) = classes.last_mut() {
                    c.3 = results.join(" || ");
                }
            }
        }
    }
    for (sig, count, first, built) in &classes {
        let built: String = built.chars().take(220).collect();
        println!("PROBE CLASS {count:>3} {sig} | first: {first} | {built}");
    }
    println!("PROBE DONE classes={} [{:.0}s]", classes.len(), start.elapsed().as_secs_f64());
}

/// Round 29: four joints of Test_Frame welded by the contact builder (throat 3, flat), every edge
/// of the first part lying on the second that no flat joint covers, as one weld. Each case writes
/// `<case>.smb` (the beads joined with the two parts cut to a box round them) and `<case>.hl`
/// (the bead's faces, for solidcore-diag's --highlight) to PROBE_OUT.
#[test]
#[ignore = "local probe: needs Test_Frame.sc"]
fn contact_beads_pictured() {
    use solidcraft_doc::weld_contact::{ContactEdge, contact_fillets};
    use solidcraft_doc::weld_fillet::{FilletFace, FilletSize};
    use solidcraft_kernel::bead::End;
    use solidcraft_kernel::{BoolOp, boolean, box_solid};
    let path = std::env::var("TEST_FRAME").unwrap_or_else(|_| r"C:\Users\Alexander\Downloads\Test_Frame.sc".into());
    let out = std::path::PathBuf::from(std::env::var("PROBE_OUT").expect("PROBE_OUT: where the pictures' bodies go"));
    std::fs::create_dir_all(&out).unwrap();
    let file = solidcraft_io::read_design_file_once(&path, None::<fn(solidcraft_io::DesignPreview)>, false).unwrap_or_else(|e| panic!("{path}: {e}"));
    let model = file.model.or(file.stale).expect("Test_Frame keeps no model cache: open and save it once");
    let bodies = &model.bodies;
    let names = body_names(&model.records, bodies.len());
    let refs: Vec<&Body> = bodies.iter().collect();
    let by_name = |n: &str| names.iter().position(|m| m == n).unwrap_or_else(|| panic!("no part {n}"));
    let cases = [
        ("post-top-on-tube", "Round Tube 38x1", "Rect Tube 40x40x3 (5)"),
        ("tube-corner-on-tube", "Rect Tube 40x40x3", "Rect Tube 40x40x3 (5)"),
        ("long-run-18-on-10", "Rect Tube 40x40x3 (18)", "Rect Tube 40x40x3 (10)"),
        ("top-rail-mitre", "Rect Tube 40x40x3 (7)", "Rect Tube 40x40x3 (8)"),
    ];
    // round 59: the post stands on the corner of two tubes; its ring carries on from one onto the
    // other (Q3), so its edges on the corner tube are welded and pictured too
    let also = |case: &str| -> Vec<usize> { if case.starts_with("post-top-on-tube") { vec![by_name("Rect Tube 40x40x3")] } else { Vec::new() } };
    // round 53: each case with square, tapered and rounded ends
    let ended = cases.iter().flat_map(|&(case, an, bn)| [(End::Square, ""), (End::Taper, "-tapered"), (End::Round, "-rounded")].map(|(end, tag)| (format!("{case}{tag}"), an, bn, end, tag.is_empty())));
    for (case, an, bn, end, square) in ended {
        let (a, b) = (by_name(an), by_name(bn));
        let on_parts: Vec<usize> = std::iter::once(b).chain(also(&case)).collect();
        let edges: Vec<ContactEdge> = bodies[a]
            .edge_faces_and_points()
            .iter()
            .enumerate()
            .filter_map(|(e, (_, pts))| {
                let pts: Vec<[f64; 3]> = pts.iter().map(|p| [p.x, p.y, p.z]).collect();
                let m = if pts.len() == 2 { [0, 1, 2].map(|k| 0.5 * (pts[0][k] + pts[1][k])) } else { *pts.get(pts.len() / 2)? };
                on_parts.iter().find_map(|&on| {
                    let faces: Vec<usize> = (0..bodies[on].face_count()).collect();
                    let c = bodies[on].closest_to_point(&faces, &[], m).ok().flatten()?;
                    (c.distance < 0.05).then_some(ContactEdge { part: a, edge: e, on })
                })
            })
            .collect();
        let t = Instant::now();
        // all around: the outer loops only, as the app's All around takes them
        let got = contact_fillets(&refs, &edges, FilletSize::Throat(3.0), FilletFace::Flat, true, end);
        let secs = t.elapsed().as_secs_f64();
        let (beads, share, laid) = match got {
            Ok(made) => {
                println!("PROBE PICTURE {case}: {} stretches left out", made.left_out.len());
                for why in &made.left_out {
                    println!("PROBE PICTURE {case}: left out: {why}");
                }
                (made.beads, made.share, made.laid)
            }
            Err(why) => {
                println!("PROBE PICTURE {case}: {} edges, FAIL [{secs:.3}s] {why}", edges.len());
                continue;
            }
        };
        println!("PROBE PICTURE {case}: {} edges, {} beads, share {share:.2} [{secs:.3}s]", edges.len(), beads.len());
        // where each bead lies and how big it is
        for (i, bead) in beads.iter().enumerate() {
            if let Ok(bb) = bead.exact_bounds() {
                let vol = bead.volume_at(1e-3).unwrap_or(f64::NAN);
                // how much of the bead lies inside each part: a little where a leg's flat face
                // spans a part that curves out over it, more where the bead clips into a part
                let inside = |part: usize| {
                    match boolean(bead, &bodies[part], BoolOp::Intersect) {
                        Ok(None) => "0%".to_owned(),
                        Ok(Some(c)) => c.volume_at(1e-3).map_or("no volume".to_owned(), |v| format!("{:.1}%", 100.0 * v / vol)),
                        Err(_) => "failed".to_owned(),
                    }
                };
                println!(
                    "PROBE BEAD {case} {i}: [{:.1}, {:.1}, {:.1}] to [{:.1}, {:.1}, {:.1}] vol {vol:.1}, inside the resting part {}, the part below {}",
                    bb.min.x,
                    bb.min.y,
                    bb.min.z,
                    bb.max.x,
                    bb.max.y,
                    bb.max.z,
                    inside(a),
                    inside(b)
                );
                // round 55: how deep the bead's mesh points (and its triangles' middles) lie in
                // each part, where the boolean above fails; a leg's chord dips about 0.04
                if let Ok(mesh) = bead.mesh(&solidcraft_kernel::MeshTolerance::chord(0.02)) {
                    let corners: Vec<[f64; 3]> = mesh.positions.iter().map(|v| [v.x, v.y, v.z]).collect();
                    let mut points = corners.clone();
                    points.extend(mesh.triangles.iter().map(|t| {
                        let [p, q, r] = t.map(|k| corners[k as usize]);
                        [0, 1, 2].map(|k| (p[k] + q[k] + r[k]) / 3.0)
                    }));
                    let depth = |part: usize| {
                        let faces: Vec<usize> = (0..bodies[part].face_count()).collect();
                        // at most about 1500 points a bead, to keep the run short
                        let step = (points.len() / 1500).max(1);
                        let deep: Vec<(f64, [f64; 3])> = points
                            .iter()
                            .step_by(step)
                            .filter(|&&x| matches!(bodies[part].classify_point(x.into()), Ok(solidcraft_kernel::PointClass::Inside)))
                            .filter_map(|&x| bodies[part].closest_to_point(&faces, &[], x).ok().flatten().map(|c| (c.distance, x)))
                            .collect();
                        let worst = deep.iter().copied().fold((0.0, [0.0; 3]), |w, d| if d.0 > w.0 { d } else { w });
                        format!("{} of {} points, deepest {:.3} at {:.1?}", deep.len(), points.len().div_ceil(step), worst.0, worst.1)
                    };
                    println!("PROBE CLIP {case} {i}: in the resting part {}; in the part below {}", depth(a), depth(b));
                    if let Some(sections) = laid.get(i) {
                        let (first, last) = (sections[0][0], sections[sections.len() - 1][0]);
                        println!("PROBE RUN {case} {i}: {} sections, root {first:.1?} to {last:.1?}", sections.len());
                    }
                }
                // round 56: where it dips, at the sections (root and toes, as laid) or between two
                // (the straight chord from one's corner to the next's, its middle)
                if let Some(sections) = laid.get(i) {
                    let deep = |part: usize, x: [f64; 3]| -> f64 {
                        let body = &bodies[part];
                        if !matches!(body.classify_point(x.into()), Ok(solidcraft_kernel::PointClass::Inside)) {
                            return 0.0;
                        }
                        let faces: Vec<usize> = (0..body.face_count()).collect();
                        body.closest_to_point(&faces, &[], x).ok().flatten().map_or(0.0, |c| c.distance)
                    };
                    let names = ["root", "toe below", "toe up the wall"];
                    let mut at_sections = (0.0, String::new());
                    let mut between = (0.0, String::new());
                    for (k, sec) in sections.iter().enumerate() {
                        for (c, &x) in sec.iter().enumerate() {
                            for part in [a, b] {
                                let d = deep(part, x);
                                if d > at_sections.0 {
                                    at_sections = (d, format!("section {k} of {}, {} {x:.2?}, in part {part}", sections.len(), names[c]));
                                }
                            }
                        }
                        if let Some(next) = sections.get(k + 1) {
                            for c in 0..3 {
                                let x = [0, 1, 2].map(|q| 0.5 * (sec[c][q] + next[c][q]));
                                for part in [a, b] {
                                    let d = deep(part, x);
                                    if d > between.0 {
                                        let gap = (0..3).map(|q| (next[0][q] - sec[0][q]).powi(2)).sum::<f64>().sqrt();
                                        between = (d, format!("sections {k}-{} ({gap:.2} apart), {} {x:.2?}, in part {part}", k + 1, names[c]));
                                    }
                                }
                            }
                        }
                    }
                    println!("PROBE DIP {case} {i}: at the sections {:.3} {}; between {:.3} {}", at_sections.0, at_sections.1, between.0, between.1);
                }
            }
        }
        // the bore's beads too, for the count the outside-only rule takes away
        if square {
            let t = Instant::now();
            let every = contact_fillets(&refs, &edges, FilletSize::Throat(3.0), FilletFace::Flat, false, end);
            println!("PROBE PICTURE {case}: with the bore {} beads [{:.3}s]", every.map_or(0, |m| m.beads.len()), t.elapsed().as_secs_f64());
        }
        // what the builder's queries cost on these parts
        if let Some(p) = edges.first().filter(|_| square).and_then(|e| bodies[a].edge_faces_and_points().get(e.edge).and_then(|(_, pts)| pts.first().copied())) {
            let t = Instant::now();
            let _ = bodies[a].edge_faces_and_points();
            let read = t.elapsed().as_secs_f64() * 1e3;
            let t = Instant::now();
            for _ in 0..20 {
                let _ = bodies[b].nearest_face(p);
            }
            let near = t.elapsed().as_secs_f64() * 1e3 / 20.0;
            let face = bodies[b].nearest_face(p).map_or(0, |(_, f)| f);
            let t = Instant::now();
            for _ in 0..20 {
                let _ = bodies[b].point_lies_on_face(face, p, 0.05);
                let _ = bodies[b].face_normal_at(face, p);
            }
            let on = t.elapsed().as_secs_f64() * 1e3 / 20.0;
            let t = Instant::now();
            let _ = bodies[a].face_hits_by_ray([p.x, p.y, p.z], [0.0, 0.0, 1.0]);
            let ray = t.elapsed().as_secs_f64() * 1e3;
            println!("PROBE COST {case}: edges read {read:.1} ms, nearest_face {near:.2} ms, on face + normal {on:.2} ms, ray {ray:.2} ms");
        }
        // the beads, and the parts cut to a box 20 mm round them
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for bead in &beads {
            if let Ok(bb) = bead.exact_bounds() {
                for (k, (l, h)) in [(bb.min.x, bb.max.x), (bb.min.y, bb.max.y), (bb.min.z, bb.max.z)].into_iter().enumerate() {
                    lo[k] = lo[k].min(l - 20.0);
                    hi[k] = hi[k].max(h + 20.0);
                }
            }
        }
        let window = box_solid(lo.into(), hi.into()).unwrap();
        // the parts cut to the box and the beads side by side as one body of several pieces, no
        // union (a bead's legs cut a little into a part that curves away, which a union refuses);
        // the pieces' faces are numbered one piece after another, the beads' last
        let parts: Vec<Body> = std::iter::once(a).chain(on_parts.iter().copied()).filter_map(|part| boolean(&bodies[part], &window, BoolOp::Intersect).ok().flatten()).collect();
        let part_faces: usize = parts.iter().map(Body::face_count).sum();
        let bead_faces: usize = beads.iter().map(Body::face_count).sum();
        let numbers = |from: usize| (from..from + bead_faces).map(|f| f.to_string()).collect::<Vec<_>>().join(",");
        if let Ok(Some(only)) = solidcraft_kernel::ops::join_pieces(beads.clone()) {
            only.smlib().unwrap().write(&out.join(format!("{case}-beads.smb")), false).unwrap();
            std::fs::write(out.join(format!("{case}-beads.hl")), numbers(0)).unwrap();
        }
        let Ok(Some(scene)) = solidcraft_kernel::ops::join_pieces(parts.into_iter().chain(beads.iter().cloned()).collect()) else {
            println!("PROBE PICTURE {case}: the scene did not join");
            continue;
        };
        scene.smlib().unwrap().write(&out.join(format!("{case}.smb")), false).unwrap();
        std::fs::write(out.join(format!("{case}.hl")), numbers(part_faces)).unwrap();
        // the parts' faces, drawn see-through for the pictures that show where beads go inside
        std::fs::write(out.join(format!("{case}.st")), (0..part_faces).map(|f| f.to_string()).collect::<Vec<_>>().join(",")).unwrap();
        // two views aimed at the joint: from above the face the beads lie on, tipped 60° to each
        // side across the joint (out from the resting part's middle to the beads). solidcore-diag
        // puts the eye at (-sin az cos el, -cos az cos el, -sin el): its depth grows with +z
        let mid = |lo: [f64; 3], hi: [f64; 3]| [0, 1, 2].map(|k| 0.5 * (lo[k] + hi[k]));
        let unit = |v: [f64; 3]| {
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            (l > 1e-9).then(|| v.map(|x| x / l))
        };
        let views = (|| {
            let c = mid(lo, hi);
            let (_, face) = bodies[b].nearest_face(c.into())?;
            let at = bodies[b].closest_to_point(&[face], &[], c).ok()??.to;
            let n = bodies[b].face_normal_at(face, at.into()).ok()??;
            let n = [n.x, n.y, n.z];
            let rb = bodies[a].exact_bounds().ok()?;
            let out = {
                let d = [0, 1, 2].map(|k| c[k] - mid([rb.min.x, rb.min.y, rb.min.z], [rb.max.x, rb.max.y, rb.max.z])[k]);
                let along = d[0] * n[0] + d[1] * n[1] + d[2] * n[2];
                let d = [0, 1, 2].map(|k| d[k] - along * n[k]);
                // a ring round a post: no way out, any way across the face
                unit(d).filter(|_| (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() > 1.0).or_else(|| unit([n[1], -n[0], 0.0])).or_else(|| unit([0.0, n[2], -n[1]]))?
            };
            // round 43: 35° from a side face's normal still looked through the resting part; 60°
            // clears it, and a side joint is also lifted 30° towards world up (the frame's z)
            let tip = 60f64.to_radians().tan();
            Some([1.0, -1.0].map(|s| {
                let e = unit([0, 1, 2].map(|k| n[k] + s * tip * out[k])).unwrap_or(n);
                let e = if e[2] < 0.5 { unit([e[0], e[1], e[2] + 0.6]).unwrap_or(e) } else { e };
                format!("{:.1},{:.1}", (-e[0]).atan2(-e[1]).to_degrees(), (-e[2]).clamp(-1.0, 1.0).asin().to_degrees())
            }))
        })();
        if let Some(views) = views {
            std::fs::write(out.join(format!("{case}.views")), views.join("\n")).unwrap();
            println!("PROBE PICTURE {case}: views {}", views.join(" "));
        }
        println!("PROBE PICTURE {case}: wrote, {bead_faces} bead faces");
    }
}

/// The root along `r`'s edge as path segments from `r.start` on: the edge's own curve, or, for an
/// edge the record holds only as the intersection of its two surfaces, the spline through 33 of
/// its points (said in `log`).
fn root_path(body: &Body, r: &solidcraft_doc::weld_contact::Root, log: &mut Vec<String>) -> Result<Vec<solidcraft_kernel::PathSeg>, String> {
    use solidcraft_kernel::{PathPiece, PathSeg};
    let segs = match solidcraft_kernel::edge_path(body, r.edge) {
        Ok(segs) => segs,
        Err(why) => {
            let curve = body.edge_curve(r.edge).ok_or_else(|| format!("edge {} has no curve ({why})", r.edge))?;
            let [a, b] = curve.interval();
            let fit = (0..=32).map(|i| curve.point(a + (b - a) * f64::from(i) / 32.0)).collect::<Option<Vec<_>>>().ok_or_else(|| format!("edge {} does not evaluate", r.edge))?;
            log.push(format!("edge {} as a spline through 33 of its points ({why})", r.edge));
            PathPiece::Spline { fit, reversed: false }.spans().map_err(|e| e.to_string())?.ok_or_else(|| format!("edge {}: no spline through its points", r.edge))?
        }
    };
    let off = |p: solidcraft_kernel::api::Vec3| dot(sub([p.x, p.y, p.z], r.start), sub([p.x, p.y, p.z], r.start)).sqrt();
    let (from_start, from_end) = match (segs.first(), segs.last()) {
        (Some(first), Some(last)) => (off(first.start()), off(last.end())),
        _ => return Err(format!("edge {} has no path", r.edge)),
    };
    // the run enters the edge at `r.start`: the path's own start, or its end (then turned round)
    if from_start.min(from_end) > 0.05 {
        return Err(format!("edge {}: its path starts {from_start:.3} and ends {from_end:.3} from where the root does", r.edge));
    }
    Ok(if from_end < from_start { segs.iter().rev().map(PathSeg::reversed).collect() } else { segs })
}

/// The crown of the bead's face over the chord from toe to toe (mm), at legs a·√2 for a3 (face
/// 6 mm wide at 90°): within ISO 5817 level B (`1 + 0.1 b` = 1.6) and AWS D1.1's 1/16 in (1.6) for
/// W up to 8 mm, as weld_fillet.rs `convexity_limit` reads both.
const CROWN: f64 = 1.0;

/// Points along a path every `step` mm or so, ends included, with the way along it there.
fn along(path: &[solidcraft_kernel::PathSeg], step: f64) -> Result<Vec<([f64; 3], [f64; 3])>, String> {
    let long: f64 = path.iter().filter_map(solidcraft_kernel::PathSeg::length).sum();
    let n = ((long / step).ceil() as usize).clamp(4, 400);
    (0..=n)
        .map(|i| solidcraft_kernel::along_path(path, i as f64 / n as f64).map(|(p, t)| ([p.x, p.y, p.z], [t.x, t.y, t.z])).map_err(|e| e.to_string()))
        .collect()
}

/// Where the circle of the bead's face is centred at root point `p` (way along `t`): through both
/// toes, at `leg` from the root along the part below and up the wall, with [`CROWN`] over their
/// chord at 90° (radius `radius`). Normals turned out of their parts, as asked at the root's middle.
fn face_centre(bodies: &[Body], r: &solidcraft_doc::weld_contact::Root, p: [f64; 3], t: [f64; 3], leg: f64, radius: f64, flip: [f64; 2]) -> Option<[f64; 3]> {
    let below = &bodies[r.below];
    let (_, face) = below.nearest_face(p.into())?;
    let nb = below.face_normal_at(face, p.into()).ok()??;
    let nw = bodies[r.rest].face_normal_at(r.wall, p.into()).ok()?.or_else(|| {
        let (_, f) = bodies[r.rest].nearest_face(p.into())?;
        bodies[r.rest].face_normal_at(f, p.into()).ok()?
    })?;
    let (nb, nw) = ([nb.x, nb.y, nb.z].map(|c| c * flip[0]), [nw.x, nw.y, nw.z].map(|c| c * flip[1]));
    let leg_way = |n: [f64; 3], other: [f64; 3]| {
        // `n` (the other face's normal) laid in the plane of `other`'s face, square to the root
        let v = [0, 1, 2].map(|k| n[k] - dot(n, other) * other[k] - dot(n, t) * t[k]);
        let l = dot(v, v).sqrt();
        (l > 1e-6).then(|| v.map(|c| c / l))
    };
    let (u1, u2) = (leg_way(nw, nb)?, leg_way(nb, nw)?);
    let toes = [u1, u2].map(|u| [0, 1, 2].map(|k| p[k] + leg * u[k]));
    let mid = [0, 1, 2].map(|k| 0.5 * (toes[0][k] + toes[1][k]));
    let half = 0.5 * dot(sub(toes[0], toes[1]), sub(toes[0], toes[1])).sqrt();
    let out = sub(mid, p);
    let l = dot(out, out).sqrt().max(1e-9);
    // a corner opened past what the radius spans: the circle through the chord's ends at most
    let back = (radius * radius - half * half).max(0.0).sqrt();
    Some([0, 1, 2].map(|k| mid[k] - back * out[k] / l))
}

/// One run's bead cut from the parts (round 62): a round tool swept along the centres of the
/// bead's face ([`face_centre`]), so its face runs from toe to toe with [`CROWN`]; cut by each
/// part of `cut_by`; of what is left the lumps in the corner (holding a point a third of a leg
/// out from a root's middle, between the ways out along the part below and up the wall) that the
/// parts cut (under half the tool: a tool no part touches is no weld). Each step's time to `log`.
fn cut_bead(bodies: &[Body], run: &[solidcraft_doc::weld_contact::Root], closed: bool, cut_by: &[usize], leg: f64, log: &mut Vec<String>) -> Result<Vec<Body>, String> {
    use solidcraft_geom::PlaneGeom;
    use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2};
    use solidcraft_kernel::{BoolOp, PathPiece, PointClass, PointPath, SweepControl, boolean, sweep_point_path_with};
    let half = 0.5 * leg * std::f64::consts::SQRT_2;
    let radius = (CROWN * CROWN + half * half) / (2.0 * CROWN);
    let t = Instant::now();
    let mut pieces: Vec<Vec<solidcraft_kernel::api::Vec3>> = Vec::new();
    for r in run {
        let path = root_path(&bodies[r.rest], r, log)?;
        let at = along(&path, 2.0)?;
        // the normals turned out of their parts, asked once at the root's middle
        let (mp, _) = at[at.len() / 2];
        let outward = |b: &Body, face: Option<usize>| -> f64 {
            let Some(face) = face.or_else(|| b.nearest_face(mp.into()).map(|(_, f)| f)) else { return 1.0 };
            let Some(n) = b.face_normal_at(face, mp.into()).ok().flatten() else { return 1.0 };
            let x = [0, 1, 2].map(|k| mp[k] + 0.2 * [n.x, n.y, n.z][k]);
            if matches!(b.classify_point(x.into()), Ok(PointClass::Inside)) { -1.0 } else { 1.0 }
        };
        let flip = [outward(&bodies[r.below], None), outward(&bodies[r.rest], Some(r.wall))];
        let mut fit: Vec<solidcraft_kernel::api::Vec3> =
            at.iter().map(|&(p, t)| face_centre(bodies, r, p, t, leg, radius, flip).map(Into::into)).collect::<Option<_>>().ok_or_else(|| format!("edge {}: no face centre along it", r.edge))?;
        // each piece starts where the last ended, so the path has no gaps
        if let (Some(prev), Some(first)) = (pieces.last().and_then(|p| p.last()), fit.first_mut()) {
            *first = *prev;
        }
        pieces.push(fit);
    }
    if closed && let (Some(start), Some(end)) = (pieces.first().and_then(|p| p.first()).copied(), pieces.last_mut().and_then(|p| p.last_mut())) {
        *end = start;
    }
    let path = PointPath { pieces: pieces.into_iter().map(|fit| PathPiece::Spline { fit, reversed: false }).collect() };
    let pts = path.points();
    let (a, b) = (pts.first().ok_or("no path")?, pts.get(1).ok_or("a path of one point")?);
    let plane = Plane::from_normal(*a, *b - *a).ok_or("no plane square to the path's start")?;
    let region = Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), radius), holes: vec![] };
    log.push(format!("face centres {:.3}s (radius {radius:.2})", t.elapsed().as_secs_f64()));
    let t = Instant::now();
    let tool = sweep_point_path_with(&plane, &region, &path, &SweepControl::default()).map_err(|e| format!("sweep along {} pieces refused: {e}", path.pieces.len()))?;
    let whole = tool.volume_at(1e-3).unwrap_or(f64::INFINITY);
    log.push(format!("sweep along {} pieces {:.3}s ({} faces)", path.pieces.len(), t.elapsed().as_secs_f64(), tool.face_count()));
    let mut piece = tool;
    for &p in cut_by {
        let t = Instant::now();
        piece = match boolean(&piece, &bodies[p], BoolOp::Cut) {
            Ok(Some(left)) => left,
            Ok(None) => return Err(format!("the cut by part {p} left nothing")),
            Err(e) => return Err(format!("cut by part {p} refused: {e}")),
        };
        log.push(format!("cut by part {p} {:.3}s", t.elapsed().as_secs_f64()));
    }
    let t = Instant::now();
    let lumps = piece.lumps().map_err(|e| format!("lumps: {e}"))?;
    let corner: Vec<[f64; 3]> = run
        .iter()
        .filter_map(|r| {
            let up = bodies[r.rest].edge_inward(r.edge, r.wall).ok()?;
            let (mid, out) = r.out;
            let d = [0, 1, 2].map(|k| out[k] + up[k]);
            let l = dot(d, d).sqrt();
            (l > 1e-9).then(|| [0, 1, 2].map(|k| mid[k] + leg / 3.0 * d[k] / l))
        })
        .collect();
    let all = lumps.len();
    let in_corner: Vec<Body> = lumps.into_iter().filter(|lump| corner.iter().any(|&x| matches!(lump.classify_point(x.into()), Ok(PointClass::Inside)))).collect();
    let held = in_corner.len();
    // a lump the parts hardly cut is the tool round an edge where they lie flush (Q7), no fillet
    let kept: Vec<Body> = in_corner.into_iter().filter(|lump| lump.volume_at(1e-3).is_some_and(|v| v < 0.5 * whole)).collect();
    log.push(format!("{all} lumps, {held} in the corner, {} cut by the parts {:.3}s", kept.len(), t.elapsed().as_secs_f64()));
    if kept.is_empty() {
        return Err(format!("none of the {all} lumps holds a corner point ({} asked)", corner.len()));
    }
    Ok(kept)
}

/// Rounds 61–62, a spike (chat-briefs\pg-test-frame-6.md): round 60's four joints with each bead
/// cut from the parts ([`cut_bead`]) instead of lofted, square ends, legs a·√2 for throat 3, the
/// face crowned [`CROWN`] from toe to toe; runs under four times the size beside a longer one left
/// out. A run whose tool or cut is refused is tried root by root. Per run a `PROBE CUT`
/// line with each step's time, per bead a `PROBE CUTBEAD` line (faces, edges, how deep it lies in
/// each part); writes the same files as [`contact_beads_pictured`] to PROBE_OUT.
#[test]
#[ignore = "local probe: needs Test_Frame.sc"]
fn cut_beads_pictured() {
    use solidcraft_doc::weld_contact::{ContactEdge, contact_roots};
    use solidcraft_kernel::{BoolOp, PointClass, boolean, box_solid};
    let path = std::env::var("TEST_FRAME").unwrap_or_else(|_| r"C:\Users\Alexander\Downloads\Test_Frame.sc".into());
    let out = std::path::PathBuf::from(std::env::var("PROBE_OUT").expect("PROBE_OUT: where the pictures' bodies go"));
    std::fs::create_dir_all(&out).unwrap();
    let file = solidcraft_io::read_design_file_once(&path, None::<fn(solidcraft_io::DesignPreview)>, false).unwrap_or_else(|e| panic!("{path}: {e}"));
    let model = file.model.or(file.stale).expect("Test_Frame keeps no model cache: open and save it once");
    let bodies = &model.bodies;
    let names = body_names(&model.records, bodies.len());
    let refs: Vec<&Body> = bodies.iter().collect();
    let by_name = |n: &str| names.iter().position(|m| m == n).unwrap_or_else(|| panic!("no part {n}"));
    let cases = [
        ("post-top-on-tube", "Round Tube 38x1", "Rect Tube 40x40x3 (5)"),
        ("tube-corner-on-tube", "Rect Tube 40x40x3", "Rect Tube 40x40x3 (5)"),
        ("long-run-18-on-10", "Rect Tube 40x40x3 (18)", "Rect Tube 40x40x3 (10)"),
        ("top-rail-mitre", "Rect Tube 40x40x3 (7)", "Rect Tube 40x40x3 (8)"),
    ];
    let leg = 3.0 * std::f64::consts::SQRT_2;
    for (case, an, bn) in cases {
        let (a, b) = (by_name(an), by_name(bn));
        // the post stands on the corner of two tubes (round 59)
        let on_parts: Vec<usize> = std::iter::once(b).chain((case == "post-top-on-tube").then(|| by_name("Rect Tube 40x40x3"))).collect();
        let edges: Vec<ContactEdge> = bodies[a]
            .edge_faces_and_points()
            .iter()
            .enumerate()
            .filter_map(|(e, (_, pts))| {
                let pts: Vec<[f64; 3]> = pts.iter().map(|p| [p.x, p.y, p.z]).collect();
                let m = if pts.len() == 2 { [0, 1, 2].map(|k| 0.5 * (pts[0][k] + pts[1][k])) } else { *pts.get(pts.len() / 2)? };
                on_parts.iter().find_map(|&on| {
                    let faces: Vec<usize> = (0..bodies[on].face_count()).collect();
                    let c = bodies[on].closest_to_point(&faces, &[], m).ok().flatten()?;
                    (c.distance < 0.05).then_some(ContactEdge { part: a, edge: e, on })
                })
            })
            .collect();
        let whole = Instant::now();
        let t = Instant::now();
        let (runs, left_out) = contact_roots(&refs, &edges, true);
        println!("PROBE CUT {case}: {} edges, {} runs, roots read {:.3}s, {} edges no root", edges.len(), runs.len(), t.elapsed().as_secs_f64(), left_out.len());
        let cut_by: Vec<usize> = std::iter::once(a).chain(on_parts.iter().copied()).collect();
        let mut beads: Vec<Body> = Vec::new();
        // a run shorter than four times the size beside a longer one is a crumb, not a weld (AWS
        // D1.1:2000 2.4.2.3, as weld_contact.rs leaves those out)
        let long = |run: &[solidcraft_doc::weld_contact::Root]| -> f64 {
            run.iter().filter_map(|r| root_path(&bodies[r.rest], r, &mut Vec::new()).ok()).flatten().filter_map(|s| s.length()).sum()
        };
        let lengths: Vec<f64> = runs.iter().map(|(run, _)| long(run)).collect();
        let shortest = 4.0 * leg;
        let any_whole = lengths.iter().any(|&l| l >= shortest);
        for (k, (run, closed)) in runs.iter().enumerate() {
            let shape = if *closed { "closed" } else { "open" };
            if any_whole && lengths[k] < shortest {
                println!("PROBE CUT {case} run {k} ({} roots, {shape}): left out, {:.1} long, under four times its size", run.len(), lengths[k]);
                continue;
            }
            let (mut log, t) = (Vec::new(), Instant::now());
            match cut_bead(bodies, run, *closed, &cut_by, leg, &mut log) {
                Ok(made) => {
                    println!("PROBE CUT {case} run {k} ({} roots, {shape}): {} beads [{:.3}s] {}", run.len(), made.len(), t.elapsed().as_secs_f64(), log.join("; "));
                    beads.extend(made);
                }
                Err(why) => {
                    println!("PROBE CUT {case} run {k} ({} roots, {shape}): FAIL {why} [{:.3}s] {}", run.len(), t.elapsed().as_secs_f64(), log.join("; "));
                    // root by root: which edge the tool or the cut stops at
                    for r in run.iter().filter(|_| run.len() > 1) {
                        let (mut log, t) = (Vec::new(), Instant::now());
                        match cut_bead(bodies, std::slice::from_ref(r), false, &cut_by, leg, &mut log) {
                            Ok(made) => {
                                println!("PROBE CUT {case} run {k} edge {} alone: {} beads [{:.3}s] {}", r.edge, made.len(), t.elapsed().as_secs_f64(), log.join("; "));
                                beads.extend(made);
                            }
                            Err(why) => println!("PROBE CUT {case} run {k} edge {} alone: FAIL {why} [{:.3}s] {}", r.edge, t.elapsed().as_secs_f64(), log.join("; ")),
                        }
                    }
                }
            }
        }
        println!("PROBE CUT {case}: {} beads in all [{:.3}s]", beads.len(), whole.elapsed().as_secs_f64());
        if beads.is_empty() {
            continue;
        }
        // each bead: its size, and how deep it lies in each part (its mesh's points and its
        // triangles' middles, as round 55 measured the lofted ones)
        for (i, bead) in beads.iter().enumerate() {
            let vol = bead.volume_at(1e-3).unwrap_or(f64::NAN);
            let depth = |part: usize| -> String {
                let Ok(mesh) = bead.mesh(&solidcraft_kernel::MeshTolerance::chord(0.02)) else { return "no mesh".into() };
                let corners: Vec<[f64; 3]> = mesh.positions.iter().map(|v| [v.x, v.y, v.z]).collect();
                let mut points = corners.clone();
                points.extend(mesh.triangles.iter().map(|t| {
                    let [p, q, r] = t.map(|k| corners[k as usize]);
                    [0, 1, 2].map(|k| (p[k] + q[k] + r[k]) / 3.0)
                }));
                let faces: Vec<usize> = (0..bodies[part].face_count()).collect();
                let step = (points.len() / 1500).max(1);
                let deepest = points
                    .iter()
                    .step_by(step)
                    .filter(|&&x| matches!(bodies[part].classify_point(x.into()), Ok(PointClass::Inside)))
                    .filter_map(|&x| bodies[part].closest_to_point(&faces, &[], x).ok().flatten().map(|c| c.distance))
                    .fold(0.0, f64::max);
                format!("{deepest:.3}")
            };
            let deep: Vec<String> = cut_by.iter().map(|&p| format!("part {p} {}", depth(p))).collect();
            println!("PROBE CUTBEAD {case} {i}: {} faces, {} edges, vol {vol:.1}, deepest in {}", bead.face_count(), bead.edge_count(), deep.join(", "));
        }
        // the beads, and the parts cut to a box 20 mm round them, as contact_beads_pictured writes them
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for bead in &beads {
            if let Ok(bb) = bead.exact_bounds() {
                for (k, (l, h)) in [(bb.min.x, bb.max.x), (bb.min.y, bb.max.y), (bb.min.z, bb.max.z)].into_iter().enumerate() {
                    lo[k] = lo[k].min(l - 20.0);
                    hi[k] = hi[k].max(h + 20.0);
                }
            }
        }
        let window = box_solid(lo.into(), hi.into()).unwrap();
        let parts: Vec<Body> = cut_by.iter().filter_map(|&part| boolean(&bodies[part], &window, BoolOp::Intersect).ok().flatten()).collect();
        let part_faces: usize = parts.iter().map(Body::face_count).sum();
        let bead_faces: usize = beads.iter().map(Body::face_count).sum();
        let numbers = |from: usize| (from..from + bead_faces).map(|f| f.to_string()).collect::<Vec<_>>().join(",");
        if let Ok(Some(only)) = solidcraft_kernel::ops::join_pieces(beads.clone()) {
            only.smlib().unwrap().write(&out.join(format!("{case}-beads.smb")), false).unwrap();
            std::fs::write(out.join(format!("{case}-beads.hl")), numbers(0)).unwrap();
        }
        let Ok(Some(scene)) = solidcraft_kernel::ops::join_pieces(parts.into_iter().chain(beads.iter().cloned()).collect()) else {
            println!("PROBE CUT {case}: the scene did not join");
            continue;
        };
        scene.smlib().unwrap().write(&out.join(format!("{case}.smb")), false).unwrap();
        std::fs::write(out.join(format!("{case}.hl")), numbers(part_faces)).unwrap();
        std::fs::write(out.join(format!("{case}.st")), (0..part_faces).map(|f| f.to_string()).collect::<Vec<_>>().join(",")).unwrap();
        println!("PROBE CUT {case}: wrote, {bead_faces} bead faces");
    }
}

/// Round 63 (chat-briefs\pg-test-frame-7.md): one case welded All around with the bounded-solid
/// builder (`weld_solids`): through `build_weld` as the app runs it (cold), then `weld_solids`
/// itself again (warm, with each step's time), and the lofted beads (`contact_fillets`) as the
/// preview's time. Per bead: lumps, faces, volume, how much of it lies in each part (an
/// intersection), how much of the run its toes and root touch it, the throat by ray; sections
/// across the run where the face under the root turns from flat to round. Writes the scene,
/// the beads alone and the sections to `out`.
fn solid_case(case: &str, named: &[(&str, &Body)], out: &std::path::Path, app: bool) {
    use solidcraft_doc::weld_contact::{ContactEdge, contact_fillets, weld_solids};
    use solidcraft_doc::weld_fillet::{FilletFace, FilletSize};
    use solidcraft_kernel::bead::End;
    use solidcraft_kernel::{BoolOp, boolean, box_solid};
    let refs: Vec<&Body> = named.iter().map(|(_, b)| *b).collect();
    // the resting part is the first; the edges of it lying on any of the others
    let edges: Vec<ContactEdge> = refs[0]
        .edge_faces_and_points()
        .iter()
        .enumerate()
        .filter_map(|(e, (_, pts))| {
            let pts: Vec<[f64; 3]> = pts.iter().map(|p| [p.x, p.y, p.z]).collect();
            let m = if pts.len() == 2 { [0, 1, 2].map(|k| 0.5 * (pts[0][k] + pts[1][k])) } else { *pts.get(pts.len() / 2)? };
            (1..refs.len()).find_map(|on| {
                let faces: Vec<usize> = (0..refs[on].face_count()).collect();
                let c = refs[on].closest_to_point(&faces, &[], m).ok().flatten()?;
                (c.distance < 0.05).then_some((ContactEdge { part: 0, edge: e, on }, m))
            })
        })
        .map(|(e, _)| e)
        .collect();
    let size = FilletSize::Throat(3.0);
    // the app's way: one edge picked, All around
    if app && let Some(first) = edges.first() {
        let read = refs[0].edge_faces_and_points();
        let Some(pts) = read.get(first.edge).map(|(_, pts)| pts.iter().map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>()) else { return };
        let Some(&m) = pts.get(pts.len() / 2) else { return };
        let m = if pts.len() == 2 { [0, 1, 2].map(|k| 0.5 * (pts[0][k] + pts[1][k])) } else { m };
        let mut s = template("fillet");
        s.all_around = true;
        s.picks.insert("line".into(), vec![WeldPick { point: None, edge: Some(m), face: None, body: Some(named[0].0.to_owned()), index: Some(first.edge) }]);
        let t = Instant::now();
        let got = build_weld(&s, named);
        let secs = t.elapsed().as_secs_f64();
        match got {
            Ok(w) => println!(
                "PROBE SOLID {case}: build_weld cold [{secs:.3}s] {} bodies, vol {:.1}, notices {:?}",
                w.bodies.len(),
                w.bodies.iter().filter_map(|b| b.volume_at(1e-3)).sum::<f64>(),
                w.notices
            ),
            Err(e) => println!("PROBE SOLID {case}: build_weld cold FAIL [{secs:.3}s] {e}"),
        }
    }
    let t = Instant::now();
    let preview = contact_fillets(&refs, &edges, size, FilletFace::Flat, true, End::Square);
    println!("PROBE SOLID {case}: preview (lofts) [{:.3}s] {} beads", t.elapsed().as_secs_f64(), preview.as_ref().map_or(0, |m| m.beads.len()));
    let t = Instant::now();
    let made = match weld_solids(&refs, &edges, size, FilletFace::Flat, true, End::Square) {
        Ok(made) => made,
        Err(why) => {
            println!("PROBE SOLID {case}: {} edges, FAIL [{:.3}s] {why}", edges.len(), t.elapsed().as_secs_f64());
            return;
        }
    };
    let secs = t.elapsed().as_secs_f64();
    println!("PROBE SOLID {case}: {} edges, {} beads, share {:.2}, final warm [{secs:.3}s]", edges.len(), made.beads.len(), made.share);
    for line in &made.log {
        println!("PROBE STEP {case}: {line}");
    }
    for why in &made.fell_back {
        println!("PROBE LOFTED {case}: {why}");
    }
    for why in &made.left_out {
        println!("PROBE LEFT {case}: {why}");
    }
    for (i, bead) in made.beads.iter().enumerate() {
        let vol = bead.volume_at(1e-3).unwrap_or(f64::NAN);
        let lumps = bead.lumps().map_or(0, |l| l.len());
        let all: Vec<usize> = (0..bead.face_count()).collect();
        let t = Instant::now();
        let inside: Vec<String> = (1..refs.len())
            .chain([0])
            .map(|p| match boolean(bead, refs[p], BoolOp::Intersect) {
                Ok(None) => format!("{} 0", named[p].0),
                Ok(Some(c)) => format!("{} {:.4}", named[p].0, c.volume_at(1e-3).unwrap_or(f64::NAN)),
                Err(e) => format!("{} failed ({e})", named[p].0),
            })
            .collect();
        let interference = t.elapsed().as_secs_f64();
        let Some(sections) = made.laid.get(i) else { continue };
        // the toes and the root on the bead's surface, section by section
        let touches = |x: [f64; 3]| bead.closest_to_point(&all, &[], x).ok().flatten().is_some_and(|c| c.distance < 0.05);
        let n = sections.len().max(1);
        let [root, below, wall] = [0, 1, 2].map(|c| sections.iter().filter(|s| touches(s[c])).count());
        // the throat: from the root square to the chord between the toes (the way to their middle)
        let mut throats: Vec<f64> = sections
            .iter()
            .filter_map(|&[p, a, b]| {
                let mid = [0, 1, 2].map(|k| 0.5 * (a[k] + b[k]) - p[k]);
                let l = dot(mid, mid).sqrt();
                (l > 1e-9).then(|| mid.map(|v| v / l)).and_then(|d| {
                    let from = [0, 1, 2].map(|k| p[k] - 0.3 * d[k]);
                    bead.face_hits_by_ray(from, d).ok()?.into_iter().map(|h| h.distance - 0.3).filter(|&x| x > 0.05).reduce(f64::max)
                })
            })
            .collect();
        throats.sort_by(f64::total_cmp);
        let q = |f: f64| throats.get(((throats.len() as f64 - 1.0) * f).round().max(0.0) as usize).copied().unwrap_or(f64::NAN);
        println!(
            "PROBE SOLIDBEAD {case} {i}: {lumps} lumps, {} faces, {} edges, vol {vol:.1}; inside {} [{interference:.1}s]; touching: root {root}/{n}, toe below {below}/{n}, toe up the wall {wall}/{n}; throat min {:.2} median {:.2} max {:.2} (asked 3, {} rays)",
            bead.face_count(),
            bead.edge_count(),
            inside.join(", "),
            q(0.0),
            q(0.5),
            q(1.0),
            throats.len()
        );
    }
    let beads = &made.beads;
    // the parts cut to a box 20 mm round the beads, and the beads, as one body of several pieces
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for bead in beads {
        if let Ok(bb) = bead.exact_bounds() {
            for (k, (l, h)) in [(bb.min.x, bb.max.x), (bb.min.y, bb.max.y), (bb.min.z, bb.max.z)].into_iter().enumerate() {
                lo[k] = lo[k].min(l - 20.0);
                hi[k] = hi[k].max(h + 20.0);
            }
        }
    }
    let Ok(window) = box_solid(lo.into(), hi.into()) else { return };
    let parts: Vec<Body> = refs.iter().filter_map(|part| boolean(part, &window, BoolOp::Intersect).ok().flatten()).collect();
    let part_faces: usize = parts.iter().map(Body::face_count).sum();
    let bead_faces: usize = beads.iter().map(Body::face_count).sum();
    let numbers = |from: usize, count: usize| (from..from + count).map(|f| f.to_string()).collect::<Vec<_>>().join(",");
    if let Ok(Some(only)) = solidcraft_kernel::ops::join_pieces(beads.clone()) {
        only.smlib().unwrap().write(&out.join(format!("{case}-beads.smb")), false).unwrap();
        std::fs::write(out.join(format!("{case}-beads.hl")), numbers(0, bead_faces)).unwrap();
    }
    let Ok(Some(scene)) = solidcraft_kernel::ops::join_pieces(parts.iter().cloned().chain(beads.iter().cloned()).collect()) else {
        println!("PROBE SOLID {case}: the scene did not join");
        return;
    };
    scene.smlib().unwrap().write(&out.join(format!("{case}.smb")), false).unwrap();
    std::fs::write(out.join(format!("{case}.hl")), numbers(part_faces, bead_faces)).unwrap();
    std::fs::write(out.join(format!("{case}.st")), numbers(0, part_faces)).unwrap();
    // sections: where the face under the root turns from flat to round (or back), and 3 mm
    // before and after, each cut square to the axis the root runs most along there, seen from
    // the cut side
    let roots: Vec<([f64; 3], [f64; 3])> = made.laid.iter().flat_map(|s| s.iter().map(|t| (t[0], t[1]))).collect();
    let flat_under = |p: [f64; 3]| {
        (1..refs.len()).find_map(|k| refs[k].face_within(p.into(), 0.05).ok().flatten().map(|f| refs[k].planar_face(f).is_some()))
    };
    let turn_at = roots.windows(2).position(|w| matches!((flat_under(w[0].0), flat_under(w[1].0)), (Some(a), Some(b)) if a != b));
    let Some(k) = turn_at else {
        println!("PROBE SOLID {case}: no flat-to-round turn under the root, sections left out");
        return;
    };
    let along = |from: usize, d: f64| -> usize {
        let (mut i, mut gone) = (from, 0.0);
        let step: isize = if d < 0.0 { -1 } else { 1 };
        while gone < d.abs() {
            let j = i as isize + step;
            if j < 0 || j as usize >= roots.len() {
                break;
            }
            let (a, b) = (roots[i].0, roots[j as usize].0);
            gone += dot(sub(b, a), sub(b, a)).sqrt();
            i = j as usize;
        }
        i
    };
    for (name, at) in [("before", along(k, -3.0)), ("at", k + 1), ("after", along(k + 1, 3.0))] {
        let p = roots[at].0;
        let next = roots[(at + 1).min(roots.len() - 1)].0;
        let prev = roots[at.saturating_sub(1)].0;
        let t = sub(next, prev);
        let axis = (0..3).max_by(|&a, &b| t[a].abs().total_cmp(&t[b].abs())).unwrap_or(0);
        let (mut a, b) = (lo, hi);
        a[axis] = p[axis];
        let Ok(half) = box_solid(a.into(), b.into()) else { continue };
        let cut: Vec<Body> = parts.iter().chain(beads.iter()).filter_map(|x| boolean(x, &half, BoolOp::Intersect).ok().flatten()).collect();
        let n_parts = parts.iter().filter_map(|x| boolean(x, &half, BoolOp::Intersect).ok().flatten()).map(|x| x.face_count()).sum::<usize>();
        let total: usize = cut.iter().map(Body::face_count).sum();
        let Ok(Some(section)) = solidcraft_kernel::ops::join_pieces(cut) else { continue };
        let stem = format!("{case}-sec-{name}");
        section.smlib().unwrap().write(&out.join(format!("{stem}.smb")), false).unwrap();
        std::fs::write(out.join(format!("{stem}.hl")), numbers(n_parts, total - n_parts)).unwrap();
        // eye on the cut side: solidcore-diag's eye is (-sin az cos el, -cos az cos el, -sin el)
        let view = match axis {
            0 => "90,0",
            1 => "0,0",
            _ => "0,90",
        };
        std::fs::write(out.join(format!("{stem}.views")), view).unwrap();
        println!("PROBE SECTION {case} {name}: root {p:.2?}, cut square to axis {axis}");
    }
    println!("PROBE SOLID {case}: wrote, {bead_faces} bead faces");
}

/// The same four Test_Frame joints and two references used in the round 63 and 64 pictures.
fn visit_solid_cases(mut visit: impl FnMut(&str, &[(&str, &Body)])) {
    use solidcraft_kernel::{BoolOp, boolean, box_solid, cylinder};
    let path = std::env::var("TEST_FRAME").unwrap_or_else(|_| r"C:\Users\Alexander\Downloads\Test_Frame.sc".into());
    let file = solidcraft_io::read_design_file_once(&path, None::<fn(solidcraft_io::DesignPreview)>, false).unwrap_or_else(|e| panic!("{path}: {e}"));
    let model = file.model.or(file.stale).expect("Test_Frame keeps no model cache: open and save it once");
    let bodies = &model.bodies;
    let names = body_names(&model.records, bodies.len());
    let by_name = |n: &str| names.iter().position(|m| m == n).unwrap_or_else(|| panic!("no part {n}"));
    let cases: [(&str, &[&str]); 4] = [
        ("post-top-on-tube", &["Round Tube 38x1", "Rect Tube 40x40x3 (5)", "Rect Tube 40x40x3"]),
        ("tube-corner-on-tube", &["Rect Tube 40x40x3", "Rect Tube 40x40x3 (5)"]),
        ("long-run-18-on-10", &["Rect Tube 40x40x3 (18)", "Rect Tube 40x40x3 (10)"]),
        ("top-rail-mitre", &["Rect Tube 40x40x3 (7)", "Rect Tube 40x40x3 (8)"]),
    ];
    for (case, parts) in cases {
        let named: Vec<(&str, &Body)> = parts.iter().map(|&n| (n, &bodies[by_name(n)])).collect();
        visit(case, &named);
    }
    // a straight reference: a plate 10 thick, an upright 10 by 60 on it (its exact prism through
    // build_weld, which keeps flat corners for the exact builder: legs 4.24, 9 mm² a mm)
    let plate = box_solid([-50.0, -20.0, 0.0].into(), [50.0, 80.0, 10.0].into()).unwrap();
    let upright = box_solid([-5.0, 0.0, 10.0].into(), [5.0, 60.0, 60.0].into()).unwrap();
    visit("straight-reference", &[("Upright", &upright), ("Plate", &plate)]);
    // a round bar 30 across standing at 30° on the plate: the corner opens from 60° to 120° round it
    let (s, c) = (30f64.to_radians().sin(), 30f64.to_radians().cos());
    let bar = cylinder([-10.0, 30.0, -20.0].into(), [s, 0.0, c].into(), 15.0, 90.0).unwrap();
    let below = box_solid([-200.0, -200.0, -100.0].into(), [200.0, 200.0, 10.0].into()).unwrap();
    let bar = boolean(&bar, &below, BoolOp::Cut).unwrap().expect("the bar above the plate");
    let wide = box_solid([-60.0, -30.0, 0.0].into(), [80.0, 90.0, 10.0].into()).unwrap();
    visit("slanted-bar", &[("Bar", &bar), ("Plate", &wide)]);
}

/// Round 63's direct-builder comparison.
#[test]
#[ignore = "local probe: needs Test_Frame.sc"]
fn solid_beads_pictured() {
    let out = std::path::PathBuf::from(std::env::var("PROBE_OUT").expect("PROBE_OUT: where the pictures' bodies go"));
    std::fs::create_dir_all(&out).unwrap();
    let whole = Instant::now();
    visit_solid_cases(|case, parts| solid_case(case, parts, &out, true));
    println!("PROBE SOLID all cases [{:.1}s]", whole.elapsed().as_secs_f64());
}

struct AppContact {
    edge: solidcraft_doc::weld_contact::ContactEdge,
    point: [f64; 3],
    curved: bool,
    length: f64,
}

/// Contact candidates on the resting piece. Each point comes from the actual edge curve.
fn app_contacts(parts: &[(&str, &Body)]) -> Vec<AppContact> {
    let body = parts[0].1;
    (0..body.edge_count())
        .filter_map(|edge| {
            let curve = body.edge_curve(edge)?;
            let [a, b] = curve.interval();
            let points: Vec<_> = (0..=4).map(|i| curve.point(a + (b - a) * f64::from(i) / 4.0)).collect::<Option<_>>()?;
            let support = |p| {
                parts.iter().enumerate().skip(1).filter_map(|(on, (_, part))| {
                    part.face_and_dist_at(p, 0.05).map(|(distance, face)| (distance, on, face))
                }).min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
            };
            let (_, on, face) = support(points[2])?;
            let shoulders = [support(points[1]), support(points[3])];
            if shoulders.iter().all(Option::is_none) { return None; }
            let curved = parts[on].1.planar_face(face).is_none();
            let crosses = shoulders.into_iter().flatten().any(|(_, part, f)| (part, f) != (on, face));
            let curved_wall = matches!(curve.kind(), solidcraft_kernel::EdgeCurveKind::Line)
                && body.topology().edge_faces(edge).iter().any(|&f| body.planar_face(f).is_none());
            let length = points
                .windows(2)
                .map(|p| {
                    let step = sub([p[1].x, p[1].y, p[1].z], [p[0].x, p[0].y, p[0].z]);
                    dot(step, step).sqrt()
                })
                .sum::<f64>();
            let p = points[2];
            Some(AppContact {
                edge: solidcraft_doc::weld_contact::ContactEdge { part: 0, edge, on },
                point: [p.x, p.y, p.z],
                curved: curved || crosses || curved_wall || !matches!(curve.kind(), solidcraft_kernel::EdgeCurveKind::Line),
                length,
            })
        })
        .collect()
}

fn app_ring(case: &str, parts: &[(&str, &Body)], contacts: &[AppContact], beads: &[Body], lumps: usize) -> bool {
    let parents: Vec<_> = parts.iter().map(|(_, part)| *part).collect();
    let edges: Vec<_> = contacts.iter().map(|c| c.edge).collect();
    let (runs, _) = solidcraft_doc::weld_contact::contact_roots(&parents, &edges, true);
    let mut samples = 0;
    let mut touched = 0;
    let mut closed = 0;
    for (run, is_closed) in runs {
        closed += usize::from(is_closed);
        for root in run {
            let Some(curve) = parents[root.rest].edge_curve(root.edge) else {
                continue;
            };
            let [a, b] = curve.interval();
            for i in 1..8 {
                samples += 1;
                let Some(p) = curve.point(a + (b - a) * f64::from(i) / 8.0) else { continue };
                touched += usize::from(beads.iter().any(|b| b.nearest_face(p).is_some_and(|(d, _)| d <= 0.05)));
            }
        }
    }
    println!("PROBE APP_RING {case}: {closed} closed outside roots, {lumps} returned lumps, {touched}/{samples} exact root points on app weld");
    closed == 1 && lumps == 1 && samples > 0 && touched == samples
}

fn write_app_beads(case: &str, parts: &[(&str, &Body)], beads: &[Body], seed: [f64; 3], out: &std::path::Path) -> Result<(), String> {
    use solidcraft_kernel::{BoolOp, boolean, box_solid, ops::join_pieces};
    let write = |name: &str, pieces, donors: usize, n: usize| {
        let scene = join_pieces(pieces).map_err(|e| e.to_string())?.ok_or("no bodies to render")?;
        scene.smlib().map_err(|e| e.to_string())?.write(&out.join(format!("{name}.smb")), false).map_err(|e| e.to_string())?;
        let indices = |start, end| (start..end).map(|i: usize| i.to_string()).collect::<Vec<_>>().join(",");
        std::fs::write(out.join(format!("{name}.hl")), indices(donors, donors + n)).map_err(|e| e.to_string())?;
        std::fs::write(out.join(format!("{name}.st")), indices(0, donors)).map_err(|e| e.to_string())
    };
    let n: usize = beads.iter().map(Body::face_count).sum();
    if !beads.is_empty() {
        write(&format!("{case}-beads"), beads.to_vec(), 0, n)?;
    }

    // Clip only the display copies. A refused weld gets the real parts around its pick.
    let (mut lo, mut hi) = (seed, seed);
    for bead in beads {
        let b = bead.exact_bounds().map_err(|err| err.to_string())?;
        for (i, (a, b)) in [(b.min.x, b.max.x), (b.min.y, b.max.y), (b.min.z, b.max.z)].into_iter().enumerate() {
            lo[i] = lo[i].min(a);
            hi[i] = hi[i].max(b);
        }
    }
    let window = box_solid(lo.map(|x| x - 20.0).into(), hi.map(|x| x + 20.0).into()).map_err(|err| err.to_string())?;
    let mut scene = Vec::new();
    for (name, part) in parts {
        match boolean(part, &window, BoolOp::Intersect) {
            Ok(Some(clipped)) => scene.push(clipped),
            Ok(None) => {}
            Err(err) => {
                println!("PROBE APP_DIAG {case}: display clip failed on {name}: {err}");
                scene.push((*part).clone());
            }
        }
    }
    let n_parts = scene.iter().map(Body::face_count).sum();
    scene.extend_from_slice(beads);
    if beads.is_empty() { write(&format!("{case}-refused"), scene, n_parts, n) } else { write(case, scene, n_parts, n) }
}

/// Shaded views of the actual kernel meshes. The CAD edge list is deliberately
/// separate from the triangles and is not stroked over the welded surfaces.
fn frame_shaded_views(
    out: &std::path::Path, name: &str, parts: &[(&str, &Body)], beads: &[Body],
    cameras: &mut std::collections::BTreeMap<String, ([f64; 3], f64)>,
    groups: &[std::ops::Range<usize>],
) -> Result<(), String> {
    let view_case = name.strip_suffix("-2mm").unwrap_or(name);
    let post = name.starts_with("post-");
    let mut geometry = Vec::new();
    for (body, weld) in beads.iter().map(|b| (b, true)).chain(parts.iter().map(|&(_, b)| (b, false))) {
        let tol = if weld { 0.008 } else { 0.02 };
        let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(tol)).map_err(|e| e.to_string())?;
        if mesh.triangles.is_empty() || mesh.normals.len() != mesh.positions.len() {
            return Err("display mesh has no triangles or incomplete normals".into());
        }
        geometry.push((mesh, weld));
    }
    let (az, el) = if post { (-90., -24.) } else if name.starts_with("mitre") { (-48., -27.) }
        else if name.starts_with("corner") { (45., -27.) } else if name.starts_with("brace16") { (-63., -27.) } else { (112., 25.) };
    let mut views: Vec<(&str, f64, f64, bool, Option<([f64; 3], f64)>)> =
        vec![("joint", az, el, false, None), ("isolated", az, el, true, None)];
    if post {
        views.push(("plan", -90., -82., true, None));
        views.push(("shoulder", 180., -21., true, Some(([80.5, 181.82431555, 19.], 42.))));
        views.push(("handoff", 0., -21., true, Some(([80.5, 143.82431555, 21.], 42.))));
        if matches!(view_case, "post-edge" | "post-convex" | "post-concave") {
            views.push(("left-transfer", 0., -21., true, Some(([66.5, 148.82431555, 21.], 16.))));
            views.push(("right-transfer", 0., -21., true, Some(([94.5, 148.82431555, 21.], 16.))));
        }
        if matches!(view_case, "post-edge" | "post-faces" | "post-convex" | "post-concave") {
            views.push(("rail-end", -90., -22., false, Some(([99.5, 162.82431555, 22.], 32.))));
            views.push(("rail-detail", -90., -38., true, Some(([99.5, 162.82431555, 22.], 26.))));
        }
    } else if name.starts_with("mitre") {
        views.push(("tip", -72., -18., true, Some(([-568., 145., 456.], 22.))));
    } else if name.starts_with("corner") {
        views.push(("tip", 45., -18., true, Some(([63., 145., 16.], 22.))));
    }
    let outlines = std::env::var_os("PG_SHADED_EDGES").is_some().then(|| {
        geometry.iter().map(|(mesh, weld)| {
            if *weld { solidcraft_doc::weld_contact::shaded_bead_edges(mesh) }
            else { (0..mesh.edges.len()).map(|i| mesh.shaded_edge_visible(i)).collect() }
        }).collect::<Vec<Vec<bool>>>()
    });
    // Choose the line of sight by coarse depth coverage. Only the best
    // assembled view is shaded at output resolution and saved.
    let proof = name.starts_with("proof-");
    if proof {
        views.clear();
        let (azimuth, elevation) = match name {
            "proof-upper" => (143.0, 23.0),
            "proof-corner" => (-38.0, -27.0),
            _ => (-53.0, -27.0),
        };
        for da in [0.0, -25.0, 25.0, -52.0, 52.0, -91.0, 91.0, 180.0] {
            for el in [elevation, -elevation, elevation * 0.45] {
                views.push(("joint", azimuth + da, el, false, None));
            }
        }
    }
    let mut best = (0_usize, 0_usize, 0_usize);
    for pass in 0..views.len() + usize::from(proof) {
        let scout = proof && pass < views.len();
        let (label, az, el, isolated, focus) = views[if proof && !scout { best.2 } else { pass }];
        let (sa, ca) = az.to_radians().sin_cos();
        let (se, ce) = el.to_radians().sin_cos();
        let project = |[x,y,z]: [f64; 3]| {
            let d = sa*x + ca*y;
            [ca*x - sa*y, se*d - ce*z, ce*d + se*z]
        };
        let (width_px,height_px): (usize,usize) = if scout { (360,240) } else { (2400,1600) };
        let (centre, scale) = if let Some((at, width)) = focus {
            (project(at), width_px as f64 / width)
        } else {
            let mut lo = [f64::INFINITY; 2];
            let mut hi = [f64::NEG_INFINITY; 2];
            for (mesh, weld) in &geometry {
                if !*weld { continue; }
                for v in &mesh.positions {
                    let q = project([v.x, v.y, v.z]);
                    for k in 0..2 { lo[k] = lo[k].min(q[k]); hi[k] = hi[k].max(q[k]); }
                }
            }
            let factor = if proof { 0.77 } else if isolated { 0.9 } else { 0.73 };
            ([(lo[0]+hi[0])*0.5, (lo[1]+hi[1])*0.5, 0.],
                (factor * (width_px as f64/(hi[0]-lo[0])).min(height_px as f64/(hi[1]-lo[1]))).min(if proof { width_px as f64/108.0 } else { f64::INFINITY }))
        };
        // The small bead must not grow on screen because its bounds shrink.
        let (centre, scale) = if proof { (centre, scale) } else { *cameras.entry(label.to_owned()).or_insert((centre, scale)) };
        let mut owners = if proof { vec![usize::MAX; width_px*height_px] } else { vec![] };
        let mut depth = vec![f64::INFINITY; width_px*height_px];
        let mut pixels = vec![[248u8,249,250]; width_px*height_px];
        for (body_index, (mesh, weld)) in geometry.iter().enumerate() {
            if isolated && !*weld { continue; }
            let pts: Vec<_> = mesh.positions.iter().zip(&mesh.normals).map(|(p,n)| {
                let [x,y,z] = project([p.x,p.y,p.z]);
                let [nx,ny,nz] = project([n.x,n.y,n.z]);
                let diffuse = (-0.38*nx - 0.63*ny - 0.67*nz).max(0.);
                let gloss = (-0.2*nx - 0.34*ny - 0.919*nz).clamp(0.,1.).powi(32);
                [(x-centre[0])*scale+width_px as f64*0.5, (y-centre[1])*scale+height_px as f64*0.5, z, 0.47+0.53*diffuse, gloss]
            }).collect();
            let base = if *weld { [28., 131., 211.] } else { [193., 201., 210.] };
            for tri in &mesh.triangles {
                let [a,b,c] = tri.map(|i| pts[i as usize]);
                let area = (b[0]-a[0])*(c[1]-a[1])-(c[0]-a[0])*(b[1]-a[1]);
                if area.abs() < 1e-10 { continue; }
                let extent = |k: usize, n: usize| {
                    let l = a[k].min(b[k]).min(c[k]).floor().clamp(0., n as f64) as usize;
                    let h = a[k].max(b[k]).max(c[k]).ceil().clamp(0., n as f64) as usize;
                    l..h
                };
                let xs = extent(0,width_px);
                for y in extent(1,height_px) {
                    for x in xs.clone() {
                        let (u,v) = (x as f64+0.5-a[0], y as f64+0.5-a[1]);
                        let s = (u*(c[1]-a[1])-v*(c[0]-a[0]))/area;
                        let t = (v*(b[0]-a[0])-u*(b[1]-a[1]))/area;
                        if s < 0. || t < 0. || s+t > 1. { continue; }
                        let interp = |k: usize| a[k]*(1.-s-t)+s*b[k]+t*c[k];
                        let i = y*width_px+x;
                        let z = interp(2);
                        if z >= depth[i] { continue; }
                        depth[i] = z;
                        if proof { owners[i] = body_index; }
                        pixels[i] = base.map(|channel| (channel*interp(3)+37.*interp(4)).clamp(0.,255.) as u8);
                    }
                }
            }
        }
        if proof {
            let mut counts = vec![0_usize; beads.len()];
            for id in owners {
                if let Some(n) = counts.get_mut(id) { *n += 1; }
            }
            // A complete wrap has surfaces behind the stock. Maximize the
            // least visible joint/profile, including both lower assemblies.
            let least = groups.iter().map(|g| counts[g.clone()].iter().sum::<usize>()).min().unwrap_or(0);
            let sum = counts.iter().sum::<usize>();
            if scout {
                if (least, sum) > (best.0, best.1) { best = (least, sum, pass); }
                continue;
            }
            println!("FRAME {name} visible samples {counts:?}, camera {az:.1}/{el:.1}");
            if least < 40 { return Err("a joint or profile is hidden in this assembly".into()); }
        }
        // Draw visible model edges after every body has populated depth.
        // Rasterize at twice the output resolution just like the shading.
        if let Some(flags) = &outlines {
            let screen = |p: &solidcraft_kernel::api::Vec3| {
                let [x, y, z] = project([p.x, p.y, p.z]);
                [(x-centre[0])*scale+width_px as f64*0.5, (y-centre[1])*scale+height_px as f64*0.5, z]
            };
            for ((mesh, weld), visible) in geometry.iter().zip(flags) {
                if isolated && !*weld { continue; }
                for (line, &show) in mesh.edges.iter().zip(visible) {
                    if !show { continue; }
                    for pair in line.windows(2) {
                        let (a, b) = (screen(&pair[0]), screen(&pair[1]));
                        let (dx, dy) = (b[0]-a[0], b[1]-a[1]);
                        let len = dx.hypot(dy);
                        if len < 1e-8 { continue; }
                        let mut lo = 0.0_f64;
                        let mut hi = 1.0_f64;
                        for (start, delta, bound) in [(a[0], dx, width_px as f64), (a[1], dy, height_px as f64)] {
                            if delta.abs() < 1e-10 {
                                if start < -2.0 || start > bound+2.0 { hi = -1.0; }
                                continue;
                            }
                            let (l, h) = ((-2.0-start)/delta, (bound+2.0-start)/delta);
                            lo = lo.max(l.min(h));
                            hi = hi.min(l.max(h));
                        }
                        if lo > hi { continue; }
                        let steps = ((hi-lo)*len*1.5).ceil().max(1.0) as usize;
                        for k in 0..=steps {
                            let u = lo + (hi-lo)*k as f64/steps as f64;
                            let (x, y, z) = (a[0]+u*dx, a[1]+u*dy, a[2]+u*(b[2]-a[2]));
                            for iy in y.floor() as i32-1..=y.floor() as i32+1 {
                                for ix in x.floor() as i32-1..=x.floor() as i32+1 {
                                    if ix < 0 || iy < 0 || ix >= width_px as i32 || iy >= height_px as i32 { continue; }
                                    if (ix as f64+0.5-x).hypot(iy as f64+0.5-y) > 1.25 { continue; }
                                    let i = iy as usize*width_px + ix as usize;
                                    if z <= depth[i] + 0.02 + 1.25/scale {
                                        pixels[i] = if *weld { [12, 38, 63] } else { [53, 65, 75] };
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut rgb = Vec::with_capacity(width_px*height_px*3/4);
        for y in (0..height_px).step_by(2) {
            for x in (0..width_px).step_by(2) {
                let i = y*width_px+x;
                for k in 0..3 {
                    let sum: u16 = [i,i+1,i+width_px,i+width_px+1].iter().map(|&j| u16::from(pixels[j][k])).sum();
                    rgb.push((sum/4) as u8);
                }
            }
        }
        let path = out.join(format!("{name}-{label}.png"));
        let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), (width_px/2) as u32, (height_px/2) as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgb).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
    }
    Ok(())
}

// A through seam can pass under the wall of a coped member. Prove that
// both flanks are seated against that same member and that it occupies
// the opening. A nearby cylinder, an empty bore, one touching flank or
// an uncertain query is never enough to excuse a missing weld.
fn sealed_contact(
    parts: &[(&str, &Body)], r: &solidcraft_doc::weld_contact::Root,
    q: solidcraft_kernel::api::Vec3,
) -> Option<usize> {
    let a = parts[r.rest].1.face_normal_at(r.wall,q).ok()??;
    let b = parts[r.below].1.face_normal_at(r.support_face,q).ok()??;
    let xyz = |p: solidcraft_kernel::api::Vec3| [p.x,p.y,p.z];
    let cosine = dot(xyz(a),xyz(b));
    if cosine.abs() > 0.999 { return None; }
    let v = a+b;
    let outward = v*(1.0/dot(xyz(v),xyz(v)).sqrt());
    let along = solidcraft_kernel::api::Vec3::from([
        a.y*b.z-a.z*b.y, a.z*b.x-a.x*b.z, a.x*b.y-a.y*b.x,
    ])*(0.05/(1.0-cosine*cosine).sqrt());
    parts.iter().enumerate().find_map(|(i,&(_,stock))| {
        if i == r.rest || i == r.below { return None; }
        let bounds = stock.exact_bounds().ok()?;
        if q.x < bounds.min.x-0.001 || q.y < bounds.min.y-0.001 || q.z < bounds.min.z-0.001
            || q.x > bounds.max.x+0.001 || q.y > bounds.max.y+0.001 || q.z > bounds.max.z+0.001 { return None; }
        let faces = stock.faces_within(q,0.05).ok()?;
        let opposed = |n| faces.iter().find_map(|&(f,d)| {
            if d > 0.001 { return None; }
            let m = stock.face_normal_at(f,q).ok()??;
            (dot(xyz(n),xyz(m)) < -0.999999).then_some(f)
        });
        let (left,right) = (opposed(a)?,opposed(b)?);
        if left == right { return None; }
        // A cope feathers down to zero at the flush tip. A fixed depth
        // can jump through its outer skin even with both flanks seated.
        // Stay inside half the distance to any other trimmed face. Keep
        // the full along-seam span so an open end cannot pass this check.
        let depth = faces.iter().filter(|&&(f,_)| f != left && f != right)
            .map(|&(_,d)| d*0.5).fold(0.05_f64,f64::min);
        if depth*0.5 <= 0.001 { return None; }
        let step = outward*depth;
        // The end of a cover is itself an exposed junction. Require
        // material on both approaches before counting a point as sealed.
        for p in [q+step*0.5,q+step,q+step*0.5-along,q+step*0.5+along] {
            if stock.classify_point(p).ok()? != solidcraft_kernel::PointClass::Inside
                || stock.face_within(p,0.001).ok()?.is_some() { return None; }
        }
        Some(i)
    })
}

#[test]
fn frame_sealed_contact_keeps_the_exposed_vertex() {
    use solidcraft_kernel::{api::Vec3, box_solid};
    let wall = box_solid([-2.0,-2.0,-2.0].into(),[0.0,2.0,2.0].into()).unwrap();
    let base = box_solid([0.0,-2.0,-2.0].into(),[2.0,0.0,2.0].into()).unwrap();
    let cover = box_solid([0.0,0.0,-1.0].into(),[2.0,2.0,1.0].into()).unwrap();
    let parts = [("wall",&wall),("base",&base),("cover",&cover)];
    let root = solidcraft_doc::weld_contact::Root {
        rest:0, below:1, edge:0, start:[0.0,0.0,-2.0], out:([0.0;3],[1.0,0.0,0.0]),
        wall:wall.face_within([0.0,1.0,0.0].into(),0.001).unwrap().unwrap(),
        support_face:base.face_within([1.0,0.0,0.0].into(),0.001).unwrap().unwrap(),
    };
    assert_eq!(sealed_contact(&parts,&root,Vec3::from([0.0;3])),Some(2));
    for z in [-1.5,-1.0,1.0,1.5] {
        assert_eq!(sealed_contact(&parts,&root,[0.0,0.0,z].into()),None);
    }
    // Both flanks seated, but a 0.05 mm bisector step exits the skin.
    let thin = box_solid([0.0,0.0,-1.0].into(),[0.024,0.024,1.0].into()).unwrap();
    let parts = [("wall",&wall),("base",&base),("thin",&thin)];
    assert_eq!(sealed_contact(&parts,&root,Vec3::from([0.0;3])),Some(2));
    for z in [-1.0,-0.98,0.98,1.0] {
        assert_eq!(sealed_contact(&parts,&root,[0.0,0.0,z].into()),None);
    }
    let gap = box_solid([0.0,0.003,-1.0].into(),[0.024,0.024,1.0].into()).unwrap();
    let parts = [("wall",&wall),("base",&base),("gap",&gap)];
    assert_eq!(sealed_contact(&parts,&root,Vec3::from([0.0;3])),None);
}

// Select the joint once. Inspect every member, including the rails and the
// post, and check the returned solids against the entire local root set.
fn proof_joint(
    parts: &[(&str, &Body)], anchor: [f64; 3], profile: &str, corner: bool,
    failures: &mut Vec<String>, beads: &mut Vec<Body>, visible: &mut Vec<std::ops::Range<usize>>,
) -> Result<(), String> {
    use solidcraft_doc::weld_build::fillet_joint_roots;
    let roots = fillet_joint_roots(parts, anchor, 85.0);
    if roots.is_empty() { return Err(format!("no exterior roots near {anchor:?}")); }
    let mut groups = std::collections::BTreeMap::<&str, Vec<WeldPick>>::new();
    let mut pairs = std::collections::BTreeSet::new();
    for r in &roots {
        let owner = parts[r.rest].0;
        let mode = if corner && owner.starts_with("Round Tube") { "standard" } else { profile };
        groups.entry(mode).or_default().push(WeldPick {
            body: Some(owner.into()), index: Some(r.edge), edge: Some(r.out.0), face: None, point: None,
        });
        pairs.insert((r.rest.min(r.below), r.rest.max(r.below)));
        println!("FRAME root {owner} edge {} on {} {mode} at {:.2?}", r.edge, parts[r.below].0, r.out.0);
    }
    // The first two members identify the brace and post at this end.
    // These checks are independent of how many roots discovery returns.
    for i in [0, 1] {
        if !pairs.iter().any(|&(a, b)| a == i && b >= 2 && parts[b].0.starts_with("Rect Tube")
            && !["(15)", "(16)", "(17)", "(18)"].iter().any(|suffix| parts[b].0.ends_with(*suffix))) {
            failures.push(format!("{} missing rail contact", parts[i].0));
        }
    }
    if !corner && !pairs.contains(&(0, 1)) { failures.push(format!("{} missing brace/post contact", parts[0].0)); }
    let start = beads.len();
    let mut group_failed = false;
    for (mode, picks) in groups {
        let mut settings = template("fillet");
        settings.face = mode.into();
        settings.all_around = true;
        if matches!(mode, "convex" | "concave") { settings.size.insert("h".into(), 1.0); }
        settings.picks.insert("line".into(), picks);
        let weld = match build_weld(&settings, parts) {
            Ok(weld) => weld,
            Err(e) => {
                failures.push(format!("{mode} at {anchor:?}: {e}"));
                group_failed = true;
                continue;
            }
        };
        println!("FRAME {mode} {} solids, notices {:?}", weld.bodies.len(), weld.notices);
        if corner && mode == "standard" && weld.bodies.len() != 1 {
            failures.push("post rim is split".into());
        }
        visible.push(beads.len()..beads.len() + weld.bodies.len());
        beads.extend(weld.bodies);
    }
    if group_failed { return Ok(()); }
    check_deposits(parts,anchor,&roots,&beads[start..],failures)
}

fn check_clearance(parts: &[(&str,&Body)], beads: &[Body], failures: &mut Vec<String>) -> Result<(),String> {
    if beads.is_empty() { return Err("empty junction".into()); }
    // Each body has its own probe buffer and worst penetration per member.
    // Collect in input order so the failure report stays deterministic.
    let checks = solidcraft_kernel::map_on_threads(beads, 4, |body| -> Result<Vec<String>,String> {
        let mut clashes = Vec::new();
        solidcraft_kernel::check_kept(body).map_err(|e| e.to_string())?;
        if !body.lumps().is_ok_and(|l| l.len() == 1)
            || !body.volume_at(1e-6).is_some_and(|v| v.is_finite() && v > 0.0) {
            return Err("invalid deposit".into());
        }
        // Check the interior of the exposed face as well as the vertices.
        // Mesh chords may cut a curved surface. Confirm suspected clashes
        // on the actual bead before reporting a penetration.
        let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.008)).map_err(|e| e.to_string())?;
        if mesh.triangles.is_empty() { return Err("empty weld mesh".into()); }
        let mut probes = Vec::new();
        for i in 0..body.topology().vertex_count() {
            probes.push(body.vertex_point(i).ok_or("missing bead vertex")?);
        }
        let exact = probes.len();
        probes.extend(mesh.triangles.iter().map(|t| {
            let [a,b,c] = t.map(|i| mesh.positions[i as usize]);
            (a+b+c)*(1.0/3.0)
        }));
        for &(name, stock) in parts {
            let bounds = stock.exact_bounds().map_err(|e| e.to_string())?;
            let mut worst = None;
            let mut depth = 0.01;
            // Preserve the original index across box rejection and batching.
            // Only mesh samples need projecting back onto the exact weld.
            let candidates: Vec<_> = probes.iter().enumerate().filter_map(|(i,q)| {
                (q.x >= bounds.min.x && q.x <= bounds.max.x && q.y >= bounds.min.y
                    && q.y <= bounds.max.y && q.z >= bounds.min.z && q.z <= bounds.max.z).then_some(i)
            }).collect();
            for ids in candidates.chunks(2048) {
                let points: Vec<_> = ids.iter().map(|&i| probes[i]).collect();
                let classes = stock.classify_points(&points).map_err(|e| e.to_string())?;
                let inside: Vec<_> = ids.iter().copied().zip(classes)
                    .filter_map(|(i,class)| (class==solidcraft_kernel::PointClass::Inside).then_some(i)).collect();
                let queries: Vec<_> = inside.iter().map(|&i| probes[i]).collect();
                let reach = depth;
                let near = stock.points_within_faces(&queries, reach).map_err(|e| e.to_string())?;
                for (index,on_surface) in inside.into_iter().zip(near) {
                    if on_surface { continue; }
                    let mut q = probes[index];
                    if depth > reach && stock.face_within(q,depth).map_err(|e| e.to_string())?.is_some() { continue; }
                    if index >= exact {
                        let (_, f) = body.nearest_face(q).ok_or("missing weld face")?;
                        q = body.closest_to_point(&[f], &[], [q.x,q.y,q.z]).map_err(|e| e.to_string())?
                            .ok_or("missing weld surface point")?.to.into();
                        if !matches!(stock.classify_point(q).map_err(|e| e.to_string())?, solidcraft_kernel::PointClass::Inside) { continue; }
                    }
                    let (d, _) = stock.nearest_face(q).ok_or("missing stock face")?;
                    if d > depth && !solidcraft_doc::weld_build::confirmed_exterior(stock,q).map_err(|e| e.to_string())? {
                        depth = d;
                        worst = Some(q);
                    }
                }
            }
            if let Some(q) = worst { clashes.push(format!("weld enters {name} by {depth:.4} mm at {q:.4?}")); }
        }
        println!("FRAME clearance {exact} vertices and {} face samples against {} members", mesh.triangles.len(), parts.len());
        Ok(clashes)
    });
    for result in checks {
        failures.extend(result.ok_or("clearance worker failed")??);
    }
    Ok(())
}

fn check_deposits(parts: &[(&str,&Body)], anchor: [f64;3], roots: &[solidcraft_doc::weld_contact::Root],
    beads: &[Body], failures: &mut Vec<String>) -> Result<(),String> {
    check_clearance(parts,beads,failures)?;
    // Keep the same exact 0.05 mm test, but avoid an unrestricted
    // nearest-face search on every remote bead for every root sample.
    let boxes = beads.iter().map(|body| body.exact_bounds().map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>,_>>()?;
    let covers = |id: usize, p: solidcraft_kernel::api::Vec3| {
        let b = &boxes[id];
        if p.x < b.min.x-0.05 || p.x > b.max.x+0.05
            || p.y < b.min.y-0.05 || p.y > b.max.y+0.05
            || p.z < b.min.z-0.05 || p.z > b.max.z+0.05 { return false; }
        beads[id].face_within(p,0.05).is_ok_and(|f| f.is_some())
            || matches!(beads[id].classify_point(p), Ok(solidcraft_kernel::PointClass::Inside))
    };
    let mut vertices: Vec<([f64; 3], Vec<usize>)> = Vec::new();
    let mut samples = 0;
    let mut sealed = 0;
    let mut missed = 0;
    let mut pairs = std::collections::BTreeSet::new();
    for r in roots {
        pairs.insert((r.rest.min(r.below),r.rest.max(r.below)));
        let curve = parts[r.rest].1.edge_curve(r.edge).ok_or("missing root curve")?;
        let [a,b] = curve.interval();
        // Include both vertices, even on very short shoulder transitions.
        for k in 0..=16 {
            let q = curve.point(a + (b-a)*f64::from(k)/16.0).ok_or("missing root point")?;
            if let Some(id) = sealed_contact(parts,r,q) {
                println!("FRAME sealed {} edge {} sample {k}/16 by {} at {q:.3?}", parts[r.rest].0,r.edge,parts[id].0);
                sealed += 1;
                continue;
            }
            samples += 1;
            if !(0..beads.len()).any(|id| covers(id,q)) {
                missed += 1;
                let nearest = beads.iter().filter_map(|body| body.nearest_face(q))
                    .map(|(d,_)| d).fold(f64::INFINITY,f64::min);
                failures.push(format!("{} edge {} sample {k}/16 at {q:.3?}, nearest bead {nearest:.5} mm", parts[r.rest].0, r.edge));
            }
            if k == 0 || k == 16 {
                // Two square caps can both touch a vertex while leaving a
                // notch. One solid must also cover the approaches at a fork.
                let f = if k == 0 { 0.02 } else { 0.98 };
                let approach = curve.point(a + (b-a)*f).ok_or("missing approach")?;
                let p = [q.x, q.y, q.z];
                let ids: Vec<_> = (0..beads.len()).filter(|&id| covers(id,q) && covers(id,approach)).collect();
                if let Some((_, common)) = vertices.iter_mut().find(|(v, _)| {
                    let delta = sub(*v, p);
                    dot(delta, delta) <= 0.05 * 0.05
                }) {
                    common.retain(|id| ids.contains(id));
                    if common.is_empty() { failures.push(format!("split junction at {p:.3?}")); }
                } else {
                    vertices.push((p, ids));
                }
            }
        }
    }
    if samples == 0 || samples+sealed != 17*roots.len() { return Err("incomplete seam accounting".into()); }
    println!("FRAME coverage {anchor:?} {} pairs, {} roots, {} solids, {missed}/{samples} exposed missed, {sealed} sealed",
        pairs.len(), roots.len(), beads.len());
    Ok(())
}

fn frame_part<'a>(names: &'a [String], bodies: &'a [Body], number: usize) -> (&'a str,&'a Body) {
        let (stock, suffix) = if (11..=14).contains(&number) { ("Round Tube 38x1", number-10) }
            else { ("Rect Tube 40x40x3", number) };
        let name = if suffix == 1 { stock.to_owned() } else { format!("{stock} ({suffix})") };
        let i = names.iter().position(|n| n == &name).expect("Test_Frame member");
        (names[i].as_str(), &bodies[i])
}

// Reproduce the two failed upper cuts with the same seven bodies and
// complete selection. Other deposits are absent, so only check the
// trims and clearance here. Coverage belongs to frame_three_joints.
#[test]
#[ignore = "local Test_Frame geometry, no pictures"]
fn frame_upper_crossing_trims() {
    use solidcraft_doc::weld_build::{fillet_joint_roots,probe_contact_trims};
    let total = Instant::now();
    let path = std::env::var("TEST_FRAME").unwrap();
    let file = solidcraft_io::read_design_file_once(&path,None::<fn(solidcraft_io::DesignPreview)>,false).unwrap();
    let model = file.model.or(file.stale).expect("missing Test_Frame geometry");
    let names = body_names(&model.records,model.bodies.len());
    let parts = [17,12,9,10,15,16,18].map(|id| frame_part(&names,&model.bodies,id));
    let roots = fillet_joint_roots(&parts,[80.5,-137.18,420.0],85.0);
    for seat in [0,1] {
        assert!(roots.iter().any(|r| r.rest==5 && r.below==seat),"missing brace 16 seat on {}",parts[seat].0);
    }
    let mut settings = template("fillet");
    settings.face = "concave".into();
    settings.size.insert("h".into(),1.0);
    settings.all_around = true;
    settings.picks.insert("line".into(),roots.iter().map(|r| WeldPick {
        body:Some(parts[r.rest].0.into()),index:Some(r.edge),edge:Some(r.out.0),face:None,point:None,
    }).collect());
    let start = Instant::now();
    let beads = probe_contact_trims(&settings,&parts,&[(0,26),(1,27)]).expect("upper brace and post trims");
    let exact = start.elapsed().as_secs_f64();
    println!("FRAME upper trims {exact:.5}s, {} solids before union",beads.len());
    assert_eq!(beads.len(),9,"Run 27 produced four brace and five post regions");
    assert!(beads.iter().all(|body| !body.is_mesh()));
    let mut issues = Vec::new();
    let checking = Instant::now();
    check_clearance(&parts,&beads,&mut issues).unwrap();
    assert!(issues.is_empty(),"FRAME upper clearance errors {issues:?}");
    let clearance = checking.elapsed().as_secs_f64();
    let elapsed = total.elapsed().as_secs_f64();
    println!("FRAME speed exact {:.3}x vs Run 27, target 0.165102s, met={}",1651.02/exact,exact<=0.165102);
    println!("FRAME speed clearance {clearance:.4}s, full check {elapsed:.4}s, {:.3}x vs Run 27",2354.49/elapsed);

    // Measure the normal preview path separately. Only the model is warm
    // for the first request. Change the size on every subsequent request.
    let editor = solidcraft_doc::weld_build::WeldEdit::default();
    let first = Instant::now();
    let draft = editor.next_task().draft(&settings,&parts).expect("upper preview");
    println!("FRAME preview initial {:.3} ms",first.elapsed().as_secs_f64()*1000.0);
    assert!(draft.is_mesh());
    let mut times = Vec::new();
    for i in 0..100 {
        settings.size.insert("a".into(),2.0+f64::from(i)*0.02);
        let tick = Instant::now();
        let draft = editor.next_task().draft(&settings,&parts).expect("size preview");
        times.push(tick.elapsed().as_secs_f64()*1000.0);
        assert!(draft.is_mesh());
    }
    times.sort_by(f64::total_cmp);
    println!("FRAME preview resize 100 samples p50 {:.3} ms p95 {:.3} ms max {:.3} ms",times[49],times[94],times[99]);
}

// Reproduce the failed contact selection and rail solids on the
// actual model without building the expensive diagonal wraps first.
#[test]
#[ignore = "local Test_Frame geometry, no pictures"]
fn frame_crossing_regressions() {
    use solidcraft_doc::weld_build::fillet_joint_roots;
    let path = std::env::var("TEST_FRAME").unwrap();
    let file = solidcraft_io::read_design_file_once(&path,None::<fn(solidcraft_io::DesignPreview)>,false).unwrap();
    let model = file.model.or(file.stale).expect("missing Test_Frame geometry");
    let names = body_names(&model.records,model.bodies.len());
    let part = |id| frame_part(&names,&model.bodies,id);
    let mut issues = Vec::new();
    for (members,anchor) in [
        (&[17,12,9,10,15,16,18][..],[80.5,-137.18,420.0]),
        (&[17,14,16,13,2,3,5,6][..],[-586.0,162.82,20.0]),
    ] {
        let parts: Vec<_> = members.iter().copied().map(&part).collect();
        let roots = fillet_joint_roots(&parts,anchor,85.0);
        // Check the exterior post rim independently of the picker's
        // partition into runs. Each endpoint needs a continuation.
        let mut ends = Vec::new();
        for r in roots.iter().filter(|r| r.rest==1) {
            let curve = parts[1].1.edge_curve(r.edge).unwrap();
            for u in curve.interval() {
                let p = curve.point(u).unwrap();
                ends.push((r.edge,[p.x,p.y,p.z]));
            }
        }
        if ends.is_empty() { issues.push(format!("missing post at {anchor:?}")); }
        for (i,(edge,p)) in ends.iter().enumerate() {
            if !ends.iter().enumerate().any(|(j,(_,q))| {
                let d = sub(*p,*q);
                i!=j && dot(d,d)<=0.05*0.05
            }) {
                issues.push(format!("open post edge {edge} at {p:.4?}"));
            }
        }
        println!("FRAME post {anchor:?} checked {} ends",ends.len());
    }
    // Both ends of the same rail, including the skew cross member.
    // No brace cutter is needed in this isolated rail assembly.
    let parts = [2,3,5,6].map(part);
    let anchor = [-586.0,-137.18,20.0];
    let mut roots = fillet_joint_roots(&parts,anchor,85.0);
    roots.extend(fillet_joint_roots(&parts,[-586.0,162.82,20.0],85.0));
    roots.sort_by_key(|r| (r.rest,r.edge));
    roots.dedup_by_key(|r| (r.rest,r.edge));
    for (a,b) in [(0,2),(0,3),(1,0),(1,3)] {
        if !roots.iter().any(|r| (r.rest,r.below)==(a,b) || (r.rest,r.below)==(b,a)) {
            issues.push(format!("missing rail contact {} to {}",parts[a].0,parts[b].0));
        }
    }
    let mut settings = template("fillet");
    settings.face = "convex".into();
    settings.size.insert("h".into(),1.0);
    settings.all_around = true;
    settings.picks.insert("line".into(),roots.iter().map(|r| WeldPick {
        body:Some(parts[r.rest].0.into()),index:Some(r.edge),edge:Some(r.out.0),face:None,point:None,
    }).collect());
    let editor = solidcraft_doc::weld_build::WeldEdit::default();
    let mut changed = settings.clone();
    changed.size.insert("h".into(),0.5);
    for (name,request) in [("first",&settings),("resize",&changed)] {
        let task = editor.next_task();
        let start = Instant::now();
        let mesh = task.draft(request,&parts);
        println!("FRAME draft {name} {:.2} ms",start.elapsed().as_secs_f64()*1000.0);
        if !mesh.is_some_and(|body| body.is_mesh()) { issues.push(format!("missing {name} draft")); }
    }
    let start = Instant::now();
    match editor.next_task().build(&settings,&parts) {
        Ok(weld) => {
            println!("FRAME exact rail build {:.2}s, {} solids",start.elapsed().as_secs_f64(),weld.bodies.len());
            // Eight rail runs. The cross member covers a length on
            // each of two rolls, allowing two additional pieces.
            if weld.bodies.len()>10 {
                issues.push(format!("fragmented rails: {} solids",weld.bodies.len()));
            } else if weld.bodies.iter().any(Body::is_mesh) {
                issues.push("draft escaped into exact weld".into());
            } else if let Err(e) = check_deposits(&parts,anchor,&roots,&weld.bodies,&mut issues) {
                issues.push(e);
            }
        }
        Err(e) => issues.push(e.to_string()),
    }
    assert!(issues.is_empty(),"FRAME crossing errors {issues:?}");
}

#[test]
#[ignore = "local proof on the Test_Frame model cache"]
fn frame_three_joints() {
    let path = std::env::var("TEST_FRAME").unwrap();
    let out = std::path::PathBuf::from(std::env::var("PROBE_OUT").unwrap());
    let file = solidcraft_io::read_design_file_once(&path, None::<fn(solidcraft_io::DesignPreview)>, false).unwrap();
    let model = file.model.or(file.stale).expect("missing Test_Frame geometry");
    let names = body_names(&model.records, model.bodies.len());
    let part = |id| frame_part(&names,&model.bodies,id);
    type Joint = (usize, usize, [f64; 3], &'static str);
    let scenes: [(&str, &[usize], &[Joint]); 3] = [
        ("proof-upper", &[17,12,9,10,15,16,18], &[(17,12,[80.5,-137.18,420.0],"concave")]),
        ("proof-corner", &[18,14,7,8], &[(18,14,[-586.0,162.82,440.0],"flat")]),
        ("proof-lower", &[16,17,13,14,2,3,5,6], &[
            (16,13,[-586.0,-137.18,20.0],"convex"),
            (17,14,[-586.0,162.82,20.0],"flat"),
        ]),
    ];
    let mut failures = Vec::new();
    for (name, members, joints) in scenes {
        let scene: Vec<_> = members.iter().copied().map(&part).collect();
        let mut beads = Vec::new();
        let mut errors = Vec::new();
        let mut visible = Vec::new();
        for &(brace, post, anchor, profile) in joints {
            let mut selected = vec![part(brace), part(post)];
            selected.extend(members.iter().copied().filter(|&id| id != brace && id != post).map(&part));
            if let Err(e) = proof_joint(&selected, anchor, profile, name == "proof-corner", &mut errors, &mut beads, &mut visible) {
                errors.push(e);
            }
        }
        if errors.is_empty() && !beads.is_empty() && let Err(e) = frame_shaded_views(&out, name, &scene, &beads, &mut Default::default(), &visible) {
            errors.push(e);
        }
        if errors.is_empty() {
            println!("FRAME {name} OK");
        } else {
            println!("FRAME {name} FAIL {} issues, first {:?}", errors.len(), &errors[..errors.len().min(4)]);
            failures.push(name);
        }
    }
    assert!(failures.is_empty(), "failed: {failures:?}");
}

/// Exercise the actual diagonal members, including those whose saved names
/// say "Rect Tube" although their copes meet the round posts. Use the same
/// physical location for edge and face picks and verify the selected root.
#[test]
#[ignore = "local probe: needs Test_Frame.sc"]
fn frame_angled_fillets() {
    let path = std::env::var("TEST_FRAME").expect("TEST_FRAME");
    let out = std::path::PathBuf::from(std::env::var("PROBE_OUT").expect("PROBE_OUT"));
    let file = solidcraft_io::read_design_file_once(&path, None::<fn(solidcraft_io::DesignPreview)>, false).unwrap();
    let model = file.model.or(file.stale).expect("model cache");
    let names = body_names(&model.records, model.bodies.len());
    let mut failures = Vec::new();
    for (case, members) in [
        ("brace16", &["Rect Tube 40x40x3 (16)", "Round Tube 38x1 (3)", "Rect Tube 40x40x3 (6)",
            "Rect Tube 40x40x3 (2)", "Rect Tube 40x40x3 (3)"][..]),
        ("brace17", &["Rect Tube 40x40x3 (17)", "Round Tube 38x1 (2)", "Rect Tube 40x40x3 (9)",
            "Rect Tube 40x40x3 (10)"][..]),
        ("post", &["Round Tube 38x1", "Rect Tube 40x40x3 (5)", "Rect Tube 40x40x3"][..]),
        ("corner", &["Rect Tube 40x40x3", "Rect Tube 40x40x3 (5)"][..]),
        ("mitre", &["Rect Tube 40x40x3 (7)", "Rect Tube 40x40x3 (8)"][..]),
    ] {
        if std::env::var_os("PG_POST_ONLY").is_some() && case != "post" { continue; }
        let parts: Vec<_> = members.iter().map(|&name| {
            let i = names.iter().position(|n| n == name).unwrap_or_else(|| panic!("missing {name}"));
            (name, &model.bodies[i])
        }).collect();
        let parents: Vec<_> = parts.iter().map(|&(_, b)| b).collect();
        let contacts = app_contacts(&parts);
        let edges: Vec<_> = contacts.iter().map(|c| c.edge).collect();
        let (runs, rejected) = solidcraft_doc::weld_contact::contact_roots(&parents, &edges, true);
        let seed = contacts.iter().filter_map(|c| {
            let r = runs.iter().flat_map(|(run, _)| run).find(|r| r.edge == c.edge.edge)?;
            Some((c, r, r.support_face))
        }).max_by(|(a, _, _), (b, _, _)| {
            let rank = |c: &AppContact| (case.starts_with("brace") && c.edge.on == 1, c.curved);
            rank(a).cmp(&rank(b)).then_with(|| a.length.total_cmp(&b.length))
        });
        let Some((c, root, seat)) = seed else {
            println!("FRAME {case} FAIL no exterior seed {rejected:?}");
            failures.push(case.to_owned());
            continue;
        };
        let p = c.point;
        let edge = WeldPick { body: Some(parts[0].0.into()), index: Some(root.edge), edge: Some(p), face: None, point: None };
        let face = |i: usize, f| WeldPick { body: Some(parts[i].0.into()), index: Some(f), edge: None, face: Some(p), point: None };
        let curve = parents[0].edge_curve(root.edge).unwrap();
        let [a, b] = curve.interval();
        let mut cases = vec![("edge", vec![edge.clone()]), ("faces", vec![face(root.below, seat), face(0, root.wall)])];
        let all_profiles = std::env::var_os("PG_ALL_PROFILES").is_some();
        let contour_mm = if all_profiles { 1.0_f64 } else { 0.5 };
        if all_profiles {
            cases.extend([("convex", vec![edge.clone()]), ("concave", vec![edge.clone()])]);
            if case == "post" {
                for mode in ["flat-tapered", "concave-tapered", "flat-rounded", "convex-rounded"] {
                    cases.push((mode, vec![edge.clone()]));
                }
            }
        }
        if case == "post" {
            cases.extend([("convex-tapered", vec![edge.clone()]), ("concave-rounded", vec![edge])]);
        }
        let mut continuous = std::collections::BTreeMap::new();
        let mut rows = std::collections::BTreeMap::new();
        for (mode, picks) in cases {
            let sizes: &[f64] = if std::env::var_os("PG_COMPARE_SIZE").is_some() { &[3.0, 2.0] } else { &[3.0] };
            for &throat in sizes {
            let suffix = if throat == 2.0 { "-2mm" } else { "" };
            let name = format!("{case}-{mode}{suffix}");
            let mut settings = template("fillet");
            settings.size.insert("a".into(), throat);
            settings.face = "flat".into();
            settings.all_around = !case.starts_with("brace");
            let intermittent = mode.contains('-');
            let profile = if mode.starts_with("convex") { "convex" }
                else if mode.starts_with("concave") { "concave" } else { "flat" };
            if profile != "flat" {
                settings.face = profile.into();
                settings.size.insert("h".into(), contour_mm);
            }
            if let Some((_, ends)) = mode.split_once('-') {
                settings.ends = ends.into();
                settings.spans = Some(solidcraft_doc::weld::WeldSpans { count: 2, length_mm: 30.0, pitch_mm: 60.0 });
            }
            settings.picks.insert("line".into(), picks.clone());
            let start = Instant::now();
            println!("FRAME {name} pick edge {} faces {}/{} on {} at {p:.3?}", root.edge, root.wall, seat, parts[root.below].0);
            let weld = match build_weld(&settings, &parts) {
                Ok(w) => w,
                Err(e) => {
                    println!("FRAME {name} FAIL {e}");
                    failures.push(name);
                    continue;
                }
            };
            let seconds = start.elapsed().as_secs_f64();
            let beads = &weld.bodies;
            let touched = (1..8).filter(|&i| {
                curve.point(a + (b - a) * f64::from(i) / 8.0).is_some_and(|q| {
                    let distance = beads.iter().filter_map(|bead| bead.nearest_face(q).map(|(d, _)| d)).fold(f64::INFINITY, f64::min);
                    if distance > 0.05 && !intermittent {
                        println!("FRAME {name} missing root {i}/8 at {q:.5?}, nearest bead {distance:.6} mm");
                    }
                    distance <= 0.05
                })
            }).count();
            let valid = !beads.is_empty() && beads.iter().all(|bead| {
                solidcraft_kernel::check_kept(bead).is_ok() && bead.lumps().is_ok_and(|l| l.len() == 1)
                    && bead.volume_at(1e-6).is_some_and(|v| v.is_finite() && v > 0.0)
            });
            let ring = case != "post" || intermittent || app_ring(case, &parts, &contacts, beads, beads.len());
            let warning = case != "post" || intermittent || weld.notices.iter().any(|n| {
                matches!(n, solidcraft_doc::weld_build::WeldNotice::WideContact { peak_deg } if *peak_deg > 135.0)
                    && n.text().is_some_and(|s| s.contains("135°"))
            });
            let mut intrusion = 0.0_f64;
            let mut witness = None;
            for bead in beads {
                for v in 0..bead.topology().vertex_count() {
                    let Some(q) = bead.vertex_point(v) else { continue };
                    for (id, parent) in parents.iter().enumerate() {
                        if matches!(parent.classify_point(q), Ok(solidcraft_kernel::PointClass::Inside))
                            && let Some((d, _)) = parent.nearest_face(q)
                            && d > intrusion
                        {
                            intrusion = d;
                            witness = Some((parts[id].0, q));
                        }
                    }
                }
            }
            if intrusion > 0.01 { println!("FRAME {name} deepest vertex {witness:.6?}"); }
            // Independent fixture measurements: two flush vertices and
            // throat squared times (28 straight + 2 * integral cos²(phi) dz).
            let flush = matches!(case, "mitre" | "corner");
            let mitre = if flush && beads.len() == 1 {
                let volume = beads[0].volume_at(1e-6).unwrap_or_default();
                let (x, heights) = if case == "mitre" { (-572.0, [420.0, 460.0]) } else { (66.5, [-20.0, 20.0]) };
                let ends = heights.map(|z| {
                    beads[0].nearest_face([x, 148.824315553646, z].into()).map_or(f64::INFINITY, |(d, _)| d)
                });
                // Compare with the circular segment at the requested
                // sagitta, integrated over the straight and both runouts.
                let sag = match profile { "convex" => contour_mm, "concave" => -contour_mm, _ => 0.0 };
                let half = throat + (-sag).max(0.0);
                let segment = if sag == 0.0 { 0.0 } else {
                    let r = (half*half + sag*sag) / (2.0*sag.abs());
                    let theta = 4.0*(sag.abs()/half).atan();
                    0.5*r*r*(24.0*(theta/24.0).sin()-theta.sin())*sag.signum()
                };
                let expected = 36.0 * (half * half + segment);
                println!("FRAME {name} tip distances={ends:.6?} volume={volume:.6} expected={expected}");
                ends.iter().all(|&d| d <= 0.01) && (volume - expected).abs() < 0.01
            } else { !flush };
            let covered = if intermittent { beads.len() == 2 && touched > 0 && touched < 7 } else { touched == 7 };
            let rail_end = if case == "post" && !intermittent {
                // At the two rail transfers the seat is at z=20. Measure
                // the worst dip on each side independently of rendering.
                let mut dip = [0.0_f64; 2];
                let mut count = [0_usize; 2];
                for bead in beads {
                    for v in 0..bead.topology().vertex_count() {
                        let Some(q) = bead.vertex_point(v) else { continue };
                        let (x, y) = (q.x - 80.5, 162.82431555 - q.y);
                        if y < 10.0 || (x.abs() - y).abs() > 2.0 || x.hypot(y) < 19.05 { continue; }
                        let side = usize::from(x > 0.0);
                        count[side] += 1;
                        dip[side] = dip[side].max(20.0 - q.z);
                    }
                }
                println!("FRAME {name} transfer toe dips {dip:.5?} mm, samples {count:?}");
                let height = (throat + if profile == "concave" { contour_mm } else { 0.0 }) * std::f64::consts::SQRT_2;
                // Sample between construction stations as well as on them.
                // An upright wall toe should pass through the same horizontal
                // circle even where the root turns down over the rail radius.
                let top_error = (0..48).map(|i| {
                    let a = std::f64::consts::TAU * f64::from(i) / 48.0;
                    let q = [80.5 + 19.0 * a.cos(), 162.82431555 + 19.0 * a.sin(), 20.0 + height];
                    beads.iter().filter_map(|b| b.nearest_face(q.into()).map(|(d, _)| d)).fold(f64::INFINITY, f64::min)
                }).fold(0.0_f64, f64::max);
                println!("FRAME {name} level ring maximum distance {top_error:.5} mm (48 points)");
                let distances = [[100.5, 162.82431555, 20.0], [99.5, 162.82431555, 20.0 + height]].map(|q| {
                    beads.iter().filter_map(|b| b.nearest_face(q.into()).map(|(d, _)| d)).fold(f64::INFINITY, f64::min)
                });
                println!("FRAME {name} 1 mm rail / {height:.3} mm wall toe errors {distances:.5?}");
                top_error <= 0.01 && distances.iter().all(|d| *d <= 0.01) && count.iter().all(|n| *n > 0) && dip.iter().all(|d| *d <= 0.01)
            } else { true };
            let ok = valid && covered && ring && warning && mitre && rail_end && intrusion <= 0.01;
            println!("FRAME {name} {} {seconds:.3}s bodies={} root={touched}/7 valid={valid} vertex_intrusion={intrusion:.4} notices={:?}",
                if ok { "OK" } else { "FAIL" }, beads.len(), weld.notices);
            if let Err(e) = write_app_beads(&name, &parts, beads, p, &out) {
                println!("FRAME {name} display export failed: {e}");
            }
            let cameras = if intermittent { &mut rows } else { &mut continuous };
            if let Err(e) = frame_shaded_views(&out, &name, &parts, beads, cameras, &[]) {
                println!("FRAME {name} shaded render failed: {e}");
                failures.push(format!("{name}-render"));
            }
            if !ok { failures.push(name); }
            }
        }
    }
    assert!(failures.is_empty(), "failed: {failures:?}");
}

/// Round 64 renders the exact bodies returned by a one-edge All around application weld.
#[test]
#[ignore = "local probe: needs Test_Frame.sc"]
fn app_solid_beads_pictured() {
    use solidcraft_kernel::{BoolOp, boolean, check_kept};
    let out = std::path::PathBuf::from(std::env::var("PROBE_OUT").expect("PROBE_OUT: where the pictures' bodies go"));
    std::fs::create_dir_all(&out).unwrap();
    let whole = Instant::now();
    let mut failed = Vec::new();
    visit_solid_cases(|case, parts| {
        let contacts = app_contacts(parts);
        let parents: Vec<_> = parts.iter().map(|(_, part)| *part).collect();
        let edges: Vec<_> = contacts.iter().map(|c| c.edge).collect();
        let (exterior, _) = solidcraft_doc::weld_contact::contact_roots(&parents, &edges, true);
        let exterior_edge = |c: &AppContact| exterior.iter().any(|(run, _)| run.iter().any(|r| r.rest == c.edge.part && r.edge == c.edge.edge));
        // Pick one exterior edge. A coped foot can also contain edges buried in its own seat.
        let pick = contacts
            .iter()
            .max_by(|a, b| exterior_edge(a).cmp(&exterior_edge(b)).then_with(|| a.curved.cmp(&b.curved))
                .then_with(|| a.length.total_cmp(&b.length)).then_with(|| b.edge.edge.cmp(&a.edge.edge)));
        let Some(&AppContact { edge: contact, point: p, .. }) = pick else {
            println!("PROBE APP_CASE {case} FAIL no single contact edge found");
            failed.push(case.to_owned());
            return;
        };
        let (edge, on) = (contact.edge, contact.on);
        let mut settings = template("fillet");
        settings.all_around = true;
        settings.face = "flat".into();
        settings
            .picks
            .insert("line".into(), vec![WeldPick { point: None, edge: Some(p), face: None, body: Some(parts[0].0.to_owned()), index: Some(edge) }]);
        println!("PROBE APP_PICK {case}: All around, flat, throat 3 mm, {} edge {edge} near {p:.4?} on {}", parts[0].0, parts[on].0);
        let t = Instant::now();
        let result = build_weld(&settings, parts);
        let secs = t.elapsed().as_secs_f64();
        let beads = match result {
            Err(err) => {
                println!("PROBE APP_CASE {case} FAIL [{secs:.3}s] {err}");
                failed.push(case.to_owned());
                Vec::new()
            }
            Ok(weld) => {
                let mut valid = !weld.bodies.is_empty();
                let mut total_lumps = 0;
                for (i, bead) in weld.bodies.iter().enumerate() {
                    let volume = bead.volume_at(1e-3);
                    let lumps = bead.lumps().map(|l| l.len());
                    total_lumps += lumps.as_ref().copied().unwrap_or_default();
                    let check = check_kept(bead);
                    valid &= volume.is_some_and(|v| v.is_finite() && v > 0.0) && matches!(&lumps, Ok(n) if *n > 0) && check.is_ok();
                    println!(
                        "PROBE APP_BEAD {case} {i}: {lumps:?} lumps, {} faces, {} edges, volume {volume:?}, B-rep check {check:?}",
                        bead.face_count(),
                        bead.edge_count()
                    );
                    for (name, part) in parts {
                        match boolean(bead, part, BoolOp::Intersect) {
                            Ok(None) => println!("PROBE APP_OVERLAP {case} {i} ZERO {name}"),
                            Ok(Some(overlap)) => match overlap.volume_at(1e-3) {
                                Some(v) if v.is_finite() && v > 0.0 => {
                                    valid = false;
                                    println!("PROBE APP_OVERLAP {case} {i} POSITIVE {v:.6} mm³ in {name}");
                                }
                                Some(0.0) => println!("PROBE APP_OVERLAP {case} {i} ZERO {name}"),
                                measured => println!("PROBE APP_OVERLAP {case} {i} UNKNOWN {name}: volume {measured:?}"),
                            },
                            Err(err) => println!("PROBE APP_OVERLAP {case} {i} UNKNOWN {name}: {err}"),
                        }
                    }
                }
                if matches!(case, "post-top-on-tube" | "slanted-bar") {
                    valid &= app_ring(case, parts, &contacts, &weld.bodies, total_lumps);
                }
                let status = if valid { "OK" } else { "FAIL" };
                if status != "OK" {
                    failed.push(case.to_owned());
                }
                println!("PROBE APP_CASE {case} {status} [{secs:.3}s] {} bodies, notices {:?}", weld.bodies.len(), weld.notices);
                weld.bodies
            }
        };
        if let Err(err) = write_app_beads(case, parts, &beads, p, &out) {
            println!("PROBE APP_DIAG {case}: could not write display bodies: {err}");
            failed.push(case.to_owned());
        }
    });
    println!("PROBE APP_DONE [{:.1}s]", whole.elapsed().as_secs_f64());
    assert!(failed.is_empty(), "round 64 cases with refusals, invalid bodies, stock overlap, incomplete rings or missing display data: {failed:?}");
}

/// Round 65's synthetic joints: a solid and a hollow post, their feet coped onto a hollow pipe
/// (the two document tests that fail), built as those tests build them.
fn visit_coped_posts(mut visit: impl FnMut(&str, &[(&str, &Body)])) {
    use solidcraft_kernel::profiles::{ProfileCurve as Curve, revolve_curves};
    use solidcraft_kernel::{BoolOp, boolean, box_solid};
    let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    let outline = [l([-30.0, 5.0], [30.0, 5.0]), l([30.0, 5.0], [30.0, 10.0]), l([30.0, 10.0], [-30.0, 10.0]), l([-30.0, 10.0], [-30.0, 5.0])];
    let pipe = revolve_curves(&outline, [0.0; 3], [1.0, 0.0, 0.0], std::f64::consts::TAU, true, None).unwrap();
    let block = |lo: [f64; 3], hi: [f64; 3]| box_solid(lo.into(), hi.into()).unwrap();
    let solid = boolean(&block([-4.0, -6.0, 8.0], [4.0, 6.0, 30.0]), &pipe, BoolOp::Cut).unwrap().unwrap();
    visit("coped-solid-post", &[("Post", &solid), ("Pipe", &pipe)]);
    let hollow = boolean(&block([-4.0, -6.0, 5.0], [4.0, 6.0, 30.0]), &block([-2.5, -4.5, 4.0], [2.5, 4.5, 31.0]), BoolOp::Cut).unwrap().unwrap();
    let hollow = boolean(&hollow, &pipe, BoolOp::Cut).unwrap().unwrap();
    visit("coped-hollow-post", &[("Post", &hollow), ("Pipe", &pipe)]);
}

/// The kernel's own blends instead of the weld tool: unite the parts, chamfer (two equal legs of
/// 3·√2, the flat 3 mm throat) or round the exterior contact edges the app finds, and take the
/// bead as what the blend added (blended − united). Reports per case and method: the union, the
/// blend and the subtraction (time, refusal), then the bead's lumps, volume, B-rep check, root
/// coverage and overlap with each part. Pictures: the first method that gives a bead.
#[test]
#[ignore = "local probe: needs Test_Frame.sc"]
fn chamfer_union_pictured() {
    use solidcraft_kernel::api::Vec3;
    use solidcraft_kernel::{BoolOp, ChamferSide, boolean, chamfer_sides, chamfer_sides_carrying_face, check_kept, fillet};
    let out = std::path::PathBuf::from(std::env::var("PROBE_OUT").expect("PROBE_OUT: where the pictures' bodies go"));
    std::fs::create_dir_all(&out).unwrap();
    let leg = 3.0 * std::f64::consts::SQRT_2;
    let whole = Instant::now();
    let mut case = |case: &str, parts: &[(&str, &Body)]| {
        let parents: Vec<_> = parts.iter().map(|(_, part)| *part).collect();
        let edges: Vec<_> = app_contacts(parts).iter().map(|c| c.edge).collect();
        let (runs, _) = solidcraft_doc::weld_contact::contact_roots(&parents, &edges, true);
        let roots: Vec<_> = runs.iter().flat_map(|(run, _)| run.iter().copied()).collect();
        let shape: Vec<String> = runs.iter().map(|(run, closed)| format!("{}{}", run.len(), if *closed { " closed" } else { " open" })).collect();
        println!("PROBE CHAMFER_ROOTS {case}: {} contact edges, exterior runs {shape:?}", edges.len());
        let Some(seed) = roots.first().map(|r| r.out.0) else {
            println!("PROBE CHAMFER_CASE {case} FAIL no exterior root");
            return;
        };
        // root samples on the exact edge curves, as the app probe's ring check takes them
        let samples: Vec<Vec3> = roots.iter().filter_map(|r| {
            let curve = parents[r.rest].edge_curve(r.edge)?;
            let [a, b] = curve.interval();
            Some((1..8).filter_map(move |i| curve.point(a + (b - a) * f64::from(i) / 8.0)).collect::<Vec<_>>())
        }).flatten().collect();
        let picks: Vec<Vec3> = roots.iter().map(|r| Vec3::from(r.out.0)).collect();
        let t = Instant::now();
        let mut union = parts[0].1.clone();
        for (name, part) in &parts[1..] {
            match boolean(&union, part, BoolOp::Union) {
                Ok(Some(u)) => union = u,
                Ok(None) => {
                    println!("PROBE CHAMFER_CASE {case} FAIL union with {name} is empty");
                    return;
                }
                Err(e) => {
                    println!("PROBE CHAMFER_CASE {case} FAIL union with {name}: {e}");
                    return;
                }
            }
        }
        let lumps = union.lumps().map(|l| l.len());
        println!("PROBE CHAMFER_UNION {case} [{:.3}s] {lumps:?} lumps, {} faces", t.elapsed().as_secs_f64(), union.face_count());
        let methods: [(&str, &dyn Fn() -> solidcraft_kernel::Result<Body>); 3] = [
            ("chamfer", &|| chamfer_sides(&union, &picks, leg, ChamferSide::Distance(leg), false)),
            ("chamfer carrying face", &|| chamfer_sides_carrying_face(&union, &picks, leg, ChamferSide::Distance(leg), false)),
            ("round", &|| fillet(&union, &picks, leg)),
        ];
        let mut pictured = false;
        for (method, blend) in methods {
            let t = Instant::now();
            let blended = match blend() {
                Ok(b) => b,
                Err(e) => {
                    println!("PROBE CHAMFER_CASE {case} {method} FAIL [{:.3}s] blend: {e}", t.elapsed().as_secs_f64());
                    continue;
                }
            };
            let blend_s = t.elapsed().as_secs_f64();
            let t = Instant::now();
            let bead = match boolean(&blended, &union, BoolOp::Cut) {
                Ok(Some(b)) => b,
                Ok(None) => {
                    println!("PROBE CHAMFER_CASE {case} {method} FAIL [blend {blend_s:.3}s] the blend added nothing");
                    continue;
                }
                Err(e) => {
                    println!("PROBE CHAMFER_CASE {case} {method} FAIL [blend {blend_s:.3}s] blended − union: {e}");
                    continue;
                }
            };
            let cut_s = t.elapsed().as_secs_f64();
            let lumps = bead.lumps().map(|l| l.len());
            let volume = bead.volume_at(1e-3);
            let check = check_kept(&bead);
            let touched = samples.iter().filter(|&&p| bead.nearest_face(p).is_some_and(|(d, _)| d <= 0.05)).count();
            let overlaps: Vec<String> = parts.iter().map(|(name, part)| match boolean(&bead, part, BoolOp::Intersect) {
                Ok(None) => format!("{name} zero"),
                Ok(Some(o)) => format!("{name} {:?}", o.volume_at(1e-3)),
                Err(e) => format!("{name} unknown ({e})"),
            }).collect();
            let ok = matches!(lumps, Ok(1)) && volume.is_some_and(|v| v > 0.0) && check.is_ok() && touched == samples.len();
            println!(
                "PROBE CHAMFER_CASE {case} {method} {} [blend {blend_s:.3}s, subtract {cut_s:.3}s] {lumps:?} lumps, volume {volume:?}, {} faces, B-rep check {check:?}, {touched}/{} root points on it, overlap {overlaps:?}",
                if ok { "OK" } else { "FAIL" }, bead.face_count(), samples.len()
            );
            if !pictured {
                pictured = true;
                let name = format!("chamfer-{case}");
                if let Err(e) = write_app_beads(&name, parts, std::slice::from_ref(&bead), seed, &out) {
                    println!("PROBE CHAMFER_DIAG {case}: could not write display bodies: {e}");
                }
            }
        }
        if !pictured && let Err(e) = write_app_beads(&format!("chamfer-{case}"), parts, &[], seed, &out) {
            println!("PROBE CHAMFER_DIAG {case}: could not write display bodies: {e}");
        }
    };
    visit_coped_posts(&mut case);
    visit_solid_cases(&mut case);
    println!("PROBE CHAMFER_DONE [{:.1}s]", whole.elapsed().as_secs_f64());
}
