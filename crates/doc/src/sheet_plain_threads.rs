//! Sheet metal reads a modelled thread through a plate as a plain hole at the thread's crest
//! (#24786): the sheet has no thread, so the part converts and its flat shows the hole.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use solidcraft_feature_sheet_metal::Query;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::history::{Change, FaceOrigin, FaceProv, History};
use solidcraft_kernel::{Body, BoolOp, CommonAxis, FaceSurface, PointClass, face_surface};

use crate::ModelBody;
use crate::lineage::{Lineage, Operand};

struct ThreadedHole {
    faces: Vec<usize>,
    origin: Vec3,
    axis: Vec3,
    crest: f64,
    root: f64,
    span: (f64, f64),
    /// How far the plain hole's tool runs past each rim: only just through them.
    past: f64,
}

impl ThreadedHole {
    fn margin(&self) -> f64 {
        (self.span.1 - self.span.0) * 0.25
    }

    /// The volume a kernel boolean or measure may be off by over a cylinder of `radius` about the
    /// hole's axis, just past both rims: ten tolerances over its skin.
    fn slack(&self, radius: f64, tol: f64) -> f64 {
        let length = self.span.1 - self.span.0 + 2.0 * self.past;
        10.0 * tol * 2.0 * std::f64::consts::PI * radius * (length + radius)
    }

    /// The cylinder round the thread that a plain hole may change the body within: a thread's
    /// depth beyond its root.
    fn reach(&self) -> f64 {
        self.root + (self.root - self.crest)
    }

    /// A cylinder of `radius` about the hole's axis, just past both rims.
    fn tool(&self, radius: f64) -> Option<Body> {
        let base = self.origin + self.axis * (self.span.0 - self.past);
        solidcraft_kernel::cylinder(base, self.axis, radius, self.span.1 - self.span.0 + 2.0 * self.past).ok()
    }
}

/// `mb` with each threaded hole through it a plain hole at the thread's crest radius, and the
/// lineage of its faces from `mb`'s; `None` when it has none, or they can't be made plain.
pub(crate) fn plain_threads(mb: &ModelBody) -> Option<(ModelBody, Lineage)> {
    let (body, from) = plain_threaded_holes(&mb.body)?;
    let faces = from
        .iter()
        .map(|k| match k {
            Some(face) => FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face: *face }], change: Change::Modified },
            None => FaceProv { origins: Vec::new(), change: Change::Generated },
        })
        .collect();
    let lineage = Lineage {
        history: History { operands: 1, faces, edges: Vec::new() },
        operands: vec![Arc::new(Operand::Body(mb.name.clone()))],
        tool_edges: Default::default(),
        cap_pieces: Vec::new(),
        pieces: None,
    };
    let mut plain = ModelBody::new(mb.name.clone(), body, mb.feature);
    plain.source_name = mb.source_name.clone();
    plain.source_transform = mb.source_transform.clone();
    plain.component = mb.component;
    plain.transferred = mb.transferred;
    plain.imported = mb.imported.clone();
    plain.sheet = mb.sheet;
    Some((plain, lineage))
}

/// `b` with each modelled thread through it a plain hole at the thread's crest, and for each of
/// its faces the face of `b` it was, from the kernel's history. `None` where `b` has no such
/// thread, the kernel can't heal or cut it, or the result would differ from `b` anywhere but
/// inside the threads (the plain hole would cut into `b`, the result lacks material `b` has, or
/// has some more than a thread's depth beyond a thread's root).
#[doc(hidden)]
pub fn plain_threaded_holes(b: &Body) -> Option<(Body, Vec<Option<usize>>)> {
    if b.is_mesh() {
        return None;
    }
    let holes = threaded_holes(b);
    if holes.is_empty() {
        return None;
    }
    let tol = b.tolerance();
    let volume = |x: &Body| solidcraft_kernel::measure_mass(x).ok().map(|m| m.volume);
    for h in &holes {
        if let Some(cut) = solidcraft_kernel::boolean(b, &h.tool(h.crest)?, BoolOp::Intersect).ok()?
            && volume(&cut)? > h.slack(h.crest, tol)
        {
            return None;
        }
    }
    let faces: Vec<usize> = holes.iter().flat_map(|h| h.faces.iter().copied()).collect();
    let mut body = solidcraft_kernel::delete_faces(b, &faces).ok()?;
    let mut from: Vec<Option<usize>> = single_origins(&body)?;
    for h in &holes {
        body = solidcraft_kernel::boolean(&body, &h.tool(h.crest)?, BoolOp::Cut).ok()??;
        from = single_origins(&body)?.into_iter().map(|m| m.and_then(|m| from.get(m).copied().flatten())).collect();
    }
    // Material may only be added, and only within each thread's reach.
    let slack: f64 = holes.iter().map(|h| h.slack(h.reach(), tol)).sum();
    if let Some(removed) = solidcraft_kernel::boolean(b, &body, BoolOp::Cut).ok()?
        && volume(&removed)? > slack
    {
        return None;
    }
    let mut added = solidcraft_kernel::boolean(&body, b, BoolOp::Cut).ok()?;
    for h in &holes {
        let Some(left) = added else { break };
        added = solidcraft_kernel::boolean(&left, &h.tool(h.reach())?, BoolOp::Cut).ok()?;
    }
    match added {
        Some(beyond) if volume(&beyond)? > slack => None,
        _ => Some((body, from)),
    }
}

