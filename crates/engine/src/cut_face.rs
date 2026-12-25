//! The cut faces a Section Analysis shows, as something to pick (#6620). A cut face is no face of
//! its body: it is one connected region of the section's plane inside the body, found on the
//! body's exact faces ([`solidcraft_kernel::plane_section_regions`]) and kept to what the
//! section's other planes keep. [`Sel::CutFace`] names it by its body, the section's plane and the
//! picked point; what it is measured and drawn as is a flat sheet of that region. Its edges
//! ([`Sel::CutEdge`]) and corners ([`Sel::CutVertex`]) are that sheet's.
//!
//! Cutting a body can take a while, so the answer is kept (shared by the session's copies) and
//! the window asks for it on another thread: [`Session::cut_face_ready`] never cuts,
//! [`Session::cut_face_work`] is what the other thread runs.

use std::sync::{Arc, Mutex, OnceLock};

use cad_values::{Plane, Vec2, Vec3};
use solidcraft_doc::{ModelBody, ModelState};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{
    self as kernel, Body,
    api::record::{Loop2, Region2},
};

use crate::{SectionPlane, SectionState, Sel, Session, section_cuts};

/// How closely a section's curves must meet to close a loop (mm), as `inspect.section.measure`.
pub(crate) const SECTION_JOIN: f64 = 1e-6;
/// How far off the section's plane a picked point may be (mm).
const ON_PLANE: f64 = 0.01;
/// How many bodies' cuts are kept.
const KEPT: usize = 24;

/// One connected cut face: an exact region of the section's plane.
#[derive(Debug)]
pub struct CutFace {
    /// The plane it lies in, its normal towards the side the section hides.
    pub plane: Plane,
    region: Region2,
    feature: u64,
    sheet: OnceLock<Result<ModelBody, String>>,
}

