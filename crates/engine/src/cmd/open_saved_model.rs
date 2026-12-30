//! Opening a design whose saved model another build computed (another version, or the same
//! version on another operating system): the open evaluates the design again, and here the
//! rebuild is compared with the model the file kept, body by body. A body that came out
//! differently is kept as it was saved, the model the user saw when saving: a Remove feature takes
//! the rebuilt body away and a base feature brings the saved B-rep back, as Remove History does,
//! in one undo step, so Undo shows the rebuilt body. The open says which body differed and how.
//! A body a link's Import feature made is shown as rebuilt instead: it is the linked file's, and a
//! saved copy in front of it would stop its component following the file through Update Links.
//! A step that failed when saved can now build, or one that built can make more bodies. Where
//! its work shows on a linked body, everything it changed is shown as rebuilt with it. Otherwise
//! a Combine could leave its tool beside its cut, or a new split piece could disappear.
//! A design whose rebuild matches is left exactly as it opened.
//! A body an older version kept as saved, because it could not read the feature that makes it, is
//! there twice once that feature builds again. Where the two are proved the same, the copy is left out
//! and what was put on it moves to the rebuilt one, as part of the open with nothing to undo (#38762).
//! Else the kept one stays the only one, in the same undo step ([`settle_built_again`], decision
//! 180). No step shows the two together.
//! A body the rebuild has and the saved model has not is left out by a Remove feature where the step
//! that makes it built when the design was saved too, and said: the design opens as saved. One of a
//! step refused then, of an import or of a link is shown, and said. One that a body kept as it was
//! saved already contains goes with the rebuilt one. A piece split off a body that is kept as saved is
//! shown and said too where it shares no material with any saved body; where that can't be told it is
//! left out and said.
//! A sketch whose curves the rebuild put somewhere else, or no longer solves, is shown as rebuilt, and said
//! ([`sketches_differing`]): there is no saved copy of a sketch to keep, and a body made from it is kept as above.
//! A step that built when the design was saved and fails now is named. The bodies it works on that
//! the saved model no longer has, such as the tool of a Combine, were used up by it: a Remove
//! feature takes them away again (in the same undo step), unless a body that differs could not be
//! kept as saved.
//!
//! The comparison is one geometric criterion (decision 97, PF6091): the saved body and its rebuild
//! are the same when they occupy the same region within the bodies' local tolerances, as scx
//! measures it ([`solidcraft_kernel::same_solid`]): each boundary covers the other, both ways,
//! modulo partitions of a smooth wall (a split face, an extra seam, a vertex that only splits a
//! curve), with the physical edges and the solid pieces and cavities corresponding. Topology counts
//! are said beside a difference, as a diagnostic only, and volume and area are a consistency check
//! of a match, never a way to one: a hole moved sideways keeps every count, the volume and the
//! area. One of them off by more than the tolerances allow is a difference by itself, whatever the
//! comparison could show: a face folded over itself inside its own outline covers the same points
//! with more area. A comparison that cannot decide keeps the body as saved and says its rebuild could not be
//! verified. Whether the design's saved picks and attachments still resolve is not this check's:
//! they resolve on the rebuild as any evaluation resolves them.
//!
//! Two sheets of one shape are then compared by which way their faces face
//! ([`super::open_saved_facing`]), which also turns an older design's Midsurface pairs to the
//! facing its saved model shows before anything is kept as saved.
//!
//! A body proved the same is shown as rebuilt. Where its surface is divided into other faces than
//! the saved one's it is kept as saved all the same when showing the rebuild would lose something: a
//! feature fails in the rebuild, a face's appearance would be lost with it, or a face that a joint,
//! a joint origin, a colour, the print face or a configured face names is not the same there
//! ([`keeps_named_faces`]).

use solidcraft_doc::config::Column;
use solidcraft_doc::display_quality::DisplayQuality;
use solidcraft_doc::naming::{edge_names, face_names, strip_edge_piece, strip_piece};
use solidcraft_doc::{BodyName, Document, FeatureKind, ModelBody, ModelState, SavedModel};
use solidcraft_geom::{Vec2Geom as _, Vec3Geom as _};
use solidcraft_kernel::{SaidVolume, Unsaid};
use solidcraft_math::narrow_bump::{Along, FlatSide};

use super::remove_history::{Frozen, FrozenPayload, freeze_as_saved, moved};
use crate::{Session, Snapshot};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Condvar, Mutex};

/// The undo step's label: Undo gives the rebuilt bodies back.
const LABEL: &str = "Keep Saved Model";

/// What a body whose flat side came back curved is said to differ by.
const FOLLOWS_ITS_CURVE: &str = "a flat side now follows the curve it was drawn with";
/// How the difference starts that [`words`] gives for the area, and the one for the volume.
const CHANGED_AREA: &str = "its faces have an area of ";
const CHANGED_VOLUME: &str = "it encloses a different volume";
/// How many rim points of a face its inside points are spread towards.
const MAX_SPREAD: usize = 4;
/// The app's floor on the comparison's local tolerances (mm): no probe's reach is under it.
const BASE_TOL: f64 = 1e-6;
/// How far apart (mm) the faces of two bodies may lie, however loose the tolerance one of them
/// states: what Compare Bodies takes as agreeing unless told otherwise.
const SNUG: f64 = 0.01;
/// How near each other their edges must lie for that (mm): well under [`SNUG`].
const EDGES_MEET: f64 = SNUG / 10.0;

/// How a body's rebuild differs from it as saved.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Differs {
    /// Measured to differ: how, in plain words.
    Changed(String),
    /// Neither shown the same nor shown to differ: why, in plain words.
    Unverified(String),
}

#[cfg(test)]
thread_local! {
    /// The bodies whose next comparison on this thread runs with too little work to decide, each
    /// once (tests). An empty name lets one comparison, of any body, run with its full work first.
    pub(crate) static SHORT_OF_WORK: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    /// How many features the last rebuild taken on this thread evaluated here (tests read it).
    static TAKING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The work the comparison of body `name`, saved (`a`) and rebuilt (`b`), may do in all.
fn work(name: &str, a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> u64 {
    #[cfg(test)]
    if SHORT_OF_WORK.with(|n| {
        let mut n = n.borrow_mut();
        if n.first().is_some_and(String::is_empty) {
            n.remove(0);
            return false;
        }
        n.iter().position(|b| b == name).map(|i| n.remove(i)).is_some()
    }) {
        return 1;
    }
    let _ = name;
    solidcraft_kernel::same_solid::work_for(a, b)
}

/// How the rebuilt body `rebuilt` differs from `saved`, in plain words; `None` when it is the
/// same solid (see the module notes).
pub(crate) fn difference(saved: &ModelBody, rebuilt: Option<&ModelBody>) -> Option<Differs> {
    use solidcraft_kernel::same_solid::{Finding, SolidMatch, same_solid};
    let Some(rebuilt) = rebuilt else { return Some(Differs::Changed("it is no longer built".into())) };
    let (a, b) = (&saved.body, &rebuilt.body);
    if a.is_mesh() || b.is_mesh() {
        return mesh_difference(saved, rebuilt);
    }
    let found = match same_solid(a, b, BASE_TOL, work(&saved.name, a, b)) {
        // A body that states so loose a tolerance does not say its faces are known any better, and
        // two builds fit such a face a little apart: they are held to [`SNUG`], as main does (#38810).
        differs @ SolidMatch::Differs(Finding::FaceOff { .. }) if body_tolerance(a).max(body_tolerance(b)) > SNUG => {
            match same_solid(a, b, SNUG, work(&saved.name, a, b)) {
                SolidMatch::Same(measured) if measured.widest_edge <= EDGES_MEET => SolidMatch::Same(measured),
                _ => differs,
            }
        }
        found => found,
    };
    match found {
        // The comparison takes no notice of the side a sheet faces: that is asked for itself.
        SolidMatch::Same(_) => super::open_saved_facing::facing_difference(saved, rebuilt)
            .map(Differs::Changed)
            .or_else(|| super::open_saved_facing::facing_unavailable(saved, rebuilt).map(Differs::Unverified))
            .or_else(|| inconsistent(saved, rebuilt).map(Differs::Unverified)),
        SolidMatch::Differs(found) => {
            // A flat side drawn with a spline came back following a narrow bump in it (#36318).
            let curved = matches!(found, Finding::FaceOff { .. }) && bulged(a, b);
            let what = if curved { FOLLOWS_ITS_CURVE.to_string() } else { words(&found) };
            Some(Differs::Changed(diagnosed(what, saved, rebuilt)))
        }
        SolidMatch::Unverified(found) => Some(Differs::Unverified(diagnosed(words(&found), saved, rebuilt))),
    }
}

/// Whether a spline face of `b` runs along one of `a`'s flat faces, all round its edges, and leaves
/// its plane in between ([`FlatSide::left_by`]), where that flat face was: not over a hole in it. A
/// face whose net is not read cannot tell. Asked only of two bodies already known to differ, to say
/// how.
fn bulged(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> bool {
    use solidcraft_kernel::{FaceSurface, FaceSurfaceKind, face_surface_kind, nets};
    let near = body_tolerance(a).max(body_tolerance(b)) + BASE_TOL;
    let flat: Vec<(usize, FaceSurface, FlatSide)> = (0..a.face_count())
        .filter_map(|f| match face_surface_kind(a, f) {
            FaceSurfaceKind::Analytic(plane @ FaceSurface::Plane { normal, point }) => {
                let (n, p) = (normal.vec(), point);
                Some((f, plane, FlatSide { normal: [n.x, n.y, n.z], point: [p.x, p.y, p.z] }))
            }
            _ => None,
        })
        .collect();
    let edges = face_edges(b);
    let (saved, query) = (solidcraft_kernel::query::Query::of(a), solidcraft_kernel::query::Query::of(b));
    // Whether flat face `i` of `a` was under face `f` of `b`: a plate with a hole has the edges of a dome
    // over the hole in its plane too, but was never that dome.
    let under = |i: usize, plane: FaceSurface, f: usize| {
        let Ok(inside) = b.point_inside_face(f) else { return false };
        solidcraft_kernel::datum::surface_foot_and_normal(plane, inside).is_ok_and(|(foot, _)| saved.face_contains(i, foot, near))
    };
    (0..b.face_count()).any(|f| {
        let Ok(net) = nets::face_net(b, f, nets::MAX_NET_POINTS) else { return false };
        let rim: Vec<[f64; 3]> = edges.get(f).into_iter().flatten().flat_map(|e| edge_points(b, *e)).collect();
        let Some((_, _, was)) = flat.iter().find(|(i, plane, was)| !rim.is_empty() && was.holds(&rim, near) && under(*i, *plane, f)) else {
            return false;
        };
        let along = [0, 1].map(|k| Along { knots: &net.knots[k], domain: net.domain[k], degree: net.degree[k] });
        was.left_by(
            along,
            near,
            |uv| query.face_point(f, uv).map(|p| [p.x, p.y, p.z]),
            |p| query.face_contains(f, solidcraft_values::Vec3::new(p[0], p[1], p[2]), near),
        )
    })
}

/// What the comparison found, in plain words, of the rebuilt body against the saved one.
fn words(found: &solidcraft_kernel::same_solid::Finding) -> String {
    use solidcraft_kernel::same_solid::Finding;
    let at = |p: &[f64; 3]| format!("({:.3}, {:.3}, {:.3})", p[0], p[1], p[2]);
    match found {
        Finding::FaceOff { of_first: true, at: p } => format!("its face through {} moved or changed shape", at(p)),
        Finding::FaceOff { of_first: false, at: p } => format!("it has a new face through {}", at(p)),
        Finding::EdgeOff { of_first: true, at: p } => format!("its edge through {} moved or is gone", at(p)),
        Finding::EdgeOff { of_first: false, at: p } => format!("it has a new edge through {}", at(p)),
        Finding::Sides { of_first: true, at: p } => format!("its face through {} has its material on the other side", at(p)),
        Finding::Sides { of_first: false, at: p } => format!("it has its material on the other side of a face through {}", at(p)),
        Finding::Pieces { first, second } => format!("its solid pieces and cavities do not correspond ({first} shells saved, {second} rebuilt)"),
        Finding::Volume { first, second } => format!("it encloses a different volume (by {:.3e} mm³)", (second - first).abs()),
        Finding::Area { first, second } => format!("its faces have an area of {first:.3} mm² saved, {second:.3} mm² rebuilt"),
        Finding::NoForm => "it has no exact form to compare".into(),
        Finding::Undecided { what, at: Some(p) } => format!("{what} at {}", at(p)),
        Finding::Undecided { what, at: None } => what.clone(),
    }
}

/// `what` and, as a diagnostic, the topology counts that differ and both volumes when they do.
fn diagnosed(what: String, saved: &ModelBody, rebuilt: &ModelBody) -> String {
    let counts = |b: &solidcraft_kernel::Body| [b.face_count(), b.edge_count(), b.vertex_count(), b.shell_count()];
    let (cs, cr) = (counts(&saved.body), counts(&rebuilt.body));
    let parts: Vec<String> = ["faces", "edges", "vertices", "shells"]
        .into_iter()
        .zip(cs.into_iter().zip(cr))
        .filter(|(_, (s, r))| s != r)
        .map(|(what, (s, r))| format!("{s} {what} saved, {r} rebuilt"))
        .collect();
    let what = if parts.is_empty() { what } else { format!("{what}; {}", parts.join(", ")) };
    with_volume(what, saved, rebuilt)
}

/// Why a rebuild the comparison found the same is not taken as it: its volume or area disagrees
/// with the saved body's past what their tolerances allow (a consistency check of the comparison,
/// never a way to a match), or could not be measured to be checked. `None` when they agree.
fn inconsistent(saved: &ModelBody, rebuilt: &ModelBody) -> Option<String> {
    let (Ok(s), Ok(r)) = (solidcraft_kernel::measure_mass(&saved.body), solidcraft_kernel::measure_mass(&rebuilt.body)) else {
        return Some("its boundary matches, but its volume and area could not be measured to check it".into());
    };
    let area = s.area.abs().max(r.area.abs());
    let volume_slack = 1e-6 * s.volume.abs().max(r.volume.abs()).max(1.0) + BASE_TOL * area;
    let area_slack = 1e-6 * area.max(1.0);
    ((s.volume - r.volume).abs() > volume_slack || (s.area - r.area).abs() > area_slack).then(|| {
        format!(
            "its boundary matches, but its volume ({:.6} mm³ saved, {:.6} mm³ rebuilt) or area ({:.6} mm² saved, {:.6} mm² rebuilt) does not",
            s.volume, r.volume, s.area, r.area
        )
    })
}

/// `what` and, when the volumes differ, both of them.
fn with_volume(what: String, saved: &ModelBody, rebuilt: &ModelBody) -> String {
    match volume(saved).and_then(|s| Ok((s, volume(rebuilt)?))) {
        Ok((s, r)) if apart(s, r) => format!("{what}; volume {} mm³ saved, {} mm³ rebuilt", s.text(), r.text()),
        Err(Unsaid::TooLong) => format!("{what}; {NOT_COMPARED}"),
        _ => what,
    }
}

/// What the message says in place of volumes that would take too long: without a word they would seem unchanged.
const NOT_COMPARED: &str = "volumes not compared: the body takes too long to measure";

/// Whether two volumes measured for a message differ, past what their own errors could make.
fn apart(a: SaidVolume, b: SaidVolume) -> bool {
    (a.volume - b.volume).abs() > (1e-6 * a.volume.abs().max(b.volume.abs()).max(1.0)).max(a.error + b.error)
}

/// The volume of `b` for a message, where it can be measured with the little work that is worth.
fn volume(b: &ModelBody) -> Result<SaidVolume, Unsaid> {
    solidcraft_kernel::volume_to_say(&b.body)
}

/// What the open says of a body kept as saved. A measured difference is always named. Where
/// something could not be verified, the rebuild or (`unsure`) the body put back, one message of the
/// catalogue says which. `called` is how it calls the body ([`said_of`]).
fn kept_line(k: &Kept, called: &str) -> String {
    let (name, base) = (("name", called), ("base", k.base.as_str()));
    let say = solidcraft_ui_text::format_with_shared_english;
    match (&k.why, &k.unsure) {
        (Differs::Changed(_), None) => shown_line(
            called,
            &k.why,
            &format!(
                ". The body as it was saved is kept, as the base feature {}, so edits of earlier features will not change it; Undo shows the rebuilt one instead, and so does Use Rebuilt Body",
                k.base
            ),
        ),
        (Differs::Changed(why), Some(_)) => say("document.saved_body_kept_changed_unverified", &[name, base, ("why", why)]),
        (Differs::Unverified(why), None) => say("document.saved_body_kept_rebuild_unverified", &[name, base, ("why", why)]),
        (Differs::Unverified(_), Some(why)) => say("document.saved_body_kept_unverified", &[base, ("why", why)]),
    }
}

/// What the open says of body `name` whose rebuild differs as `d`, `then` saying what became of it.
fn shown_line(name: &str, d: &Differs, then: &str) -> String {
    match d {
        Differs::Changed(why) => format!("{name} came out differently when this version of SolidCraft rebuilt the design ({why}){then}"),
        Differs::Unverified(why) => {
            format!(
                "{name} was rebuilt by this version of SolidCraft, but the rebuild could not be verified to match the body as saved ({why}){then}"
            )
        }
    }
}

fn mesh_difference(saved: &ModelBody, rebuilt: &ModelBody) -> Option<Differs> {
    let (Ok(a), Ok(b)) = (solidcraft_kernel::measure(&saved.body), solidcraft_kernel::measure(&rebuilt.body)) else {
        return Some(Differs::Unverified("it could not be measured".into()));
    };
    let scale = a.bbox.min.dist(a.bbox.max).max(1.0);
    let tol = BASE_TOL.max(1e-9 * scale);
    let same = (a.faces, a.edges, a.vertices) == (b.faces, b.edges, b.vertices)
        && (a.volume - b.volume).abs() <= 1e-9 * a.volume.abs().max(b.volume.abs()).max(1.0)
        && a.bbox.min.dist(b.bbox.min) <= tol
        && a.bbox.max.dist(b.bbox.max) <= tol;
    (!same).then(|| {
        Differs::Changed(format!("{} triangles saved, {} rebuilt; volume {:.3} mm³ saved, {:.3} mm³ rebuilt", a.faces, b.faces, a.volume, b.volume))
    })
}

/// For each face of `a`, the face of `b` it has become: the one that holds the most of the points
/// spread over it, on its surface and inside its loops. A face whose outline changed (a longer
/// plate, a wider mouth of a bore) still finds it. `None` where no face of `b` holds any, or two
/// hold as many: a face that moved off its surface is not guessed at. `None` too for a face not
/// `wanted` (by its place): spreading points over a face reads the whole body.
pub(super) fn same_faces(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, wanted: &[bool]) -> Vec<Option<usize>> {
    if a.is_mesh() || b.is_mesh() {
        return vec![None; a.face_count()];
    }
    let tol = body_tolerance(a).max(body_tolerance(b));
    let edges = face_edges(a);
    let query = solidcraft_kernel::query::Query::of(b);
    // Only a face whose box holds a point is asked about it: the exact query is the slow part.
    let boxes = b.face_boxes().filter(|boxes| boxes.len() == b.face_count());
    let reach = tol + BASE_TOL;
    let near = |m: usize, p: [f64; 3]| {
        boxes.as_ref().and_then(|boxes| boxes.get(m)).is_none_or(|b| {
            let (lo, hi) = ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]);
            (0..3).all(|k| !(p[k] < lo[k] - reach || p[k] > hi[k] + reach))
        })
    };
    let v = |p: &[f64; 3]| solidcraft_values::Vec3::new(p[0], p[1], p[2]);
    (0..a.face_count())
        .map(|i| {
            if wanted.get(i) != Some(&true) {
                return None;
            }
            let points = face_points(a, i, &edges, tol);
            let held = |m: usize| points.iter().filter(|p| near(m, **p) && query.face_contains(m, v(p), reach)).count();
            let mut best = (0, None);
            for m in 0..b.face_count() {
                match held(m) {
                    0 => {}
                    n if n > best.0 => best = (n, Some(m)),
                    n if n == best.0 => best.1 = None,
                    _ => {}
                }
            }
            best.1
        })
        .collect()
}

/// Points of edge `edge` of `body`, exactly: at a quarter, half and three quarters of it.
fn edge_points(body: &solidcraft_kernel::Body, edge: usize) -> Vec<[f64; 3]> {
    let Some(curve) = body.edge_curve(edge) else { return Vec::new() };
    let [t0, t1] = curve.interval();
    [0.25, 0.5, 0.75].into_iter().filter_map(|f| curve.point(t0 + f * (t1 - t0))).filter(|p| p.is_finite()).map(|p| [p.x, p.y, p.z]).collect()
}

/// Points inside face `face` of `body`, exactly: up to 13 points spread between its centre and
/// its edges' points (a quarter, half and three quarters along each), put on its surface and
/// kept when they lie on the face itself; its edges' points when none does.
fn face_points(body: &solidcraft_kernel::Body, face: usize, edges_of: &[Vec<usize>], tol: f64) -> Vec<[f64; 3]> {
    let inside = inside_points(body, face, edges_of, tol);
    if inside.is_empty() { edges_of.get(face).into_iter().flatten().flat_map(|e| edge_points(body, *e)).collect() } else { inside }
}

/// [`face_points`], none when none of the points spread over the face lies on it.
fn inside_points(body: &solidcraft_kernel::Body, face: usize, edges_of: &[Vec<usize>], tol: f64) -> Vec<[f64; 3]> {
    on_surface(body, face, edges_of, true)
        .into_iter()
        .filter_map(|p| body.point_lies_on_face(face, solidcraft_values::Vec3::new(p[0], p[1], p[2]), tol).ok().flatten())
        .map(|p| [p.x, p.y, p.z])
        .collect()
}

/// Points spread over face `face`'s surface, exactly: the centre of its edges' points and points
/// on the way from it to edge points spread around the face (`dense`: a third and two thirds of
/// the way, and points between edge points across it, up to 1 + 2 x 4 + 4; else half way, up to
/// 1 + 4), each put on the face's surface (not checked against its trim).
fn on_surface(body: &solidcraft_kernel::Body, face: usize, edges_of: &[Vec<usize>], dense: bool) -> Vec<[f64; 3]> {
    let rim: Vec<[f64; 3]> = edges_of.get(face).into_iter().flatten().flat_map(|e| edge_points(body, *e)).collect();
    if rim.is_empty() {
        return Vec::new();
    }
    let n = rim.len();
    let k = n as f64;
    let sum = rim.iter().fold([0.0; 3], |s, p| [s[0] + p[0], s[1] + p[1], s[2] + p[2]]);
    let centre = [sum[0] / k, sum[1] / k, sum[2] / k];
    let between = |p: [f64; 3], q: [f64; 3], t: f64| [p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1]), p[2] + t * (q[2] - p[2])];
    let mut guesses = vec![centre];
    let spread: Vec<usize> = (0..n.min(MAX_SPREAD)).map(|i| i * n / n.min(MAX_SPREAD)).collect();
    for &i in &spread {
        if !dense {
            if let Some(p) = rim.get(i) {
                guesses.push(between(centre, *p, 0.5));
            }
            continue;
        }
        if let Some(p) = rim.get(i) {
            guesses.push(between(centre, *p, 1.0 / 3.0));
            guesses.push(between(centre, *p, 2.0 / 3.0));
        }
        if let (Some(p), Some(q)) = (rim.get(i), rim.get((i + n / 2) % n)) {
            guesses.push(between(*p, *q, 0.5));
        }
    }
    let Ok(on) = solidcraft_kernel::query::face_surface_points(body, face, &guesses) else { return Vec::new() };
    on.into_iter().flatten().collect()
}

/// For each face of `body`, its edges.
fn face_edges(body: &solidcraft_kernel::Body) -> Vec<Vec<usize>> {
    let query = solidcraft_kernel::query::Query::of(body);
    let mut out = vec![Vec::new(); body.face_count()];
    for e in 0..body.edge_count() {
        for f in query.edge_faces(e) {
            if let Some(list) = out.get_mut(f)
                && !list.contains(&e)
            {
                list.push(e);
            }
        }
    }
    out
}

/// The largest of `body`'s vertex tolerances, and never under [`BASE_TOL`].
fn body_tolerance(body: &solidcraft_kernel::Body) -> f64 {
    (0..body.vertex_count()).filter_map(|i| body.vertex_tolerance(i)).filter(|t| t.is_finite()).fold(BASE_TOL, f64::max)
}

/// What a rebuild of a design edited meanwhile says at once, before the design is rebuilt as it is
/// now: the steps to check and the sketches it has somewhere else (the edit may already have solved
/// them again, so the next rebuild can find nothing moved). Then what that next one says (`later`),
/// a line both have once.
fn said_before(to_check: Vec<String>, sketches: Vec<String>, later: Vec<String>) -> Vec<String> {
    let mut said: Vec<String> = to_check.into_iter().chain(sketches).collect();
    for line in later {
        if !said.contains(&line) {
            said.push(line);
        }
    }
    said
}

/// Whether `a` lies wholly in `b`: every point spread over its faces is in `b` or on its boundary.
pub(super) fn lies_in(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> bool {
    if a.is_mesh() || b.is_mesh() {
        return false;
    }
    let points = spread_points(a);
    !points.is_empty() && b.classify_points(&points).is_ok_and(|at| at.iter().all(|c| !matches!(c, solidcraft_kernel::PointClass::Outside)))
}

/// Points spread over the faces of `a`, on its exact surfaces.
fn spread_points(a: &solidcraft_kernel::Body) -> Vec<solidcraft_values::Vec3> {
    let (tol, edges) = (body_tolerance(a), face_edges(a));
    (0..a.face_count()).flat_map(|i| face_points(a, i, &edges, tol)).map(|p| solidcraft_values::Vec3::new(p[0], p[1], p[2])).collect()
}

/// `why` and, when there is one, what `also` adds to it.
fn joined(also: Option<String>, why: String) -> String {
    match also {
        Some(also) => format!("{why}; {also}"),
        None => why,
    }
}

/// The strings anywhere in `value`.
fn strings<'a>(value: &'a serde_json::Value, out: &mut BTreeSet<&'a str>) {
    match value {
        serde_json::Value::String(text) => {
            out.insert(text);
        }
        serde_json::Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
        serde_json::Value::Object(map) => map.values().for_each(|item| strings(item, out)),
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
}

/// Whether every area or length of `was` is also one of `is`, each used once. A
/// hundred-thousandth apart is the same, as in [`same_area`]: the exact integral of one face held
/// two ways agrees far closer, and a neighbour merged into a face adds far more to it.
fn sizes_among(was: &[Option<f64>], is: &[Option<f64>]) -> bool {
    let mut left = is.to_vec();
    was.iter().all(|x| {
        let same = |y: &Option<f64>| x.zip(*y).is_some_and(|(x, y)| (x - y).abs() <= 1e-5 * x.abs().max(y.abs()).max(1e-9));
        left.iter().position(same).map(|at| left.swap_remove(at)).is_some()
    })
}

/// Whether each face of `saved` that a joint, a joint origin, a colour, the print face or a
/// configured face of `doc` names is in `rebuilt` under that name with the same area, and each
/// painted face with its area. A face merged into a neighbour would take these with it: a joint
/// to the middle of the larger face, a colour over all of it. So is each edge a joint or joint
/// origin names (the edge it sits on, its corner's other edge, the one its x runs along), with the
/// same length: an edge cut in two has other names than the whole one, and a joint left with a
/// name no edge has loses its frame. What the features pick is not asked about: a feature that
/// loses its face fails.
fn keeps_named_faces(doc: &Document, saved: &ModelBody, rebuilt: &ModelBody) -> bool {
    if saved.body.is_mesh() || rebuilt.body.is_mesh() {
        return true;
    }
    let painted = |body: &ModelBody| -> Vec<Option<f64>> {
        doc.authored_face_colors(body).iter().map(|(face, _)| body.body.face_area(*face).ok().flatten()).collect()
    };
    if !sizes_among(&painted(saved), &painted(rebuilt)) {
        return false;
    }
    let body = saved.definition_name();
    let joints = serde_json::to_value((&doc.assembly.joints, &doc.assembly.origins));
    let Ok(joints) = joints else { return false };
    let mut wanted = BTreeSet::new();
    strings(&joints, &mut wanted);
    wanted.extend(doc.appearances.faces.iter().filter(|face| face.body == body).filter_map(|face| face.name.as_deref()));
    wanted.extend(doc.print_faces.get(body).map(|target| target.name.as_str()));
    wanted.extend(doc.configs.columns.iter().filter_map(|column| match column {
        Column::FaceAppearance(target) if target.body == body => Some(target.name.as_str()),
        _ => None,
    }));
    // The areas of the face called `name`, or else of the pieces it was cut into.
    let areas = |of: &ModelBody, names: &[String], name: &str| -> Vec<Option<f64>> {
        let mut faces: Vec<usize> = (0..names.len()).filter(|i| names.get(*i).is_some_and(|n| n == name)).collect();
        if faces.is_empty() {
            faces = (0..names.len()).filter(|i| names.get(*i).is_some_and(|n| strip_piece(n) == name)).collect();
        }
        faces.into_iter().map(|i| of.body.face_area(i).ok().flatten()).collect()
    };
    if wanted.is_empty() {
        return true;
    }
    // The lengths of the edges called `name`, or else of the pieces it was cut into.
    let lengths = |of: &ModelBody, names: &(Vec<String>, Vec<String>), name: &str| -> Vec<Option<f64>> {
        let (whole, stems) = names;
        let mut edges: Vec<usize> = (0..whole.len()).filter(|i| whole.get(*i).is_some_and(|n| n == name)).collect();
        if edges.is_empty() {
            edges = (0..stems.len()).filter(|i| stems.get(*i).is_some_and(|n| n == name)).collect();
        }
        let length = |i: usize| {
            let (curve, interval) = of.body.edge_exact(i)?;
            solidcraft_kernel::curves::arc_length(&curve, Some(interval)).ok()
        };
        edges.into_iter().map(length).collect()
    };
    let edges_of = |of: &ModelBody| {
        let whole = edge_names(of);
        let stems: Vec<String> = whole.iter().map(|n| strip_edge_piece(n)).collect();
        (whole, stems)
    };
    let (was, is) = (face_names(saved), face_names(rebuilt));
    let (edges_was, edges_is) = (edges_of(saved), edges_of(rebuilt));
    wanted.into_iter().all(|name| {
        let (mut old, mut new) = (areas(saved, &was, name), areas(rebuilt, &is, name));
        // No face of the saved body has the name: it may be an edge's.
        if old.is_empty() && new.is_empty() {
            (old, new) = (lengths(saved, &edges_was, name), lengths(rebuilt, &edges_is, name));
        }
        old.len() == new.len() && sizes_among(&old, &new)
    })
}

/// Whether showing `rebuilt`, of the same shape as `saved` but divided otherwise, would lose something:
/// a feature of `doc` fails in its `model`, a face's appearance finds no face on it, or a face or edge
/// that something else in the design names is not the same there ([`keeps_named_faces`]).
fn loses(doc: &Document, model: &solidcraft_doc::Model, saved: &ModelBody, rebuilt: &ModelBody) -> bool {
    let counts = |x: &solidcraft_kernel::Body| (x.face_count(), x.edge_count(), x.vertex_count());
    let (was, is) = (counts(&saved.body), counts(&rebuilt.body));
    let failed = || model.results.iter().any(|r| r.error.is_some());
    let faces_lost = || was.0 != is.0 && (failed() || doc.painted_faces_found(rebuilt) < doc.painted_faces_found(saved));
    was != is && (faces_lost() || !keeps_named_faces(doc, saved, rebuilt))
}

/// The bodies a design's saved model has, each with how the rebuild in `rebuilt` differs from it
/// (those that differ only, in the saved model's order); and, where a step's saved bodies come out
/// the same and it only makes more ([`more_bodies`]), those new pieces, which are left out with
/// nothing put in place of the saved body (#37589). A link's are shown and said ([`shown_new`]). The
/// bodies `spent`, which a step that fails now had used up, are no new pieces ([`all_used_up`]).
///
/// A body of the same shape divided into other faces is one of those that differ where showing it as
/// rebuilt would lose something ([`loses`]) in the rebuild `model`, whose state is `rebuilt`: a Split
/// Face that no longer divides leaves the shape as it was. The bodies named in `unread` were saved
/// too ([`unread_bodies`]), so they are no new pieces.
fn differing<'a, 'b>(
    saved: &'a ModelState,
    (model, rebuilt): (&solidcraft_doc::Model, &'b ModelState),
    doc: &Document,
    spent: &BTreeSet<String>,
    unread: &[String],
) -> Differing<'a, 'b> {
    let how = |body: &ModelBody, now: Option<&ModelBody>| {
        // Sheets that face the other way in a body whose shape differs too are named beside it.
        let turned = |why: &str| now.and_then(|now| super::open_saved_facing::turned_too(body, now, why));
        let lost = |now: &ModelBody| {
            loses(doc, model, body, now)
                .then(|| Differs::Changed(format!("{} faces saved, {} rebuilt", body.body.face_count(), now.body.face_count())))
        };
        match difference(body, now) {
            Some(Differs::Changed(why)) => Some(Differs::Changed(joined(turned(&why), why))),
            Some(Differs::Unverified(why)) => Some(Differs::Unverified(joined(turned(&why), why))),
            None => now.and_then(lost),
        }
    };
    let mut changes = Vec::new();
    let mut more_of = Vec::new();
    for body in &saved.bodies {
        let now = rebuilt.body(&body.name);
        if let Some(why) = how(body, now) {
            changes.push((body, why, now.is_some()));
            continue;
        }
        if linked_component(doc, body).is_none() && !more_bodies(saved, rebuilt, body, spent, unread).is_empty() {
            more_of.push(body.name.as_str());
        }
    }
    // A piece that goes with a body kept as saved is taken away with it.
    let gone: BTreeSet<String> = changes.iter().flat_map(|(body, _, _)| with_pieces(saved, rebuilt, &body.name, spent, unread)).collect();
    let new: BTreeSet<String> = more_of.into_iter().flat_map(|name| with_pieces(saved, rebuilt, name, spent, unread)).collect();
    let extra = rebuilt
        .bodies
        .iter()
        .filter(|b| saved.body(&b.name).is_none() && new.contains(&b.name) && !gone.contains(&b.name) && !spent.contains(&b.name))
        .collect();
    (changes, extra)
}

/// What [`differing`] finds, with the bodies [`unsaved_bodies`] finds among the second. A body whose
/// material a saved body that differs holds ([`made_of_saved`], [`lies_in`], [`stands_for`]) is not among
/// them: it goes with that one, taken away where that is kept as saved and shown where that is shown as rebuilt.
fn differing_and_unsaved<'a, 'b>(
    saved: &'a ModelState,
    (model, rebuilt): (&solidcraft_doc::Model, &'b ModelState),
    doc: &Document,
    built: &BTreeSet<u64>,
    spent: &BTreeSet<String>,
    unread: &[String],
) -> Differing<'a, 'b> {
    let (changes, mut unsaved) = differing(saved, (model, rebuilt), doc, spent, unread);
    unsaved.extend(unsaved_bodies(saved, rebuilt, doc, built, spent, unread));
    if !changes.is_empty() && !unsaved.is_empty() {
        let differ: Vec<&ModelBody> = changes.iter().map(|(body, _, _)| *body).collect();
        let of_saved = made_of_saved(doc, built, saved, rebuilt, &differ, unread);
        let stood_for: BTreeSet<String> =
            changes.iter().flat_map(|(body, _, _)| stands_for(model, saved, rebuilt, &body.name, spent, unread)).collect();
        let held = |b: &ModelBody, by: &ModelBody| of_saved.get(&b.name).is_some_and(|holder| *holder == by.name) || lies_in(&b.body, &by.body);
        unsaved.retain(|b| !stood_for.contains(&b.name) && !changes.iter().any(|(body, _, _)| held(b, body)));
    }
    (changes, unsaved)
}

/// What [`differing`] finds: the saved bodies that differ (each with how, and whether it is still
/// built), and the new pieces beside saved bodies that did not.
type Differing<'a, 'b> = (Vec<(&'a ModelBody, Differs, bool)>, Vec<&'b ModelBody>);

/// The bodies the rebuild makes that the saved model lacks, by the step that made `body`: a step
/// that now builds one piece more leaves the saved bodies as they were (#37589). They are listed
/// for the step's first saved body only, without those `spent` or `unread`.
fn more_bodies(saved: &ModelState, rebuilt: &ModelState, body: &ModelBody, spent: &BTreeSet<String>, unread: &[String]) -> Vec<String> {
    if saved.bodies.iter().find(|b| b.feature == body.feature).is_none_or(|first| first.name != body.name) {
        return Vec::new();
    }
    rebuilt
        .bodies
        .iter()
        .filter(|b| b.feature == body.feature && saved.body(&b.name).is_none() && !unread.contains(&b.name) && !spent.contains(&b.name))
        .map(|b| b.name.clone())
        .collect()
}

/// The bodies the rebuild makes of steps the saved model has no body of: a later step took away
/// what such a step made then, by name, and the piece it makes besides now is left (#37589). Only
/// steps that `built` in the saved model count. An import's or a link's bodies are named by their
/// file, and a piece split off a saved body, or off one that [`more_bodies`] lists, goes with it.
/// Those `spent` are taken away for the step that had used them up, and those named in `unread` were
/// saved too ([`unread_bodies`]).
fn unsaved_bodies<'a>(
    saved: &ModelState,
    rebuilt: &'a ModelState,
    doc: &Document,
    built: &BTreeSet<u64>,
    spent: &BTreeSet<String>,
    unread: &[String],
) -> Vec<&'a ModelBody> {
    rebuilt
        .bodies
        .iter()
        .filter(|b| built.contains(&b.feature) && !spent.contains(&b.name) && !unread.contains(&b.name))
        .filter(|b| new_throughout(saved, rebuilt, b) && linked_component(doc, b).is_none())
        .filter(|b| !doc.feature(b.feature).is_some_and(|f| matches!(f.kind, FeatureKind::Import { .. })))
        .collect()
}

/// Whether `body` of the rebuild, and each body it was split off, is one `saved` lacks, of a step
/// it has no body of.
fn new_throughout<'a>(saved: &ModelState, rebuilt: &'a ModelState, body: &'a ModelBody) -> bool {
    let mut at = body;
    for _ in 0..=rebuilt.bodies.len() {
        if saved.body(&at.name).is_some() || saved.bodies.iter().any(|s| s.feature == at.feature) {
            return false;
        }
        let Some(whole) = at.split_from.as_deref() else { return true };
        match rebuilt.body(whole) {
            Some(b) => at = b,
            None => return saved.body(whole).is_none(),
        }
    }
    false
}

/// What came out differently in the press-in hardware the sheets of a design's saved model keep
/// (`saved`), against the rebuild (`rebuilt`): a stud's or standoff's length (#30852). Its body is
/// the same shape, so nothing is kept as saved: the hardware is shown as rebuilt. The sheets of
/// the bodies in `skip` (kept as saved) are left out. One line for each sheet and feature.
fn hardware_differing(saved: &ModelState, rebuilt: &ModelState, doc: &Document, skip: &[&str]) -> Vec<String> {
    let length = |l: Option<f64>| l.map_or_else(|| "none".to_string(), |l| format!("{l:.3} mm"));
    let mut said = Vec::new();
    for sheet in saved.surface_sheets.iter().filter(|sheet| !skip.contains(&sheet.body.as_str())) {
        let Some(now) = rebuilt.surface_sheets.iter().find(|s| s.body == sheet.body) else { continue };
        for (i, mark) in sheet.hardware.iter().enumerate() {
            // The same mark rebuilt: its feature's mark in the same order (the hardware list keeps the
            // order the feature made them in).
            let nth = sheet.hardware.iter().take(i).filter(|h| h.feature == mark.feature).count();
            let Some(again) = now.hardware.iter().filter(|h| h.feature == mark.feature).nth(nth) else { continue };
            let differs = match (mark.length, again.length) {
                (Some(a), Some(b)) => (a - b).abs() > 1e-9 * a.abs().max(b.abs()).max(1.0),
                (a, b) => a.is_some() != b.is_some(),
            };
            if !differs {
                continue;
            }
            let feature = doc.feature(mark.feature).map_or_else(|| format!("F{}", mark.feature), |f| f.name.clone());
            let line = format!(
                "{}'s press-in hardware ({feature}) came out differently when this version of SolidCraft rebuilt the design (length {} saved, {} rebuilt): it is shown as rebuilt",
                sheet.body,
                length(mark.length),
                length(again.length)
            );
            if !said.contains(&line) {
                said.push(line);
            }
        }
    }
    said
}

/// How far (mm) a point or a radius of a saved sketch must be from where the rebuild has it to be
/// said: far above what two solves of the same sketch differ by, far below what can be seen.
const SKETCH_MOVED: f64 = 1e-6;

/// The same for a curve the rebuild has in another form, such as an ellipse for the splines of a body's
/// section: solidcore fitted those to the section, within 3e-5 mm in a design of 0.73.0.
const FORM_MOVED: f64 = 1e-4;

/// The sketches of a design's saved model (`saved`) that the rebuild (`rebuilt`) has somewhere else on
/// their plane, or no longer solves. A sketch is shown as rebuilt, also where the body made from it is
/// kept as saved. One line for each, with the farthest any of its points or radii moved; those the
/// rebuild has under another id, such as a projection's, are not compared.
fn sketches_differing(saved: &ModelState, rebuilt: &ModelState, doc: &Document) -> Vec<String> {
    let differs = |sketch: &Arc<solidcraft_doc::SolvedSketch>| {
        let now = rebuilt.sketches.iter().find(|s| s.feature == sketch.feature).filter(|now| !Arc::ptr_eq(sketch, now))?;
        let what = match (sketch_moved(&sketch.sketch, &now.sketch), sketch.report.ok() && !now.report.ok()) {
            (None, false) => return None,
            (Some(moved), false) => moved,
            (None, true) => "its constraints are no longer solved".to_string(),
            (Some(moved), true) => format!("{moved}, and its constraints are no longer solved"),
        };
        Some(sketch_as_rebuilt(doc.feature(sketch.feature).map_or(&sketch.name, |f| &f.name), &what))
    };
    saved.sketches.iter().filter_map(differs).collect()
}

/// [`sketches_differing`] for a design opened from a file without a saved model to compare with, such
/// as one with no body: its sketches as the file has them stored, which is as they were last solved.
/// Only for one an older build saved ([`Document::tangents_estimated`]), and only of the sketches with
/// such a tangent: any other can be stored as it was before something it is linked to moved. The file
/// doesn't say whether a sketch was solved, so one that isn't now is said to be so, not to have changed.
pub(super) fn stored_sketches_differing(s: &Session) -> Vec<String> {
    if !s.doc.tangents_estimated {
        return Vec::new();
    }
    let state = s.model.state();
    let differs = |f: &solidcraft_doc::Feature| {
        let FeatureKind::Sketch { sketch, .. } = &f.kind else { return None };
        let now = state.sketch(f.id).filter(|_| solidcraft_sketch::tangent_read_from_gap(sketch))?;
        match (sketch_moved(sketch, &now.sketch), now.report.ok()) {
            (None, true) => None,
            (Some(moved), true) => Some(sketch_as_rebuilt(&f.name, &moved)),
            (Some(moved), false) => Some(sketch_as_rebuilt(&f.name, &format!("{moved}, and its constraints are not solved"))),
            (None, false) => Some(format!("{}: its constraints are not solved in this version of SolidCraft", f.name)),
        }
    };
    s.doc.features.iter().filter_map(differs).collect()
}

/// The line for the sketch `name` the rebuild has otherwise than it was saved: `what`.
fn sketch_as_rebuilt(name: &str, what: &str) -> String {
    format!("{name} came out differently when this version of SolidCraft rebuilt the design ({what}): it is shown as rebuilt")
}

/// How far any point or radius of the sketch `saved` is from where `now` has it, in words; `None`
/// within [`SKETCH_MOVED`]. A curve `now` has in another form ([`curve_form`]) is compared by where it
/// runs ([`other_form_moved`]), not by its points: a body's section the file has as splines, by their
/// control points, is one ellipse here (decision 201), whose centre and end can have the ids of two of
/// those. So is a curve whose own points have other ids now: a projected spline with more or fewer
/// control points renumbers every point after them, such as the ends of the lines beside it.
fn sketch_moved(saved: &solidcraft_sketch::Sketch, now: &solidcraft_sketch::Sketch) -> Option<String> {
    let points: BTreeMap<&str, _> = now.points.iter().map(|p| (p.id.as_str(), p.pos)).collect();
    let forms: BTreeMap<&str, _> = now.curves.iter().map(|c| (c.id.as_str(), (curve_form(now, c), own_radius(c)))).collect();
    let (same, other): (Vec<_>, Vec<_>) = (0..saved.curves.len())
        .partition(|i| saved.curves.get(*i).is_some_and(|c| forms.get(c.id.as_str()).is_some_and(|f| f.0 == curve_form(saved, c))));
    let of = |curves: &[usize]| curves.iter().filter_map(|i| saved.curves.get(*i)).flat_map(|c| c.kind.point_ids()).collect::<BTreeSet<usize>>();
    let (of_same, of_other) = (of(&same), of(&other));
    let compared = saved.points.iter().enumerate().filter(|(i, _)| of_same.contains(i) || !of_other.contains(i));
    let radius = |i: &usize| saved.curves.get(*i).and_then(|c| Some((own_radius(c)? - forms.get(c.id.as_str())?.1?).abs()));
    let moved =
        (compared.filter_map(|(_, p)| Some(p.pos.dist(*points.get(p.id.as_str())?)))).chain(same.iter().filter_map(radius)).fold(0.0, f64::max);
    let reshaped = other_form_moved(saved, now, &other);
    let moved = moved.max(if reshaped > FORM_MOVED { reshaped } else { 0.0 });
    // A move too small for three decimals as a power of ten.
    let shown = if moved < 0.0005 { format!("{moved:.0e}") } else { format!("{moved:.3}") };
    (moved > SKETCH_MOVED).then(|| format!("moved by up to {shown} mm"))
}

/// The most a curve of `saved` runs beside what `now` has for it, and that beside what `saved` has, at
/// the ends and the places each is drawn through ([`solidcraft_sketch::Sketch::polyline`]). `curves` are those of `saved`
/// that `now` has not in the same form. What `now` has for one are the curves with its id and those of its
/// link; where there is none, it is not compared, as a point under another id isn't.
fn other_form_moved(saved: &solidcraft_sketch::Sketch, now: &solidcraft_sketch::Sketch, curves: &[usize]) -> f64 {
    use solidcraft_geom::Seg2Geom as _;
    let theirs = |sketch: &solidcraft_sketch::Sketch, id: &str, link: Option<&str>| -> Vec<usize> {
        let of = |c: &solidcraft_sketch::Curve| c.id == id || (link.is_some() && c.link.as_deref() == link);
        sketch.curves.iter().enumerate().filter(|(_, c)| of(c)).map(|(i, _)| i).collect()
    };
    let off = |from: (&solidcraft_sketch::Sketch, &[usize]), to: (&solidcraft_sketch::Sketch, &[usize])| {
        let pieces: Vec<_> = to.1.iter().flat_map(|i| to.0.exact_pieces(*i)).map(|s| (s.bounds(), s)).collect();
        // The pieces whose box is nearest first: a piece is not searched where its box is farther than one
        // found, nor any more once the place is no farther off than another was.
        from.1.iter().flat_map(|i| from.0.polyline(*i)).fold(0.0, |most: f64, p| {
            let mut near: Vec<_> = pieces.iter().map(|(b, s)| (b.distance_to(p), s)).collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut least = f64::INFINITY;
            for (gap, piece) in near {
                if gap >= least || least <= most {
                    break;
                }
                least = least.min(piece.distance_to(p));
            }
            if least.is_finite() { most.max(least) } else { most }
        })
    };
    // The curves of one link are compared with each other all at once, so once for all of them.
    let groups: BTreeSet<_> = curves
        .iter()
        .filter_map(|i| saved.curves.get(*i))
        .map(|c| (theirs(saved, &c.id, c.link.as_deref()), theirs(now, &c.id, c.link.as_deref())))
        .collect();
    groups.iter().fold(0.0, |moved, (was, is)| moved.max(off((saved, was), (now, is))).max(off((now, is), (saved, was))))
}

/// What kind of curve `curve` of `sketch` is, and the ids of the points it is given by, in their order.
fn curve_form<'a>(
    sketch: &'a solidcraft_sketch::Sketch,
    curve: &solidcraft_sketch::Curve,
) -> (std::mem::Discriminant<solidcraft_sketch::CurveKind>, Vec<Option<&'a str>>) {
    let ids = curve.kind.point_ids().into_iter().map(|i| sketch.points.get(i).map(|p| p.id.as_str())).collect();
    (std::mem::discriminant(&curve.kind), ids)
}

