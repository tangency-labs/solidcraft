//! Original schematic cylindrical hatching for evaluated cosmetic threads: helical strokes that
//! turn the way the thread does. The segments lie on the displayed triangles, so neither a
//! separate cylinder nor a helical B-rep is needed.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use cad_geom::helix_hatch::{HelixHatch, Wall, cover_mesh, hatch_mesh};
use cad_values::Vec3;
use solidcraft_doc::thread_forms::ThreadHand;
use solidcraft_doc::{ModelBody, ThreadInfo};
use solidcraft_geom::Mesh;

/// The turns of thread a scene draws one by one. One with more draws every second turn, or every
/// third and so on, on all its threads alike: each thread stays marked, only less densely. At
/// Normal display quality a turn is about 32 segments, so this is some 500,000: 16 MB, and
/// 1.6 ms a frame on a GTX 1650 (2019, entry level).
const SCENE_TURNS: f64 = 16_384.0;

/// The most turns one thread draws: a two-metre rod at a pitch of half a millimetre. It keeps a
/// pitch near zero from taking the scene's turns from every other thread.
const THREAD_TURNS: f64 = 4_096.0;

/// The most segments a scene gets, whatever its meshes: a guard against running out of memory,
/// several times what [`SCENE_TURNS`] comes to.
pub const MAX_SCENE_SEGMENTS: usize = 1 << 21;

/// The most groove triangles a scene gets, as [`MAX_SCENE_SEGMENTS`] is for the strokes: some 75 MB
/// with their vertices on the GPU, about what that many segments take.
const MAX_SCENE_GROOVES: usize = 1 << 19;

/// The cosmetic threads of one scene: which body each is on, and how densely they are drawn.
///
/// The density comes from all the threads of the design, shown or not, and from nothing else:
/// hiding a part, moving the camera and dragging a part (the still and the moving parts are drawn
/// as two scenes) leave every stroke where it was.
pub struct Markings<'a> {
    by_body: HashMap<&'a str, Vec<&'a ThreadInfo>>,
    /// Every how many turns a stroke is drawn.
    every: f64,
    left: usize,
    /// What is left of [`MAX_SCENE_GROOVES`].
    grooves_left: usize,
}

impl<'a> Markings<'a> {
    pub fn new(threads: &'a [ThreadInfo]) -> Self {
        let mut by_body: HashMap<&str, Vec<&ThreadInfo>> = HashMap::new();
        let mut turns = 0.0;
        for t in threads.iter().filter(|t| drawable(t)) {
            by_body.entry(t.body.as_str()).or_default().push(t);
            turns += (t.end - t.start) / spacing(t, 1.0) * hands(t.hand).len() as f64;
        }
        Self { by_body, every: (turns / SCENE_TURNS).ceil().max(1.0), left: MAX_SCENE_SEGMENTS, grooves_left: MAX_SCENE_GROOVES }
    }

    /// Whether the body called `name` has a thread to mark. Ask before asking for its mesh.
    pub fn marks(&self, name: &str) -> bool {
        self.left > 0 && self.by_body.contains_key(name)
    }

    /// `body`'s strokes, on the triangles of `mesh`: the mesh it is shown with, or the strokes
    /// fight the surface for the same pixels. They are depth tested and cut by a section as edges
    /// are. A schematic marking, not the manufactured thread's profile.
    pub fn segments(&mut self, body: &ModelBody, mesh: &Mesh) -> Vec<(Vec3, Vec3)> {
        self.sized(body, mesh).into_iter().map(|([a, b], _)| (a.into(), b.into())).collect()
    }

    /// [`Self::segments`], each with its [`sizes`].
    fn sized(&mut self, body: &ModelBody, mesh: &Mesh) -> Vec<([[f64; 3]; 2], [f64; 2])> {
        let Some(threads) = self.by_body.get(body.name.as_str()).filter(|_| !body.body.is_mesh()) else { return Vec::new() };
        let (mut hatches, sizes): (Vec<HelixHatch>, Vec<[f64; 2]>) =
            threads.iter().flat_map(|t| hatches(t, self.every).map(|hatch| (hatch, sizes(t, self.every)))).unzip();
        let out = hatch_mesh(mesh, &mut hatches, |face| face_wall(body, face), self.left);
        self.left -= out.len();
        out.into_iter().filter_map(|(i, stroke)| Some((stroke, *sizes.get(i)?))).collect()
    }

