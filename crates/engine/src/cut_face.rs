//! The cut faces a Section Analysis shows, as something to pick (#6620). A cut face is no face of
//! its body: it is one connected region of the section's plane inside the body, found on the
//! body's exact faces and kept to what the section's other planes keep
//! ([`solidcraft_kernel::plane_section_regions_within`]). [`Sel::CutFace`] names it by its body,
//! the section's plane and the picked point; what it is measured and drawn as is a flat sheet of
//! that region. An edge ([`Sel::CutEdge`]) and a corner ([`Sel::CutVertex`]) of one are named the
//! same way, and are the sheet's own.
//!
//! Cutting a body can take a while, so the answer is kept (shared by the session's copies) and
//! the window asks for it on another thread: [`Session::cut_face_ready`] never cuts,
//! [`Session::cut_face_work`] is what the other thread runs.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use cad_values::{Plane, Vec2, Vec3};
use solidcraft_doc::{Document, ModelBody, ModelState, kernel_stamp::RunsOn};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{
    self as kernel, Body,
    api::record::{Loop2, Region2, Seg2},
};

use crate::{SectionPlane, SectionScopes, SectionState, Sel, Session, section_cuts, section_for_body};

/// How closely a section's curves must meet to close a loop (mm), as `inspect.section.measure`.
pub(crate) const SECTION_JOIN: f64 = 1e-6;
/// How far off the section's plane a picked point may be (mm).
const ON_PLANE: f64 = 0.01;
/// Why a design keeps no cut face.
pub(crate) const NOT_KEPT: &str = "a cut face goes with the section on show, which is not saved with the design";
/// How many bodies' cuts are kept, besides those of the picked cut faces.
const KEPT: usize = 24;

/// One connected cut face: an exact region of the section's plane.
#[derive(Debug)]
pub struct CutFace {
    /// The plane it lies in, its normal towards the side the section hides.
    pub plane: Plane,
    region: Region2,
    /// The cut it is a face of, and which one there.
    cut: Arc<Cut>,
    index: usize,
    sheet: OnceLock<Result<ModelBody, String>>,
}