/// The radius a sketch curve keeps itself, not in its points: a circle's, or an ellipse's minor one.
fn own_radius(curve: &solidcraft_sketch::Curve) -> Option<f64> {
    match curve.kind {
        solidcraft_sketch::CurveKind::Circle { r, .. } | solidcraft_sketch::CurveKind::Ellipse { r, .. } => Some(r),
        _ => None,
    }
}

impl Session {
    /// Leave one of the two where `saved`, the model an older version saved in this design's
    /// file, kept a body whose feature it could not read and this build makes again
    /// ([`settle_built_again`]), for a caller that goes on with the rebuild (the command line's `--in`)
    /// or takes the design into another one. To be asked before [`Session::rebuilt_differently`]. No
    /// undo step. Returns what to say.
    pub fn leave_out_doubled(&mut self, saved: &SavedModel) -> Vec<String> {
        let (clean, opened) = (!self.document_differs(), self.doc.clone());
        let out = settle_built_again(self, saved, &opened);
        if (out.rebuilt.is_some() || out.settled.is_some()) && self.read_only && clean {
            self.saved = self.doc.clone();
            self.forget_dirty_answer();
        }
        out.said
    }

    /// What came out differently in this design as this build rebuilt it, against `saved`, the
    /// model another build saved in its file, for a caller that goes on with the rebuild (the
    /// command line's `--in`), where `doc.open` keeps the saved bodies ([`keep_saved_model`]). To
    /// be asked before anything changes the design. One line for each body, with its volumes also
    /// when they are the same, one for each body the saved model does not have ([`new_bodies`]), one
    /// for each sheet's press-in hardware and one for each sketch; none when everything
    /// matches, or when `saved` was saved while its checks ran ([`SavedModel::is_unchecked`]),
    /// which no rebuild is compared with.
    pub fn rebuilt_differently(&self, saved: &SavedModel) -> Vec<String> {
        if saved.is_unchecked() {
            return Vec::new();
        }
        let (refused, unread) = (refused_ids(&self.model.results, &saved.built_features()), unread_bodies(&self.doc, saved));
        let Ok(saved) = saved.final_state() else { return Vec::new() };
        let rebuilt = self.model.state();
        let spent = all_used_up(&self.doc, refused.iter().copied(), &saved, &rebuilt, &unread);
        let (changes, _) = differing(&saved, (&self.model, &rebuilt), &self.doc, &spent, &unread);
        let bodies: Vec<&str> = changes.iter().map(|(body, _, _)| body.name.as_str()).collect();
        let hardware = hardware_differing(&saved, &rebuilt, &self.doc, &bodies);
        let line = |(body, differs, _): &(&ModelBody, Differs, bool)| {
            let (Differs::Changed(why) | Differs::Unverified(why)) = differs;
            let now = rebuilt.body(&body.name);
            let volumes = match (volume(body), now) {
                // `why` has them where they differ, and always for a mesh.
                _ if why.contains(" mm³ rebuilt") || why.contains(NOT_COMPARED) => String::new(),
                (Ok(x), Some(now)) => match volume(now) {
                    Ok(y) if (x.volume - y.volume).abs() > x.error + y.error => format!("; volume {} mm³ saved, {} mm³ rebuilt", x.text(), y.text()),
                    // Too close together to tell apart: one number for both, not two that seem to differ.
                    Ok(y) => {
                        let both = SaidVolume { error: x.error.max(y.error), ..x }.text();
                        format!("; volume {both} mm³ saved, {both} mm³ rebuilt")
                    }
                    Err(Unsaid::TooLong) => format!("; {NOT_COMPARED}"),
                    Err(Unsaid::Unmeasured) => format!("; volume {} mm³ saved", x.text()),
                },
                (Ok(x), None) => format!("; volume {} mm³ saved", x.text()),
                (Err(Unsaid::TooLong), Some(_)) => format!("; {NOT_COMPARED}"),
                (Err(_), _) => String::new(),
            };
            let used = if now.is_some() { "the rebuilt body is used" } else { "the design is used without it" };
            let why = format!("{why}{volumes}");
            let differs = match differs {
                Differs::Changed(_) => Differs::Changed(why),
                Differs::Unverified(_) => Differs::Unverified(why),
            };
            shown_line(&body.name, &differs, &format!(": {used}"))
        };
        let new = new_bodies(&self.doc, &refused, &saved, &rebuilt, &unread).into_iter().map(|name| {
            if let Some(was) = displaced_name(&name, &saved, &rebuilt) {
                return format!("{name} was saved as {was}. Another body now has that name");
            }
            let size = said_size(&name, &rebuilt);
            format!("{name}{size} was not in the design when it was saved: this version of SolidCraft builds it from the same steps. It is used")
        });
        changes.iter().map(line).chain(new).chain(hardware).chain(sketches_differing(&saved, &rebuilt, &self.doc)).collect()
    }
}

/// Whether `kept` leaves out the state of an Import feature of `doc`, which adopting it would
/// evaluate again.
fn evaluates_an_import_again(doc: &Document, kept: &SavedModel) -> bool {
    let Some(records) = kept.records.get("features").and_then(serde_json::Value::as_array) else {
        return true;
    };
    doc.features.iter().zip(records).any(|(f, r)| matches!(f.kind, FeatureKind::Import { .. }) && r.get("state").is_none())
}

/// The name of the linked component whose link's Import feature made `body` (it builds every body
/// of the linked file, those of its own components too), if a link made it.
fn linked_component(doc: &Document, body: &ModelBody) -> Option<String> {
    let (comp, _) = doc.links.iter().find(|(_, link)| link.feature == body.feature)?;
    Some(doc.components.iter().find(|c| c.id == *comp).map_or_else(|| format!("C{comp}"), |c| c.name.clone()))
}

/// Keep the saved model `saved` of the design `s` just opened and rebuilt, where a body of the
/// rebuild differs from it (see the module notes). Returns what the open says about it: nothing
/// when every body and sketch matches and no sheet that matters went uncompared
/// ([`super::open_saved_facing::not_compared`]).
pub(crate) fn keep_saved_model(s: &mut Session, saved: &SavedModel) -> Vec<String> {
    let sketches = saved.final_state().map(|state| sketches_differing(&state, &s.model.state(), &s.doc)).unwrap_or_default();
    let opened = s.doc.clone();
    let clean = !s.document_differs();
    let (before, again) = (Snapshot::of(s, LABEL), settle_built_again(s, saved, &opened));
    keep_behind(s, saved, &opened, again, (before, clean)).into_iter().chain(sketches).collect()
}

/// [`keep_saved_model`], but for the sketches that came out differently, of the design that opened as `opened`, once the bodies it already kept as
/// saved have what builds again behind them out of the way (`again`). `before` is the step before
/// that, and whether nothing was unsaved then: everything the open changes is that one step.
fn keep_behind(s: &mut Session, saved: &SavedModel, opened: &Document, again: BuiltAgain, (mut before, clean): (Snapshot, bool)) -> Vec<String> {
    if !saved.supports_wall_directions(&s.doc) {
        return vec!["The saved model predates custom Rib and Web directions. The design was rebuilt from its timeline.".into()];
    }
    if !comparable(s, saved) {
        return Vec::new();
    }
    let steps = s.undo.len();
    let mut said = again.said;
    said.extend(keep_whole(s, saved, opened));
    said.extend(shown_wrong(saved, &s.model.state()));
    if let Some(rebuilt) = again.rebuilt {
        s.undo.truncate(steps);
        before.doc = Arc::new(rebuilt);
        before.evaluated = None;
        changed_on_open(s, before, clean);
    }
    said.extend(super::open_saved_facing::not_compared(&s.doc, &s.model, saved));
    said
}

/// Whether the rebuild `s` has can be compared with `saved`: not where a rib saved before drafts,
/// new bodies or directions of its own means another shape now.
fn comparable(s: &Session, saved: &SavedModel) -> bool {
    saved.supports_wall_directions(&s.doc)
        && saved.supports_rib_draft(&s.doc)
        && saved.supports_rib_new_body(&s.doc)
        && saved.reads_own_distances(&s.doc)
}

/// What [`settle_built_again`] did.
#[derive(Default)]
struct BuiltAgain {
    /// What the open says of it.
    said: Vec<String>,
    /// The design with the rebuilt bodies in place of the kept ones, for Undo; `None` when there was
    /// nothing to take away, or all of it is `settled`.
    rebuilt: Option<Document>,
    /// The design as it opened, with every copy left out that was proved the same as the rebuilt body
    /// and none kept beside: what no step goes back past.
    settled: Option<Document>,
}

/// A body kept as saved that is built again.
struct Pair {
    kept: super::kept_body::KeptBody,
    /// The rebuilt body.
    body: ModelBody,
    /// Whether the rebuild leaves it in one piece.
    whole: bool,
    /// What brought it back, for a kept body that stays.
    how: String,
    /// The same, for a copy that is left out.
    again: String,
}

/// A design saved where a body was no longer built keeps that body as saved, with no Remove feature:
/// there was nothing to take away, or only other bodies it contains ([`REMOVE_OTHERS`]). Where this version builds it again, the two would stand in one
/// place. Where the rebuilt one is proved the same, the copy is left out ([`leave_copy_out`], #38762).
/// Else the rebuilt one is taken away by the Remove feature the keep adds else, and the kept
/// one stays, with its name (APP-102). `design` is the design `saved` is of, as it opened.
///
/// Such a pair is known by the design: the base feature the keep added, a feature before it that
/// makes a body of the name it was saved under, and the saved model, in which that body was not
/// built. A body the saved model shows beside the kept one was meant to stand there. Where the
/// saved model does not tell, both stay and it is said.
fn settle_built_again(s: &mut Session, saved: &SavedModel, design: &Document) -> BuiltAgain {
    let mut out = BuiltAgain::default();
    // One whose base feature is suppressed counts too: the design was saved without the body, and has
    // both once a configuration brings the saved one back (#39352).
    let kept = super::kept_body::find_kept(&s.doc, true);
    if !comparable(s, saved) || !kept.iter().any(|k| super::kept_body::rebuilt_not_removed(&s.doc, k)) {
        return out;
    }
    let (built_then, last) = (saved.built_features(), saved.final_state().ok());
    let unread = unread_bodies(design, saved);
    let mut doc = (*s.doc).clone();
    let (clean, as_saved) = (!s.document_differs(), !edited(design, &s.doc));
    let mut pairs: Vec<Pair> = Vec::new();
    for mut k in kept.into_iter().filter(|k| super::kept_body::rebuilt_not_removed(&s.doc, k)) {
        let suppressed = super::kept_body::is_suppressed(&s.doc, k.base);
        let left_out = || suppressed && s.doc.marker.is_none_or(|m| s.doc.feature_index(k.base).is_some_and(|at| at < m));
        if s.model.result(k.base).is_none_or(|r| r.stale || if r.skipped { !left_out() } else { r.error.is_some() }) {
            continue;
        }
        let state = s.model.state_before(k.base);
        let Some(body) = state.body(&k.rebuilt) else { continue };
        // One made since the design was saved is another body.
        let Some(maker) = design.feature(body.feature) else { continue };
        let then = last.as_ref().and_then(|last| last.body(&k.rebuilt));
        if built_then.contains(&body.feature) {
            match then {
                // The name was the kept body's own: no other had it.
                Some(then) if then.feature == k.base => {}
                Some(_) => continue,
                // A body the saved model does not have, which is left out as any other ([`unsaved_bodies`]).
                None if suppressed || (last.is_some() && !unread.contains(&k.rebuilt)) => continue,
                None => {
                    out.said.push(format!(
                        "{} is kept as it was saved, and this version of SolidCraft builds a body of that name too. The file does not tell whether both were shown when it was saved, so both are: delete the one that is not wanted",
                        k.rebuilt
                    ));
                    continue;
                }
            }
        }
        let none = ModelState::default();
        let pieces = with_pieces(last.as_deref().unwrap_or(&none), &state, &k.rebuilt, &BTreeSet::new(), &unread);
        let whole = pieces.len() == 1;
        if s.take_away_before(&mut doc, k.base, &k.rebuilt, pieces.into_iter().map(BodyName).collect()) {
            // The rebuilt body had its name first here, so the kept one was called a copy of it: it has its
            // own again. A name given since the design opened stays.
            let named = |doc: &Document| doc.feature(k.base).map(|f| f.body_names.clone());
            if named(&s.doc) == named(design)
                && let Some(f) = doc.feature_mut(k.base)
            {
                k.body = super::kept_body::name_before_the_clash(&k, last.as_deref());
                f.body_names = vec![k.body.clone()];
            }
            let (how, again) = if built_then.contains(&body.feature) {
                (
                    "The features before it did not leave it when the design was saved and do so again now".to_string(),
                    format!("The features before it leave {} again, which they did not when this design was saved", k.body),
                )
            } else {
                (
                    format!("{} did not build when the design was saved and builds again now", maker.name),
                    format!("{} builds {} again, which the version that saved this design last could not", maker.name, k.body),
                )
            };
            pairs.push(Pair { kept: k, body: body.clone(), whole, how, again });
        }
    }
    if pairs.is_empty() {
        return out;
    }
    // What was made of the kept body since has the names its file gives it.
    let bases: Vec<u64> = pairs.iter().map(|pair| pair.kept.base).collect();
    super::kept_body::names_from_the_file(&mut doc, s.names_in_file.take(), &bases);
    let as_opened = s.doc.clone();
    s.set_doc(doc);
    s.refresh();
    s.kept_watch.unedited(pairs.iter().map(|pair| (pair.kept.base, pair.body.clone())).collect());
    let linked = |body: &ModelBody| linked_component(&as_opened, body).is_some();
    let mut staying: Vec<Pair> = Vec::new();
    for pair in pairs {
        // Its Remove feature leaves the rebuilt body out in every configuration, as this one leaves the copy out.
        if super::kept_body::is_suppressed(&s.doc, pair.kept.base) {
            let base = s.doc.feature(pair.kept.base).map_or_else(|| pair.kept.body.clone(), |f| f.name.clone());
            out.said.push(format!("{}. The copy that version kept, {base}, is suppressed, so the rebuilt body is left out too", pair.again));
            continue;
        }
        if linked(&pair.body) {
            staying.push(pair);
            continue;
        }
        let Pair { kept: k, body, whole, how, again } = &pair;
        let Some(then) = s.model.result(k.base).and_then(|r| r.state.body(&k.body).cloned()) else {
            staying.push(pair);
            continue;
        };
        let why = difference(&then, Some(body));
        let base = s.doc.feature(k.base).map_or_else(|| k.body.clone(), |f| f.name.clone());
        // Two meshes are only measured alike, which proves nothing. One whose surface is only divided
        // into other faces is no copy: what names a face of the saved body could have none like it on
        // the rebuilt one.
        let proved = why.is_none() && *whole && !then.body.is_mesh() && !body.body.is_mesh() && then.body.face_count() == body.body.face_count();
        if proved && leave_copy_out(s, k, last.as_deref().filter(|_| as_saved)) {
            out.said.push(format!("{again}: the copy it kept, {base}, is left out"));
            continue;
        }
        let Some(why) = why else {
            staying.push(pair);
            continue;
        };
        out.said.push(shown_line(
            &k.body,
            &why,
            &format!(
                ". {how}. The body as it was saved is still kept, as the base feature {base}, so edits of earlier features will not change it; Undo shows the rebuilt one instead, and so does Use Rebuilt Body"
            ),
        ));
        staying.push(pair);
    }
    if staying.is_empty() {
        // Part of opening the design: a design only read is not changed by it.
        if s.read_only && clean {
            s.saved = s.doc.clone();
            s.forget_dirty_answer();
        }
        out.settled = Some((*s.doc).clone());
        return out;
    }
    let kept = super::kept_body::kept_as_saved(&s.doc);
    let shown = |k| super::kept_body::shown_name(&kept, k).to_string();
    let of_links: Vec<String> = staying.iter().filter(|pair| linked(&pair.body)).map(|pair| shown(&pair.kept)).collect();
    let names: Vec<String> = staying.iter().map(|pair| shown(&pair.kept)).collect();
    // Undo shows the rebuilt bodies alone, as Use Rebuilt Body does: the design as it opened has both.
    let mut other = Session::with_model(s.doc.clone(), solidcraft_doc::Visibility::default(), s.model.clone());
    other.kept_watch = s.kept_watch.clone();
    // A body a link made is its linked file's, kept only while the file could not be read: the file's own
    // takes its place, as Update Links does it. Undo shows the kept one.
    if !of_links.is_empty() {
        let kept_design = (*s.doc).clone();
        match super::kept_body::use_rebuilt(s, &serde_json::json!({ "bodies": of_links })) {
            Ok(_) => out.said.push(super::kept_body::linked_again(&of_links)),
            Err(e) => out.said.push(format!("{} still shown as saved: {e}", of_links.join(", "))),
        }
        if of_links.len() == names.len() {
            out.rebuilt = Some(kept_design);
            return out;
        }
    }
    out.rebuilt = Some(match super::kept_body::use_rebuilt(&mut other, &serde_json::json!({ "bodies": names })) {
        Ok(_) => (*other.doc).clone(),
        Err(e) => {
            log::info!("the rebuilt bodies take the place of the kept ones without what is on those: {e}");
            let mut doc = (*other.doc).clone();
            let gone: Vec<u64> = kept.iter().filter(|k| bases.contains(&k.base)).flat_map(|k| [Some(k.base), k.remove]).flatten().collect();
            for f in doc.features.iter_mut().filter(|f| gone.contains(&f.id)) {
                f.suppressed = true;
            }
            doc
        }
    });
    out
}

/// Put the rebuilt body in the place of `k`, the kept one, which is proved the same: its two features
/// go, and what was put on it since is on the rebuilt one, under its name. Not where that would lose
/// something, and then nothing is changed: a configuration that suppresses the copy leaves the body out
/// there, where the rebuilt one would stay; a later feature would fail; something still names the copy
/// (a drawing's dimension); a configuration colours a face of it that the rebuilt one does not have; or the rebuilt body would not be shown for the one of `last`, the finished
/// model the design was saved with (`None` for a design edited since), as [`differing`] finds it.
fn leave_copy_out(s: &mut Session, k: &super::kept_body::KeptBody, last: Option<&ModelState>) -> bool {
    if s.doc.configuration_suppression_targets().contains(&k.base) {
        return false;
    }
    let (doc, watch) = (s.doc.clone(), s.kept_watch.clone());
    let name = super::kept_body::shown_name(&super::kept_body::kept_as_saved(&doc), k).to_string();
    let used = super::kept_body::use_rebuilt(s, &serde_json::json!({ "bodies": [&name] }));
    let works = used.is_ok_and(|reply| reply.get("failing").is_none_or(serde_json::Value::is_null));
    let state = s.model.state();
    let lost = || last.and_then(|last| last.body(&name)).zip(state.body(&name)).is_some_and(|(then, now)| loses(&s.doc, &s.model, then, now));
    // The column of a face that was not found on the rebuilt body goes with the copy.
    let columns_stay = s.doc.configs.columns.len() == doc.configs.columns.len();
    if works && columns_stay && !super::kept_body::still_named(&s.doc, k.base) && !lost() {
        return true;
    }
    s.set_doc((*doc).clone());
    s.kept_watch = watch;
    s.refresh();
    false
}

/// [`keep_saved_model`]'s bodies that differ.
fn keep_whole(s: &mut Session, saved: &SavedModel, opened: &Document) -> Vec<String> {
    let Ok(saved_state) = saved.final_state() else { return Vec::new() };
    let unread = unread_bodies(opened, saved);
    let (built, rebuilt) = (saved.built_features(), s.model.state());
    let new = new_bodies(&s.doc, &refused_ids(&s.model.results, &built), &saved_state, &rebuilt, &unread);
    let mut said = keep_bodies(s, (saved, opened), &saved_state, &built, None, &unread).0;
    said.extend(shown_new(&new, &saved_state, &rebuilt, s, str::to_string));
    said
}

/// The bodies `saved` was saved with whose shape could not be read: its states lack them, though
/// they were there.
fn unread_bodies(doc: &Document, saved: &SavedModel) -> Vec<String> {
    if saved.is_partial() { doc.unread_bodies.iter().map(|b| b.name.clone()).collect() } else { Vec::new() }
}

/// The bodies of `rebuilt`, the rebuild of `doc`, that the saved model `saved` does not have. One that
/// a step of `refused` had used up is not one of them: it is there because that step fails now, and
/// that is said ([`keep_bodies`]). Nor is one named in `unread`: it was saved too ([`unread_bodies`]).
fn new_bodies(doc: &Document, refused: &BTreeSet<u64>, saved: &ModelState, rebuilt: &ModelState, unread: &[String]) -> Vec<String> {
    let used = all_used_up(doc, refused.iter().copied(), saved, rebuilt, unread);
    let new = |name: &&String| saved.body(name).is_none() && !unread.contains(name) && !used.contains(*name);
    rebuilt.bodies.iter().map(|body| &body.name).filter(new).cloned().collect()
}

/// What is said of each body the version that saved the design showed at another size than it has
/// (#42759, [`SavedModel::shown_wrong`]), of those in `now`: the design looks different, though nothing
/// in it changed.
fn shown_wrong(saved: &SavedModel, now: &ModelState) -> Vec<String> {
    let names = saved.shown_wrong().into_iter().filter(|name| now.body(name).is_some());
    names
        .map(|name| {
            format!(
                "The version of SolidCraft that saved this design showed {name} at the wrong size (one of its rounded faces went more than once round): it is shown at its right size now{}",
                said_size(&name, now)
            )
        })
        .collect()
}

/// The volume of the body `name` of `rebuilt` as it is put behind its name, where it has one.
fn said_size(name: &str, rebuilt: &ModelState) -> String {
    match rebuilt.body(name).and_then(|b| volume(b).ok()).filter(|v| v.volume > 0.0) {
        Some(v) if v.volume < 0.001 => " (less than 0.001 mm³)".into(),
        Some(v) => format!(" ({} mm³)", v.text()),
        None => String::new(),
    }
}

/// A step with just one output still makes the saved body when an earlier step has
/// taken its name. The fallback BodyN is new, the body isn't (#41946).
fn displaced_name<'a>(name: &str, saved: &'a ModelState, rebuilt: &ModelState) -> Option<&'a str> {
    let maker = rebuilt.body(name)?.feature;
    let mut was = saved.bodies.iter().filter(|b| b.feature == maker);
    let old = was.next()?;
    if was.next().is_some() || rebuilt.bodies.iter().any(|b| b.feature == maker && b.name != name) {
        return None;
    }
    (rebuilt.body(&old.name)?.feature != maker).then_some(&old.name)
}

/// What is said of each of the bodies `new` of `rebuilt` ([`new_bodies`]) that the design `s` still
/// shows, under the name `now_called` gives: a piece of a body kept as it was saved is gone with it.
fn shown_new(new: &[String], saved: &ModelState, rebuilt: &ModelState, s: &Session, now_called: impl Fn(&str) -> String) -> Vec<String> {
    let now = s.model.state();
    new.iter()
        .filter(|name| now.body(&now_called(name)).is_some())
        .map(|name| {
            if let Some(was) = displaced_name(name, saved, rebuilt) {
                return format!("{} was saved as {was}. Another body now has that name", now_called(name));
            }
            format!(
                "{}{} was not in the design when it was saved: this version of SolidCraft builds it from the same steps. It is shown; if it should not be there, remove it",
                now_called(name),
                said_size(name, rebuilt)
            )
        })
        .collect()
}

/// A step that built when the design was saved and fails now.
struct Refused {
    feature: u64,
    name: String,
    error: String,
}

/// The steps of the rebuild `results` that fail, of those the saved model built (`built`).
fn refused_steps(results: &[solidcraft_doc::FeatureResult], built: &BTreeSet<u64>) -> Vec<Refused> {
    results
        .iter()
        .filter(|r| !r.skipped && built.contains(&r.id))
        .filter_map(|r| Some(Refused { feature: r.id, name: r.name.clone(), error: r.error.clone()? }))
        .collect()
}

/// The features of those steps.
fn refused_ids(results: &[solidcraft_doc::FeatureResult], built: &BTreeSet<u64>) -> BTreeSet<u64> {
    refused_steps(results, built).iter().map(|step| step.feature).collect()
}

/// A step whose new work is shown with a linked body.
struct BuildsNow {
    name: String,
    /// The additional bodies, empty for a step that failed when saved.
    extra: Vec<String>,
    /// The bodies it changed, made or used up, and those that show its work since ([`reached`]).
    bodies: BTreeSet<String>,
    /// Bodies kept for later work, and whether that work is known from saved states.
    stay: BTreeMap<String, bool>,
}

/// What a step that the saved model built worked on then, where the rebuild has not that work.
struct WorkedOn {
    /// Its place in the timeline.
    at: usize,
    /// The bodies, as they are called now.
    bodies: BTreeSet<String>,
    /// With a missing state we only know what the step could have worked on.
    known: bool,
}

/// `f` and the steps it repeats: a Pattern or Mirror changes the bodies those work on.
fn with_sources<'a>(doc: &'a Document, f: &'a solidcraft_doc::Feature) -> Vec<&'a solidcraft_doc::Feature> {
    let mut steps = vec![f];
    let mut at = 0;
    while let Some(step) = steps.get(at).copied() {
        if let FeatureKind::Pattern { features, .. } | FeatureKind::Mirror { features, .. } = &step.kind {
            for source in features.iter().filter_map(|id| doc.feature(id.0)) {
                if !steps.iter().any(|s| s.id == source.id) {
                    steps.push(source);
                }
            }
        }
        at += 1;
    }
    steps
}