/// For each face of `b`, the face of its last operation's first operand it was, where that is
/// its one origin.
fn single_origins(b: &Body) -> Option<Vec<Option<usize>>> {
    let history = b.history()?;
    Some(
        history
            .faces
            .iter()
            .map(|f| match f.origins.as_slice() {
                [FaceOrigin::Face { operand: 0, face }] => Some(*face),
                _ => None,
            })
            .collect(),
    )
}

/// Each run of faces round a free-form face that are no planes, where it is a threaded hole's
/// wall: cylinders and cones about one axis with free-form flanks winding right round it, between
/// planes square to it at two levels, with no material on the axis between them or just past
/// them.
fn threaded_holes(b: &Body) -> Vec<ThreadedHole> {
    let Ok(record) = b.try_record() else { return Vec::new() };
    let q = Query::new(record);
    let (count, edge_count) = (q.record().faces.len(), q.record().edges.len());
    let kinds: Vec<Option<FaceSurface>> = (0..count).map(|f| face_surface(b, f)).collect();
    if kinds.iter().all(Option::is_some) {
        return Vec::new();
    }
    let mut around: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); count];
    for e in 0..edge_count {
        let faces = q.edge_faces(e);
        for &x in &faces {
            for &y in &faces {
                if x != y && x < count && y < count {
                    around[x].insert(y);
                }
            }
        }
    }
    let plane = |f: usize| matches!(kinds[f], Some(FaceSurface::Plane { .. }));
    let mut seen = BTreeSet::new();
    let mut holes = Vec::new();
    for start in (0..count).filter(|f| kinds[*f].is_none()) {
        if !seen.insert(start) {
            continue;
        }
        let (mut group, mut rims) = (vec![start], BTreeSet::new());
        let mut queue = VecDeque::from([start]);
        while let Some(f) = queue.pop_front() {
            for &g in &around[f] {
                if plane(g) {
                    rims.insert(g);
                } else if seen.insert(g) {
                    group.push(g);
                    queue.push_back(g);
                }
            }
        }
        if let Some(h) = hole_of(b, &kinds, group, &rims) {
            holes.push(h);
        }
    }
    holes
}

/// The widest turn about the axis a thread's flanks may leave empty: they wind right round it.
const FLANK_GAP: f64 = std::f64::consts::FRAC_PI_4;
/// How far a thread's flanks must lean along the axis (`|n · axis|`, about 0.5 for a 60 degree
/// thread); a wall extruded along it does not lean at all.
const FLANK_LEAN: f64 = 0.2;

fn hole_of(b: &Body, kinds: &[Option<FaceSurface>], mut faces: Vec<usize>, rims: &BTreeSet<usize>) -> Option<ThreadedHole> {
    let mut revolved = Vec::new();
    let mut flanks = Vec::new();
    for &f in &faces {
        match kinds[f] {
            Some(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. }) => revolved.push((b, f)),
            None => flanks.push(f),
            Some(_) => return None,
        }
    }
    if revolved.is_empty() {
        return None;
    }
    revolved.extend(rims.iter().map(|r| (b, *r)));
    let CommonAxis::About { origin, axis, .. } = solidcraft_kernel::common_axis(&revolved).ok()? else { return None };
    let (origin, axis) = (Vec3::new(origin[0], origin[1], origin[2]), Vec3::new(axis[0], axis[1], axis[2]));
    // A thread's flanks wind right round the axis and each leans along it; the crest is the
    // nearest they come to it, the root the farthest. A cone or cylinder reaching past them (an
    // entry chamfer, a countersink) is no part of the thread: the hole stays as it is.
    let tol = b.tolerance();
    for &f in &flanks {
        if !(solidcraft_kernel::faces_about_axis(b, &[f], origin, axis).ok()?.lean > FLANK_LEAN) {
            return None;
        }
    }
    let wound = solidcraft_kernel::faces_about_axis(b, &flanks, origin, axis).ok()?;
    let wall = solidcraft_kernel::faces_about_axis(b, &faces, origin, axis).ok()?;
    let (crest, root) = (wound.near, wound.far);
    let allow = 10.0 * tol + 1e-3 * (root - crest);
    if !(wound.gap < FLANK_GAP && crest > tol && root - crest > tol && wall.near > crest - allow && wall.far < root + allow) {
        return None;
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for &r in rims {
        for level in solidcraft_kernel::meeting_levels_on_axis(kinds[r].as_ref()?, origin, axis)? {
            (lo, hi) = (lo.min(level), hi.max(level));
        }
    }
    if !(hi - lo > tol) {
        return None;
    }
    faces.sort_unstable();
    let past = ((hi - lo) * 1e-3).max(10.0 * tol);
    let hole = ThreadedHole { faces, origin, axis, crest, root, span: (lo, hi), past };
    let open = [lo - hole.margin(), 0.5 * (lo + hi), hi + hole.margin()]
        .iter()
        .all(|level| matches!(b.classify_point(origin + axis * *level), Ok(PointClass::Outside)));
    // A hole's thread is cut into material round it; an external thread's root has air beyond it.
    let held = solidcraft_kernel::points_round_axis(origin, axis, 0.5 * (lo + hi), 0.5 * (root + hole.reach()), 4)?
        .into_iter()
        .all(|p| matches!(b.classify_point(p), Ok(PointClass::Inside)));
    (open && held).then_some(hole)
}