    /// `body`'s threaded walls, for the picture of a groove that repeats from stroke to stroke.
    pub fn grooves(&mut self, body: &ModelBody, mesh: &Mesh) -> Vec<Groove> {
        let Some(threads) = self.by_body.get(body.name.as_str()).filter(|_| !body.body.is_mesh()) else { return Vec::new() };
        let (mut hatches, ups): (Vec<HelixHatch>, Vec<f64>) = threads.iter().flat_map(|t| hatches(t, self.every).map(|hatch| (hatch, up(t)))).unzip();
        let out = cover_mesh(mesh, &mut hatches, |face| face_wall(body, face), self.grooves_left);
        self.grooves_left -= out.len();
        let corner = |([x, y, z], phase): ([f64; 3], f64), up: f64| [x, y, z, phase * up, 0.5].map(|v| v as f32);
        out.into_iter().filter_map(|(i, corners)| ups.get(i).map(|up| corners.map(|c| corner(c, *up)))).collect()
    }
}

/// A stroke's ends as a window draws them, and its [`sizes`].
pub type Stroke = ([[f32; 3]; 2], [f32; 2]);

/// A triangle of a threaded wall, its corners `[x, y, z, s, t]`: a point, and its place on the picture
/// of a groove. `s` is a whole number on a stroke and rises upwards to the next, whichever way the
/// thread's axis points, so the picture's light falls from above; `t` is the picture's middle.
pub type Groove = [[f32; 5]; 3];

/// What a window draws on a body's threaded walls.
#[derive(Debug, Default, PartialEq)]
pub struct Marks {
    pub strokes: Vec<Stroke>,
    pub grooves: Vec<Groove>,
}

/// The strokes of the bodies in a window's scene, kept for its next one: dragging a section or
/// changing a colour builds the scene again, and no stroke moves.
#[derive(Clone, Default)]
pub struct Strokes(Arc<Mutex<HashMap<usize, Kept>>>);

/// One body's strokes, by the address of the mesh they lie on, which is held so its address stays
/// its own.
struct Kept {
    mesh: Arc<Mesh>,
    /// What they were made from besides the mesh.
    threads: Vec<ThreadInfo>,
    every: f64,
    marks: Arc<Marks>,
    /// Whether a scene has asked for them since the last [`Strokes::prune`].
    used: bool,
}

impl Strokes {
    /// `body`'s strokes in the scene of `markings` ([`Markings::segments`]) and the walls they are on,
    /// made the first time.
    pub fn of(&self, markings: &mut Markings, body: &ModelBody, mesh: &Arc<Mesh>) -> Arc<Marks> {
        let key = Arc::as_ptr(mesh) as usize;
        let threads = markings.by_body.get(body.name.as_str()).map(Vec::as_slice).unwrap_or_default();
        if let Ok(mut map) = self.0.lock()
            && let Some(kept) = map.get_mut(&key)
            && Arc::ptr_eq(&kept.mesh, mesh)
            && kept.every == markings.every
            && kept.threads.iter().eq(threads.iter().copied())
            && kept.marks.strokes.len() < markings.left
            && kept.marks.grooves.len() < markings.grooves_left
        {
            kept.used = true;
            markings.left -= kept.marks.strokes.len();
            markings.grooves_left -= kept.marks.grooves.len();
            return kept.marks.clone();
        }
        let threads = threads.iter().map(|t| (*t).clone()).collect();
        let strokes = markings.sized(body, mesh).into_iter().map(|(ends, sizes)| (ends.map(|p| p.map(|x| x as f32)), sizes.map(|x| x as f32)));
        let marks = Arc::new(Marks { strokes: strokes.collect(), grooves: markings.grooves(body, mesh) });
        // Marks the scene's limits cut short are not this body's in another scene.
        if markings.left > 0
            && markings.grooves_left > 0
            && let Ok(mut map) = self.0.lock()
        {
            map.insert(key, Kept { mesh: mesh.clone(), threads, every: markings.every, marks: marks.clone(), used: true });
        }
        marks
    }