/// The steps of `opened` that `built` records, with the bodies each worked on whose work is missing in
/// `model`, the rebuild. Of a step that fails now those are the bodies it takes by name and those it
/// changed, made or used up. Of one that still builds they are those it changed, made or used up then
/// and not now: a Cut with no target picked goes on without a body that is no longer there.
/// `now_called` is the name a body has now.
fn worked_on(
    opened: &Document,
    saved: &SavedModel,
    built: &BTreeSet<u64>,
    after: &[Option<Arc<ModelState>>],
    following: &BTreeMap<u64, (usize, &ModelState)>,
    model: &solidcraft_doc::Model,
    now_called: &dyn Fn(&str) -> String,
) -> Vec<WorkedOn> {
    // The writer omits feature_bodies on states where the makers alone suffice.
    // Look across the file before falling back to pre-0.68 behaviour.
    let records_changes = saved
        .records
        .get("states")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|states| states.iter().any(|state| state.get("feature_bodies").is_some()));
    let mut before = Some(Arc::new(ModelState::default()));
    let mut found = Vec::new();
    for (at, f) in opened.features.iter().enumerate().filter(|(_, f)| built.contains(&f.id)) {
        let now = after.get(at).cloned().flatten();
        let states = std::mem::replace(&mut before, now.clone()).zip(now);
        let Some(result) = model.result(f.id) else { continue };
        let known = states.is_some();
        let names = if let Some((before, after)) = states {
            let mut changed = changed_between(&before, &after);
            if result.error.is_some() {
                changed.extend(works_on(&f.kind, &before));
            }
            changed
        } else {
            // Include explicit inputs too: the step may have used one up.
            let mut possible: BTreeSet<_> = f.kind.input_bodies().into_iter().collect();
            possible.extend(f.participants.iter().cloned());
            if let Some(&(_, state)) = following.get(&f.id) {
                // Without either record an unscoped boolean may have changed
                // any saved body, even one the rebuild has already used up.
                if !records_changes {
                    for step in with_sources(opened, f) {
                        possible.extend(step.kind.input_bodies());
                        possible.extend(step.participants.iter().cloned());
                        if step.has_implicit_boolean_targets() || step.has_unscoped_modifier_targets() {
                            possible.extend(state.bodies.iter().map(|b| b.name.clone()));
                        }
                    }
                }
                let modified = state.feature_body_names(f.id).into_iter().filter(|name| state.body(name).is_some_and(|b| b.feature != f.id));
                possible.extend(modified.map(str::to_string));
                for id in f.feature_body_ids() {
                    possible.extend(state.feature_body_names(id.0).into_iter().map(str::to_string));
                }
            }
            possible
        };
        let mut bodies: BTreeSet<_> = names.iter().map(|name| now_called(name)).collect();
        if result.error.is_none() {
            let changes = changed_between(&model.state_before(f.id), &result.state);
            bodies.retain(|name| !changes.contains(name));
        }
        found.push(WorkedOn { at, bodies, known });
    }
    found
}

/// The bodies that are only in one of the two states or have another shape in the other.
fn changed_between(before: &ModelState, after: &ModelState) -> BTreeSet<String> {
    let changed = before.bodies.iter().filter(|b| after.body(&b.name).is_none_or(|now| !now.body.same_shape(&b.body)));
    changed.chain(after.bodies.iter().filter(|b| before.body(&b.name).is_none())).map(|b| b.name.clone()).collect()
}

/// The steps of `doc`, whose rebuild is `model`, that build now or make more bodies than in `saved`,
/// and whose work one of the bodies `shown`, shown as rebuilt, has in it. What else such a step
/// reached is shown as rebuilt too, so a further step that reached that is one of them.
///
/// Not so a body that a later step had worked on when the design was saved, where the rebuild has not
/// that work ([`worked_on`]): the body stays as saved. One of a link (`linked`) can't stay, and
/// one the step itself changes is where the body it used up went.
fn building_now(
    doc: &Document,
    opened: &Document,
    model: &solidcraft_doc::Model,
    (saved, final_state): (&SavedModel, &ModelState),
    shown: &BTreeSet<String>,
    linked: &dyn Fn(&str) -> bool,
) -> Vec<BuildsNow> {
    if doc.links.is_empty() {
        return Vec::new();
    }
    let built = saved.built_features();
    let after = saved.states_after().unwrap_or_default();
    let renames = opened.body_renames_to(doc);
    let now_called = |name: &str| renames.get(name).cloned().unwrap_or_else(|| name.to_string());
    // The first saved state at or after each step. A thinned file may have only the
    // final one (#3220). A later box can have a piece's name but never its maker.
    let states: BTreeMap<_, _> = opened.features.iter().zip(&after).filter_map(|(f, state)| Some((f.id, state.as_deref()?))).collect();
    let mut next = (model.results.len(), final_state);
    let mut following = BTreeMap::new();
    for (at, r) in model.results.iter().enumerate().rev() {
        if let Some(&state) = states.get(&r.id) {
            next = (at + 1, state);
        }
        following.insert(r.id, next);
    }
    let additional = |at: usize, r: &solidcraft_doc::FeatureResult| {
        let &(end, then) = following.get(&r.id)?;
        let made = |b: &&ModelBody| b.feature == r.id;
        let was = then.bodies.iter().filter(made);
        let now = r.state.bodies.iter().filter(made);
        let count = now.clone().count();
        if count <= was.clone().count() {
            return None;
        }
        let mut names: BTreeSet<_> = was.map(|b| now_called(&b.name)).collect();
        if end > at + 1 {
            // A Join may already have used the piece up by then. Count it among the
            // saved outputs only if that step also built when saved (#41946).
            let later = model.results.get(at + 1..end)?;
            for b in now.clone() {
                // A step may fail now, or leave part of a piece it used up when
                // saved. If a box reused the name, only steps before that box
                // could have worked on the piece. Use timeline order, not ids.
                let owner = then.body(&b.name).map(|body| body.feature);
                let took = |s: &solidcraft_doc::FeatureResult| {
                    built.contains(&s.id)
                        && owner != Some(r.id)
                        && (opened.feature(s.id).is_some_and(|f| works_on(&f.kind, &model.state_before(s.id)).contains(&b.name))
                            || (s.error.is_none() && changed_between(&model.state_before(s.id), &s.state).contains(&b.name)))
                };
                let consumed = later
                    .iter()
                    .take_while(|s| Some(s.id) != owner)
                    .filter(|s| !s.skipped)
                    .find(|s| took(s) || (s.error.is_none() && s.state.body(&b.name).is_none_or(|v| v.feature != r.id)));
                if consumed.is_some_and(|s| built.contains(&s.id)) {
                    names.insert(b.name.clone());
                }
            }
        }
        (count > names.len()).then(|| now.filter(|b| !names.contains(&b.name)).map(|b| b.name.clone()).collect())
    };
    let steps: Vec<_> = model
        .results
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.skipped && r.error.is_none())
        .filter_map(|(at, r)| {
            let extra = if built.contains(&r.id) { additional(at, r)? } else { Vec::new() };
            // One edited since the design opened builds for the edit.
            let f = opened.feature(r.id)?;
            (doc.feature(r.id) == Some(f)).then(|| (r, extra, reached(doc, model, r.id)))
        })
        .filter(|(_, _, bodies)| !bodies.is_empty())
        .collect();
    if steps.is_empty() || (shown.is_empty() && steps.iter().all(|(_, extra, _)| extra.is_empty())) {
        return Vec::new();
    }
    let worked = worked_on(opened, saved, &built, &after, &following, model, &now_called);
    let now = model.state();
    let stay_as_saved = |step: u64, bodies: &BTreeSet<String>| -> BTreeMap<String, bool> {
        let Some(place) = opened.features.iter().position(|f| f.id == step) else { return BTreeMap::new() };
        let own = model.result(step).map(|r| changed_between(&model.state_before(step), &r.state)).unwrap_or_default();
        let stays = |name: &String| {
            if linked(name) || (now.body(name).is_some() && own.contains(name)) {
                return None;
            }
            let known = worked.iter().filter(|w| w.at > place && w.bodies.contains(name)).map(|w| w.known).max()?;
            Some((name.clone(), known))
        };
        bodies.iter().filter_map(stays).collect()
    };
    let mut others: Vec<BuildsNow> =
        steps.into_iter().map(|(r, extra, bodies)| BuildsNow { name: r.name.clone(), extra, stay: stay_as_saved(r.id, &bodies), bodies }).collect();
    for step in &mut others {
        step.bodies.retain(|name| !step.stay.contains_key(name));
    }
    let mut shown = shown.clone();
    let mut found = Vec::new();
    // The piece that kept the link's name can match exactly even when the other
    // side of the split gained a piece. It then isn't among the differences.
    let more_of_link = |step: &BuildsNow| !step.extra.is_empty() && step.bodies.iter().any(|name| linked(name));
    while let Some(at) = others.iter().position(|step| !step.bodies.is_disjoint(&shown) || more_of_link(step)) {
        let step = others.remove(at);
        shown.extend(step.bodies.iter().cloned());
        found.push(step);
    }
    found
}

/// The bodies the step `feature` of `doc` changed, made or used up in the rebuild `model`, and those
/// that have its work in them since: what a later Combine works on with one of them, and what a
/// later step makes of one or uses up with it. A body such a step only changes beside it, as a Move
/// of several does, has none of it.
fn reached(doc: &Document, model: &solidcraft_doc::Model, feature: u64) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for step in model.results.iter().skip_while(|r| r.id != feature).filter(|r| !r.skipped && r.error.is_none()) {
        let (before, after) = (model.state_before(step.id), &step.state);
        if step.id == feature {
            found.extend(changed_between(&before, after));
            continue;
        }
        let Some(f) = doc.feature(step.id) else { continue };
        if !works_on(&f.kind, &before).iter().any(|name| found.contains(name)) {
            continue;
        }
        let both = |name: &String| before.body(name).is_some() && after.body(name).is_some();
        let combine = matches!(f.kind, FeatureKind::Combine { .. });
        found.extend(changed_between(&before, after).into_iter().filter(|name| combine || !both(name)));
    }
    found
}

/// The bodies a step of kind `kind` works on in `state`, by name or by the features that made them.
fn works_on(kind: &FeatureKind, state: &ModelState) -> Vec<String> {
    let mut names = kind.input_bodies();
    if let FeatureKind::Combine { tool_features: by, .. }
    | FeatureKind::BoundaryFill { tool_features: by, .. }
    | FeatureKind::Stitch { body_features: by, .. } = kind
    {
        names.extend(by.iter().flat_map(|id| state.feature_body_names(id.0)).map(str::to_string));
    }
    names
}

/// What is said of the step `step`, which builds now: `linked` are the bodies of linked components
/// it reached, each with its component, `gone` the saved bodies the rebuild has no more because of
/// it, and `as_rebuilt` the others shown as rebuilt with it; `kept` are those that stay as saved.
fn builds_now(step: &BuildsNow, linked: &[(String, String)], gone: &[String], as_rebuilt: &[String], kept: &[String]) -> String {
    let mut said = if step.extra.is_empty() {
        format!("{} failed when this design was saved and builds in this version of SolidCraft", step.name)
    } else {
        format!("{} makes more bodies than when this design was saved, including {}", step.name, step.extra.join(", "))
    };
    if let Some((body, component)) = linked.iter().find(|(body, _)| step.bodies.contains(body)) {
        said += &format!(". Its work shows on {body}, which follows the file of the linked component {component}");
        if kept.is_empty() && step.extra.is_empty() {
            said += ", so all of what it does is shown";
        }
    }
    if !gone.is_empty() {
        said += &format!(". Used up by it now, and not kept as saved: {}", gone.join(", "));
    }
    if !as_rebuilt.is_empty() {
        said += &format!(". Shown as rebuilt with it, not kept as saved: {}", as_rebuilt.join(", "));
    }
    if !kept.is_empty() {
        if kept.iter().any(|name| step.stay.get(name) == Some(&false)) {
            said += &format!(". Kept as saved because the file lacks the intermediate states needed to check later work on {}", kept.join(", "));
        } else {
            said += &format!(". Not shown as rebuilt with it, because later steps had worked on it when the design was saved: {}", kept.join(", "));
        }
        if !step.extra.is_empty() {
            said += &format!(". The saved shape omits the work done with {}. Undo Keep Saved Model to see the rebuild", step.extra.join(", "));
        }
    }
    said
}

/// What is said of a step that built when the design was saved and fails now.
fn no_longer_builds(step: &Refused) -> String {
    format!("{} built when this design was saved and no longer builds in this version of SolidCraft: {}", step.name, step.error)
}

/// The bodies of `rebuilt` that the saved model `saved` shows the step `feature` used up: those
/// it works on, by name or by the features that made them, that the saved model does not have,
/// and the pieces split from them since. The bodies named in `unread` were saved too
/// ([`unread_bodies`]).
fn used_up(doc: &Document, feature: u64, saved: &ModelState, rebuilt: &ModelState, unread: &[String]) -> BTreeSet<String> {
    let Some(f) = doc.feature(feature) else { return BTreeSet::new() };
    let mut used: BTreeSet<String> = works_on(&f.kind, rebuilt)
        .into_iter()
        .filter(|name| saved.body(name).is_none() && !unread.contains(name) && rebuilt.body(name).is_some())
        .collect();
    add_split_pieces(&mut used, saved, rebuilt, unread);
    used
}

/// The bodies of `rebuilt` that any of the failing `steps` had used up ([`used_up`]).
fn all_used_up(
    doc: &Document,
    steps: impl IntoIterator<Item = u64>,
    saved: &ModelState,
    rebuilt: &ModelState,
    unread: &[String],
) -> BTreeSet<String> {
    steps.into_iter().flat_map(|step| used_up(doc, step, saved, rebuilt, unread)).collect()
}

/// Add to `removed` the pieces the rebuild separated from them: those of `rebuilt` split from one
/// of them, or from such a piece, that the saved model does not have. The bodies named in `unread`
/// were saved too.
fn add_split_pieces(removed: &mut BTreeSet<String>, saved: &ModelState, rebuilt: &ModelState, unread: &[String]) {
    for _ in 0..rebuilt.bodies.len() {
        let mut changed = false;
        for piece in &rebuilt.bodies {
            if saved.body(&piece.name).is_none()
                && !unread.contains(&piece.name)
                && piece.split_from.as_ref().is_some_and(|parent| removed.contains(parent))
            {
                changed |= removed.insert(piece.name.clone());
            }
        }
        if !changed {
            break;
        }
    }
}

/// How the notice of a kept body calls it: by its name, with the Midsurface that made it in the
/// saved model where one did (#39192).
fn said_of(doc: &Document, saved: &ModelState, name: &str) -> String {
    let maker = saved.body(name).and_then(|body| doc.feature(body.feature));
    match maker.filter(|f| matches!(f.kind, FeatureKind::SurfaceMidsurface { .. })) {
        Some(f) => format!("{name}, the midsurface of {},", f.name),
        None => name.to_string(),
    }
}

/// `name`, or a copy of it when a feature of `doc` has it.
fn free_name(doc: &Document, name: String) -> String {
    let taken = |n: &str| doc.features.iter().any(|f| f.name == n);
    if taken(&name) { solidcraft_doc::copy_name(&name, taken) } else { name }
}

/// An edit made while the design was rebuilt beside the window: what that rebuild, of the design
/// as it opened, found different.
struct Early {
    saved: Arc<SavedModel>,
    opened: Arc<Document>,
    /// The model as rebuilt before the edit: every step, and what it ends with.
    model: solidcraft_doc::Model,
    rebuilt: Arc<ModelState>,
    /// The bodies of it that came out differently: name and how.
    bodies: Vec<(String, Differs)>,
    /// The steps the saved model built that failed in it ([`refused_steps`]).
    refused: BTreeSet<u64>,
    /// The bodies of it the saved model does not have ([`new_bodies`]).
    new: Vec<String>,
}

/// What [`keep_bodies`] keeps of a design edited since it opened.
struct BeforeEdit<'a> {
    /// The bodies a rebuild before the edit found different (with how), as they are called now.
    bodies: &'a [(String, Differs)],
    /// The bodies a failing step had used up that are not taken away ([`keep_edited`]).
    stay: BTreeSet<String>,
    /// The bodies that came out differently and that the edit changed: shown as the edit leaves them.
    changed: BTreeSet<String>,
}

/// What is said of the body `body`, which came out differently (`why`) and is shown as rebuilt
/// because the design was edited before that was known.
fn edited_before_known(body: &str, why: &Differs) -> String {
    let then = format!(
        ". The design was edited before that was known, so {body} is shown as rebuilt; to see it as it was saved, open the file again before saving over it"
    );
    shown_line(body, why, &then)
}

/// The body `name`, the bodies its step makes besides ([`more_bodies`]), and the bodies of `rebuilt`
/// that `saved` has in it and not on their own: the pieces separated from it, and a body a join made
/// part of it when the design was saved and no longer does (#34448), which lies wholly in the saved
/// `name`, with its pieces. The bodies in `spent`, which a failing step had used up, are for that
/// step to take away ([`keep_bodies`]). The bodies named in `unread` were saved too.
fn with_pieces(saved: &ModelState, rebuilt: &ModelState, name: &str, spent: &BTreeSet<String>, unread: &[String]) -> BTreeSet<String> {
    let mut names = BTreeSet::from([name.to_string()]);
    names.extend(saved.body(name).into_iter().flat_map(|body| more_bodies(saved, rebuilt, body, spent, unread)));
    add_split_pieces(&mut names, saved, rebuilt, unread);
    if let Some(whole) = saved.body(name) {
        for body in &rebuilt.bodies {
            let new = saved.body(&body.name).is_none() && !unread.contains(&body.name) && !spent.contains(&body.name) && !names.contains(&body.name);
            if new && lies_in(&body.body, &whole.body) {
                names.insert(body.name.clone());
            }
        }
        add_split_pieces(&mut names, saved, rebuilt, unread);
    }
    names
}

/// The bodies of `rebuilt` that `saved` does not have and whose material a saved body holds, each
/// with that body: kept as it was saved, it takes them away with it. `built` are the steps of `doc`
/// the saved model built. The bodies named in `unread` were saved too. They are:
/// - the pieces a Split Body refused when the design was saved, or giving more pieces now, makes of a
///   saved body, or of one joined into a saved body since. The pieces of a body that a kept one only
///   cuts are that body's;
/// - what a later step separates or copies from such a piece: that step had no body to work on;
/// - a copy a step built then too, called otherwise now because a piece has its name;
/// - a body a step built then too makes now and that lies in one of the bodies `differing` from their
///   rebuild, or would had it been moved with it ([`moved_with`]): that step parts the body now.
///   Where it lies says whose it is, since the pieces of one body are named after another where it
///   was parted before, and after none by a join (#38620).
fn made_of_saved(
    doc: &Document,
    built: &BTreeSet<u64>,
    saved: &ModelState,
    rebuilt: &ModelState,
    differing: &[&ModelBody],
    unread: &[String],
) -> BTreeMap<String, String> {
    let mut held: BTreeMap<&str, &str> = saved.bodies.iter().map(|body| (body.name.as_str(), body.name.as_str())).collect();
    for step in doc.features.iter().rev().filter(|step| built.contains(&step.id)) {
        if let FeatureKind::Combine { target, tools, .. } = &step.kind
            && let Some(holder) = held.get(target.0.as_str()).copied()
        {
            for tool in tools {
                held.entry(&tool.0).or_insert(holder);
            }
        }
    }
    let new: Vec<&ModelBody> = rebuilt.bodies.iter().filter(|body| saved.body(&body.name).is_none() && !unread.contains(&body.name)).collect();
    // A piece that took the name of another body of the saved model, which is kept.
    let is_a_piece = |name: &str| match (saved.body(name), rebuilt.body(name)) {
        (Some(then), Some(now)) => then.feature != now.feature && !built.contains(&now.feature),
        _ => false,
    };
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    loop {
        let from = |name: &str| found.get(name).cloned().or_else(|| saved.body(name).map(|body| body.name.clone()));
        let holder = |body: &ModelBody| -> Option<String> {
            if let Some(parent) = &body.split_from {
                return from(parent).or_else(|| held.get(parent.as_str()).map(|name| (*name).to_string()));
            }
            let step = doc.feature(body.feature)?;
            match &step.kind {
                FeatureKind::Split { body: whole, .. } => {
                    from(&whole.0).or_else(|| held.get(whole.0.as_str()).filter(|_| !built.contains(&step.id)).map(|name| (*name).to_string()))
                }
                _ if built.contains(&step.id) => {
                    let of_step = |b: &&ModelBody| b.feature == step.id && b.split_from.is_none();
                    let at = new.iter().copied().filter(of_step).position(|b| b.name == body.name)?;
                    let renamed = |b: &&ModelBody| rebuilt.body(&b.name).is_some_and(|now| now.feature != step.id);
                    saved.bodies.iter().filter(of_step).filter(renamed).nth(at).map(|b| b.name.clone())
                }
                kind => kind.input_bodies().iter().find_map(|name| found.get(name).cloned().or_else(|| is_a_piece(name).then(|| name.clone()))),
            }
        };
        let more: Vec<_> =
            new.iter().filter(|body| !found.contains_key(&body.name)).filter_map(|body| Some((body.name.clone(), holder(body)?))).collect();
        if more.is_empty() {
            break;
        }
        found.extend(more);
    }
    for body in new.iter().filter(|body| built.contains(&body.feature)) {
        let holds = |whole: &&&ModelBody| {
            let Some(there) = moved_with(body, rebuilt.body(&whole.name).unwrap_or(whole)) else { return false };
            lies_in(&there, &whole.body) && solidcraft_kernel::interiors_disjoint(&there, &whole.body) != Some(true)
        };
        // The one it was found to be of, where that holds it too.
        let mut held_by = differing.iter().filter(holds);
        let Some(first) = held_by.next() else { continue };
        if !found.get(&body.name).is_some_and(|name| first.name == *name || held_by.any(|whole| whole.name == *name)) {
            found.insert(body.name.clone(), first.name.clone());
        }
    }
    found
}

/// Whether the solids `a` and `b` are proved to share no material. Where the kernel can't tell from
/// their distance (a saved body with a small fault of its own, #39067), their intersection is worked
/// out: it must be empty either way round, and no point spread over the faces of one may be inside
/// the other.
fn proved_apart(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> bool {
    use solidcraft_kernel::{BoolOp, Validation, boolean, interiors_disjoint, validating};
    interiors_disjoint(a, b).unwrap_or_else(|| {
        if [a, b].iter().any(|body| body.is_mesh() || body.is_surface()) {
            return false;
        }
        let empty = |a, b| matches!(validating(Validation::EachStep, || boolean(a, b, BoolOp::Intersect)).0, Ok(None));
        empty(a, b) && empty(b, a) && none_inside(a, b) && none_inside(b, a)
    })
}

/// Whether every point spread over the faces of `a` is told to be outside `b` or on its boundary.
fn none_inside(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> bool {
    let points = spread_points(a);
    !points.is_empty() && b.classify_points(&points).is_ok_and(|at| at.iter().all(|c| !matches!(c, solidcraft_kernel::PointClass::Inside)))
}

/// Whether the rebuilt solid `piece` is proved to share no material with any body of `saved`, nor to
/// be a part of the body it was split off that a later Move left behind ([`moved_with`]). Then it can
/// be shown beside the bodies kept as saved. Never so for a sheet or a mesh, or where it can't be told.
fn beside_all_saved(piece: &ModelBody, saved: &ModelState, rebuilt: &ModelState) -> bool {
    let left_behind = came_from(piece, saved, rebuilt)
        .is_some_and(|whole| moved_with(piece, rebuilt.body(&whole.name).unwrap_or(whole)).is_none_or(|there| !proved_apart(&there, &whole.body)));
    !piece.body.is_mesh()
        && !piece.body.is_surface()
        && !left_behind
        && saved.bodies.iter().all(|whole| whole.body.is_surface() || proved_apart(&piece.body, &whole.body))
}

/// The saved body that `piece` of the rebuild was split off, through the pieces between them.
fn came_from<'a>(piece: &ModelBody, saved: &'a ModelState, rebuilt: &ModelState) -> Option<&'a ModelBody> {
    let mut from = piece.split_from.as_deref();
    for _ in 0..rebuilt.bodies.len() {
        let Some(name) = from.filter(|name| saved.body(name).is_none()) else { break };
        from = rebuilt.body(name).and_then(|parent| parent.split_from.as_deref());
    }
    from.and_then(|name| saved.body(name))
}

/// Whether a saved body holds all of `piece`: where it is, or where the Moves made of the body it was
/// split off would have put it. The second is said only where it is proved: the two share the whole
/// volume of the piece. After a join a piece no longer says what it was split off. Then the saved body
/// must also be made up of the piece and of what the rebuild has under its name, with nothing in both.
fn held_by_a_saved(piece: &ModelBody, saved: &ModelState, rebuilt: &ModelState) -> bool {
    use solidcraft_kernel::{BoolOp, Validation, boolean, measure, validating};
    if saved.bodies.iter().any(|whole| lies_in(&piece.body, &whole.body)) {
        return true;
    }
    let volume_of = |body: &solidcraft_kernel::Body| measure(body).ok().map(|m| m.volume);
    let Some(all) = volume_of(&piece.body).filter(|all| *all > 0.0) else { return false };
    let holds = |whole: &ModelBody, there: &solidcraft_kernel::Body| {
        let shared = || validating(Validation::EachStep, || boolean(there, &whole.body, BoolOp::Intersect)).0.ok().flatten();
        lies_in(there, &whole.body) && shared().as_ref().and_then(volume_of).is_some_and(|held| (all - held).abs() <= 1e-6 * all)
    };
    if let Some(whole) = came_from(piece, saved, rebuilt) {
        return moved_with(piece, rebuilt.body(&whole.name).unwrap_or(whole)).is_some_and(|there| holds(whole, &there));
    }
    saved.bodies.iter().filter(|whole| !whole.body.is_mesh() && !whole.body.is_surface()).any(|whole| {
        let Some(rest) = rebuilt.body(&whole.name) else { return false };
        let adds_up =
            volume_of(&whole.body).zip(volume_of(&rest.body)).is_some_and(|(whole, rest)| (whole - rest - all).abs() <= 1e-6 * whole.min(all));
        adds_up && moved_with(piece, rest).is_some_and(|there| holds(whole, &there) && proved_apart(&there, &rest.body))
    })
}

/// `piece` where it would be had each Move made of `whole` since moved it too: a Move names the
/// bodies it moves, and the one that moved the saved whole leaves a piece the rebuild parts from it
/// where it was. `None` where it can't be moved.
fn moved_with(piece: &ModelBody, whole: &ModelBody) -> Option<solidcraft_kernel::Body> {
    let (from, to) = (piece.support_frame(), whole.support_frame());
    if from == to {
        return Some(piece.body.clone());
    }
    let since = solidcraft_doc::mat_mul(&to, &solidcraft_doc::mat_inverse(&from)?);
    solidcraft_kernel::transform_matrix(&piece.body, since).ok()
}

/// [`keep_saved_model`] for the design `s`, edited since it opened. Of the bodies that came out
/// differently from the design as it opened, one the edit changed or took away is shown as the
/// edit leaves it, which is said: the saved shape is older than the edit. The others are kept as
/// they were saved, where they would have been kept had the rebuild ended before the edit, after
/// the features the design opened with and before those added since. A feature added since that
/// fails on a saved shape is an edit of it too: then none is kept. Only a step that failed before
/// the edit too is one this version refuses ([`keep_bodies`]). Returns what to say, and the
/// rebuilt bodies from before the edit, by the base feature each kept body got.
fn keep_edited(s: &mut Session, early: &Early) -> (Vec<String>, BTreeMap<u64, ModelBody>) {
    let Ok(original) = early.saved.final_state() else { return Default::default() };
    // A body renamed since is kept under its new name.
    let renames = early.opened.body_renames_to(&s.doc);
    let now_called = |name: &str| renames.get(name).cloned().unwrap_or_else(|| name.to_string());
    let mut saved = (*original).clone();
    for body in &mut saved.bodies {
        body.name = now_called(&body.name);
    }
    let (edited, worked) = (s.doc.clone(), super::working_features(s));
    let shown = early.opened.marker.unwrap_or(usize::MAX);
    let opened_with: BTreeSet<u64> = early.opened.features.iter().take(shown).map(|f| f.id).collect();
    let at = edited.features.iter().rposition(|f| opened_with.contains(&f.id)).map_or(0, |i| i + 1);
    let mut doc = (*edited).clone();
    doc.marker = (at < doc.features.len()).then_some(at);
    s.set_doc(doc);
    s.refresh();
    // What the features the design opened with build now, against what they built before.
    let now = s.model.state();
    let unread_then = unread_bodies(&early.opened, &early.saved);
    let unread: Vec<String> = unread_then.iter().map(|name| now_called(name)).collect();
    let refused = refused_steps(&s.model.results, &early.refused);
    let spent_before = all_used_up(&early.opened, early.refused.iter().copied(), &original, &early.rebuilt, &unread_then);
    let spent = all_used_up(&s.doc, refused.iter().map(|step| step.feature), &saved, &now, &unread);
    // An edit of a body that a refused step used up is no edit of the saved body, which may only
    // have a face of it. Once the edit took that step away, its bodies are there on their own: that
    // is an edit of the saved body, which still shows what the step did.
    let edit_changed = |name: &str| {
        let was = stands_for(&early.model, &original, &early.rebuilt, name, &spent_before, &unread_then);
        let is = stands_for(&s.model, &saved, &now, &now_called(name), &spent, &unread);
        let new_piece = is.iter().any(|n| !was.iter().any(|w| now_called(w) == *n));
        new_piece
            || was.iter().any(|w| match (early.rebuilt.body(w), now.body(&now_called(w))) {
                (Some(before), after) => difference(before, after).is_some(),
                (None, after) => after.is_some(),
            })
    };
    let (changed, unchanged): (Vec<_>, Vec<_>) = early.bodies.iter().partition(|(name, _)| edit_changed(name));
    let as_edited = |of: &[&(String, Differs)]| -> Vec<String> {
        // One the saved model does not have is said as new ([`shown_new`]).
        let of = of.iter().filter(|(name, _)| original.body(name).is_some());
        of.filter(|(name, _)| now.body(&now_called(name)).is_some()).map(|(name, why)| edited_before_known(&now_called(name), why)).collect()
    };
    let bodies: Vec<(String, Differs)> = unchanged.iter().map(|(name, why)| (now_called(name), why.clone())).collect();
    // A body a refused step had used up stays when the edit changed it, or when one that came out
    // differently is shown as edited: then not every such body is as it was saved.
    let left_alone = |name: &String| early.rebuilt.bodies.iter().any(|b| now_called(&b.name) == *name && !edit_changed(&b.name));
    let stay: BTreeSet<String> = spent.iter().filter(|name| !changed.is_empty() || !left_alone(name)).cloned().collect();
    // The hardware of a body the edit changed differs from the saved one by the edit.
    saved.surface_sheets.retain(|sheet| !changed.iter().any(|(name, _)| now_called(name) == sheet.body));
    let marked = s.doc.clone();
    let (mut said, bases) = keep_bodies(
        s,
        (&early.saved, &early.opened),
        &saved,
        &early.refused,
        Some(&BeforeEdit { bodies: &bodies, stay, changed: changed.iter().map(|(name, _)| now_called(name)).collect() }),
        &unread,
    );
    let taken = *s.doc != *marked;
    let mut doc = if taken { (*s.doc).clone() } else { (*edited).clone() };
    let added = doc.features.len().saturating_sub(edited.features.len());
    doc.marker = edited.marker.map(|m| if m < at { m } else { m + added });
    s.set_doc(doc);
    s.refresh();
    if taken && !super::newly_failing_features(s, &worked).is_empty() {
        s.set_doc((*edited).clone());
        s.refresh();
        let shown = as_edited(&early.bodies.iter().collect::<Vec<_>>());
        let new = shown_new(&early.new, &original, &early.rebuilt, s, now_called);
        let said = refused.iter().map(no_longer_builds).chain(shown).chain(new).collect();
        return (said, BTreeMap::new());
    }
    said.extend(as_edited(&changed));
    said.extend(shown_new(&early.new, &original, &early.rebuilt, s, now_called));
    let first = bodies.iter().filter_map(|(name, _)| Some((*bases.get(name)?, early_body(early, &renames, name)?.clone()))).collect();
    (said, first)
}

/// The body called `name` now, as rebuilt before the edit.
fn early_body<'a>(early: &'a Early, renames: &BTreeMap<String, String>, name: &str) -> Option<&'a ModelBody> {
    early.bodies.iter().find(|(old, _)| renames.get(old).unwrap_or(old) == name).and_then(|(old, _)| early.rebuilt.body(old))
}

