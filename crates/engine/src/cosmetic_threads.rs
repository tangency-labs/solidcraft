//! Original schematic cylindrical hatching for evaluated cosmetic threads: helical strokes that
//! turn the way the thread does. The segments lie on the displayed triangles, so neither a
//! separate cylinder nor a helical B-rep is needed.
use solidcraft_geom::prelude::*;
use std::collections::HashMap;

use cad_values::Vec3;
use solidcraft_doc::thread_forms::ThreadHand;
use solidcraft_doc::{ModelBody, ThreadInfo};
use solidcraft_geom::Mesh;

/// Shared upper bound for cosmetic strokes in one viewport/snapshot scene.
pub const MAX_SCENE_SEGMENTS: usize = 65_536;

/// Shared scene limits, including unsuccessful inspections. Camera-only frames reuse the
/// viewport's existing scene cache; scene rebuilds cannot restart this budget for each body.
pub struct Budget {
    work: usize,
    strokes: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self { work: 500_000, strokes: MAX_SCENE_SEGMENTS }
    }
}

impl Budget {
    pub fn available(&self) -> bool {
        self.work > 0 && self.strokes > 0
    }
    fn spend(&mut self, n: usize) -> bool {
        if n > self.work {
            self.work = 0;
            return false;
        }
        self.work -= n;
        self.strokes > 0
    }
    /// Bounded preflight before requesting a body's potentially refined display mesh.
    pub fn has_thread(&mut self, name: &str, threads: &[ThreadInfo]) -> bool {
        for t in threads {
            if !self.spend(1) {
                return false;
            }
            if t.body == name {
                return true;
            }
        }
        false
    }
}

/// Depth-tested, section-clippable strokes. Use the same mesh as the visible surface to avoid
/// fighting a different tessellation. There are at most 32 bands and 32,768 segments per call.
/// This is a schematic marking, not a representation of the manufactured thread profile.
pub fn segments(body: &ModelBody, mesh: &Mesh, threads: &[ThreadInfo]) -> Vec<(Vec3, Vec3)> {
    segments_with_budget(body, mesh, threads, &mut Budget::default())
}