    /// Let go of the strokes no scene has asked for since the last call. Undo steps hold the meshes
    /// of earlier states, so a mesh still in use somewhere does not mean its strokes are.
    pub fn prune(&self) {
        if let Ok(mut map) = self.0.lock() {
            map.retain(|_, kept| std::mem::take(&mut kept.used));
        }
    }
}

/// `body`'s strokes in a scene with these `threads`.
pub fn segments(body: &ModelBody, mesh: &Mesh, threads: &[ThreadInfo]) -> Vec<(Vec3, Vec3)> {
    Markings::new(threads).segments(body, mesh)
}

/// Whether a thread's record can be drawn: one saved without its wall's radius has 0 there.
fn drawable(t: &ThreadInfo) -> bool {
    let positive = |v: f64| v.is_finite() && v > 0.0;
    t.axis_point.is_finite()
        && t.axis.is_finite()
        && t.start.is_finite()
        && positive(t.end - t.start)
        && [t.pitch, t.major_diameter, t.radius].into_iter().all(positive)
}

/// How far apart along the axis a thread's strokes are when every `every`th turn is drawn: at 1
/// the pitch, or more where that gives over [`THREAD_TURNS`].
fn spacing(t: &ThreadInfo, every: f64) -> f64 {
    t.pitch.max((t.end - t.start) / THREAD_TURNS) * every
}

/// What a window fades a thread's strokes by, in millimetres: how far apart they are along the axis,
/// and the diameter of their wall. The strokes of two hands cross, so they cover twice as much of the
/// wall, as if they were half as far apart.
fn sizes(t: &ThreadInfo, every: f64) -> [f64; 2] {
    [spacing(t, every) / hands(t.hand).len() as f64, 2.0 * t.radius]
}

/// Which way along a thread's axis is up: 1 along it, -1 against it. A thread that lies flat takes
/// the world's y for up, then its x, so threads side by side are lit alike.
fn up(t: &ThreadInfo) -> f64 {
    let along = [t.axis.z, t.axis.y, t.axis.x].into_iter().find(|v| v.abs() > 1e-6);
    along.map_or(1.0, f64::signum)
}

/// The senses a thread's strokes turn in, 1 for a right hand: such a thread rises as it turns
/// anticlockwise about its axis, as a modelled one is cut (`eval_thread`). "Both" draws the two
/// crossing.
fn hands(hand: ThreadHand) -> &'static [f64] {
    match hand {
        ThreadHand::Right => &[1.0],
        ThreadHand::Left => &[-1.0],
        ThreadHand::Both => &[1.0, -1.0],
    }
}

/// A thread's strokes, one hatch for each hand. There is one interleaved stroke per start, each
/// rising `starts` spacings a turn: with the spacing at the pitch, the thread's own lead. A thread
/// takes 1 to 8 starts; a saved record past that is held to 64.
fn hatches(t: &ThreadInfo, every: f64) -> impl Iterator<Item = HelixHatch> {
    let starts = f64::from(t.starts.clamp(1, 64));
    hands(t.hand).iter().filter_map(move |hand| HelixHatch::new(wall(t), t.internal, [t.start, t.end], spacing(t, every), hand * starts))
}

fn wall(t: &ThreadInfo) -> Wall {
    Wall { point: t.axis_point.into(), axis: t.axis.vec().into(), radius: t.radius }
}