/// Keep the bodies of `saved_state` that the rebuild `s` has differ from: those it finds itself, or
/// `edited`, the ones (with how they differ) a rebuild before the design was edited found. A body
/// the rebuild has only because a step of `built` fails now is taken away again ([`used_up`]),
/// unless `edited` says it stays. The other bodies the saved model lacks (those [`differing`] and
/// [`unsaved_bodies`] find, or those listed in `edited`) are taken away too, and said. Returns what to say,
/// and the base feature of each body kept.
///
/// `model` is the saved model, `design` the design it is of, as it opened. `built` are the steps it
/// has built that count as refused by this version when they fail: each is said, once, and
/// suppressed where the bodies that show what it did are kept. The bodies named in `unread` were
/// saved too, but `saved_state` lacks them, since their shape could not be read. The Midsurface
/// pairs of a design as it opened are turned to the facing the saved model shows first
/// ([`super::open_saved_facing::keep_midsurface_facing`]). An edited design is never turned; a
/// sheet that faces the other way in it is kept as saved like any other difference.
fn keep_bodies(
    s: &mut Session,
    (model, design): (&SavedModel, &Document),
    saved_state: &ModelState,
    built: &BTreeSet<u64>,
    edited: Option<&BeforeEdit<'_>>,
    unread: &[String],
) -> (Vec<String>, BTreeMap<String, u64>) {
    let first = s.model.state();
    let refused = refused_steps(&s.model.results, built);
    let spent = all_used_up(&s.doc, refused.iter().map(|step| step.feature), saved_state, &first, unread);
    let (changes, unsaved): (Vec<_>, Vec<&ModelBody>) = match edited {
        None => differing_and_unsaved(saved_state, (&s.model, &first), &s.doc, built, &spent, unread),
        Some(edited) => (
            edited.bodies.iter().filter_map(|(name, why)| Some((saved_state.body(name)?, why.clone(), first.body(name).is_some()))).collect(),
            edited
                .bodies
                .iter()
                .filter(|(name, _)| saved_state.body(name).is_none() && !unread.contains(name) && !spent.contains(name))
                .filter_map(|(name, _)| first.body(name))
                .collect(),
        ),
    };
    if changes.is_empty() && unsaved.is_empty() && refused.is_empty() {
        return (hardware_differing(saved_state, &first, &s.doc, &[]), BTreeMap::new());
    }
    let clean = !s.document_differs();
    let before = Snapshot::of(s, LABEL);
    let faced = if edited.is_none() && !changes.is_empty() { super::open_saved_facing::keep_midsurface_facing(s, model) } else { Vec::new() };
    let turned = !faced.is_empty();
    // Turned, the design is another rebuild: everything is asked of that one.
    let rebuilt = if turned { s.model.state() } else { first.clone() };
    let (refused, spent) = if turned {
        let refused = refused_steps(&s.model.results, built);
        let spent = all_used_up(&s.doc, refused.iter().map(|step| step.feature), saved_state, &rebuilt, unread);
        (refused, spent)
    } else {
        (refused, spent)
    };
    let (mut changes, mut unsaved) =
        if turned { differing_and_unsaved(saved_state, (&s.model, &rebuilt), &s.doc, built, &spent, unread) } else { (changes, unsaved) };
    // The design the bodies are kept in: as it opened, its Midsurface pairs turned.
    let opened = s.doc.clone();
    // The features the saved model has built and the rebuild has not. A body whose face changed
    // shape under one is said to differ by that, not by the feature's absence. That feature and
    // those that fail after it are `lost` with it (feature, the bodies that show what it did):
    // they are suppressed where those bodies are kept as saved.
    let failing = if changes.is_empty() { Vec::new() } else { model.no_longer_building(design, &s.model) };
    // One edited since the design opened, or that failed only then, fails for the edit, not for this version.
    let failing: Vec<_> = failing.into_iter().filter(|(id, _)| built.contains(id) && design.feature(*id) == s.doc.feature(*id)).collect();
    let mut lost: Vec<(u64, Vec<String>)> = Vec::new();
    for (id, before) in &failing {
        let Some(before) = before else { continue };
        let now = s.model.state_before(*id);
        let mut bodies = Vec::new();
        // A body joined to another later is not in the final model by its name.
        let mut joined = false;
        for then in &before.bodies {
            let Some(under) = difference(then, now.body(&then.name)) else { continue };
            let reshaped =
                matches!(&under, Differs::Changed(why) if [FOLLOWS_ITS_CURVE, CHANGED_AREA, CHANGED_VOLUME].iter().any(|what| why.starts_with(what)));
            if !reshaped && lost.is_empty() {
                continue;
            }
            let Some((_, why, _)) = changes.iter_mut().find(|(body, _, _)| body.name == then.name) else {
                joined = true;
                continue;
            };
            if reshaped && !lost.iter().any(|(_, earlier)| earlier.contains(&then.name)) {
                *why = under;
            }
            bodies.push(then.name.clone());
        }
        if joined || bodies.is_empty() && !lost.is_empty() {
            bodies = changes.iter().map(|(body, _, _)| body.name.clone()).collect();
        }
        if !bodies.is_empty() {
            lost.push((*id, bodies));
        }
    }
    // The press-in hardware of the sheets whose bodies match: said, and shown as rebuilt.
    let differing_bodies: Vec<&str> = changes.iter().map(|(body, _, _)| body.name.as_str()).collect();
    let mut warnings = faced;
    warnings.extend(hardware_differing(saved_state, &rebuilt, &s.doc, &differing_bodies));
    let said_from = warnings.len();
    warnings.extend(refused.iter().map(no_longer_builds));
    // Each body a step that fails now had used up, under the last such step that works on it: an
    // earlier one built while the body was still there.
    let mut used: Vec<(&Refused, Vec<String>)> = Vec::new();
    for step in refused.iter().rev() {
        let mut bodies = used_up(&s.doc, step.feature, saved_state, &rebuilt, unread);
        bodies.retain(|body| !used.iter().any(|(_, taken)| taken.contains(body)) && !edited.is_some_and(|edited| edited.stay.contains(body)));
        if !bodies.is_empty() {
            used.push((step, bodies.into_iter().collect()));
        }
    }
    // Those bodies, and the ones that stay: none goes with a kept body that holds it or has a face of it.
    let mut apart = spent.clone();
    apart.extend(edited.iter().flat_map(|edited| edited.stay.iter().cloned()));
    let total = changes.len();
    if total == 0 && used.is_empty() && unsaved.is_empty() {
        if turned {
            changed_on_open(s, before, clean);
        }
        return (warnings, BTreeMap::new());
    }
    let not_kept = |name: &str, why: &Differs, how: &str| {
        shown_line(name, why, &format!(", and its saved shape could not be kept ({how}): it is shown as rebuilt"))
    };
    // Each body as saved, frozen once. A body a link made is its linked file's: a saved copy in
    // front of it would hide what Update Links brings from the file, so it is shown as rebuilt.
    // Where the rebuild has no such body, the file's import being refused, the saved one is kept: it is all
    // there is of the part.
    let link_of = |name: &str| {
        let of = |state: &ModelState| state.body(name).and_then(|body| linked_component(&opened, body));
        of(saved_state).or_else(|| of(&rebuilt))
    };
    // What a step builds for the first time is shown whole or not at all: where it shows on a body
    // of a link, what else the step reached is shown as rebuilt too (#41275).
    let edited_too = edited.into_iter().flat_map(|edited| edited.changed.iter().map(String::as_str));
    let linked: Vec<(String, String)> =
        changes.iter().map(|(body, _, _)| body.name.as_str()).chain(edited_too).filter_map(|name| Some((name.to_string(), link_of(name)?))).collect();
    let shown_linked = linked.iter().map(|(name, _)| name.clone()).collect();
    let now_built = building_now(&opened, design, &s.model, (model, saved_state), &shown_linked, &|name| link_of(name).is_some());
    // A new piece can also be listed beside an unchanged sibling, or inside an unrelated
    // saved body. Neither is a reason to remove a piece we are showing as rebuilt.
    let shown = |name: &str| now_built.iter().any(|step| step.bodies.contains(name));
    unsaved.retain(|b| !shown(&b.name));
    // A new piece can take a local body's name. Later steps by name then
    // work on the piece instead. Match the saved body to its own maker's
    // output so Keep replaces only that output, under its free name (#41946).
    let mut aligned = std::borrow::Cow::Borrowed(saved_state);
    for name in now_built.iter().flat_map(|step| &step.extra) {
        let Some((body, ..)) = changes.iter().find(|(b, ..)| b.name == *name) else { continue };
        let Some(other) = rebuilt.bodies.iter().find(|b| b.feature == body.feature) else { continue };
        if linked_component(&opened, body).is_none()
            && saved_state.body(&other.name).is_none()
            && displaced_name(&other.name, saved_state, &rebuilt) == Some(name.as_str())
            && let Some(saved) = aligned.to_mut().bodies.iter_mut().find(|b| b.name == *name)
        {
            saved.name.clone_from(&other.name);
        }
    }
    if let std::borrow::Cow::Owned(state) = &aligned {
        changes.retain(|(body, ..)| state.body(&body.name).is_some());
        for body in state.bodies.iter().filter(|b| saved_state.body(&b.name).is_none()) {
            if let Some(why) = difference(body, rebuilt.body(&body.name)) {
                changes.push((body, why, true));
            }
        }
    }
    let saved_state = aligned.as_ref();
    // Each with the first step that reached it: the saved bodies gone, those shown as rebuilt, and those that stay.
    let mut with_step: Vec<[Vec<String>; 3]> = now_built.iter().map(|_| Default::default()).collect();
    let mut candidates: Vec<(&ModelBody, Differs, bool, Frozen, BTreeSet<String>)> = Vec::new();
    let mut linked_kept: Vec<(&str, String)> = Vec::new();
    for (body, why, still_built) in changes {
        let component = link_of(&body.name);
        let step = now_built.iter().position(|step| step.bodies.contains(&body.name));
        if let Some([gone, as_rebuilt, _]) = step.and_then(|at| with_step.get_mut(at)).filter(|_| component.is_none() || !still_built) {
            if still_built {
                as_rebuilt.push(match &why {
                    Differs::Changed(why) => format!("{} ({why})", body.name),
                    Differs::Unverified(why) => format!("{} (could not be verified to match the body as saved: {why})", body.name),
                });
            } else {
                gone.push(body.name.clone());
            }
            continue;
        }
        if step.is_none()
            && let Some([.., kept]) = now_built.iter().position(|step| step.stay.contains_key(&body.name)).and_then(|at| with_step.get_mut(at))
        {
            kept.push(body.name.clone());
        }
        if let Some(component) = component.clone().filter(|_| still_built) {
            warnings.push(shown_line(
                &body.name,
                &why,
                &format!(": it is shown as rebuilt, not kept as saved, so the linked component {component} still follows its file"),
            ));
            continue;
        }
        if let Some(component) = component {
            linked_kept.push((body.name.as_str(), component));
        }
        match freeze_as_saved(s, body) {
            Ok(frozen) => candidates.push((body, why, still_built, frozen, stands_for(&s.model, saved_state, &rebuilt, &body.name, &apart, unread))),
            Err(e) => warnings.push(not_kept(&body.name, &why, &e.to_string())),
        }
    }
    warnings.extend(now_built.iter().zip(&with_step).map(|(step, [gone, as_rebuilt, kept])| builds_now(step, &linked, gone, as_rebuilt, kept)));
    if candidates.is_empty() && unsaved.is_empty() && (total > 0 || used.is_empty()) {
        if turned {
            changed_on_open(s, before, clean);
        }
        return (warnings, BTreeMap::new());
    }
    // Rebuilt bodies that are a saved one under another name, by the saved one: where the rebuild
    // finds a body more, those after it are named one on, and the last has no saved body of its name
    // to be replaced by. Kept as well as the saved one, it would be in the design twice (#39055).
    let mut renamed: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let new_here = |name: &String| saved_state.body(name).is_none() && !unread.contains(name);
    for extra in rebuilt.bodies.iter().filter(|b| new_here(&b.name) && linked_component(&opened, b).is_none()) {
        if let Some((body, ..)) = candidates.iter().find(|(body, ..)| difference(body, Some(extra)).is_none()) {
            renamed.entry(body.name.as_str()).or_default().push(extra.name.clone());
        }
    }
    // A step edited since the design opened makes what the edit asks for, not what was saved.
    let steps: BTreeSet<u64> = model.built_features().into_iter().filter(|id| design.feature(*id) == opened.feature(*id)).collect();
    let to_keep: Vec<&ModelBody> = candidates.iter().map(|(body, ..)| *body).collect();
    let mut of_saved = made_of_saved(&opened, &steps, saved_state, &rebuilt, &to_keep, unread);
    of_saved.retain(|name, _| !used.iter().any(|(_, bodies)| bodies.contains(name)));
    // A piece whose material no saved body has is in the way of none: it stays, and is said ([`shown_new`]).
    // One of the same step as a kept body is left out with it, and that is said below.
    let of_its_step = |name: &String| to_keep.iter().any(|body| more_bodies(saved_state, &rebuilt, body, &spent, unread).contains(name));
    let of_another_name = |name: &String| renamed.values().flatten().any(|other| other == name);
    let new_pieces: BTreeSet<String> = rebuilt
        .bodies
        .iter()
        .filter(|b| b.split_from.is_some() && new_here(&b.name) && !apart.contains(&b.name) && !of_another_name(&b.name) && !of_its_step(&b.name))
        .filter(|b| beside_all_saved(b, saved_state, &rebuilt))
        .map(|b| b.name.clone())
        .collect();
    // Put them in the design as it opened; one whose saved shape does not come back keeps its
    // rebuild, and the rest are put in again from the design as it opened, so nothing of it
    // stays (its features, its face references).
    let (kept, new_left_out, taken) = loop {
        let mut doc: Document = (*opened).clone();
        let mut kept: Vec<Kept> = Vec::new();
        let mut failed: Vec<usize> = Vec::new();
        // The new bodies taken away so far: one that two saved bodies contain, or
        // that is another piece of the step of the first and the second under another name, goes once.
        let mut gone = std::collections::BTreeSet::new();
        for (i, (body, why, still_built, frozen, stood_for)) in candidates.iter().enumerate() {
            // Replacing the saved whole must also remove pieces that exist only
            // because this rebuild separated it. Bodies already saved separately stay, and a piece
            // that lies in another saved body goes with that one.
            let here = |name: &&String| of_saved.get(*name).is_none_or(|holder| *holder == body.name);
            let stood_for: BTreeSet<String> = stood_for.iter().filter(here).cloned().collect();
            let mut own = BTreeSet::from([body.name.clone()]);
            add_split_pieces(&mut own, saved_state, &rebuilt, unread);
            own.extend(renamed.get(body.name.as_str()).into_iter().flatten().cloned());
            // Of a body that is not built any more, only others it contains are left to take away.
            let others = !*still_built && !stood_for.is_subset(&own);
            let mut removed = stood_for;
            removed.extend(renamed.get(body.name.as_str()).into_iter().flatten().cloned());
            let made = of_saved.iter().filter(|(name, holder)| **holder == body.name && !apart.contains(*name));
            removed.extend(made.map(|(name, _)| name.clone()));
            removed.retain(|name| !gone.contains(name) && !shown(name) && !new_pieces.contains(name));
            if !*still_built {
                removed.remove(&body.name);
            }
            let removed: Vec<BodyName> = removed.into_iter().map(BodyName).collect();
            match keep_body(&mut doc, &opened, body, (&removed, others), frozen) {
                Ok(mut k) => {
                    under_todays_names(&mut k.map, &before.doc.faces_renumbered);
                    kept.push(Kept { index: i, why: why.clone(), ..k });
                    gone.extend(removed.into_iter().map(|b| b.0));
                }
                Err(e) => {
                    warnings.push(not_kept(&body.name, why, &e.to_string()));
                    failed.push(i);
                }
            }
        }
        let new_left_out = match leave_out(&mut doc, &unsaved) {
            Ok(name) => name,
            // They stay, which is said ([`shown_new`]).
            Err(e) => {
                log::warn!("bodies the saved model does not have could not be left out: {e}");
                None
            }
        };
        if kept.is_empty() && new_left_out.is_none() && (total > 0 || used.is_empty()) {
            s.set_doc((*opened).clone());
            s.refresh();
            if turned {
                changed_on_open(s, before, clean);
            }
            return (warnings, BTreeMap::new());
        }
        for (id, bodies) in &lost {
            // A link's import stays in the timeline, so that Update Links can still read its file.
            if doc.links.values().any(|link| link.feature == *id) {
                continue;
            }
            if bodies.iter().all(|body| kept.iter().any(|k| k.body == *body))
                && let Some(f) = doc.feature_mut(*id)
            {
                f.suppressed = true;
            }
        }
        s.set_doc(doc);
        s.refresh();
        let now = s.model.state();
        for k in &mut kept {
            // Only a measured difference drops the saved body: it is kept where it cannot be
            // told, as everywhere here, and the open says so.
            match saved_state.body(&k.body).map(|body| difference(body, now.body(&k.body))) {
                Some(None) => {}
                Some(Some(Differs::Unverified(why))) => k.unsure = Some(why),
                back => {
                    // The difference measured on the body put back, beside the rebuild's own.
                    let found = match back {
                        Some(Some(Differs::Changed(found))) => format!(": {found}"),
                        _ => String::new(),
                    };
                    warnings.push(not_kept(&k.body, &k.why, &format!("it did not come back the same{found}")));
                    failed.push(k.index);
                }
            }
        }
        if failed.is_empty() {
            break (kept, new_left_out, gone);
        }
        let mut index = 0;
        candidates.retain(|_| {
            index += 1;
            !failed.contains(&(index - 1))
        });
    };
    // What names the kept bodies' faces (a print face, a face's appearance, a configured face, a
    // joint) moves to the base features' faces, certified on the faces as they are now.
    let now = s.model.state();
    let mut doc: Document = (*s.doc).clone();
    for k in &kept {
        let renamed: std::collections::BTreeMap<String, String> = k.map.iter().filter_map(|(old, new)| Some((old.clone(), new.clone()?))).collect();
        if edited.is_some() {
            let _ = doc.rebind_frozen_faces(&opened, &k.body, k.base_id, &renamed, saved_state, &now);
        }
        for note in doc.rebind_frozen_faces(&opened, &k.body, k.base_id, &renamed, &rebuilt, &now) {
            warnings.push(format!("{}: {note}", k.body));
        }
        if edited.is_some() {
            // The features added since are on the body as they left it, or as it was saved.
            if let Err(e) = super::remove_history::move_faces(&mut doc, k.base_id, &k.body, &k.map) {
                warnings.push(format!("{}: what is on it could not move to its saved faces: {e}", k.body));
            }
            continue;
        }
        let none = std::collections::BTreeMap::new();
        let none_bodies = std::collections::BTreeMap::new();
        let rename = |text: &str| -> Option<String> {
            if k.map.is_empty() || !text.contains(':') || text.len() > 64 * 1024 {
                return None;
            }
            let baseline = solidcraft_doc::remap_topology(text, &none, &none_bodies);
            let mapped = solidcraft_doc::remap_topology_faces(text, &none, &none_bodies, &k.map).ok()?;
            (mapped != baseline).then_some(mapped)
        };
        for joint in &mut doc.assembly.joints {
            if let Err(e) = moved(joint, &rename) {
                warnings.push(format!("{}: a joint on it could not move to its saved faces: {e}", k.body));
            }
        }
        for origin in &mut doc.assembly.origins {
            if let Err(e) = moved(origin, &rename) {
                warnings.push(format!("{}: a joint origin on it could not move to its saved faces: {e}", k.body));
            }
        }
        for face in doc.appearances.faces.iter_mut().filter(|face| face.body == k.body) {
            if let Some(new) = face.name.as_deref().and_then(rename) {
                face.name = Some(new);
            }
        }
    }
    s.set_doc(doc);
    s.refresh();
    let now = s.model.state();
    let looks: Vec<String> = kept
        .iter()
        .filter_map(|k| {
            let lost = super::remove_history::lost_looks((&opened, saved_state.body(&k.body)?), (&s.doc, now.body(&k.body)?))?;
            Some(format!("{}: {lost}", k.body))
        })
        .collect();
    // The bodies a failing step had used up, taken away only when every body that differs is as it
    // was saved: else the design would have neither the saved bodies nor the rebuilt ones.
    let mut left_out = false;
    if kept.len() == total {
        for (step, bodies) in &used {
            // A piece a kept body's own Remove feature took with it is gone already.
            let state = s.model.state();
            let bodies: Vec<String> = bodies.iter().filter(|body| state.body(body).is_some()).cloned().collect();
            if bodies.is_empty() {
                continue;
            }
            let mut doc: Document = (*s.doc).clone();
            let name = free_name(&doc, format!("Remove {}", bodies.join(", ")));
            let component = doc.feature(step.feature).map(|f| f.component);
            match doc.add_remove_for_open(bodies.iter().cloned().map(BodyName).collect(), &name) {
                Ok(id) => {
                    if let (Some(f), Some(component)) = (doc.feature_mut(id), component) {
                        f.component = component;
                    }
                    s.set_doc(doc);
                    s.refresh();
                    left_out = true;
                    let now = s.model.state();
                    for body in &bodies {
                        warnings.push(if now.body(body).is_none() {
                            format!("{body} is left out: {} had used it up when the design was saved; Undo shows it", step.name)
                        } else {
                            format!("{body}, which {} had used up when the design was saved, could not be left out", step.name)
                        });
                    }
                }
                Err(e) => warnings.push(format!("{}, which {} had used up, could not be left out: {e}", bodies.join(", "), step.name)),
            }
        }
    }
    if kept.is_empty() && new_left_out.is_none() && !left_out {
        if turned {
            changed_on_open(s, before, clean);
        }
        return (warnings, BTreeMap::new());
    }
    changed_on_open(s, before, clean);
    if let Some(remove) = new_left_out {
        warnings.extend(unsaved.iter().map(|b| {
            format!(
                "This version also builds {}{}, which the saved design didn't have. The design opens as saved; to bring it in, use Undo or delete the feature {remove}",
                b.name,
                opened.feature(b.feature).map_or_else(String::new, |f| format!(" (from {})", f.name))
            )
        }));
    }
    // A new piece of the step of a body kept as saved went with it: said, unless it is a saved body
    // under another name or made of one.
    let mut named: BTreeSet<String> = BTreeSet::new();
    let mut with_kept: Vec<String> = kept
        .iter()
        .filter_map(|k| saved_state.body(&k.body))
        .flat_map(|body| more_bodies(saved_state, &rebuilt, body, &spent, unread).into_iter().map(move |name| (name, body)))
        .filter(|(name, _)| !of_saved.contains_key(name) && !renamed.values().flatten().any(|other| other == name))
        .filter_map(|(name, body)| Some((rebuilt.body(&name)?, body)))
        .filter(|(new, body)| !lies_in(&new.body, &body.body))
        .map(|(new, body)| {
            named.insert(new.name.clone());
            format!(
                "This version also builds {}{}, which the saved design didn't have. It is left out with {}, which is kept as it was saved; Undo shows it",
                new.name,
                opened.feature(new.feature).map_or_else(String::new, |f| format!(" (from {})", f.name)),
                body.name
            )
        })
        .collect();
    // Whatever else went with a kept body and has material that no saved body holds: never silently.
    let from = |b: &ModelBody| opened.feature(b.feature).map_or_else(String::new, |f| format!(" from {}", f.name));
    for new in rebuilt.bodies.iter().filter(|b| taken.contains(&b.name) && !named.contains(&b.name) && !spent.contains(&b.name)) {
        if new_here(&new.name) {
            if !of_another_name(&new.name) && !held_by_a_saved(new, saved_state, &rebuilt) {
                let why = if beside_all_saved(new, saved_state, &rebuilt) {
                    "It is made from a part of a body that is kept as it was saved"
                } else {
                    "It may overlap a body that is kept as it was saved"
                };
                with_kept.push(format!(
                    "This version also builds {}{}{}, which the saved design didn't have as a body of its own. {why}, so it is left out; Undo or Use Rebuilt Body shows it",
                    new.name,
                    said_size(&new.name, &rebuilt),
                    from(new)
                ));
            }
        } else if !renamed.is_empty() && beside_all_saved(new, saved_state, &rebuilt) {
            // The rebuild gave a new body the name of a saved one, and that one the next name.
            with_kept.push(format!(
                "This version also builds a body{}{} that the saved design didn't have, under the name {}. It is left out, because the body saved under that name is kept; Undo or Use Rebuilt Body shows it",
                said_size(&new.name, &rebuilt),
                from(new),
                new.name
            ));
        }
    }
    for k in &kept {
        warnings.push(kept_line(k, &said_of(design, saved_state, &k.body)));
        if let Some((_, component)) = linked_kept.iter().find(|(body, _)| *body == k.body) {
            warnings
                .push(format!("{component} is still linked to its file: Update Links shows the file's own body again once that file can be read"));
        }
    }
    warnings.extend(with_kept);
    // A step whose work a kept body still has says that instead, unless what it used up says more.
    for (step, said) in refused.iter().zip(warnings.iter_mut().skip(said_from)) {
        let suppressed = s.doc.feature(step.feature).is_some_and(|f| f.suppressed);
        let used_one = used.iter().any(|(by, _)| by.feature == step.feature);
        if suppressed || !used_one && failing.iter().any(|(id, _)| *id == step.feature) {
            let how = if suppressed { ", so it is suppressed in the timeline" } else { "" };
            *said = format!("{} can't be rebuilt in this version ({}){how}. A body kept as it was saved still has it", step.name, step.error);
        }
    }
    warnings.extend(looks);
    (warnings, kept.into_iter().map(|k| (k.body, k.base_id)).collect())
}

/// The open changed the design `s` in one undo step, back to `before`. A read-only design that had
/// nothing unsaved (`clean`) still has nothing unsaved.
fn changed_on_open(s: &mut Session, before: Snapshot, clean: bool) {
    if s.read_only && clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
    s.undo.push(before);
    s.trim_undo_history();
}

/// A body kept as it was saved: its place among the candidates, its name, how its rebuild
/// differed, the base feature (name and id), and its face names, each to the base feature's face
/// it became.
struct Kept {
    index: usize,
    body: String,
    why: Differs,
    /// Why the base feature's body could not be verified to be the saved one.
    unsure: Option<String>,
    base: String,
    base_id: u64,
    map: std::collections::BTreeMap<String, Option<String>>,
}

/// `map` ([`Kept::map`], by the names the saved body has) for a design whose joints, colours and the
/// like got other names for some of its faces when it was opened: `renumbered`
/// ([`Document::faces_renumbered`]) gives each new name the saved one. A new name can be the saved
/// name of another face, so one whose saved face isn't known leads nowhere.
fn under_todays_names(map: &mut std::collections::BTreeMap<String, Option<String>>, renumbered: &std::collections::BTreeMap<String, Option<String>>) {
    let saved = map.clone();
    for (now, then) in renumbered {
        match then.as_ref().and_then(|then| saved.get(then)) {
            Some(face) => map.insert(now.clone(), face.clone()),
            None => map.remove(now),
        };
    }
}

/// Take the bodies the saved model lacks away with a Remove feature where the history marker is,
/// and return its name; `None` when there are none.
fn leave_out(doc: &mut Document, unsaved: &[&ModelBody]) -> crate::Result<Option<String>> {
    let Some(first) = unsaved.first() else { return Ok(None) };
    let name = free_name(doc, format!("Remove {}", first.name));
    let bodies = unsaved.iter().map(|b| BodyName(b.name.clone())).collect();
    let id = doc.add_remove_for_open(bodies, &name)?;
    if let Some(f) = doc.feature_mut(id) {
        f.component = first.component;
    }
    Ok(Some(name))
}

/// The bodies of `rebuilt` that the body `name` of `saved` stands for: itself with its pieces
/// ([`with_pieces`]), and those it already contains with theirs (#35653). A Join merged them then
/// and leaves them apart now: shown beside it, their material would be there twice. Those of
/// `apart` do not count as contained: a step that fails now had used them up, and a Cut leaves
/// a face of its tool on the body too. Nor do the bodies named in `unread`: they were saved too
/// ([`unread_bodies`]).
fn stands_for(
    model: &solidcraft_doc::Model,
    saved: &ModelState,
    rebuilt: &ModelState,
    name: &str,
    apart: &BTreeSet<String>,
    unread: &[String],
) -> BTreeSet<String> {
    let mut names = with_pieces(saved, rebuilt, name, apart, unread);
    let Some(body) = saved.body(name) else { return names };
    let again = rebuilt.body(name);
    for new in rebuilt.bodies.iter().filter(|b| saved.body(&b.name).is_none() && !unread.contains(&b.name)) {
        if contains(model, body, again, new) {
            names.extend(with_pieces(saved, rebuilt, &new.name, apart, unread).into_iter().filter(|name| !apart.contains(name)));
        }
    }
    names
}

/// Whether the saved body `saved` already contains the rebuilt body `new`: it has a face that `new`
/// had when its feature made it, and that the rebuild of `saved` (`again`) has not. A face `new` got
/// later does not count: a tool joined to `saved` then may be on `new` now.
fn contains(model: &solidcraft_doc::Model, saved: &ModelBody, again: Option<&ModelBody>, new: &ModelBody) -> bool {
    let faces = |body: &ModelBody| -> std::collections::BTreeSet<String> {
        let names = face_names(body);
        names.iter().filter(|n| !n.is_empty()).map(|n| strip_piece(n).to_string()).collect()
    };
    let Some(made) = model.result(new.feature).and_then(|r| r.state.body(&new.name)).map(faces) else { return false };
    let (had, has) = (faces(saved), again.map(faces).unwrap_or_default());
    made.iter().any(|n| had.contains(n) && !has.contains(n))
}

/// What the Remove feature in front of a saved body is called, before that body's name, when it
/// takes away only other bodies the saved one contains: the body itself is not built (#35653).
pub(super) const REMOVE_OTHERS: &str = "Remove Bodies in ";

/// Put the saved `body` (`frozen`) in `doc` where the history marker is, as adding a feature
/// does: a Remove feature for the rebuilt body and the new bodies that go with it, and a base
/// feature with its B-rep. A body that had no material of its own took its copy seed's in
/// `opened` (the design as it opened); the base feature makes it no copy any more, so that
/// material becomes its own. With `others`, the rebuilt body is not among the `removed`, and the
/// Remove feature is called so ([`REMOVE_OTHERS`]). All or nothing: on an error `doc` is as it was.
fn keep_body(
    doc: &mut Document,
    opened: &Document,
    body: &ModelBody,
    (removed, others): (&[BodyName], bool),
    frozen: &Frozen,
) -> crate::Result<Kept> {
    let (step, records) = match &frozen.payload {
        FrozenPayload::Records(r) => (std::sync::Arc::from(""), Some(r.clone())),
        FrozenPayload::Step(st) => (st.clone(), None),
    };
    let mut next = doc.clone();
    let mut added = Vec::new();
    if !removed.is_empty() {
        let name = free_name(&next, format!("{}{}", if others { REMOVE_OTHERS } else { "Remove " }, body.name));
        added.push(next.add_remove_for_open(removed.to_vec(), &name)?);
    }
    let base_name = free_name(&next, format!("{} Saved Model", body.name));
    let base = next.add_feature(
        FeatureKind::Import { file: body.name.clone(), step, components: Vec::new(), skip: Vec::new(), records, body_index: None },
        Some(&base_name),
    )?;
    added.push(base);
    for id in &added {
        if let Some(f) = next.feature_mut(*id) {
            f.component = frozen.component;
            if *id == base {
                f.body_names = vec![body.name.clone()];
            }
        }
    }
    // The saved body's face names, each to the base feature's face it became (a name two faces
    // share is left alone).
    let mut map: std::collections::BTreeMap<String, Option<String>> = std::collections::BTreeMap::new();
    for (k, old) in frozen.names.iter().enumerate() {
        if old.is_empty() {
            continue;
        }
        let new = frozen.faces.get(k).copied().flatten().map(|i| format!("F{base}:face:{i}"));
        map.entry(old.clone()).and_modify(|previous| *previous = None).or_insert(new);
    }
    map.retain(|_, new| new.is_some());
    if !opened.materials.contains_key(&body.name)
        && let Some(material) = opened.resolved_body_material(&body.name)
    {
        next.materials.insert(body.name.clone(), material.to_string());
        if opened.material_from_file(&body.name) {
            next.file_materials.insert(body.name.clone(), material.to_string());
        }
    }
    *doc = next;
    Ok(Kept { index: 0, body: body.name.clone(), why: Differs::Changed(String::new()), unsure: None, base: base_name, base_id: base, map })
}

/// The rebuild of a design that opened as another build's saved model ([`Session::recheck`]):
/// the design is the user's to look at and edit at once, while this build evaluates it on a
/// thread of its own and compares it there, body by body, with what the design shows (the exact
/// comparison takes seconds on a large design). When it ends the window takes it
/// ([`Session::settle_recheck`]): the design's model becomes this build's, and a body that came
/// out differently is kept as it was saved, as an open that rebuilt first keeps it
/// ([`keep_saved_model`]), saying which. Shared with the session's copies, so a save on a copy
/// waits for it and saves this build's model.
pub struct Recheck {
    /// The design the rebuild evaluates.
    doc: Arc<Document>,
    progress: Arc<solidcraft_doc::progress::Progress>,
    /// The rebuild once it ended (`Some(None)` when it was cut short), with the bodies of it that
    /// differ from what the design showed (name, feature, how), and its end's signal.
    done: Arc<(Mutex<Option<Option<Rebuilt>>>, Condvar)>,
    /// What a window draws the rebuild from, made on the rebuild's thread before the window takes it.
    display: Arc<RebuiltDisplay>,
    /// Called once, on the rebuild's thread, when it ends: the window asks for a frame.
    on_end: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>,
    /// The other build's model the design opened with, which this rebuild is compared with.
    saved: Option<Arc<SavedModel>>,
    /// The model that says how the design's pieces were named ([`super::piece_names`]): `saved`, or
    /// one that no body is kept from, as a model saved while its checks ran is.
    names: Option<Arc<SavedModel>>,
    /// Set when the design was edited before the rebuild of it as it opened had ended.
    early: Option<Arc<Early>>,
    /// Bodies the rebuild of the design as it opened found different from what it showed, and how,
    /// when the design was edited before that rebuild ended: said once the edited design's ends.
    told: Vec<(String, Differs)>,
    /// The rebuild until it starts ([`Session::begin_recheck`]): the window starts it once it
    /// is idle, so it never competes with what the user does first.
    waiting: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// The display meshes and plans of a rebuild's bodies. Its bodies are new ones, with none made,
/// and a window that took them so made every body's on its own thread, in one frame.
#[derive(Default)]
struct RebuiltDisplay {
    /// The display quality the window draws at; `None` while no window asked, and none is made.
    quality: Mutex<Option<DisplayQuality>>,
    /// They are made, or none will be: the window may take the rebuild.
    made: std::sync::atomic::AtomicBool,
}

impl RebuiltDisplay {
    /// Make what a window draws `state` from, if one asked, until `go_on` says no.
    fn make(&self, state: &ModelState, go_on: impl Fn() -> bool + Sync) {
        let quality = self.quality.lock().ok().and_then(|q| *q);
        if let Some(quality) = quality {
            state.warm_display_at(quality, go_on);
        }
    }

    fn end(&self) {
        self.made.store(true, std::sync::atomic::Ordering::Release);
    }

    fn ended(&self) -> bool {
        self.made.load(std::sync::atomic::Ordering::Acquire)
    }
}

/// Whether the design `now` is another one than `rebuilt` for the rebuild: anything but its name
/// (which a save gives it) differs.
fn edited(rebuilt: &Document, now: &Document) -> bool {
    if rebuilt.name == now.name {
        return rebuilt != now;
    }
    let mut renamed = rebuilt.clone();
    renamed.name.clone_from(&now.name);
    renamed != *now
}

/// A rebuild and the bodies of it that differ from what the design showed: name, the feature
/// that made it, and how. Against a saved model, the design with the bodies that differ kept as
/// saved ([`keep_saved_model`]), worked out on the rebuild's thread: the design, its model and
/// what to say.
#[derive(Clone)]
struct Rebuilt {
    model: solidcraft_doc::Model,
    /// What it shows, with what builds again behind a body kept before out of the way
    /// ([`settle_built_again`]): what `differs` is of.
    state: Arc<ModelState>,
    /// The design as rebuilt, when its imports' stored body names were brought in line with this
    /// version's reader of their files first ([`super::realign_imports`], #13382): what an open
    /// that rebuilt first would have opened.
    realigned: Option<Arc<Document>>,
    differs: Vec<(String, u64, Differs)>,
    /// The steps the saved model built that fail in the rebuild ([`refused_steps`]).
    refused: BTreeSet<u64>,
    /// The bodies of it the saved model does not have ([`new_bodies`]).
    new: Vec<String>,
    /// What is said when no body is kept as saved ([`keep_saved_model`] says it otherwise): what came out
    /// differently in the sheets' press-in hardware ([`hardware_differing`]), and the bodies the version
    /// that saved the design showed at a wrong size ([`shown_wrong`]).
    hardware: Vec<String>,
    /// The sketches that came out differently ([`sketches_differing`]).
    sketches: Vec<String>,
    /// The later steps to check of a join whose pieces the saved model doesn't say the names of
    /// ([`super::piece_names`]).
    to_check: Vec<String>,
    kept: Option<KeptDesign>,
    /// What the refresh that takes it evaluates again ([`taken_ahead`]).
    ahead: Option<solidcraft_doc::Model>,
}

/// The refresh the window takes `model` with ([`Session::take_model`]), run first on the rebuild's
/// thread: the model it leaves, whose results the window's own then takes instead of evaluating.
/// The rebuild only evaluates the design; the refresh also puts the parts where the rebuilt
/// geometry has their joints, patterns and mirrors, and a feature that reads where a part is
/// placed is built again there, with those after it (#37961). `None` where it keeps every result.
fn taken_ahead(doc: Arc<Document>, model: &solidcraft_doc::Model) -> Option<solidcraft_doc::Model> {
    let mut on = Session::with_model(doc, solidcraft_doc::Visibility::default(), model.clone());
    on.refresh();
    let same =
        on.model.results.len() == model.results.len() && on.model.results.iter().zip(&model.results).all(|(a, b)| Arc::ptr_eq(&a.state, &b.state));
    (!same).then_some(on.model)
}

/// A design with its bodies kept as saved.
#[derive(Clone)]
struct KeptDesign {
    doc: Document,
    model: solidcraft_doc::Model,
    /// The design Undo gives back, each body there once; `None` for the one the bodies were kept in.
    undo: Option<Document>,
    /// That design, where it differs from the one that opened only by copies left out
    /// ([`BuiltAgain::settled`]): part of opening it, so no step goes back past it.
    settled: Option<Document>,
    /// What to say.
    said: Vec<String>,
    /// For a design edited meanwhile: the rebuilt bodies from before the edit, by base feature.
    first: BTreeMap<u64, ModelBody>,
}

impl Drop for Recheck {
    /// A rebuild nobody takes any more stops at its next feature.
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

impl Recheck {
    /// A rebuild of `doc` under `validation`, compared with `shown`, what the design shows: for a
    /// design whose model is `saved` (another build's), or `None` for one edited since it opened
    /// or a model this machine kept. It starts when [`Session::begin_recheck`] says (a save that
    /// waits for it starts it too).
    pub(crate) fn start(
        doc: Arc<Document>,
        saved: Option<SavedModel>,
        shown: Arc<ModelState>,
        validation: solidcraft_kernel::Validation,
    ) -> Option<Arc<Recheck>> {
        let saved = saved.map(Arc::new);
        Recheck::start_after(doc, saved.clone(), saved, None, shown, validation)
    }

    /// [`Recheck::start`] with no model to keep a body from: `names` only says how the design's
    /// pieces were named.
    pub(crate) fn start_named(
        doc: Arc<Document>,
        names: Option<Arc<SavedModel>>,
        shown: Arc<ModelState>,
        validation: solidcraft_kernel::Validation,
    ) -> Option<Arc<Recheck>> {
        Recheck::start_after(doc, None, names, None, shown, validation)
    }

    /// The model that says how the design's pieces were named, for a rebuild started in this one's place.
    pub(crate) fn names(&self) -> Option<Arc<SavedModel>> {
        self.names.clone()
    }