/// Generate one body's strokes, charging all inspections and emitted segments to the scene.
pub fn segments_with_budget(body: &ModelBody, mesh: &Mesh, threads: &[ThreadInfo], budget: &mut Budget) -> Vec<(Vec3, Vec3)> {
    let mut out = Vec::new();
    // Spread a readable schematic density across ordinary assemblies before hitting a hard
    // scene cap. A large set of fine-pitch threads need not consume the budget on its first
    // few occurrences. This is deliberately independent of camera motion and scene caching.
    let bands = (768.0 / threads.len().max(1) as f64).clamp(4.0, 32.0);
    if body.body.is_mesh() {
        return out;
    }
    for t in threads {
        if !budget.spend(1) {
            return out;
        }
        if t.body != body.name {
            continue;
        }
        let length = t.end - t.start;
        if !t.axis_point.is_finite()
            || !t.axis.is_finite()
            || !length.is_finite()
            || length <= 0.0
            || !t.start.is_finite()
            || !t.pitch.is_finite()
            || t.pitch <= 0.0
            || !t.major_diameter.is_finite()
            || t.major_diameter <= 0.0
            || !t.radius.is_finite()
            || t.radius <= 0.0
        {
            continue;
        }
        let seed = if t.axis.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let Some(u) = t.axis.cross(seed).normalized() else { continue };
        let tilt = 0.18 * t.radius;
        let spacing = t.pitch.max((length + 2.0 * tilt) / bands);
        // One interleaved stroke per start of the thread, each rising `starts` band spacings a
        // turn: with the spacing at the pitch, the thread's own lead. Where the band limit above
        // widens the spacing, the lead and the slope grow with it. A whole number, so a stroke
        // goes on across the seam at the half turn. A thread takes 1 to 8 starts; a saved record
        // past that is held to 64.
        let starts = f64::from(t.starts.clamp(1, 64));
        // A right-hand thread rises as it turns anticlockwise about its axis, as a modelled one
        // is cut (`eval_thread`); "both" draws the two crossing.
        let hands: &[f64] = match t.hand {
            ThreadHand::Right => &[1.0],
            ThreadHand::Left => &[-1.0],
            ThreadHand::Both => &[1.0, -1.0],
        };
        let tolerance = (t.radius * 1e-6).max(1e-7);
        let mut faces = HashMap::new();
        for (tri, face) in mesh.triangles.iter().zip(&mesh.tri_face) {
            if !budget.spend(1) || out.len() >= 32_768 {
                return out;
            }
            let matched = if let Some(found) = faces.get(face) {
                *found
            } else {
                // face_surface traverses to `face`; charge that traversal too. No unbounded
                // face collection or full-mesh scan occurs before the budget is checked.
                if !budget.spend((*face as usize).saturating_add(1)) {
                    return out;
                }
                let surface = solidcraft_kernel::guard("cosmetic thread surface", || Ok(solidcraft_kernel::face_surface(&body.body, *face as usize)))
                    .ok()
                    .flatten();
                let found = match surface {
                    Some(solidcraft_kernel::FaceSurface::Cylinder { origin, axis, radius }) => {
                        let offset = origin - t.axis_point;
                        axis.dot(t.axis).abs() > 1.0 - 1e-6
                            && (offset - t.axis * offset.dot(t.axis)).len() < tolerance
                            && (radius - t.radius).abs() < tolerance
                    }
                    _ => false,
                };
                faces.insert(*face, found);
                found
            };
            if !matched {
                continue;
            }
            let Some(points) = mesh.tri(tri) else { continue };
            let [a, b, c] = points;
            let center = (a + b + c) / 3.0 - t.axis_point;
            let radial = center - t.axis * center.dot(t.axis);
            // Mesh winding distinguishes a bore from a shaft without rescanning the entire
            // mesh for every cylindrical face.
            let inward = (b - a).cross(c - a).dot(radial) < 0.0;
            if inward != t.internal {
                continue;
            }
            for &hand in hands {
                // Helical bands round the placed cylindrical wall, in the thread's hand. The
                // world-axis seed only sets where round the wall a stroke starts.
                let Some(phase) = cad_geom::cylinder::helix_phases(
                    points.map(Into::into),
                    t.axis_point.into(),
                    t.axis.vec().into(),
                    u.into(),
                    t.start,
                    spacing,
                    hand * starts,
                ) else {
                    continue;
                };
                // A long face can extend far beyond a short threaded interval. Restrict the
                // candidate bands before the loop so its budget never hides that interval. The
                // angles lie within a whole turn either way, so a stroke in the interval has a
                // phase within `starts` of it.
                let lo = phase.into_iter().fold(f64::INFINITY, f64::min).max(-starts).ceil();
                let hi = phase.into_iter().fold(f64::NEG_INFINITY, f64::max).min(length / spacing + starts).floor();
                if !lo.is_finite() || !hi.is_finite() || lo.abs() > 1e9 || hi.abs() > 1e9 {
                    continue;
                }
                for band in (lo as i64..=hi as i64).take(64) {
                    if !budget.spend(1) || out.len() >= 32_768 {
                        return out;
                    }
                    let mut hits = Vec::with_capacity(2);
                    for (i, j) in [(0, 1), (1, 2), (2, 0)] {
                        let (Some(&a), Some(&b), Some(&fa), Some(&fb)) = (points.get(i), points.get(j), phase.get(i), phase.get(j)) else { continue };
                        let level = band as f64;
                        if (fa <= level && fb > level) || (fb <= level && fa > level) {
                            hits.push(a + (b - a) * ((level - fa) / (fb - fa)));
                        }
                    }
                    if let [a, b] = hits.as_slice()
                        && let Some(pair) = trim(*a, *b, t)
                    {
                        out.push(pair);
                        budget.strokes -= 1;
                    }
                }
            }
        }
    }
    out
}