/// The cylinder face `face` of `body` lies on. Another surface is no thread's wall any more.
fn face_wall(body: &ModelBody, face: u32) -> Option<Wall> {
    let surface = solidcraft_kernel::guard("cosmetic thread surface", || Ok(solidcraft_kernel::face_surface(&body.body, face as usize)));
    match surface.ok().flatten()? {
        solidcraft_kernel::FaceSurface::Cylinder { origin, axis, radius } => Some(Wall { point: origin.into(), axis: axis.vec().into(), radius }),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::Session;
    use serde_json::json;
    use solidcraft_geom::prelude::*;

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

    /// A picture of the view has the grooves when it has the strokes, and none over the colours of
    /// an analysis.
    #[test]
    fn a_picture_has_the_grooves_with_the_strokes() {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":3,"height":10}));
        run(&mut s, "solid.thread", json!({"face":[3,0,5],"designation":"M6"}));
        let grooves = |s: &Session, threads: bool| {
            let palette = crate::view::Palette::DEFAULT;
            let cam = solidcraft_viewport::Camera::default();
            let scene = crate::view::scene_with_thread_markings(s, &cam, &[], crate::view::world_curve_parts, &palette, Default::default(), threads);
            scene.unwrap().grooves.len()
        };
        assert!(grooves(&s, true) > 20, "{}", grooves(&s, true));
        assert_eq!(grooves(&s, false), 0);
        s.analysis = Some(crate::SurfaceAnalysis::Curvature { radius: 5.0 });
        assert_eq!(grooves(&s, true), 0);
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

    /// Which of the `threads` on `body` the strokes `lines` are on: for each stroke the thread
    /// whose axis is nearest.
    fn marked(lines: &[(Vec3, Vec3)], body: &str, threads: &[ThreadInfo]) -> std::collections::BTreeSet<usize> {
        lines
            .iter()
            .filter_map(|(a, b)| {
                let mid = (*a + *b) / 2.0;
                let away = |t: &ThreadInfo| {
                    let v = mid - t.axis_point;
                    (v - t.axis * v.dot(t.axis)).len()
                };
                let on = threads.iter().enumerate().filter(|(_, t)| t.body == body);
                on.min_by(|(_, s), (_, t)| away(s).total_cmp(&away(t))).map(|(i, _)| i)
            })
            .collect()
    }

    /// The heights at which the strokes cross the half-plane through the z line at `centre` a
    /// radian round from x (off the mesh's seam), rising.
    fn crossings(lines: &[(Vec3, Vec3)], centre: [f64; 2]) -> Vec<f64> {
        let (sn, cs) = cad_geom::det::sin_cos(1.0);
        let mut at: Vec<f64> = lines
            .iter()
            .filter_map(|(a, b)| {
                let (ax, ay, bx, by) = (a.x - centre[0], a.y - centre[1], b.x - centre[0], b.y - centre[1]);
                let (sa, sb) = (cs * ay - sn * ax, cs * by - sn * bx);
                (cs * ax + sn * ay > 0.0 && (sa < 0.0) != (sb < 0.0)).then(|| a.z + (b.z - a.z) * sa / (sa - sb))
            })
            .collect();
        at.sort_by(f64::total_cmp);
        at
    }

    /// Every tapped hole of a part is marked over its whole depth, however many there are
    /// (#36120: of these 100, 14 were).
    #[test]
    fn every_tapped_hole_of_a_part_is_marked() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":110,"width":110,"height":10,"corner":[0,0,0],"body_name":"Plate"}));
        run(&mut s, "solid.hole", json!({"position":[10,10,10],"direction":[0,0,-1],"thread":"M6","name":"Tap"}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features":["Tap"],"dir1":[1,0,0],"count1":10,"spacing1":10,"dir2":[0,1,0],"count2":10,"spacing2":10}),
        );
        let st = s.world_state().unwrap();
        assert_eq!((st.bodies.len(), st.threads.len()), (1, 100));
        let body = &st.bodies[0];
        let lines = segments(body, &body.mesh(), &st.threads);
        assert_eq!(marked(&lines, &body.name, &st.threads).len(), 100);
        // M6 is 1 mm a pitch, so a hole 10 mm deep has 10 turns, or 11 with one at each end
        for t in &st.threads {
            let own: Vec<_> =
                lines.iter().filter(|(a, _)| (a.x - t.axis_point.x).abs() < 4.0 && (a.y - t.axis_point.y).abs() < 4.0).copied().collect();
            let turns = crossings(&own, [t.axis_point.x, t.axis_point.y]).len();
            assert!((10..=11).contains(&turns), "{:?}: {turns} turns", t.axis_point);
        }
    }

    /// A long thread has a stroke at every pitch, as a short one has: 100 mm of M6 (1 mm a
    /// pitch), which had 32 strokes over 3 mm apart. A longer face has none past the thread.
    #[test]
    fn a_long_thread_has_a_stroke_at_every_pitch() {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":3,"height":150}));
        run(&mut s, "solid.thread", json!({"face":[3,0,75],"designation":"M6","length":100,"from":[3,0,0]}));
        let st = s.world_state().unwrap();
        let body = &st.bodies[0];
        let at = crossings(&segments(body, &body.mesh(), &st.threads), [0.0, 0.0]);
        assert!((100..=101).contains(&at.len()), "{}", at.len());
        assert!(at.windows(2).all(|w| (w[1] - w[0] - 1.0).abs() < 1e-6), "{at:?}");
        assert!(at.iter().all(|z| (0.0..=100.0).contains(z)));
    }

    /// Each stroke a window keeps says how far apart its own thread's strokes are and how wide that
    /// thread is, also where a body has several: a shaft of M12 with an M6 end of both hands, whose
    /// crossing strokes count as half as far apart. Drawn at every second turn they are twice that.
    #[test]
    fn a_kept_stroke_says_its_threads_sizes() {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":6,"height":20,"body_name":"Part"}));
        run(&mut s, "solid.cylinder", json!({"base":[0,0,20],"radius":3,"height":20,"operation":"join"}));
        run(&mut s, "solid.thread", json!({"face":[6,0,10],"designation":"M12"}));
        run(&mut s, "solid.thread", json!({"face":[3,0,30],"designation":"M6","hand":"both"}));
        let st = s.world_state().unwrap();
        let body = &st.bodies[0];
        let hidden = |n: usize| (0..n).map(|i| ThreadInfo { body: format!("Hidden{i}"), pitch: 0.01, ..st.threads[0].clone() });
        for (others, every) in [(0, 1.0), (9, 2.0)] {
            let threads: Vec<_> = st.threads.iter().cloned().chain(hidden(others)).collect();
            let marks = Strokes::default().of(&mut Markings::new(&threads), body, &body.mesh());
            let strokes = &marks.strokes;
            let (low, high): (Vec<&Stroke>, Vec<&Stroke>) = strokes.iter().partition(|(ends, _)| ends[0][2] < 20.0);
            assert!(low.len() > 50 && high.len() > 50, "{} {}", low.len(), high.len());
            assert!(low.iter().all(|(_, sizes)| *sizes == [1.75 * every, 12.0]), "{:?}", low[0]);
            assert!(high.iter().all(|(_, sizes)| *sizes == [0.5 * every, 6.0]), "{:?}", high[0]);
        }
    }

    /// The groove's picture lies on the thread's length only, repeats once a pitch, and is the same
    /// way up on a part turned upside down: a pitch up is one more `s`.
    #[test]
    fn a_groove_covers_its_thread_and_rises_upwards() {
        for (internal, turned) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut s = Session::default();
            let face = if internal {
                run(&mut s, "solid.box", json!({"length":20,"width":20,"height":20,"corner":[-10,-10,0],"body_name":"Part"}));
                run(&mut s, "solid.hole", json!({"position":[0,0,20],"diameter":5,"direction":[0,0,-1]}));
                json!([2.5, 0, 10])
            } else {
                run(&mut s, "solid.cylinder", json!({"radius":3,"height":20,"body_name":"Part"}));
                json!([3, 0, 10])
            };
            run(&mut s, "solid.thread", json!({"face":face,"designation":"M6","length":8,"from":[3,0,20]}));
            if turned {
                run(&mut s, "solid.move", json!({"bodies":["Part"],"axis":[1,0,0],"angle":"180 deg"}));
            }
            let st = s.world_state().unwrap();
            let marks = Strokes::default().of(&mut Markings::new(&st.threads), &st.bodies[0], &st.bodies[0].mesh());
            let case = format!("internal={internal} turned={turned}");
            let heights = || marks.grooves.iter().flatten().map(|c| c[2]);
            let long = heights().fold(f32::MIN, f32::max) - heights().fold(f32::MAX, f32::min);
            assert!((long - 8.0).abs() < 1e-4, "{case}: {long}");
            // an edge straight up the wall, M6 being 1 mm a pitch
            let mut upright = 0;
            for [a, b, c] in &marks.grooves {
                for (p, q) in [(a, b), (b, c), (c, a)] {
                    if (p[0] - q[0]).abs() < 1e-5 && (p[1] - q[1]).abs() < 1e-5 {
                        upright += 1;
                        assert!(((q[3] - p[3]) - (q[2] - p[2])).abs() < 1e-3, "{case}: {p:?} {q:?}");
                    }
                }
            }
            assert!(upright > 20, "{case}: {upright}");
        }
    }

    /// Past the turns a scene draws one by one, every thread is drawn less densely, all alike, and
    /// none is left out. The other threads count shown or not, so hiding a part changes no stroke.
    #[test]
    fn a_scene_with_too_many_turns_thins_every_thread_alike() {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":3,"height":40}));
        run(&mut s, "solid.thread", json!({"face":[3,0,20],"designation":"M6"}));
        let st = s.world_state().unwrap();
        let body = &st.bodies[0];
        // `others` more threads of 40 turns on parts not shown
        let with = |others: usize| {
            let mut threads = st.threads.clone();
            threads.extend((0..others).map(|i| ThreadInfo { body: format!("Hidden{i}"), ..st.threads[0].clone() }));
            crossings(&segments(body, &body.mesh(), &threads), [0.0, 0.0])
        };
        // up to 16,384 turns (409 threads of 40) at every pitch, then every second and third
        for (others, every) in [(0, 1.0), (408, 1.0), (409, 2.0), (1000, 3.0)] {
            let at = with(others);
            assert!(at.len() > 10, "{others}: {}", at.len());
            assert!(at.windows(2).all(|w| (w[1] - w[0] - every).abs() < 1e-6), "{others}: {at:?}");
        }
        // a pitch near zero draws its own thread's most turns and thins no other thread
        let mut threads = st.threads.clone();
        threads.push(ThreadInfo { body: "Hidden".into(), pitch: 1e-12, ..st.threads[0].clone() });
        assert_eq!(crossings(&segments(body, &body.mesh(), &threads), [0.0, 0.0]), with(0));
        // threads held to their own most turns are thinned with the others: five make 20,480
        // turns, so every second one is drawn
        let threads = vec![ThreadInfo { pitch: 1e-12, ..st.threads[0].clone() }; 5];
        let threads: Vec<_> =
            threads.into_iter().enumerate().map(|(i, t)| if i == 0 { t } else { ThreadInfo { body: format!("Hidden{i}"), ..t } }).collect();
        let turns = crossings(&segments(body, &body.mesh(), &threads), [0.0, 0.0]).len();
        assert!((2048..=2049).contains(&turns), "{turns}");
    }

    /// A window's kept strokes are the ones made anew, are made again when the thread, the density or
    /// the mesh changes, and go once a scene no longer asks for them.
    #[test]
    fn kept_strokes_follow_the_thread_the_density_and_the_mesh() {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":3,"height":20}));
        run(&mut s, "solid.thread", json!({"face":[3,0,10],"designation":"M6"}));
        let st = s.world_state().unwrap();
        let (body, mesh) = (&st.bodies[0], st.bodies[0].mesh());
        let kept = Strokes::default();
        let fresh = |threads: &[ThreadInfo]| -> Vec<_> { segments(body, &mesh, threads).iter().map(|(a, b)| [a.to_f32(), b.to_f32()]).collect() };
        let ends = |strokes: &[Stroke]| -> Vec<_> { strokes.iter().map(|(ends, _)| *ends).collect() };
        let first = kept.of(&mut Markings::new(&st.threads), body, &mesh);
        assert_eq!(ends(&first.strokes), fresh(&st.threads));
        let mut markings = Markings::new(&st.threads);
        assert!(Arc::ptr_eq(&first, &kept.of(&mut markings, body, &mesh)), "kept");
        assert_eq!(markings.left, MAX_SCENE_SEGMENTS - first.strokes.len(), "kept strokes count too");
        // the other hand, then a scene with so many threads that every second turn is drawn
        let mut left = st.threads.clone();
        left[0].hand = ThreadHand::Left;
        let mut many = st.threads.clone();
        many.extend((0..1000).map(|i| ThreadInfo { body: format!("Hidden{i}"), ..st.threads[0].clone() }));
        for threads in [&left, &many] {
            let got = kept.of(&mut Markings::new(threads), body, &mesh);
            assert_eq!(ends(&got.strokes), fresh(threads));
            assert_ne!(*got, *first);
        }
        // another mesh of the body
        let other = Arc::new(Mesh::clone(&mesh));
        kept.of(&mut Markings::new(&st.threads), body, &other);
        let held = || kept.0.lock().unwrap().values().map(|k| Arc::as_ptr(&k.mesh)).collect::<Vec<_>>();
        assert_eq!(held().len(), 2);
        kept.prune();
        kept.of(&mut Markings::new(&st.threads), body, &other);
        kept.prune();
        assert_eq!(held(), [Arc::as_ptr(&other)]);
        kept.prune();
        assert!(held().is_empty());
        // strokes the scene's limit cut short are not kept
        let mut full = Markings::new(&st.threads);
        full.left = 10;
        assert_eq!(kept.of(&mut full, body, &mesh).strokes.len(), 10);
        assert!(held().is_empty() && !full.marks(&body.name));
    }

    /// The grooves' limit holds over all the bodies of a scene, made anew or kept, and grooves it cut
    /// short are not kept.
    #[test]
    fn a_scenes_grooves_stop_at_its_limit() {
        let mut s = Session::default();
        let c = s.execute("component.create", &json!({"name":"Pegs"})).unwrap();
        run(&mut s, "solid.cylinder", json!({"radius":3,"height":20}));
        run(&mut s, "solid.thread", json!({"face":[3,0,10],"designation":"M6"}));
        for i in 1..4 {
            run(&mut s, "occurrence.copy", json!({"component":c["component"],"translate":[i*8,0,0]}));
        }
        let st = s.world_state().unwrap();
        let meshes: Vec<_> = st.bodies.iter().map(|b| b.mesh()).collect();
        let counts = |kept: &Strokes, limit: usize| -> Vec<usize> {
            let mut markings = Markings::new(&st.threads);
            markings.grooves_left = limit;
            let counts: Vec<usize> = st.bodies.iter().zip(&meshes).map(|(b, mesh)| kept.of(&mut markings, b, mesh).grooves.len()).collect();
            assert_eq!(markings.grooves_left, limit - counts.iter().sum::<usize>());
            counts
        };
        let whole = counts(&Strokes::default(), MAX_SCENE_GROOVES);
        assert!(whole.len() == 4 && whole.iter().all(|n| *n > 10), "{whole:?}");
        // room for two bodies and a part of the third
        let limit = whole[0] + whole[1] + 5;
        let kept = Strokes::default();
        for _ in 0..2 {
            assert_eq!(counts(&kept, limit), [whole[0], whole[1], 5, 0]);
            assert_eq!(kept.0.lock().unwrap().len(), 2, "only whole grooves are kept");
        }
        assert_eq!(counts(&kept, MAX_SCENE_GROOVES), whole);
        // all four are kept now: they count, and the limit still holds
        assert_eq!(counts(&kept, limit), [whole[0], whole[1], 5, 0]);
    }

    /// Placed copies of a threaded part are all marked, each from its own thread's record, and a
    /// record whose wall is no longer there marks nothing.
    #[test]
    fn every_placed_copy_of_a_threaded_part_is_marked() {
        let mut s = Session::default();
        let c = s.execute("component.create", &json!({"name":"Pegs"})).unwrap();
        run(&mut s, "solid.cylinder", json!({"radius":3,"height":20}));
        run(&mut s, "solid.thread", json!({"face":[3,0,10],"designation":"M6"}));
        for i in 1..96 {
            run(&mut s, "occurrence.copy", json!({"component":c["component"],"translate":[i*8,0,0]}));
        }
        let st = s.world_state().unwrap();
        assert_eq!((st.bodies.len(), st.threads.len()), (96, 96));
        let mut markings = Markings::new(&st.threads);
        let mut strokes = std::collections::BTreeSet::new();
        for b in &st.bodies {
            assert!(markings.marks(&b.name));
            strokes.insert(markings.segments(b, &b.mesh()).len());
        }
        // the copies are the same, but for strokes that end within rounding of a facet's edge
        let (least, most) = (*strokes.first().unwrap(), *strokes.last().unwrap());
        assert!(least > 600 && most - least < 20, "{strokes:?}");
        let mut stale = st.threads.clone();
        for t in &mut stale {
            t.radius *= 2.0;
        }
        let mut markings = Markings::new(&stale);
        assert!(st.bodies.iter().all(|b| markings.segments(b, &b.mesh()).is_empty()));
        assert!(!markings.marks("No such body"));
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
        assert!(segments(body, &body.mesh(), &[tiny]).len() <= MAX_SCENE_SEGMENTS);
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