    /// [`Recheck::start`], for a design edited (`early`) before its first rebuild ended: with no
    /// `saved`, since that is of the design as it opened.
    fn start_after(
        doc: Arc<Document>,
        saved: Option<Arc<SavedModel>>,
        names: Option<Arc<SavedModel>>,
        early: Option<Arc<Early>>,
        shown: Arc<ModelState>,
        validation: solidcraft_kernel::Validation,
    ) -> Option<Arc<Recheck>> {
        let progress = Arc::new(solidcraft_doc::progress::Progress::default());
        let done: Arc<(Mutex<Option<Option<Rebuilt>>>, Condvar)> = Default::default();
        let on_end: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>> = Default::default();
        let display: Arc<RebuiltDisplay> = Arc::default();
        let (watched, design, ended, slot, against) = (progress.clone(), doc.clone(), on_end.clone(), done.clone(), saved.clone());
        let named = names.clone();
        let edited = early.clone();
        let drawn = display.clone();
        let rebuild = move || {
            // Evaluated as an open that rebuilds first evaluates it ([`Session::opened_validating`]),
            // which first brings the stored body names of its imports in line with this version's
            // reader of their files (#13382). That build's results are kept up to the first
            // feature this build may make otherwise (its kernel families' numbers differ,
            // `SavedModel::up_to_first_changed`): only that feature and those after it are
            // evaluated. Else the design is evaluated whole.
            // An import evaluated again would take its stored body names by this reader's
            // numbering without the realign (#13382): a design whose kept model leaves one out is
            // evaluated whole, which realigns it first.
            let kept = against.as_ref().and_then(|saved| saved.up_to_first_changed(&design)).filter(|kept| !evaluates_an_import_again(&design, kept));
            let opened =
                solidcraft_doc::progress::watch(watched.clone(), || Session::opened_validating((*design).clone(), kept.as_ref(), validation));
            let mut opened = opened;
            // The pieces a join split a body into, named as the saved design has them.
            let to_check = solidcraft_doc::progress::watch(watched.clone(), || super::piece_names::settle(&mut opened, named.as_deref()));
            let realigned = (*opened.doc != *design).then(|| opened.doc.clone());
            let design = opened.doc;
            let model = opened.model;
            // A cancelled rebuild may have been cut short: it is never taken.
            let rebuilt = (!watched.is_cancelled()).then(|| {
                // A body kept as saved before, whose own this version builds again, is not kept twice.
                let mut on = Session::with_model(design.clone(), solidcraft_doc::Visibility::default(), model.clone());
                let before = (Snapshot::of(&on, LABEL), true);
                let mut again = match (&edited, &against) {
                    (Some(early), _) => settle_built_again(&mut on, &early.saved, &early.opened),
                    (None, Some(saved)) => settle_built_again(&mut on, saved, &design),
                    (None, None) => BuiltAgain::default(),
                };
                let state = on.model.state();
                let built = against.as_ref().map(|saved| saved.built_features()).unwrap_or_default();
                let refused = refused_ids(&model.results, &built);
                let unread = against.as_ref().map(|saved| unread_bodies(&design, saved)).unwrap_or_default();
                // Adopting a thinned file can already have rebuilt its missing steps in
                // the window. Compare with the file, even if the window now matches (#41946).
                let saved_state = against.as_ref().and_then(|saved| saved.final_state().ok());
                let original = saved_state.as_deref().unwrap_or(&shown);
                let spent = all_used_up(&on.doc, refused.iter().copied(), original, &state, &unread);
                let (changes, unsaved) = differing_and_unsaved(original, (&on.model, &state), &on.doc, &built, &spent, &unread);
                let mut differs: Vec<(String, u64, Differs)> =
                    changes.into_iter().map(|(body, why, _)| (body.name.clone(), body.feature, why)).collect();
                differs.extend(
                    unsaved.into_iter().map(|b| (b.name.clone(), b.feature, Differs::Changed("the saved model does not have it".to_string()))),
                );
                // The bodies that differ are kept as saved here, not on the window's thread: the
                // comparison, freezing each body and evaluating the features that keep it take
                // seconds on a large design.
                let new = against
                    .as_ref()
                    .zip(saved_state.as_ref())
                    .filter(|(saved, _)| comparable(&on, saved))
                    .map(|(_, saved)| new_bodies(&on.doc, &refused, saved, &state, &unread))
                    .unwrap_or_default();
                let twice = !again.said.is_empty() || again.rebuilt.is_some() || again.settled.is_some();
                let found = !differs.is_empty() || !refused.is_empty() || !new.is_empty() || twice;
                let keep = edited.is_some() || (against.is_some() && found);
                let sizes_say = against.as_ref().filter(|saved| comparable(&on, saved));
                let kept = keep.then(|| {
                    let (undo, settled) = (again.rebuilt.clone(), again.settled.clone());
                    let (said, first) = solidcraft_doc::progress::watch(watched.clone(), || match (&edited, &against) {
                        (Some(early), _) => {
                            let mut said = std::mem::take(&mut again.said);
                            let (more, first) = keep_edited(&mut on, early);
                            said.extend(more);
                            (said, first)
                        }
                        (None, Some(saved)) => (keep_behind(&mut on, saved, &design, again, before), BTreeMap::new()),
                        (None, None) => Default::default(),
                    });
                    KeptDesign { doc: (*on.doc).clone(), model: on.model, undo, settled, said, first }
                });
                let hardware = if kept.is_some() {
                    Vec::new()
                } else {
                    let mut said = hardware_differing(&shown, &model.state(), &design, &[]);
                    said.extend(sizes_say.iter().flat_map(|saved| shown_wrong(saved, &model.state())));
                    said.extend(against.iter().flat_map(|saved| super::open_saved_facing::not_compared(&design, &model, saved)));
                    said
                };
                let sketches = sketches_differing(&shown, &model.state(), &design);
                let (taken, of) = kept.as_ref().map_or_else(|| (design.clone(), &model), |kept| (Arc::new(kept.doc.clone()), &kept.model));
                let ahead = solidcraft_doc::progress::watch(watched.clone(), || taken_ahead(taken, of));
                Rebuilt { model, state, realigned, differs, refused, new, hardware, sketches, to_check, kept, ahead }
            });
            let rebuilt = rebuilt.filter(|_| !watched.is_cancelled());
            let state = rebuilt.as_ref().map(|r| r.kept.as_ref().map_or(&r.model, |kept| &kept.model).state());
            if let Ok(mut done) = slot.0.lock() {
                *done = Some(rebuilt);
            }
            slot.1.notify_all();
            // After the rebuild is handed out: a save waiting for it draws nothing.
            if let Some(state) = state {
                drawn.make(&state, || !watched.is_cancelled());
            }
            drawn.end();
            if let Some(wake) = ended.lock().ok().and_then(|f| f.clone()) {
                wake();
            }
        };
        let failed = (done.clone(), display.clone());
        let spawn = move || {
            if let Err(e) = solidcraft_kernel::kernel_thread("open-rebuild").spawn(rebuild) {
                log::info!("the design is not rebuilt beside the window: {e}");
                // Nothing to wait for: the design keeps the model it shows.
                if let Ok(mut done) = failed.0.0.lock() {
                    *done = Some(None);
                }
                failed.0.1.notify_all();
                failed.1.end();
            }
        };
        let waiting: Box<dyn FnOnce() + Send> = Box::new(spawn);
        Some(Arc::new(Recheck { doc, saved, names, early, progress, done, display, on_end, told: Vec::new(), waiting: Mutex::new(Some(waiting)) }))
    }

    /// This rebuild, not started yet, with what one before it found (see [`Recheck::told`]).
    fn telling(self: Arc<Self>, told: Vec<(String, Differs)>) -> Arc<Self> {
        match Arc::try_unwrap(self) {
            Ok(mut recheck) => {
                recheck.told = told;
                Arc::new(recheck)
            }
            Err(shared) => shared,
        }
    }

    /// Start the rebuild, once.
    fn begin(&self) {
        if let Some(spawn) = self.waiting.lock().ok().and_then(|mut w| w.take()) {
            spawn();
        }
    }

    /// Whether the rebuild has started.
    fn begun(&self) -> bool {
        self.waiting.lock().map(|w| w.is_none()).unwrap_or(true)
    }

    /// The rebuild: `None` while it runs or its display is made (with `wait`, waiting for the
    /// rebuild alone to end first), `Some(None)` when it was cut short.
    fn rebuilt(&self, wait: bool) -> Option<Option<Rebuilt>> {
        if !wait && !self.display.ended() {
            return None;
        }
        let (slot, ended) = &*self.done;
        let mut done = slot.lock().ok()?;
        while wait && done.is_none() {
            done = ended.wait(done).ok()?;
        }
        done.as_ref().map(Clone::clone)
    }
}

impl Session {
    /// Whether this design opened as another build's saved model and is being rebuilt beside
    /// the window ([`Session::settle_recheck`]).
    pub fn rechecking(&self) -> bool {
        self.recheck.is_some()
    }

    /// Start the rebuild beside the window ([`Session::settle_recheck`]), if it has not started:
    /// for the window once it is idle.
    pub fn begin_recheck(&self) {
        if let Some(recheck) = &self.recheck {
            recheck.begin();
        }
    }

    /// Have the rebuild make what a window drawing at `quality` draws its bodies from, on its own
    /// threads, before [`Session::settle_recheck`] gives it to the window (one that waits for the
    /// rebuild, a save's, does not wait for this). Asked before the rebuild starts, and again
    /// while it runs when the quality may have changed.
    pub fn draw_recheck_at(&self, quality: DisplayQuality) {
        if let Some(recheck) = &self.recheck
            && let Ok(mut asked) = recheck.display.quality.lock()
        {
            *asked = Some(quality);
        }
    }

    /// Whether a rebuild is waiting for the window to be idle before it starts.
    pub fn recheck_waiting(&self) -> bool {
        self.recheck.as_ref().is_some_and(|r| !r.begun())
    }

    /// Call `wake` when the rebuild ends, so the window takes it. Set before
    /// [`Session::settle_recheck`] looks: a rebuild that ends between the two still wakes it.
    pub fn on_recheck_end(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        let Some(recheck) = &self.recheck else { return };
        if let Ok(mut slot) = recheck.on_end.lock() {
            *slot = Some(wake);
        }
    }

    /// Make `realigned`, the design with its imports' body names as this version's reader numbers
    /// them, the design: nothing unsaved when the design had nothing unsaved, as when an open
    /// realigns them before it evaluates ([`Session::opened`]). Edits made since are kept as
    /// they were (the rebuild is of the design as it is now).
    fn take_realigned(&mut self, realigned: Arc<Document>) {
        let clean = !self.document_differs();
        self.take_piece_names(&realigned);
        // The undo and redo steps taken before now hold the imports as they were read: each one
        // that still holds an import exactly so takes it realigned, so taking the step never
        // brings the old body numbering back (nor makes a design with nothing unsaved unsaved).
        let moved: Vec<(&solidcraft_doc::Feature, &solidcraft_doc::Feature)> = realigned
            .features
            .iter()
            .filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Import { .. }))
            .filter_map(|new| self.doc.feature(new.id).filter(|old| *old != new).map(|old| (old, new)))
            .collect();
        let moved_none = moved.is_empty();
        if !moved_none {
            for step in self.undo.iter_mut().chain(&mut self.redo) {
                if !step.doc.features.iter().any(|f| moved.iter().any(|(old, _)| f == *old)) {
                    continue;
                }
                let mut doc = (*step.doc).clone();
                for feature in &mut doc.features {
                    if let Some((_, new)) = moved.iter().find(|(old, _)| feature == *old) {
                        feature.clone_from(new);
                    }
                }
                step.doc = Arc::new(doc);
                // Its results were the import's as it was read.
                step.evaluated = None;
            }
        }
        let mut doc = Arc::unwrap_or_clone(realigned);
        // Named after the file a save gave it meanwhile, as the design is now.
        doc.name.clone_from(&self.doc.name);
        self.set_doc(doc);
        // A step that now holds the design as it is shares it, as a step taken of it does:
        // taking it then changes only what it changed (a Show or Hide evaluates nothing).
        if !moved_none {
            for step in self.undo.iter_mut().chain(&mut self.redo) {
                if !Arc::ptr_eq(&step.doc, &self.doc) && *step.doc == *self.doc {
                    step.doc = self.doc.clone();
                }
            }
        }
        self.commit_design_token();
        if clean {
            self.saved = self.doc.clone();
        }
    }

    /// The faces of rounds have their names of today ([`super::round_names`]), in the undo and redo steps
    /// too: after an edit the saved bodies no longer say which faces they were.
    fn rounds_named(&mut self) {
        for step in self.undo.iter_mut().chain(&mut self.redo).filter(|step| step.doc.rounds_named_before) {
            Arc::make_mut(&mut step.doc).rounds_named_before = false;
        }
        if self.doc.rounds_named_before {
            let saved = Arc::ptr_eq(&self.saved, &self.doc);
            self.doc_mut().rounds_named_before = false;
            if saved {
                self.saved = self.doc.clone();
            }
        }
    }

    /// The names of the pieces joins split bodies into are settled ([`super::piece_names`]), in the undo
    /// and redo steps too, so what to check is said once.
    fn pieces_named(&mut self) {
        for step in self.undo.iter_mut().chain(&mut self.redo).filter(|step| step.doc.pieces_named_before || step.doc.rounds_named_before) {
            let doc = Arc::make_mut(&mut step.doc);
            (doc.pieces_named_before, doc.rounds_named_before) = (false, false);
        }
        if !self.doc.pieces_named_before && !self.doc.rounds_named_before {
            return;
        }
        let saved = Arc::ptr_eq(&self.saved, &self.doc);
        let doc = self.doc_mut();
        (doc.pieces_named_before, doc.rounds_named_before) = (false, false);
        if saved {
            self.saved = self.doc.clone();
        }
    }

