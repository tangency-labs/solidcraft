//! Local speed-limit probe (pg-test-frame, never committed). It welds nothing on the model: it
//! measures what the kernel charges for the steps the frame welds take, so the limit of a faster
//! builder is a measured number. Every line of the report starts with LIMIT.
//!
//! 1. What one question to a Test_Frame member costs, asked a point at a time and in one call,
//!    and the same distance worked out by formula.
//! 2. Reading the upper joint's roots, what they are made of (the kind of each root edge and of
//!    the two faces its legs lie on), and the preview of that joint.
//! 3. One solid in two forms: a ring bead round a 38 mm post (legs 4.24, concave face) as exact
//!    faces (the kernel's revolve, and 24 faces of revolution sewn) and as flat triangles sewn
//!    together (96 to 16,128 faces), each taken through the steps of a weld branch: build, check,
//!    stock samples, one cut by a crossing tube wall, check again, display mesh. A third exact
//!    ring has toes that are no circles: each leg on its part's own surface up to a fitted toe
//!    curve and one ruled face between the toes, the faces a curved-face builder would sew.
//!
//! Run: `cargo test -p solidcraft-io --test test_frame_limit -- --ignored --exact frame_speed_limit --nocapture`
//! (the model from TEST_FRAME; without it parts 1 and 2 are left out).

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, TAU};
use std::hint::black_box;
use std::time::Instant;

use solidcraft_doc::weld::{WeldPick, WeldSettings};
// The lengths, dot and cross products of the kernel's plain vectors.
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, EdgeSpec, FaceSpec, FaceSurface, MeshTolerance, PointClass, SurfSpec};

/// The ring's root radius (the 38 mm post), its legs, and how far its concave face dips under
/// the straight line between the toes.
const ROOT: f64 = 19.0;
const LEG: f64 = 4.24;
const DIP: f64 = 0.6;
/// Run 27, the brace branch from its start to its last trim, seconds
/// (claude-code-kit\renders\pg-frame-27.*-frame.log: "trimmed Rect Tube 40x40x3 (17) edge 26").
const RUN_27_BRACE: f64 = 1619.2;
/// A step expected to take longer than this many seconds is left out and named.
const STEP_BUDGET: f64 = 90.0;

/// The seconds `f` took and what it gave. A refusal is reported and the probe goes on.
fn timed<T>(what: &str, f: impl FnOnce() -> Result<T, String>) -> (f64, Option<T>) {
    let start = Instant::now();
    let out = f();
    let seconds = start.elapsed().as_secs_f64();
    match out {
        Ok(v) => (seconds, Some(v)),
        Err(e) => {
            println!("LIMIT   {what} FAILED after {seconds:.3} s: {}", e.lines().next().unwrap_or(""));
            (seconds, None)
        }
    }
}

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

/// `count` points within 1.5 mm of `body`'s vertices near `anchor`, the same every run.
fn seeds_near(body: &Body, anchor: Vec3, reach: f64, count: usize) -> Vec<Vec3> {
    let near: Vec<Vec3> = (0..body.topology().vertex_count()).filter_map(|i| body.vertex_point(i)).filter(|p| (*p - anchor).len() <= reach).collect();
    if near.is_empty() {
        return Vec::new();
    }
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut jitter = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 3.0
    };
    (0..count).map(|i| near[i % near.len()] + Vec3::new(jitter(), jitter(), jitter())).collect()
}