fn trim(a: Vec3, b: Vec3, t: &ThreadInfo) -> Option<(Vec3, Vec3)> {
    let z = (a - t.axis_point).dot(t.axis);
    let dz = (b - a).dot(t.axis);
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    if dz.abs() < 1e-12 {
        if z < t.start || z > t.end {
            return None;
        }
    } else {
        let p = (t.start - z) / dz;
        let q = (t.end - z) / dz;
        lo = lo.max(p.min(q));
        hi = hi.min(p.max(q));
    }
    (hi > lo).then(|| (a + (b - a) * lo, a + (b - a) * hi))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::Session;
    use serde_json::json;

    fn run(s: &mut Session, command: &str, params: serde_json::Value) {
        s.execute(command, &params).unwrap();
    }

    /// How many strokes turn right-handed and how many left-handed about the world z line
    /// through `centre`: a stroke from `a` to `b` turns anticlockwise seen from +z by the sign of
    /// the z part of (a - centre) x (b - centre), and rises by b.z - a.z. A right-hand stroke
    /// rises as it turns anticlockwise, whichever way the thread's axis points. Strokes that
    /// barely turn or rise are left out.
    fn hands_about_z(lines: &[(Vec3, Vec3)], centre: [f64; 2]) -> (usize, usize) {
        let (mut right, mut left) = (0, 0);
        for (a, b) in lines {
            let (ax, ay, bx, by) = (a.x - centre[0], a.y - centre[1], b.x - centre[0], b.y - centre[1]);
            let turn = (ax * by - ay * bx) / (cad_geom::det::hypot(ax, ay) * cad_geom::det::hypot(bx, by));
            let rise = b.z - a.z;
            if turn.abs() < 1e-9 || rise.abs() < 1e-9 {
                continue;
            }
            if turn * rise > 0.0 { right += 1 } else { left += 1 }
        }
        (right, left)
    }

    /// The strokes wind the way the thread turns, on a shaft and in a bore alike, so a thread
    /// reads as its own hand from every side: right, left, or both crossing. A flat tilted ring
    /// rose on one side and fell on the other, so it had as many strokes of each hand. Each part
    /// is also turned upside down, so the threads' axes point both ways along z.
    #[test]
    fn cosmetic_strokes_turn_the_way_the_thread_does_on_shafts_and_in_bores() {
        let mut axes = Vec::new();
        for internal in [false, true] {
            for turned in [false, true] {
                for hand in ["right", "left", "both"] {
                    let mut s = Session::default();
                    let face = if internal {
                        run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0],"body_name":"Part"}));
                        run(&mut s, "solid.hole", json!({"position":[10,10,10],"diameter":5,"direction":[0,0,-1]}));
                        json!([12.5, 10, 5])
                    } else {
                        run(&mut s, "solid.cylinder", json!({"radius":3,"height":10,"body_name":"Part"}));
                        json!([3, 0, 5])
                    };
                    run(&mut s, "solid.thread", json!({"face":face,"designation":"M6","hand":hand}));
                    if turned {
                        run(&mut s, "solid.move", json!({"bodies":["Part"],"axis":[1,0,0],"angle":"180 deg"}));
                    }
                    let st = s.world_state().unwrap();
                    let body = &st.bodies[0];
                    assert_eq!(st.threads.len(), 1);
                    let t = &st.threads[0];
                    axes.push(t.axis.z);
                    let (right, left) = hands_about_z(&segments(body, &body.mesh(), &st.threads), [t.axis_point.x, t.axis_point.y]);
                    let case = format!("internal={internal} turned={turned} hand={hand} axis={:?}: {right} right, {left} left", t.axis);
                    match hand {
                        "right" => assert!(right > 20 && left == 0, "{case}"),
                        "left" => assert!(left > 20 && right == 0, "{case}"),
                        _ => assert!(right > 20 && left > 20, "{case}"),
                    }
                }
            }
        }
        assert!(axes.iter().any(|z| *z > 0.5) && axes.iter().any(|z| *z < -0.5), "{axes:?}");
    }

    /// A thread of one start draws one helical line, and a thread of several starts as many
    /// interleaved lines: along the shaft the lines are a band spacing apart, and each rises its
    /// lead, the starts times that spacing, in a turn. Measured on the strokes in world terms:
    /// the spacing where they cross a half-plane through the axis (a radian round from x, off the
    /// mesh's seam), and the rise per turn from each
    /// stroke's change in z over its change in angle about z.
    #[test]
    fn cosmetic_strokes_draw_one_line_per_start() {
        let median = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v.get(v.len() / 2).copied().unwrap()
        };
        for starts in [1u32, 2, 3, 5] {
            for hand in ["right", "left"] {
                let mut s = Session::default();
                run(&mut s, "solid.cylinder", json!({"radius":5,"height":30,"body_name":"Part"}));
                run(&mut s, "solid.thread", json!({"face":[5,0,15],"designation":"M10","hand":hand,"starts":starts}));
                let st = s.world_state().unwrap();
                assert_eq!(st.threads[0].starts, starts);
                let body = &st.bodies[0];
                let lines = segments(body, &body.mesh(), &st.threads);
                let mut crossings = Vec::new();
                let mut leads = Vec::new();
                let (sn, cs) = cad_geom::det::sin_cos(1.0);
                for (a, b) in &lines {
                    // across the half-plane: the side is the z part of dir x p, dir = (cs, sn, 0)
                    let (sa, sb) = (cs * a.y - sn * a.x, cs * b.y - sn * b.x);
                    if cs * a.x + sn * a.y > 0.0 && (sa < 0.0) != (sb < 0.0) {
                        crossings.push(a.z + (b.z - a.z) * sa / (sa - sb));
                    }
                    let turn = cad_geom::det::atan2(a.x * b.y - a.y * b.x, a.x * b.x + a.y * b.y);
                    if turn.abs() > 1e-3 {
                        leads.push((b.z - a.z) / turn * std::f64::consts::TAU);
                    }
                }
                crossings.sort_by(f64::total_cmp);
                let spacing = median(crossings.windows(2).map(|w| w[1] - w[0]).collect());
                let lead = median(leads);
                let lines_per_turn = lead.abs() / spacing;
                let case = format!("starts={starts} hand={hand}: spacing {spacing}, lead {lead}, {} crossings", crossings.len());
                assert!(crossings.len() > 10, "{case}");
                // M10 is 1.5 mm a pitch; 30 mm of thread is within 32 bands, so the spacing is the pitch
                assert!((spacing - 1.5).abs() < 1e-3, "{case}");
                assert!((lines_per_turn - f64::from(starts)).abs() < 0.02, "{case}");
                assert_eq!(lead > 0.0, hand == "right", "{case}");
            }
        }
    }

    /// A mirrored copy of a body with a right-hand tapped hole has a left-hand thread (#30981),
    /// and its strokes turn left-handed while the original's still turn right-handed.
    #[test]
    fn a_mirrored_bodys_strokes_turn_the_other_way() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0],"body_name":"Plate"}));
        run(&mut s, "solid.hole", json!({"position":[10,10,10],"direction":[0,0,-1],"thread":"M6"}));
        run(&mut s, "solid.mirror", json!({"bodies":["Plate"],"plane":"YZ"}));
        let st = s.world_state().unwrap();
        assert_eq!(st.threads.len(), 2);
        for body in &st.bodies {
            let thread = st.threads.iter().find(|t| t.body == body.name).unwrap();
            let mirrored = body.name != "Plate";
            assert_eq!(thread.hand, if mirrored { ThreadHand::Left } else { ThreadHand::Right }, "{}", body.name);
            let centre = [if mirrored { -10.0 } else { 10.0 }, 10.0];
            let (right, left) = hands_about_z(&segments(body, &body.mesh(), &st.threads), centre);
            if mirrored {
                assert!(left > 20 && right == 0, "{}: {right} right, {left} left", body.name);
            } else {
                assert!(right > 20 && left == 0, "{}: {right} right, {left} left", body.name);
            }
        }
    }

    #[test]
    fn modeled_threads_do_not_receive_cosmetic_strokes() {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":3,"height":4}));
        let before = s.world_state().unwrap().bodies[0].mesh().triangles.len();
        run(&mut s, "solid.thread", json!({"face":[3,0,3],"designation":"M6","length":2,"modeled":true}));
        let st = s.world_state().unwrap();
        assert!(st.threads.is_empty());
        assert_ne!(st.bodies[0].mesh().triangles.len(), before);
        assert!(segments(&st.bodies[0], &st.bodies[0].mesh(), &st.threads).is_empty());
    }

    #[test]
    fn selection_preview_shows_tapped_hole_markings() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Part"}));
        run(&mut s, "solid.hole", json!({"position":[10,10,10],"direction":[0,0,-1],"thread":"M6"}));
        let mut cam = solidcraft_viewport::Camera::default();
        let scene = crate::view::selection_scene(&s, &mut cam, &["Part".into()], &crate::view::Palette::DEFAULT).unwrap();
        assert!(scene.lines.iter().any(|l| l.width == 0.85 && !l.on_top));
    }

    #[test]
    fn downstream_enlargement_is_not_mistaken_for_the_threaded_wall() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10}));
        run(&mut s, "solid.hole", json!({"position":[10,10,10],"direction":[0,0,-1],"thread":"M6"}));
        run(&mut s, "solid.hole", json!({"position":[10,10,10],"direction":[0,0,-1],"diameter":8,"depth":3}));
        let st = s.world_state().unwrap();
        let body = &st.bodies[0];
        let lines = segments(body, &body.mesh(), &st.threads);
        assert!(!lines.is_empty());
        for p in lines.iter().flat_map(|(a, b)| [a, b]) {
            assert!(p.z <= 7.0 + 1e-6, "enlarged smooth wall must be unmarked: {p:?}");
        }
    }

    #[test]
    fn many_occurrences_have_matching_metadata_and_share_work_and_output_limits() {
        let mut s = Session::default();
        let c = s.execute("component.create", &json!({"name":"Pegs"})).unwrap();
        run(&mut s, "solid.cylinder", json!({"radius":3,"height":20}));
        run(&mut s, "solid.thread", json!({"face":[3,0,10],"designation":"M6"}));
        for i in 1..96 {
            run(&mut s, "occurrence.copy", json!({"component":c["component"],"translate":[i*8,0,0]}));
        }
        let st = s.world_state().unwrap();
        assert_eq!(st.bodies.len(), 96);
        assert_eq!(st.threads.len(), 96);
        let started = std::time::Instant::now();
        let mut budget = Budget::default();
        let mut count = 0;
        for b in &st.bodies {
            assert!(st.threads.iter().any(|t| t.body == b.name));
            assert!(!segments(b, &b.mesh(), &st.threads).is_empty(), "{}", b.name);
            if budget.available() {
                count += segments_with_budget(b, &b.mesh(), &st.threads, &mut budget).len();
            }
        }
        eprintln!("96 occurrences: {count} strokes; {} work units left; {:?} including per-occurrence verification", budget.work, started.elapsed());
        assert!(count > 1000 && count <= MAX_SCENE_SEGMENTS);
        let mut stale = st.threads.clone();
        for t in &mut stale {
            t.radius *= 2.0;
        }
        let mut budget = Budget { work: 10_000, strokes: MAX_SCENE_SEGMENTS };
        let mut seen = 0;
        for b in st.bodies.iter().cycle().take(1000) {
            if !budget.available() {
                break;
            }
            assert!(segments_with_budget(b, &b.mesh(), &stale, &mut budget).is_empty());
            seen += 1;
        }
        assert!(seen > 1);
        assert_eq!(budget.work, 0);
        assert_eq!(budget.strokes, MAX_SCENE_SEGMENTS);
    }

    #[test]
    fn tapped_hole_marks_survive_reopen_and_rotated_occurrences() {
        let mut s = Session::default();
        // This fixture rotates its first component; new assemblies ground that part by default.
        let c = s.execute("component.create", &json!({"name":"Plate","grounded":false})).unwrap();
        run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"PlateBody"}));
        run(&mut s, "solid.hole", json!({"position":[10,10,10],"direction":[0,0,-1],"thread":"M6","depth":7}));
        run(&mut s, "occurrence.move", json!({"occurrence":c["occurrence"],"translate":[30,20,10],"axis":[1,0,0],"angle":"90 deg","capture":true}));
        let saved = s.doc.to_json();
        let reopened = solidcraft_doc::Document::from_json(&saved).unwrap();
        let mut s = Session::new(reopened);
        let st = s.world_state().unwrap();
        assert_eq!(st.threads.len(), 1);
        assert!(st.threads[0].axis.z.abs() < 1e-6);
        let body = &st.bodies[0];
        let lines = segments(body, &body.mesh(), &st.threads);
        assert!(lines.len() > 20);
        let t = &st.threads[0];
        for p in lines.iter().flat_map(|(a, b)| [a, b]) {
            let z = (*p - t.axis_point).dot(t.axis);
            assert!(z >= t.start - 1e-8 && z <= t.end + 1e-8);
        }
        let mut tiny = t.clone();
        tiny.pitch = 1e-12;
        assert!(segments(body, &body.mesh(), &[tiny]).len() <= 32_768);
        s.execute("solid.thread", &json!({"face":[0,0,0],"designation":"bad"})).unwrap_err();
        assert_eq!(s.doc.to_json(), saved);
    }

    #[test]
    fn cosmetic_internal_and_external_marks_preserve_geometry_and_partial_extent() {
        for internal in [false, true] {
            let mut s = Session::default();
            if internal {
                run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Part"}));
                run(&mut s, "solid.hole", json!({"position":[10,10,10],"diameter":5,"direction":[0,0,-1]}));
            } else {
                run(&mut s, "solid.cylinder", json!({"radius":3,"height":10,"body_name":"Part"}));
            }
            let before = s.world_state().unwrap().bodies[0].mesh();
            let face = if internal { json!([12.5, 10, 9]) } else { json!([3, 0, 9]) };
            run(&mut s, "solid.thread", json!({"face":face,"designation":"M6","length":4,"modeled":false}));
            let st = s.world_state().unwrap();
            let body = &st.bodies[0];
            assert_eq!(before.positions, body.mesh().positions);
            assert_eq!(before.triangles, body.mesh().triangles);
            let saved = s.doc.to_json();
            let lines = segments(body, &body.mesh(), &st.threads);
            assert!(lines.len() > 20, "{internal}: {}", lines.len());
            let t = &st.threads[0];
            for p in lines.iter().flat_map(|(a, b)| [a, b]) {
                let z = (*p - t.axis_point).dot(t.axis);
                assert!(z >= t.start - 1e-8 && z <= t.end + 1e-8);
                assert!(p.is_finite());
            }
            assert!(segments(body, &body.mesh(), &[]).is_empty());
            for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                for field in 0..5 {
                    let mut hostile = t.clone();
                    match field {
                        0 => hostile.pitch = value,
                        1 => hostile.start = value,
                        2 => hostile.end = value,
                        3 => hostile.axis_point.x = value,
                        _ => hostile.radius = value,
                    }
                    assert!(segments(body, &body.mesh(), &[hostile]).is_empty());
                }
            }
            assert_eq!(s.doc.to_json(), saved);
            let scene = crate::view::scene(&s, &solidcraft_viewport::Camera::default()).unwrap();
            assert!(!scene.lines.iter().any(|l| l.width == 0.85), "ordinary snapshots preserve the default-off behavior");
            for distance in [25.0, 60.0] {
                let cam = solidcraft_viewport::Camera {
                    target: if internal { Vec3::new(10., 10., 5.) } else { Vec3::new(0., 0., 5.) },
                    distance,
                    ..Default::default()
                };
                for section in [Vec::new(), vec![crate::SectionPlane { id: 1, origin: cam.target, normal: Vec3::X }]] {
                    let mut scene = crate::view::scene_with_thread_markings(
                        &s,
                        &cam,
                        &section,
                        crate::view::world_curve_parts,
                        &crate::view::Palette::DEFAULT,
                        Default::default(),
                        true,
                    )
                    .unwrap();
                    assert!(scene.lines.iter().any(|l| l.width == 0.85 && !l.on_top));
                    let marked = solidcraft_viewport::render(&scene, &cam, 320, 240).rgba;
                    scene.lines.retain(|l| l.width != 0.85);
                    let plain = solidcraft_viewport::render(&scene, &cam, 320, 240).rgba;
                    let changed = marked.as_chunks::<4>().0.iter().zip(plain.as_chunks::<4>().0.iter()).filter(|(a, b)| a != b).count();
                    assert!(changed > 15, "internal={internal}, distance={distance}, section={section:?}: {changed}");
                }
            }
            s.execute("edit.undo", &json!({})).unwrap();
            assert!(s.world_state().unwrap().threads.is_empty());
        }
    }
}