    /// Take the names of the pieces joins split bodies into, stored in `from`, this design as the
    /// rebuild beside the window has it ([`super::piece_names`]), into the design and its undo and
    /// redo steps, so no step brings the other names back.
    fn take_piece_names(&mut self, from: &Document) {
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            let mut doc = (*step.doc).clone();
            if super::piece_names::take(&mut doc, from) {
                step.doc = Arc::new(doc);
                step.evaluated = None;
            }
        }
        let mut doc = (*self.doc).clone();
        if super::piece_names::take(&mut doc, from) {
            self.set_doc(doc);
            self.commit_design_token();
        }
    }

    /// Take the rebuild of a design that opened as another build's saved model, once it has
    /// ended (with `wait`, waiting for it): the design's model becomes this build's, and what
    /// came out differently is said, per body and the feature that made it. Against the saved
    /// model, a body that differs is kept as it was saved, as an open that rebuilt first keeps it
    /// ([`keep_saved_model`]). A design edited meanwhile is rebuilt again as it is now, beside
    /// the window, and compared with what it shows then. Nothing during a live edit or an open
    /// sketch, which a refresh would end (a later call does it). Returns what to say: empty when
    /// nothing differed or nothing was taken. Taking a rebuild that matches costs the window
    /// only a refresh that reuses every result, and the bodies' display is made already when the
    /// window asked for it ([`Session::draw_recheck_at`]).
    pub fn settle_recheck(&mut self, wait: bool) -> Vec<String> {
        // What the rebuild settles is no change of the user's: rows checked before stay checked.
        self.keeping_row_checks(false, |s| Ok(s.take_recheck(wait))).unwrap_or_default()
    }

    fn take_recheck(&mut self, wait: bool) -> Vec<String> {
        let Some(recheck) = self.recheck.take() else { return Vec::new() };
        if self.live_links.is_some() || self.active_sketch.is_some() || self.provisional {
            self.recheck = Some(recheck);
            return Vec::new();
        }
        if wait {
            recheck.begin();
        }
        let Rebuilt { model: rebuilt, state: shows, realigned, differs, refused, new, hardware, sketches, to_check, kept, ahead } =
            match recheck.rebuilt(wait) {
                None => {
                    self.recheck = Some(recheck);
                    return Vec::new();
                }
                Some(None) => return Vec::new(),
                Some(Some(rebuilt)) => rebuilt,
            };
        // Any change to the design meanwhile (a feature, a parameter, the timeline marker, a link)
        // can change what it builds, and the design the bodies were kept in is the one rebuilt.
        if !Arc::ptr_eq(&recheck.doc, &self.doc) && edited(&recheck.doc, &self.doc) {
            if let Some(realigned) = &realigned {
                self.take_piece_names(realigned);
            }
            // Undoing the edit gives the design as it opened, each body there once. The steps have the
            // names of today by now, so that design is looked for with them.
            if let Some(once) = kept.as_ref().and_then(|kept| kept.undo.as_ref().or(kept.settled.as_ref())) {
                let mut opened = (*recheck.doc).clone();
                if let Some(realigned) = &realigned {
                    super::piece_names::take(&mut opened, realigned);
                }
                self.settle_steps(&opened, once);
            }
            self.rounds_named();
            // The next rebuild settles the names of the pieces the edit made, of a join it switched
            // on; those stored now are not looked at again.
            // Edited meanwhile: what was worked out is of the design before the edit, and is not
            // taken. It is rebuilt again as it is now; of the bodies that came out differently,
            // those the edit leaves as they were are still kept as saved ([`keep_edited`]).
            let early = recheck.early.clone().or_else(|| {
                let saved = recheck.saved.clone().filter(|_| kept.is_some())?;
                let bodies = differs.iter().map(|(name, _, why)| (name.clone(), why.clone())).collect();
                Some(Arc::new(Early { saved, opened: recheck.doc.clone(), model: rebuilt.clone(), rebuilt: shows, bodies, refused, new }))
            });
            if early.is_some() {
                self.recheck = Recheck::start_after(self.doc.clone(), None, None, early, self.model.state(), self.validation());
                let later = if wait { self.settle_recheck(true) } else { Vec::new() };
                return said_before(to_check, sketches, later);
            }
            // With no saved model to keep one from, what came out differently is said.
            let mut told = recheck.told.clone();
            for (body, _, why) in differs {
                if !told.iter().any(|(b, _)| *b == body) {
                    told.push((body, why));
                }
            }
            self.recheck = Recheck::start(self.doc.clone(), None, self.model.state(), self.validation()).map(|again| again.telling(told));
            let later = if wait { self.settle_recheck(true) } else { Vec::new() };
            return said_before(to_check, sketches, later);
        }
        self.pieces_named();
        log::info!("the design rebuilt beside the window is taken ({} bodies)", rebuilt.state().bodies.len());
        if let Some(realigned) = realigned {
            // Its imports' body names as this version's reader numbers them: the design as an
            // open that rebuilt first opens it, so nothing unsaved is made of it.
            self.take_realigned(realigned);
        }
        // The undo and redo steps taken until now keep the other build's results
        // ([`crate::Snapshot::evaluated`]) under this build's fingerprints: taking one would bring
        // that build's bodies back as this build's model. They are evaluated again instead.
        self.forget_step_evaluations();
        let clean = !self.document_differs();
        if let Some(KeptDesign { mut doc, model, undo, settled, said, first }) = kept {
            if let Some(settled) = settled {
                self.take_settled(settled);
            }
            // Named after the file a save gave it meanwhile, as the design is now.
            doc.name.clone_from(&self.doc.name);
            // The bodies that differ, kept as saved on the rebuild's thread: one undo step that
            // gives the rebuilt bodies back, and a design that is another one for plugins.
            let changed = doc != *self.doc;
            let mut before = Snapshot::of(self, LABEL);
            if let Some(mut undo) = undo {
                // The steps that hold the design as it opened (a Hide) would show those bodies twice.
                self.settle_steps(&self.doc.clone(), &undo);
                undo.name.clone_from(&doc.name);
                before.doc = Arc::new(undo);
                before.evaluated = None;
            }
            if changed {
                self.set_doc(doc);
                self.commit_design_token();
            }
            self.take_model(model, ahead.as_ref());
            self.kept_watch.unedited(first);
            if self.read_only && clean {
                self.saved = self.doc.clone();
                self.forget_dirty_answer();
            }
            if changed {
                self.undo.push(before);
                self.trim_undo_history();
            }
            return said.into_iter().chain(sketches).chain(to_check).collect();
        }
        // The rebuild's results become the model's (on the design as it is now: nothing is
        // evaluated here).
        self.take_model(rebuilt, ahead.as_ref());
        if self.read_only && clean {
            self.saved = self.doc.clone();
            self.forget_dirty_answer();
        }
        // Edited before the first rebuild ended: the saved shape is gone from the window, so the
        // file is the one place that has it.
        let state = self.model.state();
        let told: Vec<String> =
            recheck.told.iter().filter(|(body, _)| state.body(body).is_some()).map(|(body, why)| edited_before_known(body, why)).collect();
        let told_of = |body: &str| recheck.told.iter().any(|(b, _)| b == body) && state.body(body).is_some();
        differs
            .into_iter()
            .filter(|(body, _, _)| !told_of(body))
            .map(|(body, feature, why)| {
                let feature = self.doc.feature(feature).map_or_else(|| format!("F{feature}"), |f| f.name.clone());
                shown_line(&format!("{body} ({feature})"), &why, ": it is shown as rebuilt")
            })
            .chain(told)
            .chain(hardware)
            .chain(sketches)
            .chain(to_check)
            .collect()
    }

    /// Make `settled`, the design as it opened without the copies that were left out, the design, in the
    /// undo and redo steps too that hold it as it opened (a Hide): it is part of opening the design, so no
    /// step brings them back. The model is the caller's to take.
    fn take_settled(&mut self, mut settled: Document) {
        // Named after the file a save gave it meanwhile, as the design is now.
        settled.name.clone_from(&self.doc.name);
        if settled == *self.doc {
            return;
        }
        let opened = self.doc.clone();
        self.set_doc(settled);
        self.commit_design_token();
        self.settle_steps(&opened, &self.doc.clone());
    }

    /// Have the undo and redo steps that hold the design `opened` hold `settled`, the same without
    /// the bodies that were only there twice ([`settle_built_again`]), so no step brings them back.
    fn settle_steps(&mut self, opened: &Document, settled: &Document) {
        // Named after the file a save gave it meanwhile, as the design is now.
        let mut settled = settled.clone();
        settled.name.clone_from(&self.doc.name);
        // A step that holds the design as it is shares it: taking it then evaluates nothing.
        let settled = if settled == *self.doc { self.doc.clone() } else { Arc::new(settled) };
        for step in self.undo.iter_mut().chain(&mut self.redo).filter(|step| !edited(opened, &step.doc)) {
            step.doc = settled.clone();
            step.evaluated = None;
        }
    }

    /// Make `model`, a rebuild's, the design's model, evaluated for the design as it is now by
    /// the refresh alone, waiting for the checks of any feature it builds as the rebuild did. An
    /// evaluation of its own before the refresh made two passes over the timeline on the
    /// window's thread when the rebuild kept no placement-only proof (a construction axis, say).
    /// What the refresh would evaluate, the rebuild's thread has (`ahead`, [`taken_ahead`]).
    fn take_model(&mut self, mut model: solidcraft_doc::Model, ahead: Option<&solidcraft_doc::Model>) {
        model.set_validation(self.validation());
        self.model = model;
        #[cfg(test)]
        let before = self.model.recomputed;
        let offered = self.model.primed_count();
        if let Some(ahead) = ahead {
            self.model.prime_also(ahead);
        }
        let background = std::mem::replace(&mut self.background_checks, false);
        self.refresh();
        self.note_copied_bodies();
        self.background_checks = background;
        self.model.unprime_after(offered);
        #[cfg(test)]
        TAKING.with(|n| n.set(self.model.recomputed - before));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Differs, TAKING, difference, sketch_moved};
    use crate::Session;
    use std::sync::Arc;

    /// A sketch curve the rebuild has in another form is compared by where it runs: a line 10 long that
    /// is a flat spline in the rebuild has not moved, one 0.25 beside it has, and so has one that
    /// ends 3 before it. Its point ids say nothing: here `p2` is the line's end and the spline's third point.
    #[test]
    fn a_sketch_curve_in_another_form_is_compared_by_where_it_runs() {
        let sketch = |at: &[[f64; 2]], curve: serde_json::Value| -> solidcraft_sketch::Sketch {
            let points: Vec<_> = at.iter().enumerate().map(|(i, p)| json!({"id": format!("p{}", i + 1), "pos": p, "fixed": false})).collect();
            serde_json::from_value(json!({"points": points, "curves": [curve], "constraints": []})).unwrap()
        };
        let line = sketch(&[[0.0, 0.0], [10.0, 0.0]], json!({"id": "l1", "link": "j1", "type": "line", "a": 0, "b": 1, "construction": false}));
        let spline = |y: f64, end: f64| {
            let at = [[0.0, y], [end * 0.9, y], [end * 0.95, y], [end, y]];
            let curve = json!({"id": "s1", "link": "j1", "type": "spline", "pts": [0, 1, 2, 3], "control": true, "degree": 3, "construction": false});
            sketch(&at, curve)
        };
        assert_eq!(sketch_moved(&line, &spline(0.0, 10.0)), None);
        assert_eq!(sketch_moved(&line, &spline(0.25, 10.0)).as_deref(), Some("moved by up to 0.250 mm"));
        assert_eq!(sketch_moved(&line, &spline(0.0, 7.0)).as_deref(), Some("moved by up to 3.000 mm"));
    }

    /// APP-176: an arch over a 10 x 8 plate with a hole, projected with a control point more than it was
    /// saved with. The arch is the same curve, as putting a knot in at its middle gives it, so nothing
    /// moved, though every point after the arch's has the id the one before it had (the plate's corners,
    /// the hole's centre). A bottom edge 0.25 lower and a hole 0.5 beside its place are said by just that.
    #[test]
    fn a_projected_curve_with_another_number_of_control_points_moves_nothing_beside_it() {
        let sketch = |arch: &[[f64; 2]], bottom: f64, hole: f64| -> solidcraft_sketch::Sketch {
            let n = arch.len();
            let beside = [[10.0, bottom], [0.0, bottom], [hole, -4.0]];
            let points: Vec<_> =
                arch.iter().chain(&beside).enumerate().map(|(i, p)| json!({"id": format!("p{}", i + 1), "pos": p, "fixed": false})).collect();
            let line = |id: &str, a: usize, b: usize| json!({"id": id, "link": "j1", "type": "line", "a": a, "b": b, "construction": false});
            let curves = json!([
                {"id": "s1", "link": "j1", "type": "spline", "pts": (0..n).collect::<Vec<_>>(), "control": true, "degree": 3, "construction": false},
                line("l1", n - 1, n),
                line("l2", n, n + 1),
                line("l3", n + 1, 0),
                {"id": "c1", "link": "j1", "type": "circle", "c": n + 2, "r": 1.5, "construction": false},
            ]);
            serde_json::from_value(json!({"points": points, "curves": curves, "constraints": []})).unwrap()
        };
        let saved = sketch(&[[0.0, 0.0], [2.0, 3.0], [8.0, 3.0], [10.0, 0.0]], -8.0, 5.0);
        let again = [[0.0, 0.0], [1.0, 1.5], [5.0, 3.0], [9.0, 1.5], [10.0, 0.0]];
        assert_eq!(sketch_moved(&saved, &sketch(&again, -8.0, 5.0)), None);
        assert_eq!(sketch_moved(&saved, &sketch(&again, -8.25, 5.0)).as_deref(), Some("moved by up to 0.250 mm"));
        assert_eq!(sketch_moved(&saved, &sketch(&again, -8.0, 5.5)).as_deref(), Some("moved by up to 0.500 mm"));
    }

    /// The rebuild beside the window of a design with an imported STEP file brings the import's
    /// stored body names in line with this version's reader first (#13382), as an open that
    /// rebuilds first does, and the design takes them with nothing unsaved. Here the reader that
    /// inserted the file left its first body out, so every stored name and tree index after it
    /// is one lower; the design shows this version's bodies meanwhile.
    #[test]
    fn the_rebuild_beside_the_window_realigns_an_import_with_nothing_unsaved() {
        use solidcraft_doc::FeatureKind;
        use solidcraft_doc::kernel::StepNode;
        let dir = tempfile::tempdir().unwrap();
        let step = dir.path().join("parts.step");
        let mut src = Session::default();
        for (k, (name, size)) in [("Small", [10, 10, 10]), ("Long", [40, 6, 6]), ("Tall", [8, 8, 30])].into_iter().enumerate() {
            let made = src.execute("component.create", &json!({"name": name})).unwrap();
            src.execute("solid.box", &json!({"length": size[0], "width": size[1], "height": size[2], "body_name": name})).unwrap();
            src.execute("component.activate", &json!({"component": 0})).unwrap();
            if k > 0 {
                src.execute("occurrence.move", &json!({"occurrence": made["occurrence"], "translate": [100 * k, 0, 0], "space": "world"})).unwrap();
            }
        }
        src.execute("file.export", &json!({"path": step})).unwrap();
        let mut s = Session::default();
        s.execute("file.insert_step", &json!({"path": step})).unwrap();
        let mut older = (*s.doc).clone();
        let f = older.features.iter_mut().find(|f| matches!(f.kind, FeatureKind::Import { .. })).unwrap();
        f.body_names.remove(0);
        fn renumber(nodes: &mut [StepNode]) {
            for n in nodes {
                n.bodies = n.bodies.iter().filter(|b| **b != 0).map(|b| b - 1).collect();
                renumber(&mut n.children);
            }
        }
        if let FeatureKind::Import { components, .. } = &mut f.kind {
            renumber(components);
        }
        let first = Session::opened(older.clone(), None);
        let mut shown = Session::with_model(Arc::new(older), solidcraft_doc::Visibility::default(), s.model.clone());
        shown.mark_saved();
        // Steps taken before the rebuild lands (a Show or Hide) hold the import as it was read.
        shown.undo.push(crate::Snapshot::of(&shown, "Hide"));
        shown.redo.push(crate::Snapshot::of(&shown, "Show"));
        shown.recheck = super::Recheck::start(shown.doc.clone(), None, shown.model.state(), shown.validation());
        let said = shown.settle_recheck(true);
        assert!(said.is_empty(), "each body kept its name: {said:?}");
        assert!(!shown.rechecking() && !shown.is_dirty(), "realigned as an open realigns it: nothing unsaved");
        assert_eq!(shown.doc.features, first.doc.features, "the design an open that rebuilt first gives");
        for step in shown.undo.iter().chain(&shown.redo) {
            assert_eq!(step.doc.features, first.doc.features, "{}: the step takes the import realigned", step.label);
            assert!(step.evaluated.is_none());
        }
        shown.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(shown.doc.features, first.doc.features, "undo keeps the realigned import");
        assert!(!shown.is_dirty(), "nothing unsaved");
        let volumes = |s: &Session| -> Vec<(String, f64)> {
            s.model.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume)).collect()
        };
        assert_eq!(volumes(&shown), volumes(&first));
    }

    /// A design saved before sketches were numbered (its sketch's tag names no sketch solve)
    /// opens showing its saved model at once, and the rebuild beside the window solves the sketch
    /// again, so a solve an older solver left does not outlive the fix. The extrusion comes out
    /// the same, so only the sketch is said to have moved and the model becomes this build's.
    #[test]
    fn the_rebuild_beside_the_window_solves_again_a_sketch_saved_before_sketches_were_numbered() {
        use solidcraft_doc::{Document, FeatureKind, Operation, PlaneRef, ProfileSel, SketchId};
        use solidcraft_values::Vec2;
        let mut doc = Document::new("old sketch");
        let mut sk = solidcraft_sketch::Sketch::new();
        let p = [Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)].map(|q| sk.add_point(q, None).unwrap());
        for k in 0..4 {
            sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
        }
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.add_feature(
            FeatureKind::Extrude {
                thin: None,
                sketch: SketchId(sketch),
                profiles: ProfileSel::All,
                extent: serde_json::from_value(json!({"distance": "10"})).unwrap(),
                operation: Operation::NewBody,
                targets: Vec::new(),
                target_features: Vec::new(),
            },
            None,
        )
        .unwrap();
        let opened = Session::opened(doc, None);
        let first_x = |s: &Session| s.model.state().sketch(sketch).expect("solved").sketch.points[0].pos.x;
        let here = first_x(&opened);
        let mut saved = opened.model.saved(&opened.doc).expect("saved model");
        // As an older build saved it: no sketch number, and its solver left the first point elsewhere.
        for s in saved.records["sketches"].as_array_mut().unwrap().iter_mut().filter(|s| s["feature"] == json!(sketch)) {
            let mut sk: solidcraft_sketch::Sketch = serde_json::from_value(s["sketch"].clone()).unwrap();
            sk.points[0].pos.x += 1.0;
            s["sketch"] = serde_json::to_value(&sk).unwrap();
        }
        for f in saved.records["features"].as_array_mut().unwrap() {
            f["results"] = json!({});
        }
        let validation = opened.validation();
        let Ok(mut shown) = Session::opened_from_another_build((*opened.doc).clone(), &saved, validation) else {
            panic!("an older tag is no reason to refuse the saved model");
        };
        assert!((first_x(&shown) - (here + 1.0)).abs() < 1e-9, "shown as saved at once");
        shown.recheck = super::Recheck::start(shown.doc.clone(), Some(saved), shown.model.state(), validation);
        let said = shown.settle_recheck(true);
        // The extrusion is the same; the sketch moved, which is said (#39671).
        assert!(matches!(said.as_slice(), [line] if line.starts_with("Sketch1 came out") && line.contains("moved by up to 1.000 mm")), "{said:?}");
        assert!((first_x(&shown) - here).abs() < 1e-9, "solved again by this build");
    }

    /// #37961: taking the rebuild evaluates nothing on the window's thread where a sketch no
    /// longer builds: the features after it are taken as rebuilt, and so are they at the next
    /// refresh, though the cache has no room for them (a design of many bodies).
    #[test]
    fn taking_the_rebuild_of_a_design_with_a_failed_sketch_evaluates_nothing() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let drawn = s
            .execute(
                "sketch.draw.dimensioned",
                &json!({"command": "sketch.rectangle.center", "params": {"center": [0, 0], "corner": [20, 10]}, "dimensions": {"width": 40, "height": 20}}),
            )
            .unwrap();
        let width = drawn["dimensions"]["width"]["param"].as_str().unwrap().to_string();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance": 5})).unwrap();
        s.execute("solid.box", &json!({"body_name": "Block", "corner": [100, 0, 0], "length": 10, "width": 20, "height": 30})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[110, 10, 30]], "radius": 2})).unwrap();
        // A width the sketch cannot take: `parameters.change` refuses it, so it is set in the design.
        let mut doc = (*s.doc).clone();
        doc.change_param(&width, "-10", None, None).unwrap();
        s.set_doc(doc);
        s.refresh();
        let failed = |s: &Session| s.model.results.iter().filter(|r| r.error.is_some()).count();
        assert_eq!(failed(&s), 2, "the sketch and its extrusion");
        let mut shown = Session::with_model(s.doc.clone(), solidcraft_doc::Visibility::default(), s.model.clone());
        shown.recheck = super::Recheck::start(shown.doc.clone(), None, shown.model.state(), shown.validation());
        assert!(shown.settle_recheck(true).is_empty(), "the same bodies");
        assert_eq!(TAKING.with(std::cell::Cell::get), 0, "every result is reused");
        assert_eq!(failed(&shown), 2);
        *shown.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
        let before = shown.model.recomputed;
        shown.refresh();
        assert_eq!((shown.model.recomputed - before, shown.model.last_restored), (0, 0), "nor at the next refresh");
    }

    /// #37961: a part whose joint puts it elsewhere on the rebuilt geometry than where the file
    /// has it (an older version left it there) is moved as the rebuild is taken. The feature that
    /// reads where it is placed is built there on the rebuild's thread, not on the window's.
    #[test]
    fn taking_a_rebuild_whose_joints_move_a_part_evaluates_nothing() {
        let mut s = Session::default();
        for (name, x) in [("A", 0), ("B", 20)] {
            s.execute("component.create", &json!({"name": name, "grounded": name == "A"})).unwrap();
            s.execute("solid.box", &json!({"body_name": name, "corner": [x, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
            s.execute("component.activate", &json!({"component": "root"})).unwrap();
        }
        s.execute(
            "joint.create",
            &json!({"type": "rigid", "a": {"occurrence": "A", "face": [5, 5, 10]}, "b": {"occurrence": "B", "face": [25, 5, 0]}}),
        )
        .unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "join", "keep_tools": true})).unwrap();
        let sizes = |s: &Session| -> Vec<(String, f64, [f64; 3])> {
            s.model
                .state()
                .bodies
                .iter()
                .map(|b| solidcraft_kernel::measure(&b.body).map(|m| (b.name.clone(), m.volume, [m.bbox.max.x, m.bbox.max.y, m.bbox.max.z])).unwrap())
                .collect()
        };
        let want = sizes(&s);
        let mut doc = (*s.doc).clone();
        doc.occurrences.iter_mut().find(|o| o.name.starts_with('B')).unwrap().transform[3][0] += 5.0;
        // The model of the design as the file has it, evaluated and not refreshed: as an open shows it.
        let mut shown = Session::opened(doc, None);
        shown.mark_saved();
        assert_ne!(format!("{:?}", sizes(&shown)), format!("{want:?}"), "the combine reads where B is");
        shown.recheck = super::Recheck::start(shown.doc.clone(), None, shown.model.state(), shown.validation());
        shown.settle_recheck(true);
        assert_eq!(TAKING.with(std::cell::Cell::get), 0, "built on the rebuild's thread");
        assert_eq!(shown.model.primed_count(), 0, "nothing is offered any more");
        for (now, was) in sizes(&shown).iter().zip(&want) {
            assert_eq!(now.0, was.0);
            assert!((now.1 - was.1).abs() < 1e-6 && now.2.iter().zip(&was.2).all(|(a, b)| (a - b).abs() < 1e-6), "{now:?} {was:?}");
        }
    }

    /// A Combine that built when the design was saved and fails now, where the saved body has the
    /// shape of the Combine's target, so no body comes out differently: the tool is left out all
    /// the same, the step is named, and Undo gives the tool back.
    #[test]
    fn a_failing_combine_leaves_its_tool_out_where_nothing_else_differs() {
        // The 20 mm box holds the 10 mm one, so what they share is the 10 mm box, 1000 mm³.
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("solid.box", &json!({"body_name": "B", "length": 20, "width": 20, "height": 20})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"})).unwrap();
        let model = s.model.saved(&s.doc).unwrap();
        let saved = s.model.state();
        let built: std::collections::BTreeSet<u64> = s.model.results.iter().map(|r| r.id).collect();
        // The Combine refused: here, for the target listed as its own tool too.
        let mut doc = (*s.doc).clone();
        let combine = doc.features.last().unwrap().id;
        if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = doc.feature_mut(combine).map(|f| &mut f.kind) {
            tools.push(solidcraft_doc::BodyName("A".into()));
        }
        s.set_doc(doc);
        s.refresh();
        let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&s), ["A", "B"]);

        let opened = s.doc.clone();
        let (said, bases) = super::keep_bodies(&mut s, (&model, &opened), &saved, &built, None, &[]);
        let said = said.join(" ");
        assert!(bases.is_empty(), "no body is brought back: {said}");
        assert!(said.contains("Combine1 built when this design was saved") && said.contains("B is left out"), "{said}");
        assert_eq!(names(&s), ["A"]);
        let volume = solidcraft_kernel::measure(&s.model.state().body("A").unwrap().body).unwrap().volume;
        assert!((volume - 1000.0).abs() < 1e-6, "{volume}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(names(&s), ["A", "B"]);
    }

    /// A 10 mm box `A` inserted from a STEP file, a 4 mm box `B` that shares 2 mm of its corner, and
    /// what `then` adds. With `broken`, the link is broken.
    fn linked_with(broken: bool, then: &dyn Fn(&mut Session, &str)) -> (Session, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("part.step");
        let mut part = Session::default();
        part.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]})).unwrap();
        part.execute("file.export_step", &json!({"path": path})).unwrap();
        let mut s = Session::default();
        s.execute("file.insert_step", &json!({"path": path})).unwrap();
        if broken {
            let component = *s.doc.links.keys().next().unwrap();
            s.execute("component.break_link", &json!({"component": component})).unwrap();
        }
        let a = s.model.state().bodies[0].name.clone();
        assert_eq!(super::linked_component(&s.doc, s.model.state().body(&a).unwrap()).is_none(), broken);
        s.execute("solid.box", &json!({"body_name": "B", "length": 4, "width": 4, "height": 4, "corner": [8, 8, 8], "operation": "new"})).unwrap();
        then(&mut s, &a);
        (s, a)
    }

    /// The model of `s` as a version saved it that refused the Combines `refused`: here, for a target
    /// listed as its own tool too.
    fn saved_refusing(s: &Session, refused: &[&str]) -> solidcraft_doc::SavedModel {
        let mut then = Session::default();
        let mut doc = (*s.doc).clone();
        for f in doc.features.iter_mut().filter(|f| refused.contains(&f.name.as_str())) {
            if let solidcraft_doc::FeatureKind::Combine { target, tools, .. } = &mut f.kind {
                tools.push(target.clone());
            }
        }
        then.set_doc(doc);
        then.refresh();
        for name in refused {
            assert!(then.model.results.iter().any(|r| r.name == *name && r.error.is_some()), "{name} is refused");
        }
        then.model.saved(&then.doc).unwrap()
    }

    fn sizes(s: &Session) -> Vec<(String, f64)> {
        let size = |b: &solidcraft_doc::ModelBody| (solidcraft_kernel::measure(&b.body).unwrap().volume * 1000.0).round() / 1000.0;
        let mut all: Vec<_> = s.model.state().bodies.iter().map(|b| (b.name.clone(), size(b))).collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    fn combine(s: &mut Session, name: &str, target: &str, tool: &str, operation: &str, keep_tools: bool) {
        s.execute("solid.combine", &json!({"name": name, "target": target, "tools": [tool], "operation": operation, "keep_tools": keep_tools}))
            .unwrap();
    }

    fn of(sizes: &[(&str, f64)]) -> Vec<(String, f64)> {
        sizes.iter().map(|(name, size)| ((*name).to_string(), *size)).collect()
    }

    /// #41275: a Combine on a linked body, refused when the design was saved, builds now. The body
    /// follows its file, so the Combine shows, and its tool is used up. With the link broken both
    /// bodies are kept as saved, and Undo shows the Combine.
    #[test]
    fn a_combine_that_builds_now_on_a_linked_body_uses_its_tool_up() {
        for (operation, size) in [("cut", 992.0), ("intersect", 8.0), ("join", 1056.0)] {
            let (mut s, a) = linked_with(false, &|s, a| combine(s, "C1", a, "B", operation, false));
            let model = saved_refusing(&s, &["C1"]);
            let steps = s.undo.len();
            let said = super::keep_saved_model(&mut s, &model).join(" ");
            assert_eq!(sizes(&s), of(&[(&a, size)]), "{operation}: {said}");
            assert!(said.contains("C1 failed when this design was saved and builds in this version"), "{operation}: {said}");
            assert!(said.contains("not kept as saved: B") && !said.contains("B Saved Model"), "{operation}: {said}");
            assert_eq!(s.undo.len(), steps, "{operation}: nothing was put in the design");

            let (mut s, a) = linked_with(true, &|s, a| combine(s, "C1", a, "B", operation, false));
            let model = saved_refusing(&s, &["C1"]);
            let said = super::keep_saved_model(&mut s, &model).join(" ");
            assert_eq!(sizes(&s), of(&[(&a, 1000.0), ("B", 64.0)]), "{operation}, link broken: {said}");
            assert!(said.contains("B Saved Model") && !said.contains("C1 failed"), "{operation}, link broken: {said}");
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(sizes(&s), of(&[(&a, size)]), "{operation}, link broken, after Undo");
        }
    }

    /// #41275: the linked body is the tool. It is used up, so the block it is cut from is shown cut, not
    /// kept whole without it.
    #[test]
    fn a_combine_that_builds_now_with_a_linked_tool_shows_on_its_target() {
        let (mut s, a) = linked_with(false, &|s, a| combine(s, "C1", "B", a, "cut", false));
        let model = saved_refusing(&s, &["C1"]);
        let said = super::keep_saved_model(&mut s, &model).join(" ");
        assert_eq!(sizes(&s), of(&[("B", 56.0)]), "{said}");
        assert!(said.contains(&format!("not kept as saved: {a}")) && said.contains("Shown as rebuilt with it, not kept as saved: B ("), "{said}");
        assert!(!said.contains(&format!("{a} came out differently")), "{said}");
    }

    /// #41275: where the Combine built before too, and where another body came out differently beside
    /// it, all is as without it: that body is kept as saved.
    #[test]
    fn a_body_no_step_that_builds_now_reached_is_kept_as_saved() {
        let design = |side: f64| {
            linked_with(false, &|s, a| {
                combine(s, "C1", a, "B", "cut", false);
                s.execute("solid.box", &json!({"body_name": "E", "length": side, "width": 1, "height": 1, "corner": [50, 0, 0], "operation": "new"}))
                    .unwrap();
            })
        };
        for refused in [&["C1"][..], &[]] {
            let mut model = saved_refusing(&design(3.0).0, refused);
            let (mut s, a) = design(5.0);
            // The design's own hash is not looked at here: only the bodies differ.
            let said = super::keep_saved_model(&mut s, &model).join(" ");
            assert_eq!(sizes(&s), of(&[(&a, 992.0), ("E", 3.0)]), "{refused:?}: {said}");
            assert_eq!(said.contains("C1 failed"), !refused.is_empty(), "{said}");
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(sizes(&s), of(&[(&a, 992.0), ("E", 5.0)]), "{refused:?}, after Undo");
            model = saved_refusing(&s, refused);
            assert_eq!(super::keep_saved_model(&mut s, &model).is_empty(), refused.is_empty());
        }
    }

    /// #41275: one body is the tool of two Combines. Each shows its work whole: the one on the linked
    /// body as rebuilt, the one on another body as saved.
    #[test]
    fn a_tool_of_two_combines_is_never_there_beside_its_work() {
        let design = |keep: bool| {
            linked_with(false, &|s, a| {
                s.execute("solid.box", &json!({"body_name": "D", "length": 5, "width": 5, "height": 5, "corner": [11, 11, 11], "operation": "new"}))
                    .unwrap();
                combine(s, "C1", a, "B", "cut", true);
                combine(s, "C2", "D", "B", "cut", false);
                let mut doc = (*s.doc).clone();
                for f in doc.features.iter_mut().filter(|f| f.name == "C1") {
                    if let solidcraft_doc::FeatureKind::Combine { keep_tools, .. } = &mut f.kind {
                        *keep_tools = keep;
                    }
                }
                s.set_doc(doc);
                s.refresh();
            })
        };
        // C1 keeps B for C2. Refused both: C2 changes no linked body, so its bodies are as saved.
        let (mut s, a) = design(true);
        let model = saved_refusing(&s, &["C1", "C2"]);
        let said = super::keep_saved_model(&mut s, &model).join(" ");
        assert_eq!(sizes(&s), of(&[(&a, 992.0), ("B", 64.0), ("D", 125.0)]), "{said}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(sizes(&s), of(&[(&a, 992.0), ("D", 124.0)]), "after Undo");
        // C1 takes B, so C2, which had it when the design was saved, fails now. Its work is kept.
        let (mut s, a) = design(false);
        let model = saved_refusing(&s, &["C1"]);
        let said = super::keep_saved_model(&mut s, &model).join(" ");
        assert_eq!(sizes(&s), of(&[(&a, 992.0), ("D", 124.0)]), "{said}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(sizes(&s), of(&[(&a, 992.0), ("D", 125.0)]), "after Undo");
    }

    /// #41275: the Combine works on D, which a later Join makes part of the linked body: the tool is
    /// used up all the same. A body the linked one then cuts is shown as rebuilt with it.
    #[test]
    fn a_combine_that_builds_now_is_followed_into_the_linked_body() {
        let (mut s, a) = linked_with(false, &|s, a| {
            s.execute("solid.box", &json!({"body_name": "D", "length": 5, "width": 5, "height": 5, "corner": [10, 5, 5], "operation": "new"}))
                .unwrap();
            s.execute("solid.box", &json!({"body_name": "E", "length": 5, "width": 2, "height": 2, "corner": [12, 8, 8], "operation": "new"}))
                .unwrap();
            combine(s, "C1", "D", "B", "cut", false);
            combine(s, "C2", a, "D", "join", false);
            combine(s, "C3", "E", a, "cut", true);
        });
        // D reaches to x = 15 and lies in y and z from 5 to 10; B takes 2 x 2 x 2 of it from its corner.
        let model = saved_refusing(&s, &["C1"]);
        let was = model.final_state().unwrap();
        assert!(was.body("B").is_some() && was.body("D").is_none());
        let now = sizes(&s);
        assert_eq!(now.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), [a.as_str(), "E"], "{now:?}");
        let said = super::keep_saved_model(&mut s, &model).join(" ");
        assert_eq!(sizes(&s), of(&[(&a, 1117.0), ("E", 8.0)]), "{said}");
    }

    /// #41275, review: the tool was worked on after the Combine that failed, so it holds work the
    /// rebuild has not: it stays as saved, as D does above, and Undo shows the design rebuilt. It is used
    /// up where the later step was suppressed or worked on another body. A fillet of radius 1 on its
    /// edge of 4 takes 4 (1 - pi / 4) = 0.858 of the 64, a shell of 1 open at the top 2 x 2 x 3 = 12.
    /// A box with no target picked still builds without the tool, on the other bodies it meets or alone.
    /// Of 1 x 1 x 9 from (11, 11, 11) it adds 8, as 1 of it is in the tool; of 40 on each side from there
    /// it shares 1 with the tool and 1 with E.
    #[test]
    fn a_tool_later_steps_worked_on_stays_when_its_combine_builds_now() {
        type Then<'a> = &'a dyn Fn(&mut Session, &str);
        let boxed = |s: &mut Session, name: &str, side: f64, at: f64| {
            s.execute(
                "solid.box",
                &json!({"body_name": name, "length": side, "width": side, "height": side, "corner": [at, at, at], "operation": "new"}),
            )
            .unwrap();
        };
        let run = |s: &mut Session, command: &str, params: serde_json::Value| {
            s.execute(command, &params).unwrap();
        };
        let untargeted = |s: &mut Session, operation: &str, [x, y, z]: [f64; 3]| {
            boxed(s, "E", 5.0, 50.0);
            run(s, "solid.box", json!({"corner": [11, 11, 11], "length": x, "width": y, "height": z, "operation": operation}));
        };
        let moved = json!({"bodies": ["B"], "translate": [200, 0, 0], "name": "M"});
        let cases: [(&str, Then, &[(&str, f64)]); 12] = [
            ("moved away", &|s, _| run(s, "solid.move", json!({"bodies": ["B"], "translate": [200, 0, 0]})), &[("B", 64.0)]),
            ("scaled", &|s, _| run(s, "solid.scale", json!({"bodies": ["B"], "factor": "2"})), &[("B", 512.0)]),
            // D shares 2 x 2 x 2 with B
            (
                "D joined to it",
                &|s, _| {
                    boxed(s, "D", 5.0, 10.0);
                    combine(s, "C2", "B", "D", "join", false);
                },
                &[("B", 181.0)],
            ),
            (
                "it cuts D and is kept",
                &|s, _| {
                    boxed(s, "D", 5.0, 10.0);
                    combine(s, "C2", "D", "B", "cut", true);
                },
                &[("B", 64.0), ("D", 117.0)],
            ),
            ("shelled", &|s, _| run(s, "solid.shell", json!({"body": "B", "faces": [[10, 10, 12]], "thickness": 1})), &[("B", 52.0)]),
            ("an edge rounded", &|s, _| run(s, "solid.fillet", json!({"edges": [[12, 12, 10]], "radius": 1})), &[("B", 63.142)]),
            (
                "moved, suppressed",
                &|s, _| {
                    run(s, "solid.move", moved.clone());
                    run(s, "timeline.suppress", json!({"feature": "M", "suppressed": true}));
                },
                &[],
            ),
            ("a box joined to it, no target", &|s, _| untargeted(s, "join", [1.0, 1.0, 9.0]), &[("B", 72.0), ("E", 125.0)]),
            ("a box cut from it and E, no target", &|s, _| untargeted(s, "cut", [40.0; 3]), &[("B", 63.0), ("E", 124.0)]),
            ("a box joined to it and E, no target", &|s, _| untargeted(s, "join", [40.0; 3]), &[("B", 64187.0)]),
            ("another body", &|s, _| boxed(s, "E", 1.0, 50.0), &[("E", 1.0)]),
            ("the linked body moved", &|s, a| run(s, "solid.move", json!({"bodies": [a], "translate": [0, 200, 0]})), &[]),
        ];
        for (operation, size) in [("cut", 992.0), ("join", 1056.0)] {
            for (what, then, rest) in &cases {
                // The steps after it are made with C1 refused, as they were then.
                let (mut s, a) = linked_with(false, &|s, a| {
                    combine(s, "C1", a, "B", operation, false);
                    let listed = |s: &mut Session, on: bool| {
                        let mut doc = (*s.doc).clone();
                        for f in doc.features.iter_mut().filter(|f| f.name == "C1") {
                            if let solidcraft_doc::FeatureKind::Combine { target, tools, .. } = &mut f.kind {
                                tools.truncate(1);
                                tools.extend(on.then(|| target.clone()));
                            }
                        }
                        s.set_doc(doc);
                        s.refresh();
                    };
                    listed(s, true);
                    then(s, a);
                    listed(s, false);
                });
                let model = saved_refusing(&s, &["C1"]);
                let steps = s.undo.len();
                let rebuilt = sizes(&s);
                let said = super::keep_saved_model(&mut s, &model).join(" ");
                let shown = sizes(&s);
                for body in of(&[(&a, size)]).into_iter().chain(of(rest)) {
                    assert!(shown.contains(&body), "{operation}, {what}: {body:?} of {shown:?}: {said}");
                }
                // (D, which a later Join had used up, is there beside it: #41547)
                let beside = usize::from(*what == "D joined to it");
                assert_eq!(shown.len(), 1 + rest.len() + beside, "{operation}, {what}: {shown:?}: {said}");
                assert!(said.contains("C1 failed when this design was saved"), "{operation}, {what}: {said}");
                let stays = rest.iter().any(|(name, _)| *name == "B");
                assert_eq!(shown.iter().any(|(name, _)| name == "B"), stays, "{operation}, {what}: {shown:?}: {said}");
                assert_eq!(said.contains("later steps had worked on it when the design was saved: B"), stays, "{operation}, {what}: {said}");
                assert_eq!(said.contains("not kept as saved: B"), !stays, "{operation}, {what}: {said}");
                assert_eq!(s.undo.len(), steps + usize::from(stays), "{operation}, {what}");
                if stays {
                    s.execute("edit.undo", &json!({})).unwrap();
                    assert_eq!(sizes(&s), rebuilt, "{operation}, {what}, after Undo");
                }
            }
        }
    }

    /// #41275, with the linked body edited while the design was rebuilt beside the window: the tool is
    /// not brought back beside the edited body either.
    #[test]
    fn a_combine_that_builds_now_uses_its_tool_up_under_an_early_edit() {
        let (mut s, a) = linked_with(false, &|s, a| combine(s, "C1", a, "B", "cut", false));
        let model = saved_refusing(&s, &["C1"]);
        let original = model.final_state().unwrap();
        let rebuilt = s.model.state();
        let (changes, _) = super::differing(&original, (&s.model, &rebuilt), &s.doc, &std::collections::BTreeSet::new(), &[]);
        let bodies = changes.into_iter().map(|(b, why, _)| (b.name.clone(), why)).collect();
        let early = super::Early {
            saved: Arc::new(model),
            opened: s.doc.clone(),
            model: s.model.clone(),
            rebuilt: s.model.state(),
            bodies,
            refused: std::collections::BTreeSet::new(),
            new: Vec::new(),
        };
        for edits_a in [true, false] {
            let corner = if edits_a { [0, 0, 0] } else { [50, 0, 0] };
            s.execute("solid.box", &json!({"body_name": "Z", "length": 1, "width": 1, "height": 1, "corner": corner, "operation": "new"})).unwrap();
            if edits_a {
                combine(&mut s, "Notch", &a, "Z", "cut", false);
            }
            let said = super::keep_edited(&mut s, &early).0.join(" ");
            let expected = if edits_a { of(&[(&a, 991.0)]) } else { of(&[(&a, 992.0), ("Z", 1.0)]) };
            assert_eq!(sizes(&s), expected, "{said}");
            assert!(said.contains("not kept as saved: B"), "{said}");
            for _ in 0..if edits_a { 2 } else { 1 } {
                s.execute("edit.undo", &json!({})).unwrap();
            }
        }
    }

    /// The saved Intersect used B up without changing A: a 10 mm cube inside a 20 mm cube
    /// still has volume 10 x 10 x 10 = 1000 mm³. Its refused rebuild adds only a Remove for B,
    /// with no saved base body. Repairing the Intersect uses B up again, leaving that Remove idle.
    #[test]
    fn a_remove_of_a_refused_steps_tool_allows_the_step_to_build_again() {
        use super::super::open_kept_tests::{check_missing_remove_after_reopen, opened_both_ways, with_stale_model};

        let dir = tempfile::tempdir().unwrap();
        let mut original = Session::default();
        for (name, size) in [("A", 10), ("B", 20)] {
            original.execute("solid.box", &json!({"body_name": name, "length": size, "width": size, "height": size})).unwrap();
        }
        original.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"})).unwrap();
        let saved = original.model.saved(&original.doc).unwrap();
        let combine = original.doc.features.last().unwrap().id;
        let valid = original.doc.feature(combine).unwrap().kind.clone();
        let mut doc = (*original.doc).clone();
        if let solidcraft_doc::FeatureKind::Combine { tools, .. } = &mut doc.feature_mut(combine).unwrap().kind {
            tools.push(solidcraft_doc::BodyName("A".into()));
        }
        let path = with_stale_model(dir.path(), "refused-intersect.sc", &doc, &saved);
        for (mut s, said) in opened_both_ways(&path) {
            assert!(s.kept_as_saved().is_empty(), "A is unchanged: {said}");
            let remove = s.doc.features.iter().find(|f| f.name == "Remove B").unwrap().id;
            assert!(s.doc.feature(remove).unwrap().added_by_open.is_some(), "{said}");
            assert!(s.model.result(remove).unwrap().error.is_none(), "{said}");
            assert_eq!(s.model.state().bodies.len(), 1, "{said}");
            let volume = solidcraft_kernel::measure(&s.model.state().body("A").unwrap().body).unwrap().volume;
            assert!((volume - 1000.0).abs() < 1e-6, "{volume}: {said}");
            s.doc_mut().feature_mut(combine).unwrap().kind = valid.clone();
            s.refresh();
            assert!(s.model.result(combine).unwrap().error.is_none());
            check_missing_remove_after_reopen(&mut s, remove, "A", 1000.0, dir.path());
        }
        crate::wait_for_kept_designs();
    }

    /// A design whose rebuild has a body more than its saved model: here a Combine that kept its tool
    /// only in the rebuild.
    fn gained() -> (Session, solidcraft_doc::SavedModel, Arc<solidcraft_doc::ModelState>) {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("solid.box", &json!({"body_name": "B", "length": 20, "width": 20, "height": 20})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"})).unwrap();
        let model = s.model.saved(&s.doc).unwrap();
        let saved = s.model.state();
        let mut doc = (*s.doc).clone();
        let combine = doc.features.last().unwrap().id;
        if let Some(solidcraft_doc::FeatureKind::Combine { keep_tools, .. }) = doc.feature_mut(combine).map(|f| &mut f.kind) {
            *keep_tools = true;
        }
        s.set_doc(doc);
        (s, model, saved)
    }

    /// #38508, #37589: a body the design was not saved with, of a step that built then too, is said and
    /// left out, whether the design was rebuilt before it opened or beside the window: the design opens
    /// as saved. Undo brings the body in, and so does deleting the feature that is named.
    #[test]
    fn a_body_the_design_was_not_saved_with_is_said() {
        let want = "This version also builds B (from Box2), which the saved design didn't have. The design opens as saved; to bring it in, use Undo or delete the feature Remove B";
        let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        let both_ways_bring_it_in = |s: &mut Session, features: usize| {
            assert_eq!((names(s), s.doc.features.len()), (vec!["A".to_string()], features + 1));
            s.execute("timeline.delete", &json!({"feature": "Remove B"})).unwrap();
            assert_eq!((names(s), s.doc.features.len()), (vec!["A".to_string(), "B".to_string()], features));
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(names(s), ["A"]);
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!((names(s), s.doc.features.len()), (vec!["A".to_string(), "B".to_string()], features));
        };
        let (mut s, model, _) = gained();
        s.refresh();
        let features = s.doc.features.len();
        // A caller that goes on with the rebuild keeps the body, which is named.
        let used = "B (8000.000 mm³) was not in the design when it was saved: this version of SolidCraft builds it from the same steps. It is used";
        assert_eq!(s.rebuilt_differently(&model), [used]);
        assert_eq!(super::keep_saved_model(&mut s, &model), [want]);
        both_ways_bring_it_in(&mut s, features);

        let (mut s, model, shown) = gained();
        let steps = s.undo.len();
        s.recheck = super::Recheck::start(s.doc.clone(), Some(model), shown, s.validation());
        assert_eq!(s.settle_recheck(true), [want]);
        assert_eq!(s.undo.len(), steps + 1, "one undo step");
        both_ways_bring_it_in(&mut s, features);
    }

    /// The old saved Intersect used B up; this rebuild keeps B, so the open adds a Remove for it.
    /// Restoring the Intersect's choice uses B up again. A is the 10 mm cube inside B's 20 mm
    /// cube, unchanged at 10 x 10 x 10 = 1000 mm³ throughout, including a save and another open.
    #[test]
    fn a_remove_of_an_unsaved_body_allows_that_body_to_be_used_up() {
        use super::super::open_kept_tests::{check_missing_remove_after_reopen, opened_both_ways, with_stale_model};

        let dir = tempfile::tempdir().unwrap();
        let (original, saved, _) = gained();
        let combine = original.doc.features.last().unwrap().id;
        let path = with_stale_model(dir.path(), "extra-tool.sc", &original.doc, &saved);
        for (mut s, said) in opened_both_ways(&path) {
            let remove = s.doc.features.iter().find(|f| f.name == "Remove B").unwrap().id;
            assert!(s.doc.feature(remove).unwrap().added_by_open.is_some(), "{said}");
            assert!(s.model.result(remove).unwrap().error.is_none(), "{said}");
            assert_eq!(s.model.state().bodies.len(), 1, "{said}");
            let volume = solidcraft_kernel::measure(&s.model.state().body("A").unwrap().body).unwrap().volume;
            assert!((volume - 1000.0).abs() < 1e-6, "{volume}: {said}");
            if let solidcraft_doc::FeatureKind::Combine { keep_tools, .. } = &mut s.doc_mut().feature_mut(combine).unwrap().kind {
                *keep_tools = false;
            }
            s.refresh();
            assert!(s.model.result(combine).unwrap().error.is_none());
            check_missing_remove_after_reopen(&mut s, remove, "A", 1000.0, dir.path());
        }
        crate::wait_for_kept_designs();
    }

    /// The body of a step refused when the design was saved, which builds now, is said and shown: the
    /// saved model kept nothing for that step, and its owner wanted the body. Nothing to undo.
    #[test]
    fn a_body_of_a_step_refused_when_saved_is_said_and_shown() {
        let want = "B (8000.000 mm³) was not in the design when it was saved: this version of SolidCraft builds it from the same steps. It is shown; if it should not be there, remove it";
        let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        let builds_now = || {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10})).unwrap();
            s.execute(
                "solid.box",
                &json!({"body_name": "B", "corner": [50, 0, 0], "length": 20, "width": 20, "height": 20, "operation": "new_body"}),
            )
            .unwrap();
            let good = s.doc.clone();
            // The second box refused: here, for a length no parameter gives.
            let mut doc = (*good).clone();
            let last = doc.features.last().unwrap().id;
            if let Some(solidcraft_doc::FeatureKind::Box { length, .. }) = doc.feature_mut(last).map(|f| &mut f.kind) {
                *length = solidcraft_doc::Expr::new("no_such_parameter");
            }
            s.set_doc(doc);
            s.refresh();
            assert_eq!(names(&s), ["A"]);
            let (model, saved) = (s.model.saved(&s.doc).unwrap(), s.model.state());
            assert!(!model.built_features().contains(&last), "refused when saved");
            s.set_doc((*good).clone());
            (s, model, saved)
        };
        let (mut s, model, _) = builds_now();
        s.refresh();
        let (features, steps) = (s.doc.features.len(), s.undo.len());
        assert_eq!(super::keep_saved_model(&mut s, &model), [want]);
        assert_eq!((names(&s), s.doc.features.len(), s.undo.len()), (vec!["A".to_string(), "B".to_string()], features, steps));

        let (mut s, model, shown) = builds_now();
        let steps = s.undo.len();
        s.recheck = super::Recheck::start(s.doc.clone(), Some(model), shown, s.validation());
        assert_eq!(s.settle_recheck(true), [want]);
        assert_eq!((names(&s), s.doc.features.len(), s.undo.len()), (vec!["A".to_string(), "B".to_string()], features, steps));
    }

    /// The design with a body more, edited before its rebuild beside the window ended: the body is said
    /// once and left out, a body the edit made is not, and nothing is said where the edit took the new
    /// body away. One the edit changed is shown.
    #[test]
    fn a_new_body_is_said_after_an_early_edit_and_not_one_the_edit_made() {
        let left_out = "This version also builds B (from Box2), which the saved design didn't have.";
        let shown_anyway = "B (8000.000 mm³) was not in the design when it was saved";
        for (id, params, says, bodies) in [
            ("solid.box", json!({"body_name": "C", "length": 3, "width": 3, "height": 3, "corner": [50, 0, 0]}), Some(left_out), vec!["A", "C"]),
            ("solid.remove", json!({"bodies": ["B"]}), None, vec!["A"]),
            ("timeline.edit", json!({"feature": "Box2", "set": {"length": "30"}}), Some(shown_anyway), vec!["A", "B"]),
        ] {
            let (mut s, model, shown) = gained();
            s.recheck = super::Recheck::start(s.doc.clone(), Some(model), shown, s.validation());
            s.refresh();
            s.execute(id, &params).unwrap();
            let said = s.settle_recheck(true);
            assert_eq!(said.len(), usize::from(says.is_some()), "{id}: {said:?}");
            assert!(said.iter().zip(says).all(|(line, says)| line.starts_with(says)), "{id}: {said:?}");
            assert_eq!(s.model.state().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), bodies, "{id}");
        }
    }

    /// Two refused steps that both work on B: B is joined with C, then A intersected with B. B is
    /// used up by the second, C by the first, and each is named for its own.
    #[test]
    fn a_body_two_refused_steps_work_on_is_named_for_the_one_that_used_it_up() {
        let mut s = Session::default();
        for (name, size) in [("A", 10), ("B", 20), ("C", 5)] {
            s.execute("solid.box", &json!({"body_name": name, "length": size, "width": size, "height": size})).unwrap();
        }
        s.execute("solid.combine", &json!({"target": "B", "tools": ["C"], "operation": "join"})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"})).unwrap();
        let model = s.model.saved(&s.doc).unwrap();
        let saved = s.model.state();
        let built: std::collections::BTreeSet<u64> = s.model.results.iter().map(|r| r.id).collect();
        // Both Combines refused: each target listed as its own tool too.
        let mut doc = (*s.doc).clone();
        for feature in doc.features.iter().map(|f| f.id).collect::<Vec<_>>() {
            if let Some(solidcraft_doc::FeatureKind::Combine { target, tools, .. }) = doc.feature_mut(feature).map(|f| &mut f.kind) {
                tools.push(target.clone());
            }
        }
        s.set_doc(doc);
        s.refresh();

        let opened = s.doc.clone();
        let (said, _) = super::keep_bodies(&mut s, (&model, &opened), &saved, &built, None, &[]);
        let said = said.join(" ");
        assert!(said.contains("B is left out: Combine2 had used it up"), "{said}");
        assert!(said.contains("C is left out: Combine1 had used it up"), "{said}");
        assert_eq!(s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>(), ["A"]);
    }

    /// A join that built when the design was saved and fails now: the saved A holds its tool B, a
    /// 5 mm box against the 10 mm one, and is kept. B is still left out by the join that had used it
    /// up, which is said, and not taken away unsaid as a body the saved A has in it (#34448).
    #[test]
    fn a_tool_a_kept_body_holds_is_still_left_out_by_its_refused_join() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("solid.box", &json!({"body_name": "B", "corner": [10, 0, 0], "length": 5, "width": 5, "height": 5})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "join"})).unwrap();
        let model = s.model.saved(&s.doc).unwrap();
        let saved = s.model.state();
        let built: std::collections::BTreeSet<u64> = s.model.results.iter().map(|r| r.id).collect();
        // The Combine refused: here, for the target listed as its own tool too.
        let mut doc = (*s.doc).clone();
        let combine = doc.features.last().unwrap().id;
        if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = doc.feature_mut(combine).map(|f| &mut f.kind) {
            tools.push(solidcraft_doc::BodyName("A".into()));
        }
        s.set_doc(doc);
        s.refresh();
        let volumes = |s: &Session| -> Vec<(String, f64)> {
            s.model.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume.round())).collect()
        };
        assert_eq!(volumes(&s), [("A".to_string(), 1000.0), ("B".to_string(), 125.0)]);

        let opened = s.doc.clone();
        let (said, bases) = super::keep_bodies(&mut s, (&model, &opened), &saved, &built, None, &[]);
        let said = said.join(" ");
        assert_eq!(bases.len(), 1, "A is kept as saved: {said}");
        assert!(said.contains("B is left out: Combine1 had used it up"), "{said}");
        assert_eq!(volumes(&s), [("A".to_string(), 1125.0)]);
    }

    /// A join that built when the design was saved and fails now, its tool B wholly inside A: A is as
    /// it was saved, and B is loose for the join's failure alone. B is not said to
    /// be a new body.
    #[test]
    fn a_tool_left_loose_by_a_refused_join_is_no_piece_of_the_target() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("solid.box", &json!({"body_name": "B", "corner": [2, 2, 2], "length": 5, "width": 5, "height": 5})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "join"})).unwrap();
        let model = s.model.saved(&s.doc).unwrap();
        let saved = s.model.state();
        assert_eq!(shown(&s), ["A"]);
        let built: std::collections::BTreeSet<u64> = s.model.results.iter().map(|r| r.id).collect();
        // The Combine refused: here, for the target listed as its own tool too.
        let mut doc = (*s.doc).clone();
        let combine = doc.features.last().unwrap().id;
        if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = doc.feature_mut(combine).map(|f| &mut f.kind) {
            tools.push(solidcraft_doc::BodyName("A".into()));
        }
        s.set_doc(doc);
        s.refresh();
        assert_eq!(shown(&s), ["A", "B"]);

        let rebuilt = s.model.state();
        let spent = super::all_used_up(&s.doc, [combine], &saved, &rebuilt, &[]);
        let (differs, new) = super::differing(&saved, (&s.model, &rebuilt), &s.doc, &spent, &[]);
        let differs: Vec<_> = differs.into_iter().map(|(body, why, _)| (body.name.clone(), why)).collect();
        let new: Vec<_> = new.into_iter().map(|body| body.name.clone()).collect();
        assert!(differs.is_empty() && new.is_empty(), "{differs:?}, {new:?}");
        let opened = s.doc.clone();
        let said = super::keep_bodies(&mut s, (&model, &opened), &saved, &built, None, &[]).0.join(" ");
        assert!(!said.contains("A came out differently") && !said.contains("This version also builds"), "{said}");
    }

    /// A 10 mm three-sided prism, equal sides bowed out by `bow`, its top a crowned patch whose edges were picked from the
    /// one at `first` on, stitched to it when `stitch`.
    fn capped(first: usize, bow: f64, crown: f64, stitch: bool) -> Session {
        let mut s = Session::default();
        let top = 5.0 * 3.0_f64.sqrt();
        let corners = [[0.0, 0.0], [10.0, 0.0], [5.0, top]];
        s.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
        let mut mids = Vec::new();
        for k in 0..3 {
            let (a, b): ([f64; 2], [f64; 2]) = (corners[k], corners[(k + 1) % 3]);
            let out = [(b[1] - a[1]) / 10.0 * bow, (a[0] - b[0]) / 10.0 * bow];
            let mid = [(a[0] + b[0]) / 2.0 + out[0], (a[1] + b[1]) / 2.0 + out[1]];
            if bow > 0.0 {
                s.execute("sketch.arc.three_point", &json!({"start": a, "end": b, "through": mid})).unwrap();
            } else {
                s.execute("sketch.line", &json!({"points": [a, b]})).unwrap();
            }
            mids.push([mid[0], mid[1], 2.0]);
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch": "S", "distance": 2, "body_name": "A"})).unwrap();
        s.execute("face.delete", &json!({"faces": [[5.0, top / 3.0, 2.0]], "heal": false})).unwrap();
        mids.rotate_left(first);
        s.execute("surface.patch", &json!({"body": "A", "edges": mids, "body_name": "P", "continuity": "g1", "crown": crown})).unwrap();
        if stitch {
            s.execute("surface.stitch", &json!({"bodies": ["A", "P"], "body_name": "J"})).unwrap();
        }
        s
    }

    /// A 10 mm box A intersected with a box B, `side` mm wide, which holds it: what is left is A. With
    /// `broken` the Combine is refused: here, for its target listed as its own tool too.
    fn combined(side: f64, broken: bool) -> Session {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("solid.box", &json!({"body_name": "B", "length": side, "width": side, "height": side})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"})).unwrap();
        if broken {
            let mut doc = (*s.doc).clone();
            let combine = doc.features.last().unwrap().id;
            if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = doc.feature_mut(combine).map(|f| &mut f.kind) {
                tools.push(solidcraft_doc::BodyName("A".into()));
            }
            s.set_doc(doc);
            s.refresh();
        }
        s
    }

    /// The patch's edges picked from another one on: the same corners, edges, area and volume, with the
    /// crown turned by a third of a turn. That is another shape, alone and stitched to its prism.
    ///
    /// Test change (scx port, decision 97): main names the centre of mass, which it measures for this;
    /// here the faces themselves are found apart, so what is asked is that the shapes are told apart.
    #[test]
    fn a_crowned_patch_turned_by_a_third_of_a_turn_is_another_shape() {
        for (bow, crown) in [(0.0, 0.25), (1.0, 0.2)] {
            for (stitch, name) in [(false, "P"), (true, "J")] {
                let [as_picked, again, second, third] = [0, 0, 1, 2].map(|first| capped(first, bow, crown, stitch));
                let differs = |to: &Session| difference(as_picked.model.state().body(name).unwrap(), to.model.state().body(name));
                assert_eq!(differs(&again), None, "sides bowed by {bow}, {name}");
                for turned in [&second, &third] {
                    let said = differs(turned);
                    assert!(matches!(said, Some(Differs::Changed(_))), "sides bowed by {bow}, {name}: {said:?}");
                }
            }
        }
    }

    /// `opened` as the rebuild beside the window found it, saved when the Combine still built (B 20 mm
    /// wide): its Combine had failed there too with `refused`.
    fn rebuilt_beside(opened: &Session, refused: bool) -> super::Early {
        let good = combined(20.0, false);
        let saved = std::sync::Arc::new(good.model.saved(&good.doc).unwrap());
        let combine = opened.doc.features.last().unwrap().id;
        super::Early {
            saved,
            opened: opened.doc.clone(),
            model: opened.model.clone(),
            rebuilt: opened.model.state(),
            bodies: Vec::new(),
            refused: refused.then_some(combine).into_iter().collect(),
            new: Vec::new(),
        }
    }

    fn shown(s: &Session) -> Vec<String> {
        s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
    }

    /// The Combine is refused by this version, and a box is added during the rebuild: the tool B is left
    /// out all the same, and the added box stays.
    #[test]
    fn an_edit_elsewhere_still_leaves_a_refused_combines_tool_out() {
        let early = rebuilt_beside(&combined(20.0, true), true);
        let mut s = combined(20.0, true);
        s.execute("solid.box", &json!({"body_name": "C", "length": 1, "width": 1, "height": 1, "corner": [50, 0, 0], "operation": "new"})).unwrap();
        let said = super::keep_edited(&mut s, &early).0.join(" ");
        assert_eq!(shown(&s), ["A", "C"], "{said}");
        assert!(said.contains("B is left out"), "{said}");
    }

    /// The Combine is refused by this version, and B is made wider during the rebuild: the edited B stays.
    /// The Combine is still named.
    #[test]
    fn a_refused_combines_tool_edited_meanwhile_stays() {
        let early = rebuilt_beside(&combined(20.0, true), true);
        let mut s = combined(21.0, true);
        let said = super::keep_edited(&mut s, &early).0.join(" ");
        assert_eq!(shown(&s), ["A", "B"], "{said}");
        assert!(said.contains("no longer builds") && !said.contains("left out"), "{said}");
    }

    /// The Combine built in this version too, until the edit made during the rebuild broke it: nothing is
    /// taken away, and nothing is said of this version.
    #[test]
    fn a_combine_only_the_edit_broke_is_not_called_refused() {
        let early = rebuilt_beside(&combined(20.0, false), false);
        let mut s = combined(20.0, true);
        let said = super::keep_edited(&mut s, &early).0.join(" ");
        assert_eq!(shown(&s), ["A", "B"], "{said}");
        assert!(said.is_empty(), "{said}");
    }

    /// The Combine is refused by this version, and B's edge is rounded during the rebuild: without B that
    /// round would fail, so B stays.
    #[test]
    fn a_refused_combines_tool_rounded_meanwhile_stays() {
        let early = rebuilt_beside(&combined(20.0, true), true);
        let mut s = combined(20.0, true);
        s.execute("solid.fillet", &json!({"edges": [[20, 20, 10]], "radius": 2})).unwrap();
        let said = super::keep_edited(&mut s, &early).0.join(" ");
        assert_eq!(shown(&s), ["A", "B"], "{said}");
        assert!(s.model.results.last().unwrap().error.is_none() && !said.contains("left out"), "{said}");
    }

    /// A plate with `n` x `n` holes cut by a pattern, from one corner or from the other: the same
    /// shape with its faces numbered in another order.
    fn plate(n: usize, reversed: bool) -> Session {
        let mut s = Session::default();
        let size = 10.0 * n as f64 + 10.0;
        s.execute("solid.box", &json!({"body_name": "Plate", "length": size, "width": size, "height": 5})).unwrap();
        let (seed, dir) = if reversed { (size - 10.0, -1.0) } else { (10.0, 1.0) };
        s.execute("solid.cylinder", &json!({"radius": 2, "height": 20, "base": [seed, seed, -5], "operation": "cut", "name": "Hole"})).unwrap();
        s.execute(
            "solid.pattern.rectangular",
            &json!({"features": ["Hole"], "dir1": [dir, 0, 0], "count1": n, "spacing1": 10, "dir2": [0, dir, 0], "count2": n, "spacing2": 10}),
        )
        .unwrap();
        s
    }

    /// The same plate with its faces in another order compares as the same: every face of each
    /// lies on the other's, whatever their order.
    ///
    /// Test change: this also counted the old comparison's exact solves a point (at most two);
    /// that comparison is gone (decision 97: one geometric criterion, scx's picks through its box
    /// tree), so the outcome is what stays: the two orders are the same solid.
    #[test]
    fn reordered_faces_compare_equal() {
        let (a, b) = (plate(12, false), plate(12, true));
        let (sa, sb) = (a.model.state(), b.model.state());
        let (pa, pb) = (sa.body("Plate").unwrap(), sb.body("Plate").unwrap());
        assert!(pa.body.face_count() > 100, "{}", pa.body.face_count());
        assert_eq!(difference(pa, Some(pb)), None);
        let moved = (0..pa.body.face_count())
            .filter(|i| !pa.body.face_exact(*i).zip(pb.body.face_exact(*i)).is_some_and(|(x, y)| solidcraft_kernel::same_exact_surface(&x, &y, 1e-6)))
            .count();
        assert!(moved > 100, "the faces come back in another order: {moved}");
    }

    /// A plate with `n` x `n` square posts, and, with `cut`, its top face divided between two
    /// rows of them.
    fn posts(n: usize, cut: bool) -> Session {
        let mut s = Session::default();
        let size = 10.0 * n as f64 + 10.0;
        s.execute("solid.box", &json!({"body_name": "Plate", "length": size, "width": size, "height": 5, "corner": [0, 0, 0]})).unwrap();
        s.execute("solid.box", &json!({"length": 4, "width": 4, "height": 3, "corner": [8, 8, 5], "operation": "join", "name": "Post"})).unwrap();
        s.execute(
            "solid.pattern.rectangular",
            &json!({"features": ["Post"], "dir1": [1, 0, 0], "count1": n, "spacing1": 10, "dir2": [0, 1, 0], "count2": n, "spacing2": 10}),
        )
        .unwrap();
        if cut {
            let x = 10.0 * (n / 2) as f64 + 5.0;
            s.execute("solid.split_face", &json!({"faces": [[2, 2, 5]], "body": "Plate", "plane": {"origin": [x, 0, 0], "normal": [1, 0, 0]}}))
                .unwrap();
        }
        s
    }

    /// A face with many edges divided in two is the same shape, both ways round. 8 x 8 posts: 6 faces of
    /// the plate and 5 a post, 326, and 327 cut.
    ///
    /// Test change (scx port, decision 97): main also counts the exact queries of its own comparison
    /// (`a_divided_face_with_many_edges_asks_about_few_points`), which is not in the port.
    #[test]
    fn a_divided_face_with_many_edges_is_the_same_shape() {
        let (whole, cut) = (posts(8, false), posts(8, true));
        let (sa, sb) = (whole.model.state(), cut.model.state());
        let (a, b) = (sa.body("Plate").unwrap(), sb.body("Plate").unwrap());
        assert_eq!((a.body.face_count(), b.body.face_count()), (326, 327));
        for (saved, rebuilt) in [(a, b), (b, a)] {
            assert_eq!(difference(saved, Some(rebuilt)), None);
        }
    }

    /// #42759: half a ball of radius 15 on a block's side, scaled 1.05 times along Y, as 0.75.0
    /// saved it and as it is built now: the same surfaces between the same edges, but the saved
    /// round's trims lay a whole turn too far apart, and the part was shown 1.098 times too large.
    ///
    /// Test change (scx port, decision 230): main reads the saved part as large as 0.75.0 showed it and says
    /// that its round differs. scx reads it at its right size, the same as it is built now, and what is
    /// said is that 0.75.0 showed it wrong.
    #[test]
    fn a_spline_face_trimmed_elsewhere_on_its_surface_is_said() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/half-ball-scaled-unevenly-0.75.0.sc");
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        let mut built = Session::default();
        for (command, params) in [
            ("solid.box", json!({"body_name": "P", "length": 100, "width": 70, "height": 40, "corner": [0, 0, 0]})),
            ("solid.sphere", json!({"center": [100, 35, 20], "radius": 15, "operation": "join", "targets": ["P"]})),
            ("solid.scale", json!({"bodies": ["P"], "factor": 1, "factors": [1, 1.05, 1]})),
        ] {
            built.execute(command, &params).unwrap();
        }
        let (saved, rebuilt) = (opened.model.state(), built.model.state());
        let (saved, rebuilt) = (saved.body("P").unwrap(), rebuilt.body("P").unwrap());
        assert!((0..saved.body.face_count()).all(|i| {
            saved.body.face_exact(i).zip(rebuilt.body.face_exact(i)).is_some_and(|(x, y)| solidcraft_kernel::same_exact_surface(&x, &y, 1e-6))
        }));
        let right = 1.05 * (280_000.0 + 2.0 / 3.0 * std::f64::consts::PI * 3375.0);
        for body in [saved, rebuilt] {
            let got = volume(body);
            assert!((got / right - 1.0).abs() < 1e-6, "{got} vs {right}");
        }
        assert_eq!(difference(saved, Some(rebuilt)), None);
        let said = opened.settle_recheck(true);
        assert!(said.len() == 1 && said[0].contains("showed P at the wrong size"), "{said:?}");
    }

    /// A hollow body whose faces come back in another order is the same one (#37070): a 30 x 30 x 5 mm
    /// plate with four holes of radius 2, hollowed to a 1 mm wall.
    ///
    /// Test change (scx port, decision 97): main's
    /// `a_cavity_turned_inside_out_is_said_with_its_faces_in_another_order` goes on with the cavity's
    /// faces turned round in solidcore's record, which the port has no body for;
    /// `a_shell_turned_inside_out_is_said_by_the_volume` asks that of one shell read from STEP.
    #[test]
    fn a_hollow_plate_with_its_faces_in_another_order_is_the_same() {
        let hollow = |reversed: bool| {
            let mut s = plate(2, reversed);
            s.execute("solid.shell", &json!({"faces": [], "thickness": 1})).unwrap();
            s
        };
        let (s, t) = (hollow(false), hollow(true));
        let (one, other) = (s.model.state(), t.model.state());
        assert_eq!(difference(one.body("Plate").unwrap(), other.body("Plate")), None);
        assert_eq!(difference(other.body("Plate").unwrap(), one.body("Plate")), None);
    }

    /// Whether the first face of `body` is a plane.
    fn flat(body: &solidcraft_kernel::Body) -> bool {
        use solidcraft_kernel::{FaceSurface, FaceSurfaceKind, face_surface_kind};
        matches!(face_surface_kind(body, 0), FaceSurfaceKind::Analytic(FaceSurface::Plane { .. }))
    }

    /// A dome stitched to a flat plate that runs on under it, the plate's face first or the dome's,
    /// is the same shape: the plate holds the dome's edges, but was never the dome's face.
    #[test]
    fn a_plate_under_a_dome_is_not_taken_for_the_flat_side_it_was() {
        let states = [["Plate", "Dome"], ["Dome", "Plate"]].map(|bodies| {
            let mut s = Session::default();
            let loops = [
                ("S", [[0.0, 0.0], [29.18519, 50.48365], [12.39874, 31.77571], [0.30116, 20.51877]]),
                ("O", [[-10.0, -10.0], [45.0, -10.0], [45.0, 60.0], [-10.0, 60.0]]),
            ];
            for (name, corners) in loops {
                s.execute("sketch.create", &json!({"plane": "XY", "name": name})).unwrap();
                for k in 0..4 {
                    s.execute("sketch.line", &json!({"points": [corners[k], corners[(k + 1) % 4]]})).unwrap();
                }
                s.execute("sketch.finish", &json!({})).unwrap();
            }
            s.execute("surface.patch", &json!({"sketch": "O", "body_name": "Plate"})).unwrap();
            let curves = ["l1", "l2", "l3", "l4"];
            s.execute("surface.boundary", &json!({"sketch": "S", "curves": curves, "crown": 0.02, "body_name": "Dome"})).unwrap();
            s.execute("surface.stitch", &json!({"bodies": bodies})).unwrap();
            s.model.state()
        });
        let [plate_first, dome_first] = states.each_ref().map(|state| {
            assert_eq!(state.bodies.len(), 1);
            &state.bodies[0]
        });
        assert!(flat(&plate_first.body) && !flat(&dome_first.body), "the faces in another order");
        assert_eq!(difference(plate_first, Some(dome_first)), None);
        assert_eq!(difference(dome_first, Some(plate_first)), None);
    }

    /// A loose tolerance hides no change of a face whose edges lie where they were (#38810), and
    /// makes none up. The saved body of `boundary-crown-in-plate-faces-reordered-loose.sc`, a dome
    /// (crown 0.01) in a plate, states 0.678 mm. A build before #38273 made it: this one gives the
    /// same shape a tight tolerance, and its two faces in another order, which is no difference. A
    /// dome is `crown` times the loop's size high, so with a crown of 0.008 it is a fifth lower,
    /// 0.12 mm of 0.60: far less than the 0.678 mm, and with too little area to tell.
    ///
    /// Test change (scx port, decision 97): main also asks that its finer second comparison is taken,
    /// and for its words; the one comparison here has neither, and must tell the same.
    ///
    /// Test change (r45): scx reads a file's tolerance as an accuracy of half of it, so that two things
    /// that far off meet within the whole (solidcraft-solidcore-compat `a_tolerance_past_the_zone_is_a_stated_accuracy_of_half_of_it`).
    /// The 0.678 mm in the file is 0.339 mm here, and is held to main's 0.5 mm as the file states it.
    /// The build here has the plate first, as the saved body does, so the faces come in another order
    /// from the design with its two sheets stitched the other way round; both must be the same shape.
    #[test]
    fn a_loose_tolerance_hides_no_changed_face_and_makes_none_up() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/boundary-crown-in-plate-faces-reordered-loose.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let saved = s.model.state();
        let said = s.settle_recheck(true);
        assert!(said.is_empty(), "{said:?}");
        let rebuilt = s.model.state();
        // The design with one of its features changed.
        let with = |change: &dyn Fn(&mut solidcraft_doc::FeatureKind)| {
            let mut doc = (*s.doc).clone();
            for feature in doc.features.iter().map(|f| f.id).collect::<Vec<_>>() {
                change(&mut doc.feature_mut(feature).unwrap().kind);
            }
            let mut made = Session::new(doc);
            made.refresh();
            made.model.state()
        };
        let other_order = with(&|kind| {
            if let solidcraft_doc::FeatureKind::Stitch { bodies, .. } = kind {
                bodies.reverse();
            }
        });
        let lowered = with(&|kind| {
            if let solidcraft_doc::FeatureKind::SurfaceBoundary { crown, .. } = kind {
                *crown = 0.008;
            }
        });

        let [was, again, turned, lower] = [&saved, &rebuilt, &other_order, &lowered].map(|state| {
            assert_eq!(state.bodies.len(), 1);
            &state.bodies[0]
        });
        let loose = super::body_tolerance(&was.body);
        assert!(2.0 * loose > 0.5, "a loose tolerance: {loose}");
        assert!(flat(&was.body) && !flat(&turned.body), "the faces in another order");
        let height = |b: &solidcraft_doc::ModelBody| solidcraft_kernel::measure(&b.body).unwrap().bbox.max.z;
        let lost = height(was) - height(lower);
        assert!((lost - 0.12).abs() < 0.01, "lower by {lost}");
        let same = [(was, again), (again, was), (was, turned), (turned, was)].map(|(x, y)| difference(x, Some(y)));
        assert_eq!(same, [const { None }; 4], "the same shape");
        for (x, y) in [(was, lower), (lower, was)] {
            let why = difference(x, Some(y));
            assert!(matches!(why, Some(Differs::Changed(_))), "a dome of another height: {why:?}");
        }
        // The dome lies a little off the saved one, and is still seen to face the other way when it does.
        let inside: Vec<_> = (0..turned.body.face_count()).map(|f| turned.body.point_inside_face(f).unwrap()).collect();
        let over = solidcraft_kernel::reverse_faces(&turned.body, &inside).unwrap();
        for (now, count) in [(&turned.body, 0), (&over, 2)] {
            let facings = solidcraft_kernel::sheet_facings(&was.body, now);
            assert_eq!((facings.turned.len(), facings.unavailable.len()), (count, 0), "{facings:?}");
        }
    }

    /// #41830: a plate with 64 pads, each one spline face domed a little, all their edges in the
    /// plate's flat top, saved with the pads in the opposite order. The top is beside every pad and
    /// is none of them, so the rebuild is the same body as the saved one.
    ///
    /// Test change (scx port, decision 97): main also counted how many points of each face's rim its
    /// own comparison measured. Here scx's `same_solid` compares the bodies, which has no such count.
    #[test]
    fn domed_pads_in_a_flat_side_are_told_from_it_by_a_few_points() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plate-64-domed-pads-reordered-0.71.0.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let saved = s.model.state();
        let said = s.settle_recheck(true);
        assert!(said.is_empty(), "{said:?}");
        let rebuilt = s.model.state();
        let [was, now] = [&saved, &rebuilt].map(|state| state.body("Plate").unwrap());
        assert_eq!(was.body.face_count(), now.body.face_count());
        // A point inside each saved face, asked of the rebuilt face of the same number.
        let elsewhere = |f: &usize| {
            let inside = was.body.point_inside_face(*f).unwrap();
            now.body.point_lies_on_face(*f, inside, super::SNUG).unwrap().is_none()
        };
        let moved = (0..was.body.face_count()).filter(elsewhere).count();
        assert!(moved >= 60, "the pads come back in another order: {moved}");
        for (x, y) in [(was, now), (now, was)] {
            assert_eq!(difference(x, Some(y)), None);
        }
    }

    /// #39455: a STEP model of two boxes, 10 x 10 x 5 and 10 x 10 x 7, 3 apart, and the same with the
    /// first one's faces turned round. Its shell bounds no other shell, so its material can only be
    /// inside it: both files are the two boxes, 500 + 700 mm³.
    ///
    /// Test change (scx port, decision 191): main read the turned one as 700 - 500 mm³ and this test
    /// held the words for the changed volume. scx turns such a shell right as it reads the file, so
    /// the two are one shape and nothing has changed.
    #[test]
    fn a_shell_written_inside_out_is_read_the_right_way_out() {
        let whole = include_str!("../tests/fixtures/step-two-boxes-one-model.step");
        let first = whole.find("=CLOSED_SHELL").expect("a shell");
        let turned: String = whole
            .split_inclusive('\n')
            .scan(0, |at, line| {
                let face = *at < first && (line.contains("=ADVANCED_FACE") || line.contains("=FACE_OUTER_BOUND"));
                *at += line.len();
                Some(if face { line.replace(",.T.)", ",.F.)") } else { line.to_string() })
            })
            .collect();
        let dir = tempfile::tempdir().unwrap();
        let read = |text: &str| {
            let path = dir.path().join("boxes.step");
            std::fs::write(&path, text).unwrap();
            let mut s = Session::default();
            s.execute("file.insert_step", &json!({"path": path})).unwrap();
            s.model.state()
        };
        let (whole, again, turned) = (read(whole), read(whole), read(&turned));
        let [whole, again, turned] = [&whole, &again, &turned].map(|state| &state.bodies[0]);
        assert_eq!(whole.body.shell_count(), 2);
        assert_eq!(difference(whole, Some(again)), None);
        for body in [whole, turned] {
            let volume = body.body.volume_at(1e-9).unwrap();
            assert!((volume - 1200.0).abs() < 880.0 * solidcraft_geom::LINEAR_TOL, "{volume}");
        }
        assert_eq!(turned.body.shell_count(), 2);
        assert_eq!(difference(turned, Some(whole)), None, "the same shape");
        assert_eq!(difference(whole, Some(turned)), None, "the same shape");
    }

    /// A block 8 x 4 x 10 whose top side is a straight line, or a control point spline along it whose
    /// point 198 of 201 is raised 0.3 and pulled 0.3 past the side's end: the bump runs on over the
    /// flat side's outline, and the flat side is still what it was.
    #[test]
    fn a_bump_past_the_flat_sides_outline_is_still_found() {
        let block = |command: &str, top: serde_json::Value| {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
            for points in [[[8, 0], [8, -4]], [[8, -4], [0, -4]], [[0, -4], [0, 0]]] {
                s.execute("sketch.line", &json!({"points": points})).unwrap();
            }
            s.execute(command, &json!({"points": top})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("solid.extrude", &json!({"sketch": "S", "distance": 10, "body_name": "Block"})).unwrap();
            s.model.state()
        };
        let mut points: Vec<[f64; 2]> = (0..=200).map(|i| [0.04 * f64::from(i), 0.0]).collect();
        points[198] = [8.3, 0.3];
        let (flat, bumped) = (block("sketch.line", json!([[0, 0], [8, 0]])), block("sketch.spline.control_point", json!(points)));
        let why = difference(flat.body("Block").unwrap(), bumped.body("Block"));
        assert!(matches!(&why, Some(Differs::Changed(why)) if why.starts_with(super::FOLLOWS_ITS_CURVE)), "{why:?}");
    }

    /// Manual timing up to about 2000 reordered faces (44 x 44 holes): `cargo test --profile ci -p solidcraft-engine
    /// --lib reordered_faces_timing -- --ignored --nocapture`.
    #[test]
    #[ignore = "manual timing of the comparison on a large reordered body"]
    fn reordered_faces_timing() {
        let sizes: Vec<usize> = std::env::var("PLATE_SIZES")
            .ok()
            .map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect())
            .unwrap_or_else(|| vec![8, 16, 32, 44]);
        for n in sizes {
            let built = std::time::Instant::now();
            let (a, b) = (plate(n, false), plate(n, true));
            let build_ms = built.elapsed().as_secs_f64() * 1000.0;
            let (sa, sb) = (a.model.state(), b.model.state());
            let (pa, pb) = (sa.body("Plate").unwrap(), sb.body("Plate").unwrap());
            let t = std::time::Instant::now();
            let found = solidcraft_kernel::same_solid::same_solid(
                &pa.body,
                &pb.body,
                super::BASE_TOL,
                solidcraft_kernel::same_solid::work_for(&pa.body, &pb.body),
            );
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            println!("faces={} compare_ms={ms:.1} build_ms={build_ms:.0} {found:?}", pa.body.face_count());
        }
    }

    /// The offset walls of a shelled loft take more work to measure than the message is worth: it says that
    /// the volumes were not compared. Two boxes take little: it has both volumes.
    #[test]
    fn a_body_too_long_to_measure_is_said_to_be_without_volumes() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-shell-thick-at-a-seam-0.70.0.sc");
        let read = solidcraft_io::read_design_file_to_open(&path.to_string_lossy(), None::<fn(solidcraft_io::DesignPreview)>, false, false);
        let (file, unread) = read.unwrap();
        let shelled = file.model.or(file.stale).or_else(|| unread.and_then(|u| u.read().0)).unwrap().final_state().unwrap();
        let shelled = shelled.body("B").unwrap();
        let block = |height: f64| {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"body_name": "B", "length": 40, "width": 20, "height": height})).unwrap();
            s.model.state().body("B").unwrap().clone()
        };
        let (low, high) = (block(10.0), block(20.0));
        let said = |a: &solidcraft_doc::ModelBody, b: &solidcraft_doc::ModelBody| super::with_volume("it moved".into(), a, b);
        assert_eq!(said(&high, &low), "it moved; volume 16000.000 mm³ saved, 8000.000 mm³ rebuilt");
        assert_eq!(said(&low, &low.clone()), "it moved");
        for (a, b) in [(shelled, &low), (&low, shelled)] {
            assert_eq!(said(a, b), "it moved; volumes not compared: the body takes too long to measure");
        }
        assert_eq!(solidcraft_kernel::volume_to_say(&shelled.body), Err(solidcraft_kernel::Unsaid::TooLong));
    }

    /// Manual timing on the saved designs of the fixtures, each final body as its file keeps it against the
    /// rebuild: `cargo test -p solidcraft-engine --lib saved_designs_timing -- --ignored --nocapture`.
    #[test]
    #[ignore = "manual timing of the comparison on the saved designs"]
    fn saved_designs_timing() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
        let mut paths: Vec<_> =
            std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "sc")).collect();
        paths.sort();
        for path in paths {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let read = solidcraft_io::read_design_file_to_open(&path.to_string_lossy(), None::<fn(solidcraft_io::DesignPreview)>, false, false);
            let Ok((file, unread)) = read else { continue };
            let Some(kept) = file.model.or(file.stale).or_else(|| unread.and_then(|u| u.read().0)) else { continue };
            let Ok(kept) = kept.final_state() else { continue };
            let s = Session::opened(file.doc, None);
            let state = s.model.state();
            for saved in &kept.bodies {
                let Some(rebuilt) = state.body(&saved.name) else { continue };
                let given = solidcraft_kernel::same_solid::work_for(&saved.body, &rebuilt.body);
                let t = std::time::Instant::now();
                let (found, did) = solidcraft_kernel::same_solid::same_solid_measured(&saved.body, &rebuilt.body, super::BASE_TOL, given);
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                let faces = saved.body.face_count();
                println!("design={name} body={:?} faces={faces} ms={ms:.1} work={} of {given} {found:?}", saved.name, did.work);
            }
        }
    }

    /// The comparison ends undecided where the certified gap of two faces has run out of work three times
    /// (decision 97). A saved body that loses one such try is still proved the same: a face that is near
    /// another only along a strip runs out on the whole and is proved in parts.
    #[test]
    fn a_saved_body_whose_gap_runs_out_on_a_whole_face_is_still_the_same_solid() {
        for (file, name) in [("strip-round-reduce-0.69.0.sc", "Block"), ("offset-prism-large-rounds-0.69.0.sc", "B")] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
            let (read, unread) =
                solidcraft_io::read_design_file_to_open(&path.to_string_lossy(), None::<fn(solidcraft_io::DesignPreview)>, false, false).unwrap();
            let kept = read.model.or(read.stale).or_else(|| unread.and_then(|u| u.read().0));
            let kept = kept.expect("the file keeps its model").final_state().unwrap();
            let saved = kept.bodies.iter().find(|b| b.name == name).expect("the body is saved");
            let s = Session::opened(read.doc, None);
            let rebuilt = s.model.state().body(name).expect("the body is built").clone();
            let given = solidcraft_kernel::same_solid::work_for(&saved.body, &rebuilt.body);
            let found = solidcraft_kernel::same_solid::same_solid(&saved.body, &rebuilt.body, super::BASE_TOL, given);
            let solidcraft_kernel::same_solid::SolidMatch::Same(cover) = found else { panic!("{file}: {found:?}") };
            assert!(cover.ran_out >= 1, "{file} no longer loses a try, take a body that does: {cover:?}");
        }
    }

    /// `slot-tangent-to-bore-0.60.2.sc` (main #34113): the design, the block as 0.60.2 saved it (the
    /// model the file keeps) and as this build builds it (evaluated from the design alone, so no
    /// model this machine kept from another test's open stands in).
    fn slot_block() -> (Session, solidcraft_doc::ModelBody, solidcraft_doc::ModelBody) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/slot-tangent-to-bore-0.60.2.sc");
        let (file, unread) =
            solidcraft_io::read_design_file_to_open(&path.to_string_lossy(), None::<fn(solidcraft_io::DesignPreview)>, false, false).unwrap();
        let kept = file.model.or(file.stale).or_else(|| unread.and_then(|u| u.read().0));
        let saved = kept.expect("the file keeps 0.60.2's model").final_state().unwrap().bodies[0].clone();
        let s = Session::opened(file.doc, None);
        let rebuilt = s.model.state().body(&saved.name).expect("the block is built").clone();
        (s, saved, rebuilt)
    }

    fn volume(body: &solidcraft_doc::ModelBody) -> f64 {
        solidcraft_kernel::measure(&body.body).unwrap().volume
    }

    /// Decision 97: the 0.60.2 block splits each bore wall in two (22 faces) where scx's true solid
    /// has one face a bore (20); where a slot side is tangent to the slanted bore, one trim gives a
    /// narrow strip to the bore and the other to the slot's side. The strip is 0.00013 mm wide off
    /// the radius-4 tangent ruling, so the plane stands off the cylinder across it by at most
    /// `4 - sqrt(4² - 0.00013²)` ≈ 2.1e-9 mm: the comparison follows the change of face across it
    /// (a change followed) and measures no gap wider than that, and the two are one solid: scx's
    /// certified gap proves the plane within reach of the whole strip and the cylinder of its part.
    /// Both ways round are asked.
    #[test]
    fn a_slot_tangent_to_a_bore_saved_by_0_60_2_is_the_same_solid_across_its_narrow_strip() {
        let (_, saved, rebuilt) = slot_block();
        assert_eq!((saved.body.face_count(), rebuilt.body.face_count()), (22, 20), "the 0.60.2 partition and scx's");
        let strip = 4.0 - (16.0_f64 - 0.00013_f64 * 0.00013).sqrt();
        let given = solidcraft_kernel::same_solid::work_for(&saved.body, &rebuilt.body);
        let found = solidcraft_kernel::same_solid::same_solid(&saved.body, &rebuilt.body, super::BASE_TOL, given);
        let solidcraft_kernel::same_solid::SolidMatch::Same(cover) = found else { panic!("{found:?}") };
        assert!(cover.work < given / 2, "proved with work to spare: {cover:?} of {given}");
        assert!(cover.changes > 0, "{cover:?}");
        assert!(cover.widest <= strip * 1.001 + 1e-12, "no gap wider than the strip's: {cover:?}, strip {strip:e}");
        assert!(cover.widest >= strip * 0.5, "the strip is probed: {cover:?}, strip {strip:e}");
        assert_eq!(difference(&saved, Some(&rebuilt)), None);
        assert_eq!(difference(&rebuilt, Some(&saved)), None);
    }

    /// The rounded plate of `midsurface-rounded-plate-0.69.0.sc`, as 0.69.0 saved it against this build's: the
    /// same within the work any two bodies are given, 2^22 and 2^14 for each face, which takes most of it. Given
    /// one unit less than it did, half of it or a quarter, it is not verified, never the same nor a difference.
    #[test]
    fn a_rounded_plate_saved_by_0_69_0_is_the_same_only_within_its_work() {
        use solidcraft_kernel::same_solid::{SolidMatch, same_solid_measured, work_for};
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/midsurface-rounded-plate-0.69.0.sc");
        let (file, unread) =
            solidcraft_io::read_design_file_to_open(&path.to_string_lossy(), None::<fn(solidcraft_io::DesignPreview)>, false, false).unwrap();
        let kept = file.model.or(file.stale).or_else(|| unread.and_then(|u| u.read().0));
        let kept = kept.expect("the file keeps 0.69.0's model").final_state().unwrap();
        let state = Session::opened(file.doc, None).model.state();
        let (saved, rebuilt) = (&kept.body("Plate").unwrap().body, &state.body("Plate").expect("the plate is built").body);
        let given = work_for(saved, rebuilt);
        let faces = u64::try_from(saved.face_count() + rebuilt.face_count()).unwrap();
        assert_eq!(given, (1 << 22) + (1 << 14) * faces, "no more work than any two bodies get");
        let (found, did) = same_solid_measured(saved, rebuilt, super::BASE_TOL, given);
        assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
        for less in [did.work - 1, did.work / 2, did.work / 4] {
            let (found, _) = same_solid_measured(saved, rebuilt, super::BASE_TOL, less);
            assert!(matches!(found, SolidMatch::Unverified(_)), "given {less} of {}: {found:?}", did.work);
        }
    }

    /// Decision 135: a name the design got on opening leads to the face it was saved for, though the
    /// saved body has another face by it; one that stands for several saved faces leads nowhere.
    #[test]
    fn a_renumbered_name_leads_to_the_face_it_was_saved_for() {
        let some = |s: &str| Some(s.to_string());
        let names = |list: &[(&str, Option<String>)]| -> std::collections::BTreeMap<String, Option<String>> {
            list.iter().map(|(a, b)| ((*a).to_string(), b.clone())).collect()
        };
        let mut map = names(&[("side~1", some("F9:face:1")), ("side~2", some("F9:face:2")), ("side~57", some("F9:face:57"))]);
        super::under_todays_names(&mut map, &names(&[("side~1", some("side~57")), ("side~2", None), ("other", some("elsewhere"))]));
        assert_eq!(map, names(&[("side~1", some("F9:face:57")), ("side~57", some("F9:face:57"))]));
    }

    /// Decision 97: the same design without its slot (the bores alone) is not the 0.60.2 block:
    /// the slot's walls are faces only one of them has.
    #[test]
    fn the_bores_alone_are_not_the_slotted_block() {
        let (s, saved, rebuilt) = slot_block();
        let mut doc = (*s.doc).clone();
        doc.features.retain(|f| !f.name.starts_with("Slot"));
        let bores = Session::opened(doc, None);
        let bores = bores.model.state().bodies[0].clone();
        assert!(volume(&bores) > volume(&rebuilt) + 1.0, "the slot takes material away: {} {}", volume(&bores), volume(&rebuilt));
        let found = difference(&saved, Some(&bores));
        assert!(matches!(found, Some(super::Differs::Changed(_))), "{found:?}");
    }

    /// A 20 x 20 x 10 block with a radius 2 hole through it at `x`.
    fn holed(x: f64) -> Session {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 20, "width": 20, "height": 10})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 2, "height": 20, "base": [x, 10, -5], "operation": "cut", "name": "Hole"})).unwrap();
        s
    }

    /// Decision 97: a hole moved sideways keeps every count, the volume and the area (the two
    /// blocks are mirror images), and the open says the block came out differently and keeps it
    /// as saved.
    #[test]
    fn a_bore_moved_sideways_comes_out_differently() {
        let saved_from = holed(6.0);
        let saved = saved_from.model.saved(&saved_from.doc).expect("saved model");
        let mut opened = holed(14.0);
        let (a, b) = (saved_from.model.state(), opened.model.state());
        let (a, b) = (a.body("Block").unwrap(), b.body("Block").unwrap());
        let (ma, mb) = (solidcraft_kernel::measure(&a.body).unwrap(), solidcraft_kernel::measure(&b.body).unwrap());
        assert_eq!((ma.faces, ma.edges, ma.vertices, ma.shells), (mb.faces, mb.edges, mb.vertices, mb.shells));
        assert!((ma.volume - mb.volume).abs() < 1e-9 * ma.volume && (ma.area - mb.area).abs() < 1e-9 * ma.area, "{ma:?} {mb:?}");
        let said = super::keep_saved_model(&mut opened, &saved).join(" ");
        assert!(said.contains("Block came out differently") && said.contains("moved") && said.contains("Undo shows"), "{said}");
        assert!(opened.doc.features.iter().any(|f| f.name == "Block Saved Model"), "kept as saved: {said}");
    }

    /// Decision 97: a comparison that cannot decide (here every query runs out of work) keeps the
    /// body as saved and says its rebuild could not be verified; Undo shows the rebuilt one.
    #[test]
    fn a_rebuild_that_cannot_be_verified_keeps_the_saved_body_and_says_so() {
        let saved_from = holed(6.0);
        let saved = saved_from.model.saved(&saved_from.doc).expect("saved model");
        let mut opened = holed(6.0);
        super::SHORT_OF_WORK.with(|n| n.borrow_mut().push("Block".into()));
        let said = super::keep_saved_model(&mut opened, &saved).join(" ");
        assert!(said.contains("could not be verified") && said.contains("Undo shows") && !said.contains("came out differently"), "{said}");
        assert!(opened.doc.features.iter().any(|f| f.name == "Block Saved Model"), "kept as saved: {said}");
        opened.execute("edit.undo", &json!({})).unwrap();
        assert!(!opened.doc.features.iter().any(|f| f.name == "Block Saved Model"));
        // With the work to decide, the same two are the same solid.
        assert_eq!(super::keep_saved_model(&mut opened, &saved), Vec::<String>::new());
    }

    /// Decision 97: the saved body put back as a base feature is compared with the saved one too.
    /// Where that cannot be decided the saved body stays and the open says so; only a measured
    /// difference would show the rebuild instead.
    #[test]
    fn a_kept_body_that_cannot_be_verified_stays_kept_and_says_so() {
        let saved_from = holed(6.0);
        let saved = saved_from.model.saved(&saved_from.doc).expect("saved model");
        let mut opened = holed(6.0);
        // The rebuild against the saved body, then the base feature's body against it.
        super::SHORT_OF_WORK.with(|n| n.borrow_mut().extend(["Block".to_string(), "Block".to_string()]));
        let said = super::keep_saved_model(&mut opened, &saved).join(" ");
        assert!(super::SHORT_OF_WORK.with(|n| n.borrow().is_empty()), "both comparisons ran short");
        // One message, of the body put back: the rebuild's own undecided comparison adds nothing to it.
        let one = "Kept Block Saved Model from the saved data. Its shape could not be verified against the saved body (";
        assert!(said.starts_with(one) && said.ends_with("). Undo shows the rebuild."), "{said}");
        assert_eq!(said.matches("could not be verified").count(), 1, "{said}");
        assert!(opened.doc.features.iter().any(|f| f.name == "Block Saved Model"), "kept as saved: {said}");
    }

    /// The same where the rebuild was measured to differ (its bore is another size): the one message
    /// says the difference found, and that the body put back could not be verified.
    #[test]
    fn a_kept_body_that_cannot_be_verified_still_says_what_differed() {
        let saved_from = holed(6.0);
        let saved = saved_from.model.saved(&saved_from.doc).expect("saved model");
        let mut opened = holed(7.0);
        super::SHORT_OF_WORK.with(|n| n.borrow_mut().extend([String::new(), "Block".to_string()]));
        let said = super::keep_saved_model(&mut opened, &saved).join(" ");
        assert!(super::SHORT_OF_WORK.with(|n| n.borrow().is_empty()), "the second comparison ran short");
        assert!(said.starts_with("Block came out differently") && said.contains("moved or changed shape"), "{said}");
        let one = "Kept Block Saved Model from the saved data. Its shape could not be verified against the saved body. Undo shows the rebuild.";
        assert!(said.ends_with(one), "{said}");
        assert!(opened.doc.features.iter().any(|f| f.name == "Block Saved Model"), "kept as saved: {said}");
    }
}