impl CutFace {
    /// The face as a flat sheet body, made the first time it is asked for.
    pub fn sheet(&self) -> Result<&ModelBody, String> {
        self.sheet
            .get_or_init(|| {
                let body = kernel::patch_region(&self.plane, &self.region).map_err(|e| e.to_string())?;
                Ok(ModelBody::new(String::new(), body, self.cut.feature))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Whether both are one cut face, also when its cut was let go of and made again between them.
    pub(crate) fn same(&self, other: &CutFace) -> bool {
        self.index == other.index && self.cut.same(&other.cut)
    }

    /// The sheet, once it is made.
    pub fn sheet_ready(&self) -> Option<&ModelBody> {
        self.sheet.get()?.as_ref().ok()
    }

    /// Whether `p` lies inside the face; not decided on its border.
    fn holds(&self, p: Vec2) -> bool {
        let inside = |lp: &Loop2| kernel::affine::loop_holds(lp, p) == Some(true);
        inside(&self.region.outer) && !self.region.holes.iter().any(inside)
    }

    /// How far `p` is from the face's border (mm), when that is no more than `reach`. The kernel
    /// measures it on the border's own curves, and only on the pieces that may come so near.
    fn border_within(&self, p: Vec2, reach: f64) -> Option<f64> {
        let segs = self.region.loops().flat_map(|lp| &lp.segs);
        let beside = segs.filter(|seg| kernel::curves::seg_ctrl_aabb_dist2(seg, p) <= reach * reach);
        let far = beside.filter_map(|seg| kernel::affine::segment_distance(seg, p).or_else(|| self.curve_distance(seg, p)));
        far.filter(|d| *d <= reach).min_by(f64::total_cmp)
    }

    /// How far `p` is from a free-form piece of the border (mm).
    fn curve_distance(&self, seg: &Seg2, p: Vec2) -> Option<f64> {
        let curve = kernel::curves::seg_curve(seg, &self.plane).ok()??;
        let at = self.plane.to_world(p);
        kernel::curves::closest_point(&curve, [at.x, at.y, at.z], SECTION_JOIN).ok()?.map(|found| found.distance)
    }

    /// The face's corners, in the world: where one piece of its border ends and the next begins.
    /// A border that is one circle has none.
    pub fn corners(&self) -> impl Iterator<Item = Vec3> + '_ {
        let cornered = self.region.loops().filter(|lp| kernel::affine::loop_circle(lp).is_none());
        cornered.flat_map(|lp| &lp.segs).map(|seg| self.plane.to_world(kernel::affine::segment_point(seg, 0.0)))
    }

    /// The corner nearest `p`, and how far it is (mm).
    fn corner_at(&self, p: Vec3) -> Option<(Vec3, f64)> {
        nearest(self.corners().map(|c| (c, c.dist(p))))
    }

    /// The point of the sheet's edge `edge` nearest the line from `a` to `b`, on the exact curve.
    pub fn edge_beside(&self, edge: usize, a: Vec3, b: Vec3) -> Option<Vec3> {
        let sheet = &self.sheet().ok()?.body;
        kernel::segment_closest(a, b, sheet, kernel::Members::Edges(&[edge])).ok()?.map(|found| found.to)
    }

    /// The edge of the face's sheet nearest `p`, and how far it is (mm).
    pub fn edge_at(&self, p: Vec3) -> Option<(usize, f64)> {
        let sheet = &self.sheet().ok()?.body;
        let off = |i: usize| kernel::point_closest(p, sheet, kernel::Members::Edges(&[i])).ok().flatten().map(|found| (i, found.distance));
        nearest((0..sheet.edge_count()).filter_map(off))
    }
}

/// The least far of `found`, each with how far it is.
fn nearest<T>(found: impl Iterator<Item = (T, f64)>) -> Option<(T, f64)> {
    found.min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Which part of a cut face a pick names.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Face,
    Edge,
    Corner,
}

/// What a body's cut faces in one plane of the section are found from.
#[derive(Clone, Debug)]
struct Cut {
    /// The body's name: two placements of a part in one place share their shape, and each has cut
    /// faces of its own.
    name: String,
    body: Body,
    feature: u64,
    /// The plane they lie in.
    at: SectionPlane,
    /// The section's other planes, which hide parts of them.
    others: Vec<SectionPlane>,
}

impl Cut {
    fn same(&self, other: &Cut) -> bool {
        self.name == other.name
            && self.at == other.at
            && self.others == other.others
            && self.feature == other.feature
            && self.body.same_shape(&other.body)
    }

    /// Every cut face, or why the body has none that can be found exactly.
    fn faces(&self) -> Result<Vec<Arc<CutFace>>, String> {
        let plane = Plane::from_normal(self.at.origin, self.at.normal)
            .filter(|p| p.origin.is_finite() && p.x.is_finite() && p.y.is_finite())
            .ok_or("the section's plane must be finite")?;
        let others: Vec<(Vec3, Vec3)> = self.others.iter().map(|c| (c.origin, c.normal)).collect();
        let regions = kernel::plane_section_regions_within(&self.body, &plane, &others, SECTION_JOIN).map_err(|e| e.to_string())?;
        let cut = Arc::new(self.clone());
        let face = |(index, region)| Arc::new(CutFace { plane, region, cut: cut.clone(), index, sheet: OnceLock::new() });
        Ok(regions.into_iter().enumerate().map(face).collect())
    }
}

type Faces = Arc<OnceLock<Result<Vec<Arc<CutFace>>, String>>>;

/// The cuts last asked for, newest last; the session's copies share them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Cache {
    cuts: Arc<Mutex<Vec<(Cut, Faces)>>>,
    /// How many picks have their cuts here, besides the last [`KEPT`] asked for
    /// ([`Session::keep_cut_faces`]).
    picked: Arc<AtomicUsize>,
}

impl Cache {
    /// The place of `cut`'s answer, made (empty) when `make`.
    fn slot(&self, cut: &Cut, make: bool) -> Option<Faces> {
        let mut kept = self.cuts.lock().ok()?;
        if let Some(i) = kept.iter().position(|(c, _)| c.same(cut)) {
            let entry = kept.remove(i);
            let faces = entry.1.clone();
            kept.push(entry);
            return Some(faces);
        }
        if !make {
            return None;
        }
        let room = KEPT.saturating_add(self.picked.load(Ordering::Relaxed));
        let over = (kept.len() + 1).saturating_sub(room).min(kept.len());
        kept.drain(..over);
        let faces = Faces::default();
        kept.push((cut.clone(), faces.clone()));
        Some(faces)
    }
}

/// Finding one picked cut face, to be run on any thread ([`CutFaceWork::run`]).
#[derive(Clone, Debug)]
pub struct CutFaceWork {
    cut: Cut,
    point: Vec3,
    part: Part,
    cache: Cache,
    /// The design's kernel, for the sheet: the window runs this on a thread of its own.
    runs_on: RunsOn,
}

impl CutFaceWork {
    /// Cut the body, unless that is done, and give the face under the picked point with its
    /// sheet made. An error says why there is none, as a sentence.
    pub fn run(&self) -> Result<Arc<CutFace>, String> {
        self.runs_on.run(|| self.find())
    }