/// What each kind of question to `stock` costs, a point at a time and all in one call.
fn stock_costs(name: &str, stock: &Body, seeds: &[Vec3]) {
    println!("LIMIT stock {name}: {} faces, {} edges, asked about {} points near the joint", stock.face_count(), stock.edge_count(), seeds.len());
    let Some((&first, rest)) = seeds.split_first() else { return };
    let few = &rest[..rest.len().min(32)];
    let each = |seconds: f64, calls: usize| seconds * 1e6 / calls.max(1) as f64;

    let (t, _) = timed("inside or outside, first point", || stock.classify_point(first).map_err(|e| e.to_string()));
    println!("LIMIT   inside or outside, the first point (makes the kernel's copy of the part): {:.2} ms", t * 1e3);
    let (t, _) = timed("inside or outside, a point a call", || {
        for &p in few {
            stock.classify_point(p).map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    println!("LIMIT   inside or outside, a point a call: {:.1} us a point ({} calls)", each(t, few.len()), few.len());
    let (t, classes) = timed("inside or outside, one call", || stock.classify_points(seeds).map_err(|e| e.to_string()));
    let inside = classes.map_or(0, |c| c.iter().filter(|c| **c == PointClass::Inside).count());
    println!("LIMIT   inside or outside, all in one call: {:.1} us a point ({inside} of {} inside)", each(t, seeds.len()), seeds.len());

    let (t, _) = timed("a face within reach, first point", || stock.face_within(first, 0.01).map_err(|e| e.to_string()));
    println!("LIMIT   a face within 0.01 mm, the first point (makes the kernel's other form): {:.2} ms", t * 1e3);
    let (t, _) = timed("a face within reach, a point a call", || {
        for &p in few {
            stock.face_within(p, 0.01).map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    println!("LIMIT   a face within 0.01 mm, a point a call: {:.1} us a point", each(t, few.len()));
    let (t, near) = timed("a face within reach, one call", || stock.points_within_faces(seeds, 0.01).map_err(|e| e.to_string()));
    let near = near.map_or(0, |n| n.iter().filter(|n| **n).count());
    println!("LIMIT   a face within 0.01 mm, all in one call: {:.1} us a point ({near} near a face)", each(t, seeds.len()));

    let mut feet: Vec<(usize, Vec3)> = Vec::new();
    let (t, _) = timed("the nearest face", || {
        for &p in few {
            if let Some((_, face)) = stock.nearest_face(p) {
                feet.push((face, p));
            }
        }
        Ok(())
    });
    println!("LIMIT   the nearest face, a point a call: {:.1} us a point", each(t, few.len()));
    let (t, _) = timed("the closest point on a face", || {
        for (face, p) in feet.iter_mut() {
            if let Some(hit) = stock.closest_to_point(&[*face], &[], [p.x, p.y, p.z]).map_err(|e| e.to_string())? {
                *p = Vec3::from(hit.to);
            }
        }
        Ok(())
    });
    println!("LIMIT   the closest point on one face: {:.1} us a point", each(t, feet.len()));
    let (t, _) = timed("a point on its face", || {
        for &(face, p) in &feet {
            stock.point_lies_on_face(face, p, 1e-3).map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    println!("LIMIT   is the point on this face (surface and trim): {:.1} us a point", each(t, feet.len()));
    let (t, _) = timed("a face's normal", || {
        for &(face, p) in &feet {
            stock.face_normal_at(face, p).map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    println!("LIMIT   a face's normal at a point: {:.1} us a point", each(t, feet.len()));
    let (t, _) = timed("a ray", || {
        for &p in few {
            stock.face_hits_by_ray([p.x, p.y, p.z], [1.0, 0.371, -0.529]).map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    println!("LIMIT   a ray through the part: {:.1} us a ray", each(t, few.len()));

    // The same distance from the face's own formula, where its surface is a plane or a cylinder:
    // what a question costs with no kernel call.
    let known: Vec<(Vec3, FaceSurface)> = feet.iter().filter_map(|&(face, p)| Some((p, solidcraft_kernel::face_surface(stock, face)?))).collect();
    let formula = known.iter().filter(|(_, s)| matches!(s, FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. })).count();
    if formula > 0 {
        let rounds = 2_000_000usize;
        let start = Instant::now();
        let mut sum = 0.0;
        for i in 0..rounds {
            let (p, surface) = black_box(known[i % known.len()]);
            sum += match surface {
                FaceSurface::Plane { normal, point } => (p - point).dot(normal.vec()),
                FaceSurface::Cylinder { origin, axis, radius } => {
                    let (v, a) = (p - origin, axis.vec());
                    (v - a * v.dot(a)).len() - radius
                }
                _ => 0.0,
            };
        }
        black_box(sum);
        println!(
            "LIMIT   the distance to the face by its formula, no kernel call: {:.1} ns a point ({formula} of {} faces asked are planes or cylinders)",
            start.elapsed().as_secs_f64() * 1e9 / rounds as f64,
            known.len()
        );
    }
}

/// Reading the upper joint's roots, and the preview of the same joint.
fn joint_costs(parts: &[(&str, &Body)], anchor: [f64; 3]) {
    use solidcraft_doc::weld_build::{WeldEdit, fillet_joint_roots};
    let start = Instant::now();
    let roots = fillet_joint_roots(parts, anchor, 85.0);
    let first = start.elapsed().as_secs_f64();
    let start = Instant::now();
    let again = fillet_joint_roots(parts, anchor, 85.0).len();
    let second = start.elapsed().as_secs_f64();
    println!("LIMIT joint read, upper joint, {} members: {first:.2} s the first time, {second:.2} s the second ({} roots, {again} again)", parts.len(), roots.len());
    if roots.is_empty() {
        return;
    }
    // What the roots are made of: the kind of each root edge and of the two faces its legs lie
    // on. A leg on a plane or a cylinder can be that surface itself, with no flat pieces.
    let surface = |body: &Body, face: usize| match solidcraft_kernel::face_surface(body, face) {
        Some(FaceSurface::Plane { .. }) => "plane",
        Some(FaceSurface::Cylinder { .. }) => "cylinder",
        Some(FaceSurface::Cone { .. }) => "cone",
        Some(_) => "sphere or torus",
        None => "spline surface",
    };
    let mut kinds: std::collections::BTreeMap<String, (usize, f64)> = std::collections::BTreeMap::new();
    for r in &roots {
        let (rest, below) = (parts[r.rest].1, parts[r.below].1);
        let (edge, long) = match rest.edge_curve(r.edge) {
            Some(curve) => {
                let [a, b] = curve.interval();
                let points: Vec<Vec3> = (0..=32).filter_map(|k| curve.point(a + (b - a) * f64::from(k) / 32.0)).collect();
                let long: f64 = points.windows(2).map(|w| (w[1] - w[0]).len()).sum();
                let edge = match curve.kind() {
                    solidcraft_kernel::EdgeCurveKind::Line => "line",
                    solidcraft_kernel::EdgeCurveKind::Circle { .. } => "circle arc",
                    solidcraft_kernel::EdgeCurveKind::Ellipse => "ellipse arc",
                    solidcraft_kernel::EdgeCurveKind::Spline => "spline",
                    _ => "traced or other curve",
                };
                (edge, long)
            }
            None => ("no curve", 0.0),
        };
        let class = format!("{edge}, wall on a {}, seat on a {}", surface(rest, r.wall), surface(below, r.support_face));
        let entry = kinds.entry(class).or_insert((0, 0.0));
        entry.0 += 1;
        entry.1 += long;
    }
    for (class, (count, long)) in &kinds {
        println!("LIMIT   roots: {count} x {class}, {long:.1} mm in all");
    }
    let mut settings = WeldSettings { weld_type: "fillet".into(), ..WeldSettings::default() };
    settings.size.insert("a".into(), 3.0);
    settings.size.insert("h".into(), 1.0);
    settings.face = "concave".into();
    settings.all_around = true;
    settings.picks.insert(
        "line".into(),
        roots.iter().map(|r| WeldPick { body: Some(parts[r.rest].0.into()), index: Some(r.edge), edge: Some(r.out.0), face: None, point: None }).collect(),
    );
    let editor = WeldEdit::default();
    let start = Instant::now();
    let draft = editor.next_task().draft(&settings, parts);
    let what = match &draft {
        Some(body) if body.is_mesh() => "a mesh body, not a solid",
        Some(_) => "a solid",
        None => "none made",
    };
    println!("LIMIT preview of that joint, the first time: {:.1} ms ({what})", start.elapsed().as_secs_f64() * 1e3);
    let mut times = Vec::new();
    for i in 0..20 {
        settings.size.insert("a".into(), 2.0 + f64::from(i) * 0.02);
        let tick = Instant::now();
        let made = editor.next_task().draft(&settings, parts).is_some();
        times.push((tick.elapsed().as_secs_f64() * 1e3, made));
    }
    times.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!(
        "LIMIT preview after a size change, 20 times: median {:.3} ms, slowest {:.3} ms ({} of 20 made)",
        times[10].0,
        times[19].0,
        times.iter().filter(|t| t.1).count()
    );
}

fn model_costs(path: &str) {
    let file = match solidcraft_io::read_design_file_once(path, None::<fn(solidcraft_io::DesignPreview)>, false) {
        Ok(file) => file,
        Err(e) => {
            println!("LIMIT model: {path} could not be read: {e:?}");
            return;
        }
    };
    let Some(model) = file.model.or(file.stale) else {
        println!("LIMIT model: no geometry in {path}");
        return;
    };
    let names = body_names(&model.records, model.bodies.len());
    // brace 17, post 12, rails 9 and 10, then the members crossing the brace's bead
    let Some(parts) = [17, 12, 9, 10, 15, 16, 18].iter().map(|&n| member(&names, &model.bodies, n)).collect::<Option<Vec<_>>>() else {
        println!("LIMIT model: a Test_Frame member is missing");
        return;
    };
    let anchor = [80.5, -137.18, 420.0];
    let seeds = seeds_near(parts[0].1, Vec3::from(anchor), 85.0, 2048);
    // the crossing tube 16 and the post
    for i in [5, 1] {
        stock_costs(parts[i].0, parts[i].1, &seeds);
    }
    joint_costs(&parts, anchor);
}

/// The ring's section in (radius, height), counter-clockwise: root, toe on the plate, three
/// points of the concave face, toe on the post's wall.
fn section() -> [[f64; 2]; 6] {
    let (plate, wall) = ([ROOT + LEG, 0.0], [ROOT, LEG]);
    let face = |s: f64| {
        let dip = DIP * 4.0 * s * (1.0 - s) * FRAC_1_SQRT_2;
        [plate[0] + s * (wall[0] - plate[0]) - dip, plate[1] + s * (wall[1] - plate[1]) - dip]
    };
    [[ROOT, 0.0], plate, face(0.25), face(0.5), face(0.75), wall]
}

/// The section's point `rz` turned to `angle` about Z.
fn at(rz: [f64; 2], angle: f64) -> Vec3 {
    let (s, c) = angle.sin_cos();
    Vec3::new(rz[0] * c, rz[0] * s, rz[1])
}

/// The ring as the kernel's own revolve of its section.
fn revolved_ring() -> Result<Body, String> {
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let outline: Vec<Vec2> = section().iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let region = Region2 { outer: Loop2::polygon(&outline), holes: Vec::new() };
    let mut made = solidcraft_kernel::revolve(&plane, &[region], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), TAU).map_err(|e| e.to_string())?;
    match (made.pop(), made.is_empty()) {
        (Some(body), true) => Ok(body),
        _ => Err("the revolve did not give one body".into()),
    }
}

/// The ring as 24 exact faces for the sewing the frame welds use: each side of the section turned
/// a quarter about the axis (the leg on the post is the post's own cylinder, the leg on the
/// plate its plane, the face four cones), as `sew.rs`'s own test lays such a face out.
fn exact_faces() -> Vec<FaceSpec> {
    let sec = section();
    let corner: Vec<f64> = (0..4).map(|q| FRAC_PI_2 * q as f64 + 0.37).collect();
    let mut faces = Vec::new();
    for q in 0..4 {
        let (a0, a1, mid) = (corner[q], corner[(q + 1) % 4], corner[q] + FRAC_PI_4);
        let arc = |rz: [f64; 2], from: f64, to: f64| EdgeSpec::Arc { a: at(rz, from), b: at(rz, to), mid: at(rz, mid) };
        let line = |a: Vec3, b: Vec3| EdgeSpec::Line { a, b };
        for k in 0..6 {
            let (pk, pl) = (sec[k], sec[(k + 1) % 6]);
            let (dr, dz) = (pl[0] - pk[0], pl[1] - pk[1]);
            let long = (dr * dr + dz * dz).sqrt();
            let (s, c) = mid.sin_cos();
            // the outward normal of a counter-clockwise section's side is (dz, -dr)
            let out = Vec3::new(dz / long * c, dz / long * s, -dr / long);
            let middle = [0.5 * (pk[0] + pl[0]), 0.5 * (pk[1] + pl[1])];
            faces.push(FaceSpec {
                loops: vec![vec![arc(pk, a0, a1), line(at(pk, a1), at(pl, a1)), arc(pl, a1, a0), line(at(pl, a0), at(pk, a0))]],
                surface: SurfSpec::Revolved { a: at(pk, a0), b: at(pl, a0), axis_origin: Vec3::ZERO, axis: Vec3::Z, angle: FRAC_PI_2 },
                probe: Some((at(middle, mid), out)),
            });
        }
    }
    faces
}

/// A cubic Bezier chain along `curve` (a point and its derivative by the angle) from angle `from`
/// over a quarter turn in `pieces` steps, each piece with the curve's own end tangents. Its ends
/// are `first` and `last` exactly, so the faces round it share their corners to the last digit.
fn quarter_chain(curve: impl Fn(f64) -> (Vec3, Vec3), from: f64, pieces: usize, first: Vec3, last: Vec3) -> EdgeSpec {
    let step = FRAC_PI_2 / pieces as f64;
    let mut ctrl = Vec::with_capacity(3 * pieces + 1);
    ctrl.push(first);
    for i in 0..pieces {
        let (p, dp) = curve(from + step * i as f64);
        let (q, dq) = curve(from + step * (i + 1) as f64);
        let p = if i == 0 { first } else { p };
        let q = if i + 1 == pieces { last } else { q };
        ctrl.push(p + dp * (step / 3.0));
        ctrl.push(q - dq * (step / 3.0));
        ctrl.push(q);
    }
    EdgeSpec::Chain { degree: 3, ctrl: ctrl.into() }
}

/// The ring with toes that wander (the wall toe up and down the post, the plate toe in and out),
/// as 12 faces: each leg on its part's own surface (the post's cylinder, the plate's plane) up to
/// a fitted toe curve, and one ruled face between the two toe curves. These are the faces a
/// curved-face builder would sew on a real joint: nothing here is a circle but the root.
fn fitted_faces() -> Vec<FaceSpec> {
    const PIECES: usize = 24;
    let root = |a: f64| at([ROOT, 0.0], a);
    let wall = |a: f64| {
        let (s, c) = a.sin_cos();
        (Vec3::new(ROOT * c, ROOT * s, LEG + 0.4 * (3.0 * a).sin()), Vec3::new(-ROOT * s, ROOT * c, 1.2 * (3.0 * a).cos()))
    };
    let plate = |a: f64| {
        let (s, c) = a.sin_cos();
        let (r, dr) = (ROOT + LEG + 0.4 * (2.0 * a).cos(), -0.8 * (2.0 * a).sin());
        (Vec3::new(r * c, r * s, 0.0), Vec3::new(dr * c - r * s, dr * s + r * c, 0.0))
    };
    let corner: Vec<f64> = (0..4).map(|q| FRAC_PI_2 * q as f64 + 0.37).collect();
    let line = |a: Vec3, b: Vec3| EdgeSpec::Line { a, b };
    let mut faces = Vec::new();
    for q in 0..4 {
        let (a0, next, mid) = (corner[q], corner[(q + 1) % 4], corner[q] + FRAC_PI_4);
        let (r0, r1) = (root(a0), root(next));
        let (w0, w1) = (wall(a0).0, wall(next).0);
        let (p0, p1) = (plate(a0).0, plate(next).0);
        let root_arc = EdgeSpec::Arc { a: r0, b: r1, mid: root(mid) };
        let wall_toe = quarter_chain(&wall, a0, PIECES, w0, w1);
        let plate_toe = quarter_chain(&plate, a0, PIECES, p0, p1);
        let (s, c) = mid.sin_cos();
        // the leg up the post, on the post's own cylinder
        faces.push(FaceSpec {
            loops: vec![vec![wall_toe.clone(), line(w1, r1), root_arc.reversed(), line(r0, w0)]],
            surface: SurfSpec::Revolved { a: r0, b: w0, axis_origin: Vec3::ZERO, axis: Vec3::Z, angle: FRAC_PI_2 },
            probe: Some((Vec3::new(ROOT * c, ROOT * s, 1.0), Vec3::new(-c, -s, 0.0))),
        });
        // the leg on the plate, on the plate's own plane
        faces.push(FaceSpec { loops: vec![vec![root_arc.clone(), line(r1, p1), plate_toe.reversed(), line(p0, r0)]], surface: SurfSpec::Plane, probe: None });
        // the weld's face, ruled between the two toe curves: along the plate toe, then across to the wall toe
        faces.push(FaceSpec {
            loops: vec![vec![plate_toe.clone(), line(p1, w1), wall_toe.reversed(), line(w0, p0)]],
            surface: SurfSpec::Ruled { a: plate_toe, b: wall_toe },
            probe: None,
        });
    }
    faces
}

/// The ring as flat triangles, 12 to a station, as the stock-conforming wrap sews its beads.
fn flat_faces(stations: usize) -> Vec<FaceSpec> {
    let sec = section();
    let rows: Vec<[Vec3; 6]> = (0..stations)
        .map(|i| {
            let angle = TAU * i as f64 / stations as f64 + 0.37;
            sec.map(|rz| at(rz, angle))
        })
        .collect();
    let triangle = |a: Vec3, b: Vec3, c: Vec3| FaceSpec {
        loops: vec![vec![EdgeSpec::Line { a, b }, EdgeSpec::Line { a: b, b: c }, EdgeSpec::Line { a: c, b: a }]],
        surface: SurfSpec::Plane,
        probe: None,
    };
    let mut faces = Vec::with_capacity(12 * stations);
    for i in 0..stations {
        let j = (i + 1) % stations;
        for k in 0..6 {
            let l = (k + 1) % 6;
            // counter-clockwise seen from outside: this side at both stations, then the next side
            let (a, b, c, d) = (rows[i][k], rows[j][k], rows[j][l], rows[i][l]);
            faces.push(triangle(a, b, c));
            faces.push(triangle(a, c, d));
        }
    }
    faces
}

fn sew_faces(faces: &[FaceSpec]) -> Result<Body, String> {
    solidcraft_kernel::sew_touching_traced(faces).map(|(body, _)| body).map_err(|e| e.to_string())
}

/// A 40 mm tube with a 3 mm wall lying across the ring, built as `CrossingTube::cut` builds its
/// tool: the bead under its wall goes, the bead inside its bore stays.
fn crossing_tube() -> Result<Body, String> {
    let outer = solidcraft_kernel::cylinder(Vec3::new(-60.0, 1.3, 18.0), Vec3::X, 20.0, 120.0).map_err(|e| e.to_string())?;
    let bore = solidcraft_kernel::cylinder(Vec3::new(-70.0, 1.3, 18.0), Vec3::X, 17.0, 140.0).map_err(|e| e.to_string())?;
    solidcraft_kernel::boolean(&outer, &bore, BoolOp::Cut).map_err(|e| e.to_string())?.ok_or_else(|| "an empty tube wall".to_string())
}

/// The bead's vertices and edge middles, as `weld_build::boundary_points` samples it.
fn boundary_points(bead: &Body) -> Vec<Vec3> {
    let mut points: Vec<Vec3> = (0..bead.topology().vertex_count()).filter_map(|i| bead.vertex_point(i)).collect();
    points.extend((0..bead.edge_count()).filter_map(|i| {
        let curve = bead.edge_curve(i)?;
        let [a, b] = curve.interval();
        curve.point(0.5 * (a + b))
    }));
    points
}

/// How many of `points` lie inside `stock` and off its faces, as `weld_build::buried_sample` asks.
fn buried_in(points: &[Vec3], stock: &Body) -> Result<usize, String> {
    let mut buried = 0;
    for batch in points.chunks(2048) {
        let classes = stock.classify_points(batch).map_err(|e| e.to_string())?;
        let inside: Vec<Vec3> = batch.iter().copied().zip(classes).filter_map(|(p, class)| (class == PointClass::Inside).then_some(p)).collect();
        buried += stock.points_within_faces(&inside, 0.01).map_err(|e| e.to_string())?.iter().filter(|near| !**near).count();
    }
    Ok(buried)
}

/// One form of the ring through the steps of a weld branch, in seconds.
#[derive(Clone, Copy, Default)]
struct Steps {
    faces: usize,
    build: f64,
    check: f64,
    sample: f64,
    cut: f64,
    recheck: f64,
    mesh: f64,
    cut_made: bool,
}

impl Steps {
    fn uncut(&self) -> f64 {
        self.build + self.check + self.sample + self.mesh
    }
    fn branch(&self) -> f64 {
        self.uncut() + self.cut + self.recheck
    }
}

fn branch_steps(label: &str, build: impl FnOnce() -> Result<Body, String>, tube: &Body, cut: bool) -> Option<Steps> {
    let mut s = Steps::default();
    let (t, bead) = timed(&format!("{label}: build"), build);
    s.build = t;
    let bead = bead?;
    s.faces = bead.face_count();
    // what checked_deposit asks of every bead
    let (t, volume) = timed(&format!("{label}: check"), || {
        solidcraft_kernel::check_kept(&bead).map_err(|e| e.to_string())?;
        let lumps = bead.lumps().map_err(|e| e.to_string())?.len();
        if lumps != 1 {
            return Err(format!("{lumps} lumps"));
        }
        bead.volume_at(1e-6).ok_or_else(|| "no volume".to_string())
    });
    s.check = t;
    let mut points = Vec::new();
    let (t, buried) = timed(&format!("{label}: stock samples"), || {
        points = boundary_points(&bead);
        buried_in(&points, tube)
    });
    s.sample = t;
    let (ask, _) = timed(&format!("{label}: a question to the bead"), || {
        let p = points.first().copied().ok_or("no boundary point")?;
        bead.nearest_face(p).map(|_| ()).ok_or_else(|| "no nearest face".to_string())
    });
    let mut pieces = 0;
    if cut {
        let (t, made) = timed(&format!("{label}: cut by the tube wall"), || {
            solidcraft_kernel::boolean(&bead, tube, BoolOp::Cut).map_err(|e| e.to_string())?.ok_or_else(|| "nothing left".to_string())
        });
        s.cut = t;
        if let Some(made) = made {
            s.cut_made = true;
            let (t, lumps) = timed(&format!("{label}: check after the cut"), || {
                solidcraft_kernel::check_kept(&made).map_err(|e| e.to_string())?;
                Ok(made.lumps().map_err(|e| e.to_string())?.len())
            });
            s.recheck = t;
            pieces = lumps.unwrap_or(0);
        }
    }
    let (t, triangles) = timed(&format!("{label}: display mesh"), || Ok(bead.mesh(&MeshTolerance::chord(0.008)).map_err(|e| e.to_string())?.triangles.len()));
    s.mesh = t;
    let cut_text = match (cut, s.cut_made) {
        (false, _) => "left out".to_string(),
        (true, false) => format!("FAILED after {:.2} ms", s.cut * 1e3),
        (true, true) => format!("{:.2} ms, {pieces} pieces, check after {:.2} ms", s.cut * 1e3, s.recheck * 1e3),
    };
    println!(
        "LIMIT {label}: {} faces, {:.1} mm3 | build {:.2} ms | check {:.2} ms | {} stock samples {:.2} ms ({} buried) | cut {cut_text} | mesh {:.2} ms, {} triangles | first question to the bead {:.2} ms",
        s.faces,
        volume.unwrap_or(f64::NAN),
        s.build * 1e3,
        s.check * 1e3,
        points.len(),
        s.sample * 1e3,
        buried.unwrap_or(0),
        s.mesh * 1e3,
        triangles.unwrap_or(0),
        ask * 1e3
    );
    Some(s)
}

/// What a step is expected to take at `next` faces, from its last two sizes, as a power of the
/// size between 1 and 3 (2 with one size only).
fn expected(history: &[(usize, f64)], next: usize) -> f64 {
    let Some(&(n1, t1)) = history.last() else { return 0.0 };
    let power = match history.len().checked_sub(2).map(|i| history[i]) {
        Some((n0, t0)) if t0 > 0.0 && t1 > 0.0 && n1 > n0 => ((t1 / t0).ln() / (n1 as f64 / n0 as f64).ln()).clamp(1.0, 3.0),
        _ => 2.0,
    };
    t1 * (next as f64 / n1.max(1) as f64).powf(power)
}

/// How a step grew between two sizes, as a power of the face count.
fn growth(small: (usize, f64), large: (usize, f64)) -> f64 {
    if small.1 > 0.0 && large.1 > 0.0 && large.0 > small.0 { (large.1 / small.1).ln() / (large.0 as f64 / small.0 as f64).ln() } else { f64::NAN }
}

fn one_solid_two_forms() {
    println!("LIMIT one solid, two forms: a ring bead round a 38 mm post, legs {LEG}, concave, cut by the wall of a crossing 40x3 tube");
    let (_, tube) = timed("the crossing tube", crossing_tube);
    let Some(tube) = tube else { return };
    let revolved = branch_steps("exact faces, kernel revolve", revolved_ring, &tube, true);
    let sewn = branch_steps("exact faces, sewn", || sew_faces(&exact_faces()), &tube, true);
    let fitted = branch_steps("exact faces, fitted toes", || sew_faces(&fitted_faces()), &tube, true);
    let mut flat: Vec<Steps> = Vec::new();
    for stations in [8usize, 32, 128, 512, 1344] {
        let faces = 12 * stations;
        let uncut_so_far: Vec<(usize, f64)> = flat.iter().map(|s| (s.faces, s.uncut())).collect();
        let uncut = expected(&uncut_so_far, faces);
        if uncut > STEP_BUDGET {
            println!("LIMIT flat triangles, {faces} faces: left out, its build and checks alone are expected to take {uncut:.0} s");
            break;
        }
        let cuts_so_far: Vec<(usize, f64)> = flat.iter().filter(|s| s.cut_made).map(|s| (s.faces, s.cut + s.recheck)).collect();
        let cut_time = expected(&cuts_so_far, faces);
        let cut = flat.iter().all(|s| s.cut_made) && cut_time <= STEP_BUDGET;
        if !cut {
            println!("LIMIT flat triangles, {faces} faces: the cut is left out (expected {cut_time:.0} s, or a smaller cut was not made)");
        }
        let Some(steps) = branch_steps(&format!("flat triangles, {stations} stations"), || sew_faces(&flat_faces(stations)), &tube, cut) else { break };
        flat.push(steps);
    }

    let (Some(small), Some(big)) = (flat.first().copied(), flat.last().copied()) else { return };
    let a_face = |seconds: f64, s: &Steps| seconds * 1e6 / s.faces.max(1) as f64;
    println!(
        "LIMIT flat triangles at {} faces, a face: build {:.0} us, check {:.0} us, stock samples {:.0} us, mesh {:.0} us",
        big.faces,
        a_face(big.build, &big),
        a_face(big.check, &big),
        a_face(big.sample, &big),
        a_face(big.mesh, &big)
    );
    println!(
        "LIMIT growth with the face count, {} to {} faces (1 = in step with it, 2 = with its square): build {:.2}, check {:.2}, stock samples {:.2}, mesh {:.2}",
        small.faces,
        big.faces,
        growth((small.faces, small.build), (big.faces, big.build)),
        growth((small.faces, small.check), (big.faces, big.check)),
        growth((small.faces, small.sample), (big.faces, big.sample)),
        growth((small.faces, small.mesh), (big.faces, big.mesh))
    );
    let cuts: Vec<Steps> = flat.iter().copied().filter(|s| s.cut_made).collect();
    if let (Some(first), Some(last)) = (cuts.first(), cuts.last()) {
        println!(
            "LIMIT flat triangles, the largest cut made: {} faces, {:.2} s with its check, {:.0} us a face; growth from {} faces {:.2}; at {} faces that is {:.0} s a cut",
            last.faces,
            last.cut + last.recheck,
            a_face(last.cut + last.recheck, last),
            first.faces,
            growth((first.faces, first.cut + first.recheck), (last.faces, last.cut + last.recheck)),
            big.faces,
            expected(&cuts.iter().map(|s| (s.faces, s.cut + s.recheck)).collect::<Vec<_>>(), big.faces)
        );
    }
    let target = RUN_27_BRACE * 0.1;
    for (name, exact) in [("kernel revolve", revolved), ("sewn", sewn), ("fitted toes", fitted)] {
        let Some(e) = exact else { continue };
        println!(
            "LIMIT exact faces ({name}, {} faces): {:.1} ms for the whole branch, {:.1} ms of it the cut and its check; the same without a cut {:.1} ms against {:.1} ms as {} flat triangles: {:.0} times",
            e.faces,
            e.branch() * 1e3,
            (e.cut + e.recheck) * 1e3,
            e.uncut() * 1e3,
            big.uncut() * 1e3,
            big.faces,
            big.uncut() / e.uncut().max(1e-9)
        );
        println!(
            "LIMIT 10,000 times faster than Run 27's brace branch ({RUN_27_BRACE} s) is {target:.1} ms a branch: exact faces ({name}) take {:.1} ms with one cut, {:.1} ms with the three cuts that branch had",
            e.branch() * 1e3,
            (e.uncut() + 3.0 * (e.cut + e.recheck)) * 1e3
        );
    }
}

#[test]
#[ignore = "local speed-limit probe: timings only (the model from TEST_FRAME)"]
fn frame_speed_limit() {
    match std::env::var("TEST_FRAME") {
        Ok(path) => model_costs(&path),
        Err(_) => println!("LIMIT TEST_FRAME is not set: the model's part of the probe is left out"),
    }
    one_solid_two_forms();
}