impl CutFace {
    /// The face as a flat sheet body, made the first time it is asked for.
    pub fn sheet(&self) -> Result<&ModelBody, String> {
        self.sheet
            .get_or_init(|| {
                let body = kernel::patch_region(&self.plane, &self.region).map_err(|e| e.to_string())?;
                Ok(ModelBody::new(String::new(), body, self.feature))
            })
            .as_ref()
            .map_err(Clone::clone)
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

    /// How far `p` is from the face's border (mm).
    fn border_distance(&self, p: Vec2) -> f64 {
        let segs = self.region.loops().flat_map(|lp| &lp.segs);
        segs.map(|seg| {
            kernel::affine::segment_distance(seg, p).or_else(|| {
                // A free-form piece: near enough on its own points, for a pick beside it.
                let points: Vec<[f64; 2]> = (0..=64)
                    .map(|i| {
                        let q = kernel::affine::segment_point(seg, f64::from(i) / 64.0);
                        [q.x, q.y]
                    })
                    .collect();
                kernel::points::polyline_2d_closest_point([p.x, p.y], &points).ok().flatten().map(|(d, _)| d)
            })
        })
        .fold(f64::INFINITY, |least, d| least.min(d.unwrap_or(f64::INFINITY)))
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
    body: Body,
    feature: u64,
    /// The plane they lie in.
    at: SectionPlane,
    /// The section's other planes, which hide parts of them.
    others: Vec<SectionPlane>,
}

impl Cut {
    fn same(&self, other: &Cut) -> bool {
        self.at == other.at && self.others == other.others && self.feature == other.feature && self.body.same_shape(&other.body)
    }

    /// Every cut face, or why the body has none that can be found exactly.
    fn faces(&self) -> Result<Vec<Arc<CutFace>>, String> {
        let plane = Plane::from_normal(self.at.origin, self.at.normal)
            .filter(|p| p.origin.is_finite() && p.x.is_finite() && p.y.is_finite())
            .ok_or("the section's plane must be finite")?;
        let regions = kernel::plane_section_regions(&self.body, &plane, SECTION_JOIN).map_err(|e| e.to_string())?;
        let regions = kept_by(&plane, regions, &self.others, &self.body)?;
        Ok(regions.into_iter().map(|region| Arc::new(CutFace { plane, region, feature: self.feature, sheet: OnceLock::new() })).collect())
    }
}

/// The part of `regions`, flat regions of `body`'s size in `plane`, that every one of `others` keeps.
fn kept_by(plane: &Plane, regions: Vec<Region2>, others: &[SectionPlane], body: &Body) -> Result<Vec<Region2>, String> {
    // A square with room for the whole body, cut back along each plane's line in this one.
    let bounds = body.exact_bounds().map_err(|e| e.to_string())?;
    let (middle, reach) = (plane.to_local(bounds.center()), bounds.diagonal() + 1.0);
    let corner = |x: f64, y: f64| Vec2::new(middle.x + x * reach, middle.y + y * reach);
    let mut kept = Loop2::polygon(&[corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)]);
    let mut whole = true;
    for other in others {
        let line = Plane::from_normal(other.origin, other.normal).and_then(|p| kernel::datum::planes_meet(plane, &p).ok());
        if let Some((on, _)) = line {
            let foot = plane.to_local(on);
            kept = cad_geom::plate_layout::clip_half_plane(&kept, foot, plane.to_local(on + other.normal) - foot);
            whole = false;
        } else if !other.keeps(plane.origin, SECTION_JOIN) {
            // A plane beside this one keeps all of it, or nothing.
            return Ok(Vec::new());
        }
    }
    if whole {
        return Ok(regions);
    }
    if kept.segs.is_empty() {
        return Ok(Vec::new());
    }
    let kept = Region2 { outer: kept, holes: Vec::new() };
    let cut = kernel::planar_regions_boolean_with_history(&regions, &[kept], kernel::BoolOp::Intersect, SECTION_JOIN).map_err(|e| e.to_string())?;
    Ok(cut.into_iter().map(|r| r.region).collect())
}

type Faces = Arc<OnceLock<Result<Vec<Arc<CutFace>>, String>>>;

/// The cuts last asked for, newest last; the session's copies share them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Cache(Arc<Mutex<Vec<(Cut, Faces)>>>);

impl Cache {
    /// The place of `cut`'s answer, made (empty) when `make`.
    fn slot(&self, cut: &Cut, make: bool) -> Option<Faces> {
        let mut kept = self.0.lock().ok()?;
        if let Some(i) = kept.iter().position(|(c, _)| c.same(cut)) {
            let entry = kept.remove(i);
            let faces = entry.1.clone();
            kept.push(entry);
            return Some(faces);
        }
        if !make {
            return None;
        }
        if kept.len() >= KEPT {
            kept.remove(0);
        }
        let faces = Faces::default();
        kept.push((cut.clone(), faces.clone()));
        Some(faces)
    }
}

/// Finding one picked cut face, to be run on any thread ([`CutFaceWork::run`]).
#[derive(Clone, Debug)]
pub struct CutFaceWork {
    cut: Cut,
    body: String,
    point: Vec3,
    part: Part,
    cache: Cache,
}

impl CutFaceWork {
    /// Cut the body, unless that is done, and give the face under the picked point with its
    /// sheet made. An error says why there is none, as a sentence.
    pub fn run(&self) -> Result<Arc<CutFace>, String> {
        let slot = self.cache.slot(&self.cut, true);
        let faces = match &slot {
            Some(slot) => slot.get_or_init(|| self.cut.faces()).clone(),
            None => self.cut.faces(),
        };
        let faces = faces.map_err(|e| format!("the cut face of `{}` can't be found: {e}", self.body))?;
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
                Some(face) if face.sheet.get().is_some() => Ok(face),
                Some(_) => return None,
                None => Err(self.nothing_there()),
            },
        })
    }

    fn nothing_there(&self) -> String {
        let Self { body, .. } = self;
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
            Part::Face | Part::Edge => f.border_distance(at(f)),
            Part::Corner => f.corner_at(self.point).map_or(f64::INFINITY, |(_, d)| d),
        };
        let holding = faces.iter().find(|f| self.part == Part::Face && f.holds(at(f)));
        let beside = || nearest(faces.iter().map(|f| (f, off(f)))).filter(|(_, d)| *d <= self.beside()).map(|(f, _)| f);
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
        let (at, others) = planes_at(&self.section_cuts(), plane, point)?;
        let state = self.world_state().map_err(|e| e.to_string())?;
        let b = state.body(body).ok_or_else(|| format!("no body `{body}`"))?;
        if b.body.is_mesh() {
            return Err(format!("`{body}` is a mesh body: its cut has no exact faces"));
        }
        if b.body.is_surface() {
            return Err(format!("`{body}` is an open body: its cut encloses no area"));
        }
        let cut = Cut { body: b.body.clone(), feature: b.feature, at, others };
        Ok(CutFaceWork { cut, body: body.to_string(), point, part, cache: self.cut_faces.clone() })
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

    /// Whether two picks are of one cut face, as far as that is known without cutting. Edges and
    /// corners are the same where they are picked at the same point.
    pub fn same_cut_face(&self, a: &Sel, b: &Sel) -> bool {
        let faces = matches!((a, b), (Sel::CutFace { .. }, Sel::CutFace { .. }));
        a == b || faces && matches!((self.cut_face_ready(a), self.cut_face_ready(b)), (Some(Ok(a)), Some(Ok(b))) if Arc::ptr_eq(&a, &b))
    }

    /// Whether a cut face can be picked at `point` on plane `plane` of the section on show.
    pub(crate) fn check_cut_face(&self, plane: u64, point: Vec3) -> Result<(), String> {
        planes_at(&self.section_cuts(), plane, point).map(|_| ())
    }

    /// The section's plane a cut face picked at `point` lies in: for a slice, its wall there.
    pub(crate) fn cut_plane_at(&self, plane: u64, point: Vec3) -> Option<SectionPlane> {
        planes_at(&self.section_cuts(), plane, point).ok().map(|(at, _)| at)
    }

    /// Drop the picked cut faces whose plane moved, turned, was hidden or went since `before`,
    /// and those another plane hides now: a pick never points at another cut.
    pub(crate) fn drop_moved_cut_faces(&mut self, before: &SectionState) {
        if !self.selection.iter().any(|x| x.cut().is_some()) {
            return;
        }
        let (old, new) = (section_cuts(&before.planes, &before.slices), self.section_cuts());
        let same = |id: u64| old.iter().filter(|c| c.id == id).eq(new.iter().filter(|c| c.id == id));
        self.selection.retain(|x| x.cut().is_none_or(|(_, plane, point)| same(plane) && planes_at(&new, plane, point).is_ok()));
    }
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
        // A name no body can have.
        let name = |i: usize| format!("\u{0}cut face {i}");
        let edge = matches!(sel, Sel::CutEdge { .. }).then(|| face.edge_at(point).ok_or_else(|| nothing("edge"))).transpose()?;
        let corner = matches!(sel, Sel::CutVertex { .. }).then(|| face.corner_at(point).ok_or_else(|| nothing("corner"))).transpose()?;
        let at = match self.faces.iter().position(|f| Arc::ptr_eq(f, &face)) {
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