    fn find(&self) -> Result<Arc<CutFace>, String> {
        let slot = self.cache.slot(&self.cut, true);
        let faces = match &slot {
            Some(slot) => slot.get_or_init(|| self.cut.faces()).clone(),
            None => self.cut.faces(),
        };
        let faces = faces.map_err(|e| format!("the cut face of `{}` can't be found: {e}", self.cut.name))?;
        let face = self.pick(&faces).ok_or_else(|| self.nothing_there())?;
        face.sheet()?;
        Ok(face)
    }

    /// The face when it is found already; an error when it is known that there is none.
    fn ready(&self) -> Option<Result<Arc<CutFace>, String>> {
        let slot = self.cache.slot(&self.cut, false)?;
        Some(match slot.get()? {
            Err(e) => Err(e.clone()),
            Ok(faces) => match self.pick(faces) {
                Some(face) => face.sheet.get()?.as_ref().map(|_| face.clone()).map_err(Clone::clone),
                None => Err(self.nothing_there()),
            },
        })
    }

    fn nothing_there(&self) -> String {
        let body = &self.cut.name;
        match self.part {
            Part::Face => format!("the section doesn't cut `{body}` at the picked point"),
            Part::Edge => format!("no cut face of `{body}` has an edge at the picked point"),
            Part::Corner => format!("no cut face of `{body}` has a corner at the picked point"),
        }
    }

    /// How far beside a border a pick still means it (mm): a cut is drawn from the display mesh,
    /// whose straight pieces run a little off a curved border.
    fn beside(&self) -> f64 {
        self.cut.body.size() * 0.005 + 1e-3
    }

    /// The face that holds the picked point, else the one whose border it is beside. For an edge
    /// or a corner, the face it is on.
    fn pick(&self, faces: &[Arc<CutFace>]) -> Option<Arc<CutFace>> {
        let at = |f: &Arc<CutFace>| f.plane.to_local(self.point);
        let off = |f: &Arc<CutFace>| match self.part {
            Part::Face | Part::Edge => f.border_within(at(f), self.beside()),
            Part::Corner => f.corner_at(self.point).map(|(_, d)| d).filter(|d| *d <= self.beside()),
        };
        let holding = faces.iter().find(|f| self.part == Part::Face && f.holds(at(f)));
        let beside = || nearest(faces.iter().filter_map(|f| Some((f, off(f)?)))).map(|(f, _)| f);
        holding.or_else(beside).cloned()
    }
}

/// The section's planes a cut face picked at `point` on plane `id` lies between: the plane it is
/// in (for a slice, the wall the point is on) and the others.
fn planes_at(cuts: &[SectionPlane], id: u64, point: Vec3) -> Result<(SectionPlane, Vec<SectionPlane>), String> {
    let at = |v: Vec3| [v.x, v.y, v.z];
    let off = |c: &SectionPlane| kernel::affine::distance_along(at(c.origin), at(c.normal), at(point)).abs();
    let found = cuts.iter().enumerate().filter(|(_, c)| c.id == id).min_by(|(_, a), (_, b)| off(a).total_cmp(&off(b)));
    let Some((i, plane)) = found else { return Err(format!("the section on show has no plane {id}")) };
    if !point.is_finite() || off(plane) > ON_PLANE {
        return Err(format!("the point isn't on the section's plane {id}"));
    }
    let others: Vec<SectionPlane> = cuts.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, c)| *c).collect();
    if others.iter().any(|c| !c.keeps(point, ON_PLANE)) {
        return Err("another plane of the section hides the point".into());
    }
    Ok((*plane, others))
}