/// Behaviour decision 100 while a window's rebuild beside it is pending (round 40, APP-24): a
/// kept failure another build saved without its cause (`inputs_lost`, a build before the bit) is
/// shown as that build saved it, its cause not known ([`solidcraft_doc::FailureCause::Unknown`]), until this
/// build's rebuild or an edit evaluates it. Nothing is evaluated for it at open, a save leaves the
/// cause out, and no evaluation takes it as it is.
#[cfg(test)]
mod d100_tests {

    use serde_json::{Value, json};
    use solidcraft_doc::{FailureCause, Model, SavedModel};

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    /// A 100 x 60 x 20 block and a lug extruded 0 high from a 20 x 20 square beside it (Lugs); Round
    /// rounds the lug's outer top edge at x = -70 and the block's top edge at y = -30 by 1 (as
    /// `features_more_tests::lug_chain` does); Edge, after them, rounds the block's top edge at y = 30
    /// by 1 and builds. Lugs is refused in its own build (its sketch and
    /// profile are all there), so Round, whose first pick is on a face Lugs makes, names it. Gives
    /// the session, evaluated here, and the ids of Lugs and Round.
    fn lug_refused() -> (Session, [u64; 2]) {
        lug_refused_with(1.0)
    }

    /// [`lug_refused`] with Edge's radius `edge`.
    fn lug_refused_with(edge: f64) -> (Session, [u64; 2]) {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "lug", "expression": "10 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BaseSketch"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -30], "p1": [50, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "BaseSketch", "distance": 20, "operation": "new"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "LugSketch"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-70, -10], "p1": [-50, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"name": "Lugs", "sketch": "LugSketch", "distance": "lug", "operation": "join"}));
        run(&mut s, "solid.fillet", json!({"name": "Round", "body": "Body1", "radius": 1, "edges": [[-70, 0, 10], [0, -30, 20]]}));
        run(&mut s, "solid.fillet", json!({"name": "Edge", "body": "Body1", "radius": edge, "edges": [[0, 30, 20]]}));
        run(&mut s, "parameters.change", json!({"name": "lug", "expression": "0 mm"}));
        let edge = s.doc.find_feature("Edge").unwrap().id;
        assert!(s.model.result(edge).unwrap().error.is_none(), "{:?}", s.model.result(edge).unwrap().error);
        let ids = ["Lugs", "Round"].map(|n| s.doc.find_feature(n).unwrap().id);
        let lugs = s.model.result(ids[0]).unwrap();
        assert!(lugs.error.is_some() && lugs.cause == FailureCause::OwnBuild, "{:?}", lugs.error);
        names_lugs(&s, &s.model, ids);
        (s, ids)
    }

    /// Round's error names Lugs, its maker, and Round counts as failed in its own build.
    #[track_caller]
    fn names_lugs(s: &Session, model: &Model, ids: [u64; 2]) {
        let round = model.result(ids[1]).unwrap();
        let error = round.error.clone().unwrap_or_default();
        let pick = s.doc.feature(ids[1]).unwrap().edge_names[0].clone();
        assert_eq!(solidcraft_doc::maker_failed_parts(&error), Some(("Round", pick.as_str(), "Lugs")), "{error}");
        assert_eq!(round.cause, FailureCause::OwnBuild, "{error}");
    }

    /// `saved` as a build before decision 100 saved it: no kept failure has its cause.
    fn without_causes(saved: &SavedModel) -> SavedModel {
        let mut old = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        let mut failures = 0;
        for record in old.records["features"].as_array_mut().unwrap() {
            if record.get("error").is_some() {
                assert!(record.as_object_mut().unwrap().remove("inputs_lost").is_some(), "{record}");
                failures += 1;
            }
        }
        assert_eq!(failures, 2, "Lugs and Round are kept as failures");
        old
    }

    fn window() -> Session {
        Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() }
    }

    /// `path` opened in a window: another build's model taken as it is, nothing evaluated, its
    /// rebuild pending beside the window.
    fn open_in_window(path: &std::path::Path) -> Session {
        let mut s = window();
        run(&mut s, "doc.open", json!({"path": path}));
        assert_eq!(s.model.recomputed, 0, "shown as saved at once");
        assert!(s.rechecking(), "rebuilt beside the window");
        s
    }

    /// Each failure of `model` as `s` saved it: the same words (Round's naming Lugs, as the build
    /// that saved it worded it), the same picks, its cause not known.
    #[track_caller]
    fn as_saved(opened: &Session, model: &Model, s: &Session, ids: [u64; 2]) {
        for id in ids {
            let (got, want) = (model.result(id).unwrap(), s.model.result(id).unwrap());
            assert_eq!(got.error, want.error, "{}: the saved words", want.name);
            assert_eq!(got.cause, FailureCause::Unknown, "{}: not known until this build evaluates it", want.name);
            assert_eq!(opened.doc.feature(id).unwrap().edge_names, s.doc.feature(id).unwrap().edge_names, "{}: picks kept", want.name);
        }
        assert_eq!(model.state().bodies.len(), s.model.state().bodies.len());
    }

    /// Each failure of `model` as this build evaluates it, its cause known.
    #[track_caller]
    fn as_built(model: &Model, s: &Session, ids: [u64; 2]) {
        for id in ids {
            let (got, want) = (model.result(id).unwrap(), s.model.result(id).unwrap());
            assert_eq!((&got.error, got.cause), (&want.error, want.cause), "{}", want.name);
        }
        names_lugs(s, model, ids);
    }

    /// What `saved` keeps of each failure's cause: `None` where it is left out.
    fn causes(saved: &SavedModel) -> Vec<Option<Value>> {
        saved.records["features"].as_array().unwrap().iter().filter(|r| r.get("error").is_some()).map(|r| r.get("inputs_lost").cloned()).collect()
    }

    /// The model a design file keeps as this build's.
    fn read_back(path: &std::path::Path) -> solidcraft_io::DesignFile {
        solidcraft_io::read_design_file_once(&path.to_string_lossy(), None::<fn(solidcraft_io::DesignPreview)>, false).unwrap()
    }

    /// The approved design (round 40): a window takes another build's failure saved without its cause
    /// as saved and evaluates nothing; saved meanwhile, again and again, the cause is left out; the
    /// rebuild beside the window ends with the same bodies, says nothing and gives each failure this
    /// build's cause. A script's open, which has no rebuild beside it, evaluates the failures.
    #[test]
    fn a_failure_saved_without_its_cause_is_shown_as_saved_until_the_rebuild_beside_the_window_ends() {
        let (s, ids) = lug_refused();
        let dir = tempfile::tempdir().unwrap();
        let old = without_causes(&s.model.saved(&s.doc).unwrap());
        let path = super::super::open_kept_tests::with_stale_model(dir.path(), "old.sc", &s.doc, &old);
        let mut opened = open_in_window(&path);
        as_saved(&opened, &opened.model, &s, ids);
        // The model saved as it stands (what a kept model and a save write): the cause left out, and
        // taken again as another build's, still not known; saved again, still left out.
        let once = opened.model.saved(&opened.doc).unwrap();
        assert_eq!(causes(&once), [None, None]);
        let again = Model::adopt_from_another_build(&opened.doc, &once).unwrap();
        assert_eq!(again.last_recomputed, 0);
        as_saved(&opened, &again, &s, ids);
        assert_eq!(causes(&again.saved(&opened.doc).unwrap()), [None, None]);
        // A model taken without a rebuild beside it evaluates them.
        let taken = Model::adopt(&opened.doc, &once).unwrap();
        assert!(taken.last_recomputed > 0);
        as_built(&taken, &s, ids);

        let said = opened.settle_recheck(true);
        assert!(said.is_empty(), "the same bodies: {said:?}");
        assert!(!opened.rechecking());
        as_built(&opened.model, &s, ids);
        assert_eq!(causes(&opened.model.saved(&opened.doc).unwrap()), [Some(json!(false)), Some(json!(false))]);

        // A script's open: no rebuild beside it, so the failures are evaluated as the file is read.
        let mut scripted = Session::default();
        run(&mut scripted, "doc.open", json!({"path": path, "reuse_import": false}));
        assert!(scripted.model.recomputed > 0 && !scripted.rechecking());
        as_built(&scripted.model, &s, ids);
    }

    /// Saved while its rebuild is pending, the design is saved as this build builds it: the save
    /// waits for the rebuild, so the file keeps each failure with this build's cause. Reopened by the
    /// same build it is taken as saved, nothing evaluated; reopened as another build's (the same
    /// records stamped as another day's) it is taken as saved with its causes known.
    #[test]
    fn saved_while_its_rebuild_is_pending_a_design_keeps_this_builds_causes_and_reopens_as_saved() {
        let (s, ids) = lug_refused();
        let dir = tempfile::tempdir().unwrap();
        let old = without_causes(&s.model.saved(&s.doc).unwrap());
        let path = super::super::open_kept_tests::with_stale_model(dir.path(), "old.sc", &s.doc, &old);
        let opened = open_in_window(&path);
        let mut copy = opened.scratch();
        assert!(copy.rechecking(), "a copy (a save's) shares the rebuild");
        let saved = dir.path().join("saved.sc");
        run(&mut copy, "file.save_as", json!({"path": saved}));
        assert!(!copy.rechecking());
        let file = read_back(&saved);
        let model = file.model.expect("this build's model, saved as this build's");
        assert_eq!(causes(&model), [Some(json!(false)), Some(json!(false))]);

        let mut reopened = window();
        run(&mut reopened, "doc.open", json!({"path": saved}));
        assert_eq!(reopened.model.recomputed, 0, "taken as saved");
        assert!(!reopened.rechecking(), "this build's own model");
        as_built(&reopened.model, &s, ids);

        let other = super::super::open_kept_tests::with_stale_model(dir.path(), "other.sc", &file.doc, &model);
        let mut reopened = open_in_window(&other);
        as_built(&reopened.model, &s, ids);
        assert!(reopened.settle_recheck(true).is_empty());
        as_built(&reopened.model, &s, ids);
    }

    /// A rebuild beside the window that is dropped (a kernel switch, `drop_recheck`) or cut short
    /// (it gives nothing to take) leaves the failure as saved, its cause not known: saved, twice, the
    /// cause is left out. Opened again by this build, with no rebuild beside it, the failures are
    /// evaluated; on the window, an edit that evaluates a feature evaluates them too.
    #[test]
    fn a_rebuild_dropped_or_cut_short_leaves_the_failure_as_saved_with_its_cause_unknown() {
        let (s, ids) = lug_refused();
        let dir = tempfile::tempdir().unwrap();
        let old = without_causes(&s.model.saved(&s.doc).unwrap());
        let path = super::super::open_kept_tests::with_stale_model(dir.path(), "old.sc", &s.doc, &old);
        for cut_short in [false, true] {
            let mut opened = open_in_window(&path);
            if cut_short {
                let recheck = opened.recheck.as_ref().unwrap();
                recheck.progress.cancel();
                recheck.begin();
            } else {
                opened.drop_recheck();
            }
            assert!(opened.settle_recheck(true).is_empty(), "nothing to take ({cut_short})");
            assert!(!opened.rechecking());
            as_saved(&opened, &opened.model, &s, ids);
            let saved = dir.path().join(format!("saved-{cut_short}.sc"));
            run(&mut opened, "file.save_as", json!({"path": saved}));
            let first = read_back(&saved).model.expect("the model saved");
            assert_eq!(causes(&first), [None, None], "left out ({cut_short})");
            run(&mut opened, "file.save", json!({}));
            let second = read_back(&saved).model.expect("the model saved again");
            assert_eq!(causes(&second), [None, None], "left out again ({cut_short})");
            as_saved(&opened, &opened.model, &s, ids);

            let mut reopened = window();
            run(&mut reopened, "doc.open", json!({"path": saved}));
            assert!(reopened.model.recomputed > 0, "evaluated as it is opened ({cut_short})");
            assert!(!reopened.rechecking());
            as_built(&reopened.model, &s, ids);

            // An edit that evaluates nothing leaves the cause not known; one that evaluates a
            // feature after the failure evaluates it too.
            run(&mut opened, "parameters.add", json!({"name": "spare", "expression": "5 mm"}));
            as_saved(&opened, &opened.model, &s, ids);
            run(&mut opened, "timeline.edit", json!({"feature": "Edge", "set": {"radius": 2}}));
            let lugs = opened.model.result(ids[0]).unwrap();
            assert_eq!((&lugs.error, lugs.cause), (&s.model.result(ids[0]).unwrap().error, FailureCause::OwnBuild));
            names_lugs(&opened, &opened.model, ids);
        }
    }

    /// Features after the failure edited while the rebuild is pending. Round's radius: the edit is
    /// evaluated on the edited design, Lugs again with it (once anything is evaluated, a failure
    /// whose cause is not known is evaluated too), so the refusal names Lugs as this build says it;
    /// the design is left as it was, its failures as this build evaluated them. Edge's radius: the edit builds, and
    /// Lugs and Round with it give this build's words and causes. The rebuild, of the design as
    /// opened, ends later: the edited design is rebuilt again and the edit stays.
    #[test]
    fn a_feature_after_the_failure_edited_while_the_rebuild_is_pending_names_its_maker_as_this_build_does() {
        let (s, ids) = lug_refused();
        let dir = tempfile::tempdir().unwrap();
        let old = without_causes(&s.model.saved(&s.doc).unwrap());
        let path = super::super::open_kept_tests::with_stale_model(dir.path(), "old.sc", &s.doc, &old);
        let mut opened = open_in_window(&path);
        opened.begin_recheck();
        let before = opened.doc.features.clone();
        let said = opened.execute("timeline.edit", &json!({"feature": "Round", "set": {"radius": 2}})).unwrap_err().to_string();
        let pick = s.doc.feature(ids[1]).unwrap().edge_names[0].clone();
        assert_eq!(solidcraft_doc::maker_failed_parts(&said), Some(("Round", pick.as_str(), "Lugs")), "{said}");
        assert_eq!(opened.doc.features, before, "the edit is refused");
        as_built(&opened.model, &s, ids);
        // The original rebuild, settled after the refusal: the design was not edited, so it is
        // taken as it is, nothing said.
        assert!(opened.rechecking());
        let said = opened.settle_recheck(true);
        assert!(said.is_empty(), "{said:?}");
        assert_eq!(opened.doc.features, before);
        as_built(&opened.model, &s, ids);
        // Opened again: Edge's radius builds, and Lugs and Round are evaluated with it.
        let mut opened = open_in_window(&path);
        opened.begin_recheck();
        run(&mut opened, "timeline.edit", json!({"feature": "Edge", "set": {"radius": 2}}));
        assert!(opened.model.recomputed > 0);
        as_built(&opened.model, &s, ids);
        let edited = (*opened.doc).clone();
        let said = opened.settle_recheck(true);
        assert!(said.is_empty(), "{said:?}");
        assert!(!opened.rechecking());
        assert_eq!(*opened.doc, edited, "the edit stays");
        as_built(&opened.model, &s, ids);
        assert_eq!(causes(&opened.model.saved(&opened.doc).unwrap()), [Some(json!(false)), Some(json!(false))]);
    }

    /// A pick edited while the rebuild runs (Round takes the block's edge alone): the rebuild, of the
    /// design as opened, ends later and is not taken over the edit; the edited design is rebuilt
    /// again, and Round, on the block alone, builds.
    #[test]
    fn a_rebuild_that_ends_after_a_pick_edit_never_replaces_it() {
        let (s, ids) = lug_refused();
        let dir = tempfile::tempdir().unwrap();
        let old = without_causes(&s.model.saved(&s.doc).unwrap());
        let path = super::super::open_kept_tests::with_stale_model(dir.path(), "old.sc", &s.doc, &old);
        let mut opened = open_in_window(&path);
        opened.begin_recheck();
        run(&mut opened, "timeline.edit", json!({"feature": "Round", "set": {"edges": [[0, -30, 20]]}}));
        let picks = opened.doc.feature(ids[1]).unwrap().edge_names.clone();
        assert_eq!(picks.len(), 1);
        assert!(opened.model.result(ids[1]).unwrap().error.is_none(), "{:?}", opened.model.result(ids[1]).unwrap().error);
        let said = opened.settle_recheck(true);
        assert!(said.is_empty(), "{said:?}");
        assert!(!opened.rechecking());
        assert_eq!(opened.doc.feature(ids[1]).unwrap().edge_names, picks, "the edited pick stays");
        assert!(opened.model.result(ids[1]).unwrap().error.is_none());
        let lugs = opened.model.result(ids[0]).unwrap();
        assert_eq!((&lugs.error, lugs.cause), (&s.model.result(ids[0]).unwrap().error, FailureCause::OwnBuild));
    }

    /// The volume of every body the design shows.
    fn volume(s: &Session) -> f64 {
        s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum()
    }

    /// The volume of the body `name` the design shows.
    fn volume_of(s: &Session, name: &str) -> f64 {
        let state = s.model.state();
        let body = state.bodies.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no body {name}"));
        solidcraft_kernel::measure(&body.body).unwrap().volume
    }

    /// [`lug_refused_with`] and a box beside it, `Spare` (a body of its own, read by nothing
    /// else), and the file of the design saved by another build whose Edge came out rounder
    /// (radius 3; this build makes radius 1), Lugs' and Round's causes left out. Gives this
    /// build's session, the ids of Lugs and Round, Body1's volume as this build and as the file
    /// has it, and the file.
    fn rounder_in_the_file(dir: &std::path::Path) -> (Session, [u64; 2], f64, f64, std::path::PathBuf) {
        let (s, ids, rebuilt, saved, differs) = rounder_model();
        let path = super::super::open_kept_tests::with_stale_model(dir, "differs.sc", &s.doc, &differs);
        (s, ids, rebuilt, saved, path)
    }

    /// [`rounder_in_the_file`]'s saved model, not yet written.
    fn rounder_model() -> (Session, [u64; 2], f64, f64, SavedModel) {
        let with_spare = |edge: f64| {
            let (mut s, ids) = lug_refused_with(edge);
            run(&mut s, "solid.box", json!({"body_name": "Spare", "length": 5, "width": 5, "height": 5, "center": [0, 100, 0], "operation": "new"}));
            (s, ids)
        };
        let (s, ids) = with_spare(1.0);
        let (rounder, _) = with_spare(3.0);
        let (rebuilt, saved) = (volume_of(&s, "Body1"), volume_of(&rounder, "Body1"));
        assert!((rebuilt - saved).abs() > 1.0, "{rebuilt} against {saved}");
        let mut differs = without_causes(&s.model.saved(&s.doc).unwrap());
        differs.bodies = rounder.model.saved(&rounder.doc).unwrap().bodies;
        (s, ids, rebuilt, saved, differs)
    }

    /// Main's rule with a failure of unknown cause before the body that differs: the window shows
    /// the file's Body1; the rebuild beside it keeps it as saved ("came out differently", "Body1
    /// Saved Model") and Undo shows the rebuilt one. The same when an edit was refused meanwhile
    /// (Round's radius): that edit evaluated Lugs and Round, which now carry this build's causes,
    /// but the design and the bodies shown are as saved, so the rebuild's end is main's step.
    #[test]
    fn a_body_that_comes_out_differently_after_an_unknown_failure_is_kept_as_saved_also_after_a_refused_edit() {
        let dir = tempfile::tempdir().unwrap();
        let (s, ids, rebuilt, saved, path) = rounder_in_the_file(dir.path());
        for refused in [false, true] {
            let mut opened = open_in_window(&path);
            assert!((volume_of(&opened, "Body1") - saved).abs() < 1e-6, "shown as saved ({refused})");
            if refused {
                // The rebuild is under way before the refused edit, and that same job is settled.
                opened.begin_recheck();
                let before = opened.doc.features.clone();
                let said = opened.execute("timeline.edit", &json!({"feature": "Round", "set": {"radius": 2}})).unwrap_err().to_string();
                assert!(said.contains("`Lugs` failed"), "{said}");
                assert_eq!(opened.doc.features, before, "the edit is refused");
                assert_eq!(opened.model.result(ids[0]).unwrap().cause, FailureCause::OwnBuild, "evaluated by the refused edit");
                assert!((volume_of(&opened, "Body1") - saved).abs() < 1e-6, "still shown as saved");
            }
            let said = opened.settle_recheck(true).join(" ");
            assert!(said.contains("came out differently") && said.contains("Undo"), "{refused}: {said}");
            assert!(opened.doc.find_feature("Body1 Saved Model").is_some(), "{refused}: {said}");
            assert!((volume_of(&opened, "Body1") - saved).abs() < 1e-6, "kept as saved ({refused})");
            run(&mut opened, "edit.undo", json!({}));
            assert!((volume_of(&opened, "Body1") - rebuilt).abs() < 1e-6, "Undo shows the rebuilt body ({refused})");
            as_built(&opened.model, &s, ids);
        }
    }

    /// Spare's height is edited, which Body1 does not read. Made while the rebuild is pending or
    /// after it ended, the edit leaves Body1, which came out differently, as it was saved, with its
    /// Saved Model base feature in the design. Test change: the edit while pending showed Body1 as
    /// rebuilt, a known gap (row APP-25) until main's #36535.
    #[test]
    fn an_edit_while_the_rebuild_is_pending_keeps_the_saved_shape_as_the_same_edit_after_it_does() {
        let dir = tempfile::tempdir().unwrap();
        let (_, _, _, saved, path) = rounder_in_the_file(dir.path());
        // Spare's box, the design's last feature.
        let spare = |s: &Session| s.doc.features.last().unwrap().id;

        let mut pending = open_in_window(&path);
        let box_id = spare(&pending);
        run(&mut pending, "timeline.edit", json!({"feature": box_id, "set": {"height": 8}}));
        assert!((volume_of(&pending, "Spare") - 200.0).abs() < 1e-6);
        let said = pending.settle_recheck(true).join(" ");
        assert!(said.contains("Body1") && said.contains("came out differently") && said.contains("Undo"), "{said}");
        assert!((volume_of(&pending, "Spare") - 200.0).abs() < 1e-6, "the edit stays");
        assert!(pending.doc.find_feature("Body1 Saved Model").is_some(), "kept as saved");
        assert!((volume_of(&pending, "Body1") - saved).abs() < 1e-6, "the saved shape stays");

        let mut after = open_in_window(&path);
        let said = after.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
        run(&mut after, "timeline.edit", json!({"feature": box_id, "set": {"height": 8}}));
        assert!((volume_of(&after, "Spare") - 200.0).abs() < 1e-6);
        assert!(after.doc.find_feature("Body1 Saved Model").is_some(), "kept after the edit");
        assert!((volume_of(&after, "Body1") - saved).abs() < 1e-6, "the saved shape stays");
    }

    /// No-op edits while the rebuild is pending, on features before the failure of unknown cause.
    /// The same value set again changes nothing: nothing is evaluated, the second pass is skipped
    /// and the failures stay as saved. Suppressing the block's extrude and unsuppressing it
    /// evaluates the design both times, so the second pass runs: the failures come back with this
    /// build's causes and words and the same body, the design as it was. Either way what is shown
    /// is the design as opened, and the rebuild's end says nothing.
    #[test]
    fn no_op_edits_before_an_unknown_failure_show_the_same_design() {
        let (s, ids) = lug_refused();
        let dir = tempfile::tempdir().unwrap();
        let old = without_causes(&s.model.saved(&s.doc).unwrap());
        let path = super::super::open_kept_tests::with_stale_model(dir.path(), "old.sc", &s.doc, &old);
        let mut opened = open_in_window(&path);
        let shown = volume_of(&opened, "Body1");
        let _ = opened.execute("parameters.change", &json!({"name": "lug", "expression": "0 mm"}));
        assert_eq!(opened.model.recomputed, 0, "nothing evaluated");
        as_saved(&opened, &opened.model, &s, ids);
        let block = opened.doc.features.iter().find(|f| f.name.starts_with("Extrude")).unwrap().id;
        let features = opened.doc.features.clone();
        run(&mut opened, "timeline.suppress", json!({"feature": block, "suppressed": true}));
        run(&mut opened, "timeline.suppress", json!({"feature": block, "suppressed": false}));
        assert_eq!(opened.doc.features, features, "the design as it was");
        as_built(&opened.model, &s, ids);
        assert!((volume_of(&opened, "Body1") - shown).abs() < 1e-6);
        let said = opened.settle_recheck(true);
        assert!(said.is_empty(), "{said:?}");
        as_built(&opened.model, &s, ids);
        assert!((volume_of(&opened, "Body1") - shown).abs() < 1e-6);
    }

    /// The review of a5a52031d3 (t2, 1222qE), test 1: a file another build thinned, Lugs and Round
    /// kept as failures without their causes and with that build's words (not this build's), the
    /// state of Edge, a later intermediate feature that built, left out, the final state (Spare's)
    /// kept. The window fills in Edge's state; the failures before it stay as saved: their words,
    /// cause Unknown, picks, the final body, and a save leaves the cause out. The rebuild ends
    /// against that same baseline: the same bodies, nothing said, this build's words and causes.
    #[test]
    fn unknown_failures_before_a_state_the_file_left_out_stay_as_saved_while_the_rebuild_is_pending() {
        let (mut s, ids) = lug_refused();
        run(&mut s, "solid.box", json!({"body_name": "Spare", "length": 5, "width": 5, "height": 5, "center": [0, 100, 0], "operation": "new"}));
        let mut old = without_causes(&s.model.saved(&s.doc).unwrap());
        let edge = s.doc.feature_index(s.doc.find_feature("Edge").unwrap().id).unwrap();
        let words = ["Lugs: refused in the build that saved it", "Round: refused in the build that saved it"];
        {
            let records = old.records["features"].as_array_mut().unwrap();
            assert!(records[edge].as_object_mut().unwrap().remove("state").is_some(), "Edge's state left out");
            assert!(records.last().unwrap().get("state").is_some(), "the final state kept");
            for (id, w) in ids.iter().zip(words) {
                records[s.doc.feature_index(*id).unwrap()]["error"] = json!(w);
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = super::super::open_kept_tests::with_stale_model(dir.path(), "thinned.sc", &s.doc, &old);
        let mut opened = window();
        run(&mut opened, "doc.open", json!({"path": path}));
        assert!(opened.rechecking());
        assert!(opened.model.result(s.doc.features[edge].id).unwrap().error.is_none(), "Edge's state filled in");
        for (id, w) in ids.iter().zip(words) {
            let r = opened.model.result(*id).unwrap();
            assert_eq!((r.error.as_deref(), r.cause), (Some(w), FailureCause::Unknown), "{}: as saved", r.name);
            assert_eq!(opened.doc.feature(*id).unwrap().edge_names, s.doc.feature(*id).unwrap().edge_names);
        }
        assert!((volume(&opened) - volume(&s)).abs() < 1e-6, "the final body");
        assert_eq!(causes(&opened.model.saved(&opened.doc).unwrap()), [None, None]);
        let said = opened.settle_recheck(true);
        assert!(said.is_empty(), "the same bodies: {said:?}");
        as_built(&opened.model, &s, ids);
    }

    /// Test 3 of that review: rolled back before Lugs and forward again while the rebuild is
    /// pending, Round (restored, from the rolled-back results or the evaluation cache) never says
    /// "reselect it" for a maker whose cause is not known: it keeps the saved words with its cause
    /// not known, or, evaluated, names Lugs.
    #[test]
    fn rolled_back_and_forward_a_pick_on_an_unknown_maker_never_asks_to_reselect() {
        let (s, ids) = lug_refused();
        let dir = tempfile::tempdir().unwrap();
        let old = without_causes(&s.model.saved(&s.doc).unwrap());
        let path = super::super::open_kept_tests::with_stale_model(dir.path(), "old.sc", &s.doc, &old);
        let mut opened = open_in_window(&path);
        let lugs = opened.doc.feature_index(ids[0]).unwrap();
        for _ in 0..2 {
            run(&mut opened, "timeline.rollback", json!({"position": lugs}));
            run(&mut opened, "timeline.rollback", json!({"position": "end"}));
            let round = opened.model.result(ids[1]).unwrap();
            let error = round.error.clone().unwrap_or_default();
            assert!(!error.contains("reselect it"), "{error}");
            match opened.model.result(ids[0]).unwrap().cause {
                FailureCause::Unknown => {
                    assert_eq!((round.error.as_ref(), round.cause), (s.model.result(ids[1]).unwrap().error.as_ref(), FailureCause::Unknown))
                }
                _ => as_built(&opened.model, &s, ids),
            }
        }
        let said = opened.settle_recheck(true);
        assert!(said.is_empty(), "{said:?}");
        as_built(&opened.model, &s, ids);
    }

    /// The hold's case with the order swapped (the coordinator, after the review of a5a52031d3):
    /// the file left out the state of LugSketch, the feature directly before Lugs, and kept Lugs
    /// and Round as failures without their causes, in that build's words; Body1 came out rounder
    /// in that build. While the rebuild is pending the window shows the failures as saved (words,
    /// cause not known, picks) and Body1 as saved; the rebuild's end keeps Body1 as saved
    /// ("came out differently", Saved Model) and Undo shows the rebuilt one.
    #[test]
    fn unknown_failures_right_after_a_state_the_file_left_out_and_the_body_after_them_stay_as_saved() {
        let (s, ids, rebuilt, saved, mut differs) = rounder_model();
        let sketch = s.doc.feature_index(ids[0]).unwrap() - 1;
        assert_eq!(s.doc.features[sketch].name, "LugSketch");
        let words = ["Lugs: refused in the build that saved it", "Round: refused in the build that saved it"];
        {
            let records = differs.records["features"].as_array_mut().unwrap();
            assert!(records[sketch].as_object_mut().unwrap().remove("state").is_some(), "LugSketch's state left out");
            assert!(records.last().unwrap().get("state").is_some(), "the final state kept");
            for (id, w) in ids.iter().zip(words) {
                records[s.doc.feature_index(*id).unwrap()]["error"] = json!(w);
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = super::super::open_kept_tests::with_stale_model(dir.path(), "thinned.sc", &s.doc, &differs);
        let mut opened = window();
        run(&mut opened, "doc.open", json!({"path": path}));
        assert!(opened.rechecking());
        for (id, w) in ids.iter().zip(words) {
            let r = opened.model.result(*id).unwrap();
            assert_eq!((r.error.as_deref(), r.cause), (Some(w), FailureCause::Unknown), "{}: as saved", r.name);
            assert_eq!(opened.doc.feature(*id).unwrap().edge_names, s.doc.feature(*id).unwrap().edge_names);
        }
        assert!((volume_of(&opened, "Body1") - saved).abs() < 1e-6, "Body1 shown as saved");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
        assert!(opened.doc.find_feature("Body1 Saved Model").is_some(), "{said}");
        assert!((volume_of(&opened, "Body1") - saved).abs() < 1e-6, "kept as saved");
        run(&mut opened, "edit.undo", json!({}));
        assert!((volume_of(&opened, "Body1") - rebuilt).abs() < 1e-6, "Undo shows the rebuilt body");
        as_built(&opened.model, &s, ids);
    }

    /// A block, Body1, its top edge rounded (radius `edge`) between two boxes of their own, First
    /// and Second, and a last box, Last.
    fn round_between(edge: f64) -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name": "Block", "body_name": "Body1", "corner": [0, 0, 0], "length": 100, "width": 60, "height": 20}));
        run(
            &mut s,
            "solid.box",
            json!({"name": "First", "body_name": "First", "corner": [0, 100, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}),
        );
        run(&mut s, "solid.fillet", json!({"name": "Edge", "body": "Body1", "radius": edge, "edges": [[50, 60, 20]]}));
        run(
            &mut s,
            "solid.box",
            json!({"name": "Second", "body_name": "Second", "corner": [20, 100, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"name": "Last", "body_name": "Last", "corner": [40, 100, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}),
        );
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
        s
    }

    /// Review 1222rQ: another build's file kept a round that this build makes otherwise (radius
    /// 3 against 1) between two states it left out (First's and Second's), and the final state.
    /// Opening fills each state left out on the one that stands before it, so Second's is made
    /// on the kept round: rolled back to Second, the design still shows the round as saved.
    #[test]
    fn a_state_left_out_after_a_kept_round_is_filled_on_that_round() {
        let (s, rounder) = (round_between(1.0), round_between(3.0));
        let (rebuilt, saved) = (volume_of(&s, "Body1"), volume_of(&rounder, "Body1"));
        assert!((rebuilt - saved).abs() > 1.0, "{rebuilt} against {saved}");
        let mut differs = s.model.saved(&s.doc).unwrap();
        differs.bodies = rounder.model.saved(&rounder.doc).unwrap().bodies;
        // That build's own fingerprints: none of them this build's.
        for f in differs.records["features"].as_array_mut().unwrap() {
            let fp = u64::from_str_radix(f["fingerprint"].as_str().unwrap(), 16).unwrap();
            f["fingerprint"] = json!(format!("{:016x}", !fp));
        }
        let at = |name: &str| s.doc.feature_index(s.doc.find_feature(name).unwrap().id).unwrap();
        {
            let records = differs.records["features"].as_array_mut().unwrap();
            for name in ["First", "Second"] {
                assert!(records[at(name)].as_object_mut().unwrap().remove("state").is_some(), "{name}'s state left out");
            }
            assert!(records.last().unwrap().get("state").is_some(), "the final state kept");
        }
        let dir = tempfile::tempdir().unwrap();
        let path = super::super::open_kept_tests::with_stale_model(dir.path(), "between.sc", &s.doc, &differs);
        let mut opened = window();
        run(&mut opened, "doc.open", json!({"path": path}));
        assert!((volume_of(&opened, "Body1") - saved).abs() < 1e-6, "shown as saved");
        let second = opened.model.result(s.doc.find_feature("Second").unwrap().id).unwrap();
        let body1 = second.state.bodies.iter().find(|b| b.name == "Body1").unwrap();
        assert!((solidcraft_kernel::measure(&body1.body).unwrap().volume - saved).abs() < 1e-6, "Second filled on the kept round");
        run(&mut opened, "timeline.rollback", json!({"position": at("Last")}));
        assert!((volume_of(&opened, "Body1") - saved).abs() < 1e-6, "rolled back to Second, the round as saved");
        run(&mut opened, "timeline.rollback", json!({"position": "end"}));
        assert!((volume_of(&opened, "Body1") - saved).abs() < 1e-6, "rolled forward, the round as saved");
    }

    /// `path` with its document replaced by `doc`'s, its model cache left as it was: a file
    /// whose document another tool changed after its model was saved.
    fn with_document_of(path: &std::path::Path, doc: &solidcraft_doc::Document) {
        use std::io::{Read as _, Write as _};
        let entry = |bytes: &[u8], name: &str| {
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
            let mut data = Vec::new();
            archive.by_name(name).unwrap().read_to_end(&mut data).unwrap();
            data
        };
        let newer = solidcraft_io::write_design_container_with_cache(doc, solidcraft_io::DesignCompression::Fast, None, None).unwrap();
        let document = entry(&newer, "document.json");
        let old = std::fs::read(path).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&old)).unwrap();
        let mut out = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        for i in 0..archive.len() {
            let mut e = archive.by_index(i).unwrap();
            let name = e.name().unwrap().to_string();
            let mut data = Vec::new();
            e.read_to_end(&mut data).unwrap();
            if name == "document.json" {
                assert_ne!(data, document, "the document changed");
                data.clone_from(&document);
            }
            zip.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
            zip.write_all(&data).unwrap();
        }
        zip.finish().unwrap();
        std::fs::write(path, out.into_inner()).unwrap();
    }

    /// What makes the fill take another build's kept results for this document: the file's
    /// model cache names the digest of the document it was computed for, and a cache for any
    /// other document is not read at all (`standing` in io's `native_cache.rs`). A file whose
    /// document changed after its model was saved (one value: Edge's radius, 3 then 1), its
    /// model thinned and fingerprinted by another build, opens as this document evaluates: the
    /// old round is never shown, and there is no rebuild beside the window to compare.
    #[test]
    fn another_builds_model_of_an_older_document_is_not_taken() {
        let (s, older) = (round_between(1.0), round_between(3.0));
        let (now, then) = (volume_of(&s, "Body1"), volume_of(&older, "Body1"));
        assert!((now - then).abs() > 1.0, "{now} against {then}");
        let mut saved = older.model.saved(&older.doc).unwrap();
        let at = |name: &str| s.doc.feature_index(s.doc.find_feature(name).unwrap().id).unwrap();
        for (i, f) in saved.records["features"].as_array_mut().unwrap().iter_mut().enumerate() {
            let fp = u64::from_str_radix(f["fingerprint"].as_str().unwrap(), 16).unwrap();
            f["fingerprint"] = json!(format!("{:016x}", !fp));
            if i == at("First") || i == at("Second") {
                assert!(f.as_object_mut().unwrap().remove("state").is_some());
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = super::super::open_kept_tests::with_stale_model(dir.path(), "older.sc", &older.doc, &saved);
        let mut opened = window();
        run(&mut opened, "doc.open", json!({"path": path.clone()}));
        assert!(opened.rechecking(), "the control: the file's own document takes its model");
        assert!((volume_of(&opened, "Body1") - then).abs() < 1e-6, "the control: shown as saved");
        with_document_of(&path, &s.doc);
        let mut opened = window();
        run(&mut opened, "doc.open", json!({"path": path}));
        assert!(!opened.rechecking(), "no model of another document is taken");
        assert!(opened.model.recomputed > 0, "evaluated");
        assert!((volume_of(&opened, "Body1") - now).abs() < 1e-6, "this document's round, not the old one");
    }
}