/// Whether the pick `sel` of a cut is let go as the section's half-spaces go from `before` to
/// `now`, which cut the bodies `scopes` says: its plane moved, turned, was hidden or went, or cuts
/// its body no more, or another plane hides the place now. A pick never points at another cut.
pub fn let_go(sel: &Sel, before: &[SectionPlane], now: &[SectionPlane], scopes: &SectionScopes) -> bool {
    let Some((body, plane, point)) = sel.cut() else { return false };
    let walls = |cuts: &[SectionPlane]| cuts.iter().filter(|c| c.id == plane).copied().collect::<Vec<_>>();
    walls(before) != walls(now) || planes_at(&section_for_body(scopes, now, body), plane, point).is_err()
}

impl Session {
    /// Cut where `of` does. A copy ([`Session::scratch`]) has no section, and what is picked of a
    /// cut is found by the section on show.
    pub fn cut_as(&mut self, of: &Session) {
        self.set_section_state(of.section_state());
    }

    /// The work of finding a picked cut face, or the one a picked edge or corner is of
    /// ([`Sel::cut`]). An error says why it can't be one: no such plane on show, no such body, or
    /// a body with no exact inside.
    pub fn cut_face_work(&self, sel: &Sel) -> Result<CutFaceWork, String> {
        let part = match sel {
            Sel::CutEdge { .. } => Part::Edge,
            Sel::CutVertex { .. } => Part::Corner,
            _ => Part::Face,
        };
        let Some((body, plane, point)) = sel.cut() else { return Err("not a cut face".into()) };
        let cuts = self.section_cuts();
        let own = section_for_body(&self.section_scopes, &cuts, body);
        let on_it = |c: &SectionPlane| c.id == plane;
        if cuts.iter().any(on_it) && !own.iter().any(on_it) {
            return Err(format!("the section's plane {plane} doesn't cut `{body}`"));
        }
        let (at, others) = planes_at(&own, plane, point)?;
        let state = self.world_state().map_err(|e| e.to_string())?;
        let b = state.body(body).ok_or_else(|| format!("no body `{body}`"))?;
        if b.body.is_mesh() {
            return Err(format!("`{body}` is a mesh body: its cut has no exact faces"));
        }
        if b.body.is_surface() {
            return Err(format!("`{body}` is an open body: its cut encloses no area"));
        }
        let cut = Cut { name: body.to_string(), body: b.body.clone(), feature: b.feature, at, others };
        Ok(CutFaceWork { cut, point, part, cache: self.cut_faces.clone(), runs_on: self.doc.runs_on.clone() })
    }

    /// A picked cut face, cutting its body when that isn't done yet.
    pub fn cut_face(&self, sel: &Sel) -> Result<Arc<CutFace>, String> {
        self.cut_face_work(sel)?.run()
    }

    /// A picked cut face when it is found already, or why there is none; `None` while nobody has
    /// asked for it ([`Session::cut_face_work`]). Cuts nothing, so the window can ask each frame.
    pub fn cut_face_ready(&self, sel: &Sel) -> Option<Result<Arc<CutFace>, String>> {
        match self.cut_face_work(sel) {
            Ok(work) => work.ready(),
            Err(e) => Some(Err(e)),
        }
    }

    /// Keep the cuts of `picks` picked cut faces at hand, besides the last ones asked for. The
    /// window asks for every pick each frame, so without room for all of them each search would
    /// push out the cut of another pick.
    pub fn keep_cut_faces(&self, picks: usize) {
        self.cut_faces.picked.store(picks, Ordering::Relaxed);
    }

    /// Whether two picks are of one cut face, as far as that is known without cutting. Edges and
    /// corners are the same where they are picked at the same point.
    pub fn same_cut_face(&self, a: &Sel, b: &Sel) -> bool {
        let faces = matches!((a, b), (Sel::CutFace { .. }, Sel::CutFace { .. }));
        a == b || faces && matches!((self.cut_face_ready(a), self.cut_face_ready(b)), (Some(Ok(a)), Some(Ok(b))) if a.same(&b))
    }

    /// The section's plane a cut face of `body` picked at `point` lies in: for a slice, its wall there.
    pub(crate) fn cut_plane_at(&self, body: &str, plane: u64, point: Vec3) -> Option<SectionPlane> {
        planes_at(&section_for_body(&self.section_scopes, &self.section_cuts(), body), plane, point).ok().map(|(at, _)| at)
    }

    /// Drop the picked cut faces the section let go of since `before`, as it was in `design`
    /// ([`let_go`]). A body with a new name is cut as before, and its pick follows the name later.
    pub(crate) fn drop_moved_cut_faces(&mut self, before: &SectionState, design: &Document) {
        if !self.selection.iter().any(|x| x.cut().is_some()) {
            return;
        }
        let (old, new) = (section_cuts(&before.planes, &before.slices), self.section_cuts());
        // A copy a command is computed on has no section ([`Session::scratch`]), and what is picked.
        if old != new || !self.cuts_same_bodies(&before.scopes, design) {
            self.selection.retain(|x| !let_go(x, &old, &new, &self.section_scopes));
        }
    }
}

/// How the sheets that stand for measured cut faces are named: as no body can be.
const STAND_IN: &str = "\u{0}cut face ";

/// Whether `body` is a sheet standing for a cut face. An edge of it was found on the exact curves
/// ([`CutFace::edge_at`]) and is that one, whichever line of its display mesh runs nearest.
pub(crate) fn is_stand_in(body: &str) -> bool {
    body.starts_with(STAND_IN)
}

/// Cut faces among measured items: each stands in the model as a sheet body of its own, picked by
/// its one face, an edge or a vertex, so it is measured as any flat face, edge or vertex is.
pub(crate) struct StandIns {
    state: Arc<ModelState>,
    faces: Vec<Arc<CutFace>>,
}

impl StandIns {
    pub(crate) fn new(state: Arc<ModelState>) -> Self {
        StandIns { state, faces: Vec::new() }
    }

    /// `sel`, or the face, edge or vertex standing for the cut it names.
    pub(crate) fn stand_in(&mut self, s: &Session, sel: Sel) -> Result<Sel, String> {
        let Some((body, _, point)) = sel.cut() else { return Ok(sel) };
        let face = s.cut_face(&sel)?;
        let nothing = |what: &str| format!("the cut face of `{body}` has no {what} there");
        let name = |i: usize| format!("{STAND_IN}{i}");
        let edge = matches!(sel, Sel::CutEdge { .. }).then(|| face.edge_at(point).ok_or_else(|| nothing("edge"))).transpose()?;
        let corner = matches!(sel, Sel::CutVertex { .. }).then(|| face.corner_at(point).ok_or_else(|| nothing("corner"))).transpose()?;
        let at = match self.faces.iter().position(|f| f.same(&face)) {
            Some(at) => at,
            None => {
                let mut sheet = face.sheet()?.clone();
                sheet.name = name(self.faces.len());
                Arc::make_mut(&mut self.state).bodies.push(sheet);
                self.faces.push(face);
                self.faces.len().saturating_sub(1)
            }
        };
        let body = name(at);
        Ok(match (edge, corner) {
            (Some((index, _)), _) => Sel::Edge { body, index, point },
            (_, Some((point, _))) => Sel::Vertex { body, point },
            _ => Sel::Face { body, index: 0, point },
        })
    }

    /// The model with the sheets in it.
    pub(crate) fn world(self) -> Arc<ModelState> {
        self.state
    }
}
