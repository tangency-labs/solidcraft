//! Keep pairs only while Align is open. Preview and OK use the same single rigid
//! Move. A bad next pair may show the last valid placement but can never commit it.
use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{self, Dialog, Kind, sels};
use crate::gizmo::{self, Change, Triad};
use crate::tool_form::Field;
use cad_geom::plane_geom::PlaneGeom as _;
use cad_geom::rigid_match::{Free, Placement, Reference, fit, fit_from, holds};
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::Mat;
use solidcraft_engine::kernel::{self, FaceSurface};

#[derive(Clone, Debug)]
struct Moving {
    bodies: Vec<String>,
    paths: Vec<Vec<u64>>,
}

#[derive(Clone, Debug)]
struct Match {
    pair: (Reference, Reference),
    // A bore has a centreline, not a forward end. A datum or a chosen frame does have one.
    geometric_axis: bool,
    /// Where this match put the part, and what it leaves free from there.
    pose: Placement,
    free: Free,
    /// How far the part has gone on since, along and about U, V and W: the dialog's fields.
    slide: [String; 3],
    turn: [String; 3],
}

// Try the chosen directions first. Only a line inferred from two pieces of body geometry
// can face the other way. Try the newest one first, so a second bore takes up the free turn
// without turning the plate over. Every trial checks *all* pairs, including the bore spacing.
// A kept line leaves at most a slide and a turn, so at most three kept lines can be independent.
pub(super) fn with_axis_senses<T>(
    pairs: &mut [(Reference, Reference)],
    axes: &[usize],
    accept: &impl Fn(&[(Reference, Reference)]) -> Option<T>,
) -> Option<T> {
    let Some((&index, rest)) = axes.split_first() else { return accept(pairs) };
    if let Some(result) = with_axis_senses(pairs, rest, accept) {
        return Some(result);
    }
    let (_, target) = pairs.get_mut(index)?;
    *target = target.reversed();
    let result = with_axis_senses(pairs, rest, accept);
    let (_, target) = pairs.get_mut(index)?;
    *target = target.reversed();
    result
}

impl Match {
    fn numbers(&self, app: &SolveApp) -> Result<[[f64; 3]; 2], String> {
        let mut to = [[0.; 3]; 2];
        for (value, (text, free)) in to[0].iter_mut().zip(self.slide.iter().zip(self.free.slides)) {
            if free {
                *value = crate::dialogs_move::len(app, text)?;
            }
        }
        for (value, (text, free)) in to[1].iter_mut().zip(self.turn.iter().zip(self.free.turns)) {
            if free {
                *value = crate::dialogs_move::ang(app, text)?;
            }
        }
        Ok(to)
    }
}

/// The two ways to turn a part over are both open: it turns freely about the one matched direction.
fn turns_over(pairs: &[(Reference, Reference)], pose: &Placement) -> bool {
    pose.turns == 1 && pairs.iter().filter(|(a, _)| !matches!(a, Reference::Point(_))).count() == 1
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Draft {
    kept: Vec<Match>,
    moving: Option<Moving>,
    /// The model the matches were picked on ([`solidcraft_engine::Session::model_revision`]):
    /// hiding or selecting something leaves them valid.
    model_revision: u64,
    flip: bool,
    frame_axis: usize,
    /// Flip match turns the part over about U (0) or V (1).
    about: usize,
    /// The slides and turns, as numbers and as text, when the drag on a handle began.
    drag: Option<([[f64; 3]; 2], [[String; 3]; 2])>,
}

/// Once a match is kept, the two parts can overlap. Let the ray reach the correct
/// side of the next pair even when the other plate is in front of it.
pub(crate) fn skip_body(d: &Dialog, name: &str) -> bool {
    let Some(moving) = d.align_matches.as_ref().and_then(|draft| draft.moving.as_ref()) else { return false };
    matches!(d.active, 1 | 2) && moving.bodies.iter().any(|b| b == name) != (d.active == 1)
}

pub(crate) fn picking_frame(d: &Dialog) -> bool {
    d.align_matches.is_some() && matches!(d.kind, Kind::Align { components: true, .. }) && matches!(d.active, 1 | 2)
}

fn is_frame(sel: &Sel) -> bool {
    matches!(sel, Sel::Occurrence { .. } | Sel::JointOrigin { .. })
}

fn frame_path(app: &SolveApp, sel: &Sel) -> Option<Vec<u64>> {
    let s = &app.session;
    match sel {
        Sel::Occurrence { path } => Some(path.clone()),
        Sel::JointOrigin { name } => {
            let named = s.doc.assembly.origins.iter().find(|o| o.name == *name)?;
            crate::dialogs_assembly::origin_placement(s, &named.origin)
        }
        _ => None,
    }
}

fn frame_world(app: &SolveApp, sel: &Sel) -> Option<Mat> {
    let s = &app.session;
    match sel {
        Sel::Occurrence { path } => Some(s.occurrence_placement(path).ok()?.world),
        Sel::JointOrigin { name } => {
            let named = s.doc.assembly.origins.iter().find(|o| o.name == *name)?;
            s.placed_document().origin_world(&s.model.state(), &named.origin).ok()
        }
        _ => None,
    }
}

const fn xyz([x, y, z, _]: [f64; 4]) -> [f64; 3] {
    [x, y, z]
}

// A frame contributes only the constraint picked on its other side. The
// remaining axes are free for subsequent matches. Two frames meet at the origin.
fn frame_reference(app: &SolveApp, sel: &Sel, other: Option<Reference>, axis: usize) -> Option<Reference> {
    let world = frame_world(app, sel)?;
    let origin = xyz(world[3]);
    let normal = xyz(world[*[2, 0, 1].get(axis)?]);
    Some(match other {
        Some(Reference::Line(..)) => Reference::Line(origin, normal),
        Some(Reference::Plane(..)) => Reference::Plane(origin, normal),
        _ => Reference::Point(origin),
    })
}

fn pair(app: &SolveApp, d: &Dialog, a: &Sel, b: &Sel, axis: usize) -> Option<(Reference, Reference)> {
    if !is_frame(a) && !is_frame(b) {
        return reference(app, d, a).zip(reference(app, d, b));
    }
    if !matches!(d.kind, Kind::Align { components: true, .. }) {
        return None;
    }
    if is_frame(a) {
        let to = if is_frame(b) { frame_reference(app, b, None, axis)? } else { reference(app, d, b)? };
        Some((frame_reference(app, a, Some(to), axis)?, to))
    } else {
        let from = reference(app, d, a)?;
        Some((from, frame_reference(app, b, Some(from), axis)?))
    }
}

fn body(sel: &Sel) -> Option<&str> {
    match sel {
        Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } if !body.is_empty() => Some(body),
        _ => None,
    }
}

fn moving(app: &SolveApp, d: &Dialog, from: &Sel) -> Result<Moving, String> {
    let s = &app.session;
    if matches!(d.kind, Kind::Align { components: true, .. }) {
        let paths = if sels(d, 0).is_empty() && is_frame(from) {
            vec![frame_path(app, from).filter(|p| !p.is_empty()).ok_or(tr!("align.free_part"))?]
        } else {
            dialogs::align_components(app, d)?
        };
        let Some((first, rest)) = paths.split_first() else { return Err(tr!("align.free_part").to_owned()) };
        for path in &paths {
            // Moving a parent and its child would carry the child twice. A shared
            // child would move inside every instance of its parent.
            if paths.iter().any(|other| other.len() < path.len() && path.starts_with(other))
                || s.occurrence_shared(path)
                || !s.drag_group(path).is_ok_and(|group| group.len() == 1)
            {
                return Err(tr!("align.free_part").to_owned());
            }
        }
        let bodies = crate::occurrence_drag::moving_bodies(app, first, rest);
        return Ok(Moving { bodies, paths });
    }
    let st = crate::open_meshing::session_world(s);
    let mut bodies = dialogs::resolve_sel_body_names(&s.doc, &st, sels(d, 0));
    if sels(d, 0).is_empty()
        && let Some(name) = body(from)
    {
        bodies.push(name.to_owned());
    }
    if bodies.is_empty() {
        return Err(tr!("align.choose_moving").to_owned());
    }
    let welded = s.doc.welded_to(&bodies);
    bodies.extend(welded.into_iter().filter(|(name, _)| st.body(name).is_some()).map(|(name, _)| name));
    Ok(Moving { bodies, paths: Vec::new() })
}

impl Moving {
    /// The angle by which a match may miss its direction, for a part of this size.
    fn lean(&self, app: &SolveApp) -> f64 {
        let st = crate::open_meshing::session_world(&app.session);
        let boxes = self.bodies.iter().filter_map(|name| st.body(name)?.body.exact_bounds().ok());
        let size = boxes.reduce(|a, b| a.union(&b)).map_or(0., |b| b.diagonal());
        if size > 0. { LEAN_MM / size } else { 0. }
    }

    // Match ownership at the placement where the feature is actually shown.
    // Two copies share a construction feature id, but only one may be moving.
    fn contains(&self, app: &SolveApp, sel: &Sel) -> Option<bool> {
        let session = &app.session;
        let carries = |at: &[u64]| self.paths.iter().any(|path| at.starts_with(path));
        let feature = match sel {
            Sel::Occurrence { .. } | Sel::JointOrigin { .. } => return Some(carries(&frame_path(app, sel)?)),
            Sel::Plane { name, feature } | Sel::Axis { name, feature } | Sel::ConstructionPoint { name, feature } => {
                if feature.is_none()
                    && !self.paths.is_empty()
                    && let Some(datum) = solidcraft_engine::origins::datum(name)
                {
                    return Some(carries(&datum.path));
                }
                let state = session.model.state();
                let c = state.construct.iter().find(|c| feature.map_or(c.name == *name, |id| c.feature == id))?;
                if self.paths.is_empty() {
                    // A body Move carries constructions built solely on moved bodies.
                    return (!c.bodies.is_empty() && c.bodies.iter().all(|body| self.bodies.contains(body))).then_some(true);
                }
                c.feature
            }
            Sel::PlacedSketchPoint { path, .. } if !self.paths.is_empty() => return Some(carries(path)),
            Sel::SketchCurve { .. } if !self.paths.is_empty() => dialogs::picks_sketch(app, std::slice::from_ref(sel), None)?,
            Sel::ExternalSketchPoint { sketch, .. } if !self.paths.is_empty() => *sketch,
            Sel::SketchPoint { id } if !self.paths.is_empty() => id.split_once(':')?.0.parse().ok()?,
            _ => return body(sel).map(|name| self.bodies.iter().any(|b| b == name)),
        };
        let component = session.doc.feature(feature)?.component;
        Some(carries(&session.feature_path(component)))
    }
}

// Entity indices and saved points address the unchanged model. The viewport
// takes a snap on the moved preview back to that model at pick time.
fn reference(app: &SolveApp, d: &Dialog, sel: &Sel) -> Option<Reference> {
    let s = &app.session;
    match sel {
        Sel::Plane { name, feature } => {
            let p = dialogs::plane_of_pick(s, name, *feature)?;
            Some(Reference::Plane(p.origin.into(), p.normal().into()))
        }
        Sel::Axis { .. } | Sel::SketchCurve { .. } => {
            let (origin, dir) = dialogs::picked_axis(app, sel)?;
            Some(Reference::Line(origin.into(), dir.into()))
        }
        Sel::Edge { body, index, .. } | Sel::Face { body, index, .. } => {
            let st = crate::open_meshing::session_world(s);
            let owner = st.body(body)?;
            let b = &owner.body;
            let middle = matches!(sel, Sel::Face { .. }).then(|| solidcraft_engine::doc::face_anchor::face_centroid(owner, &[*index])).flatten();
            kernel::guard("Align reference", || {
                Ok(if matches!(sel, Sel::Edge { .. }) {
                    b.edge_line(*index)
                        .map(|e| line(e.start, e.direction))
                        .or_else(|| kernel::edge_circle(b, *index).map(|c| line(c.center, *c.axis)))
                } else {
                    face_reference(b, *index)
                })
            })
            .ok()
            .flatten()
            // A face turns about its middle, not about the point its surface happens to be kept with.
            .map(|r| middle.map_or(r, |middle| r.through(middle.into())))
        }
        _ => crate::dialogs_move::sel_point(app, d, Some(sel)).map(|p| Reference::Point(p.into())),
    }
}

fn line(p: Vec3, v: Vec3) -> Reference {
    Reference::Line(p.into(), solidcraft_engine::doc::construct::canonical_dir(v).into())
}

/// What face `index` of `b` is matched by: its plane, axis or centre. A face of an imported part can
/// be kept as a B-spline and still be flat: the kernel tells that exactly.
pub(crate) fn face_reference(b: &kernel::Body, index: usize) -> Option<Reference> {
    match kernel::face_surface(b, index) {
        Some(FaceSurface::Plane { point, normal }) => Some(Reference::Plane(point.into(), (*normal).into())),
        Some(FaceSurface::Cylinder { origin, axis, .. }) => Some(line(origin, *axis)),
        Some(FaceSurface::Cone { apex, axis, .. }) => Some(line(apex, *axis)),
        Some(FaceSurface::Torus { center, axis, .. }) => Some(line(center, *axis)),
        Some(FaceSurface::Sphere { center, .. }) => Some(Reference::Point(center.into())),
        _ => b.planar_face(index).map(|plane| Reference::Plane(plane.origin.into(), plane.normal().into())),
    }
}

fn label(r: Reference) -> &'static str {
    match r {
        Reference::Point(_) => tr!("align.point_pair"),
        Reference::Line(..) => tr!("align.axis_pair"),
        Reference::Plane(..) => tr!("align.plane_pair"),
    }
}

const TOLERANCE_MM: f64 = 1e-7;

/// How far a part may stand off a matched direction from end to end. Faces of an imported part
/// are square only to the digits its file has.
const LEAN_MM: f64 = 1e-3;

impl Draft {
    pub(crate) fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    pub(crate) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    fn geometric_axes(&self) -> Vec<usize> {
        self.kept.iter().enumerate().filter_map(|(i, m)| m.geometric_axis.then_some(i)).collect()
    }

    /// Where the kept matches and the motion since the last one put the part.
    fn current(&self, app: &SolveApp) -> Result<Option<Mat>, String> {
        let Some(last) = self.kept.last() else { return Ok(None) };
        let [slide, turn] = last.numbers(app)?;
        let mut pairs: Vec<_> = self.kept.iter().map(|m| m.pair).collect();
        let lean = self.moving.as_ref().map_or(0., |m| m.lean(app));
        last.free
            .moved(&last.pose.matrix, slide, turn)
            .filter(|pose| with_axis_senses(&mut pairs, &self.geometric_axes(), &|p| holds(pose, p, TOLERANCE_MM, lean).then_some(())).is_some())
            .map(Some)
            .ok_or_else(|| tr!("align.breaks_match").to_owned())
    }

    /// The last match, when its free motions can be used: nothing is picked for the next one.
    fn at_rest(&self, app: &SolveApp, d: &Dialog) -> Option<&Match> {
        self.kept.last().filter(|_| d.editing.is_none() && sels(d, 1).is_empty() && sels(d, 2).is_empty() && !self.stale(app))
    }

    fn stale(&self, app: &SolveApp) -> bool {
        !self.kept.is_empty() && self.model_revision != app.session.model_revision()
    }

    fn candidate(&self, app: &SolveApp, d: &Dialog) -> Result<(Moving, Match), String> {
        let (Some(a), Some(b)) = (sels(d, 1).first(), sels(d, 2).first()) else {
            return Err(tr!("align.pick_pair").to_owned());
        };
        let objects = match &self.moving {
            Some(m) => m.clone(),
            None => moving(app, d, a)?,
        };
        // A missing frame path cannot establish which side owns the pick.
        if !objects.contains(app, a).unwrap_or(!is_frame(a)) || objects.contains(app, b).unwrap_or(is_frame(b)) {
            return Err(tr!("align.wrong_side").to_owned());
        }
        let Some((from, mut to)) = pair(app, d, a, b, self.frame_axis) else {
            return Err(tr!("align.pick_pair").to_owned());
        };
        if std::mem::discriminant(&from) != std::mem::discriminant(&to) {
            return Err(tr!("align.like_pair").to_owned());
        }
        // Face normals oppose one another on seating. Axis directions agree.
        if self.flip != matches!(to, Reference::Plane(..)) {
            to = to.reversed();
        }
        let mut pairs: Vec<_> = self.kept.iter().map(|m| m.pair).collect();
        let geometric_axis = matches!(from, Reference::Line(..)) && body(a).is_some() && body(b).is_some();
        let mut axes = self.geometric_axes();
        if geometric_axis && !self.flip {
            axes.push(pairs.len());
        }
        pairs.push((from, to));
        // The part's own X and Y give U: those of a picked frame or a component, else the model's.
        let own = if is_frame(a) {
            frame_world(app, a)
        } else {
            objects.paths.first().and_then(|p| frame_world(app, &Sel::Occurrence { path: p.clone() }))
        }
        .unwrap_or(solidcraft_engine::doc::IDENTITY);
        let start = self.current(app)?.unwrap_or(solidcraft_engine::doc::IDENTITY);
        let lean = objects.lean(app);
        let (pose, free) =
            with_axis_senses(&mut pairs, &axes, &|p| fit_from(&start, p, [xyz(own[0]), xyz(own[1])], TOLERANCE_MM, lean)).ok_or_else(|| {
                // Find the earliest prefix the new pair contradicts. Each accepted
                // match removes a freedom, so at most six prefixes are possible.
                let mut prefix = vec![(from, to)];
                let mut allowed = Vec::new();
                if geometric_axis && !self.flip {
                    allowed.push(0);
                }
                let conflict = self.kept.iter().position(|m| {
                    if m.geometric_axis {
                        allowed.push(prefix.len());
                    }
                    prefix.push(m.pair);
                    with_axis_senses(&mut prefix, &allowed, &|p| fit(p, TOLERANCE_MM, lean)).is_none()
                });
                match conflict {
                    Some(i) => tr!("align.conflict", number = &(i + 1).to_string()),
                    None => tr!("align.pick_pair").to_owned(),
                }
            })?;
        if self.kept.last().is_some_and(|m| (m.pose.turns, m.pose.slides) == (pose.turns, pose.slides)) {
            return Err(tr!("align.redundant").to_owned());
        }
        let zero = |text: String| std::array::from_fn(|_| text.clone());
        let slide = zero(crate::length_input::model(&app.session.doc, 0.));
        Ok((objects, Match { pair: (from, to), geometric_axis, pose, free, slide, turn: zero(crate::dialogs_move::deg(0.)) }))
    }

    // Rebuild every affected prefix so Undo restores the inverted direction.
    // Refuse the entire change if even one later match would break. The part turns over where it
    // is: about U or V while it still turns freely, else the one way the other matches leave.
    fn reversed(&self, app: &SolveApp, index: usize) -> Option<Vec<Match>> {
        let lean = self.moving.as_ref()?.lean(app);
        let mut kept = self.kept.clone();
        let m = kept.get_mut(index)?;
        if matches!(m.pair.0, Reference::Point(_)) {
            return None;
        }
        // A later face can have turned a bore over. Flip the direction on screen,
        // which need not be the canonical direction stored at the first pick.
        if !m.geometric_axis || holds(&self.kept.last()?.pose.matrix, &[m.pair], TOLERANCE_MM, lean) {
            m.pair.1 = m.pair.1.reversed();
        }
        let mut pairs = Vec::new();
        let mut axes = Vec::new();
        for (i, m) in kept.iter_mut().enumerate() {
            if m.geometric_axis && i != index {
                axes.push(i);
            }
            pairs.push(m.pair);
            if i < index {
                continue;
            }
            if turns_over(&pairs, &m.pose) && !holds(&m.pose.matrix, &pairs, TOLERANCE_MM, lean) {
                m.pose.matrix = m.free.turned_over(&m.pose.matrix, self.about)?;
                // Turned over, the part has gone round W the other way.
                let [.., angle] = m.numbers(app).ok()?[1];
                if angle != 0.
                    && let Some(text) = m.turn.last_mut()
                {
                    *text = crate::dialogs_move::deg(-angle);
                }
            } else {
                let (pose, free) =
                    with_axis_senses(&mut pairs, &axes, &|p| fit_from(&m.pose.matrix, p, [[1., 0., 0.], [0., 1., 0.]], TOLERANCE_MM, lean))?;
                m.pose = pose;
                // The handles go along with the part. U, V and W keep their directions.
                m.free.centre = free.centre;
            }
            with_axis_senses(&mut pairs, &axes, &|p| holds(&m.pose.matrix, p, TOLERANCE_MM, lean).then_some(()))?;
        }
        Some(kept)
    }

    fn placement(&self, app: &SolveApp, d: &Dialog, preview: bool) -> Result<(Moving, Mat), String> {
        if self.stale(app) {
            return Err(tr!("align.changed").to_owned());
        }
        let retained = self.moving.clone().zip(self.current(app)?);
        if sels(d, 1).is_empty()
            && sels(d, 2).is_empty()
            && let Some(last) = retained
        {
            return Ok(last);
        }
        match self.candidate(app, d) {
            Ok((moving, m)) => Ok((moving, m.pose.matrix)),
            Err(e) if preview => retained.ok_or(e),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn commands(&self, app: &SolveApp, d: &Dialog, preview: bool) -> Result<Vec<(String, Value)>, String> {
        let (mut moving, m) = self.placement(app, d, preview)?;
        let matrix = crate::dialogs_move::matrix_rows(&m);
        // As with Move, preview all the visible bodies with a single command. On OK move the
        // actual placements as one dialog transaction, leaving their definitions alone.
        if preview {
            moving.bodies.retain(|name| app.body_visible(name));
            if moving.bodies.is_empty() {
                return Ok(Vec::new());
            }
        } else if !moving.paths.is_empty() {
            return moving
                .paths
                .iter()
                .map(|path| {
                    let occurrence = path.last().ok_or_else(|| tr!("align.free_part").to_owned())?;
                    Ok(("occurrence.move".into(), json!({"occurrence":occurrence,"path":path,"space":"world","matrix":matrix})))
                })
                .collect();
        }
        Ok(vec![("solid.move".into(), json!({"bodies":moving.bodies,"matrix":matrix}))])
    }
}

pub(crate) fn shown(app: &SolveApp, d: &Dialog) -> Option<(Vec<String>, Mat)> {
    if !d.preview_enabled || !app.preview.active || app.preview.rolled_back {
        return None;
    }
    let (moving, m) = d.align_matches.as_ref()?.placement(app, d, true).ok()?;
    Some((moving.bodies, m))
}

fn reset_picks(d: &mut Dialog) {
    for input in d.inputs.iter_mut().skip(1).take(2) {
        input.items.clear();
    }
    d.active = 1;
    d.awaiting_pick = false;
    d.error = None;
}

fn change(d: &mut Dialog, model_revision: u64, next: Option<(Moving, Match)>, clear: bool) {
    let Some(draft) = d.align_matches.as_deref_mut() else { return };
    if let Some((moving, pair)) = next {
        draft.model_revision = model_revision;
        draft.moving = Some(moving);
        draft.kept.push(pair);
    } else {
        if clear {
            draft.kept.clear();
        } else {
            draft.kept.pop();
        }
        if draft.kept.is_empty() {
            draft.moving = None;
        }
    }
    draft.flip = false;
    draft.frame_axis = 0;
    reset_picks(d);
}

const LETTERS: [&str; 3] = ["U", "V", "W"];

/// Handles for what the kept matches leave free, while nothing is picked for the next one: they
/// would cover the faces to pick.
pub(crate) fn triad(app: &SolveApp, d: &Dialog) -> Option<Triad> {
    // Explicitly activating a pick field gives even a small face under the ring the next click.
    if d.awaiting_pick && matches!(d.active, 1 | 2) {
        return None;
    }
    let m = d.align_matches.as_deref()?.at_rest(app, d)?;
    let [slide, _] = m.numbers(app).ok()?;
    let (translate, rotate) = (m.free.slides.contains(&true), m.free.turns.contains(&true));
    (translate || rotate).then(|| Triad {
        center: Vec3::from(m.free.centre) + Vec3::from(m.free.shift(slide)),
        translate,
        rotate,
        frame: m.free.frame.map(Vec3::from),
        axes: m.free.slides,
        rings: m.free.turns,
    })
}

/// Draw the handles with their letters and carry a drag on them into the fields.
pub(crate) fn handles(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &crate::viewport::Proj, d: &mut Dialog, step: f64) {
    let Some(t) = triad(app, d) else { return };
    if let Some(g) = gizmo::show(ui, painter, proj, egui::Id::unique("sc_align_triad"), &t, step) {
        drag(app, d, g, step);
    }
    let Some(t) = triad(app, d) else { return };
    let (Some(centre), Some(mm)) = (proj.to_screen(t.center), gizmo::mm_per_px(proj, t.center)) else { return };
    let tk = solidcraft_theme::Tokens::get();
    for ((axis, letter), arrow) in t.frame.into_iter().zip(LETTERS).zip(t.axes) {
        // An axis without an arrow gets a thin line, so that Flip about and the angles say where
        // it runs.
        let reach = if arrow { 1.14 } else { 0.62 };
        let Some(end) = proj.to_screen(t.center + axis * (reach * gizmo::LEN_PX * mm)) else { continue };
        if !arrow {
            painter.line_segment([centre, centre.lerp(end, 0.8)], egui::Stroke::new(1.0, tk.text_dim));
        }
        painter.text(end, egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(tk.font_label), tk.text);
    }
}

pub(super) fn drag(app: &SolveApp, d: &mut Dialog, g: gizmo::Drag, step: f64) {
    let Some(draft) = d.align_matches.as_deref_mut() else { return };
    let Some(m) = draft.kept.last_mut() else { return };
    if g.started || draft.drag.is_none() {
        let Ok(numbers) = m.numbers(app) else { return };
        draft.drag = Some((numbers, [m.slide.clone(), m.turn.clone()]));
    }
    let Some(([slide, turn], [slide_texts, turn_texts])) = &draft.drag else { return };
    match g.change {
        Change::Translate(by) => {
            for (i, text) in m.slide.iter_mut().enumerate() {
                let (Some(axis), Some(from), Some(was)) = (m.free.frame.get(i), slide.get(i), slide_texts.get(i)) else { continue };
                let along = cad_geom::vector::distance_along(by.into(), [0.; 3], *axis);
                if m.free.slides.get(i) != Some(&true) || !crate::canvas::handle_moves_axis(g.handle, i) || along == 0. {
                    text.clone_from(was);
                } else if crate::tool_modifiers::manipulator_free() {
                    *text = crate::length_input::model(&app.session.doc, from + along);
                } else {
                    *text = crate::canvas::format_len_triad_drag(&app.session.doc, from + along, step, app.preferences.length_decimals);
                }
            }
        }
        Change::Rotate { axis, angle } => {
            if let Some(turned) = m.free.turned(*turn, axis, angle) {
                let shown = |angle| crate::dialogs_move::deg(gizmo::within_turn(angle));
                // Every angle is written each frame: one that comes back to where it began must not
                // keep the last frame's. What was typed stays where it still says the angle.
                for ((text, to), (from, was)) in m.turn.iter_mut().zip(turned).zip(turn.iter().zip(turn_texts)) {
                    let now = shown(to);
                    if angle == 0. || now == shown(*from) {
                        text.clone_from(was);
                    } else {
                        *text = now;
                    }
                }
            }
        }
    }
    if g.done {
        draft.drag = None;
    }
}

/// The fields for the free slides and turns: 0 is where the last match put the part.
fn motion_rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    const FIELDS: [[&str; 3]; 2] = [["slide_u", "slide_v", "slide_w"], ["turn_u", "turn_v", "turn_w"]];
    let Some(m) = d.align_matches.as_deref().and_then(|draft| draft.at_rest(app, d)) else { return false };
    let (mut slide, mut turn, free) = (m.slide.clone(), m.turn.clone(), m.free);
    let mut enter = false;
    let mut typed = None;
    for (id, ((letter, free), text)) in FIELDS[0].into_iter().zip(LETTERS.into_iter().zip(free.slides).zip(&mut slide)) {
        let before = text.clone();
        enter |= free && render(host, [Field::expr(id, letter, text, "")]);
        if *text != before {
            typed = Some(id);
        }
    }
    for (id, ((letter, free), text)) in FIELDS[1].into_iter().zip(LETTERS.into_iter().zip(free.turns).zip(&mut turn)) {
        let before = text.clone();
        let label = tr!("align.turn_about", axis = letter);
        enter |= free && render(host, [Field::expr(id, &label, text, "")]);
        if *text != before {
            typed = Some(id);
        }
    }
    if let Some(field) = typed {
        crate::dialog_drag_undo::before_typing(d, field);
        if let Some(m) = d.align_matches.as_deref_mut().and_then(|draft| draft.kept.last_mut()) {
            (m.slide, m.turn) = (slide, turn);
        }
    }
    enter
}

/// Cumulative snap's rows. `None` while it is off: the dialog is the ordinary Align. Else whether
/// Enter was pressed in one of its fields.
pub(crate) fn rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> Option<bool> {
    // A match is one From/To pair. An editor or a dialog with extra pick slots owns its own inputs.
    if d.editing.is_some() || d.inputs.len() != 3 {
        return None;
    }
    let mut enter = false;
    let mut enabled = d.align_matches.is_some();
    if let Some(draft) = d.align_matches.as_deref().filter(|s| !s.kept.is_empty()) {
        // Once locked, use the toggle's space to show what the next pick must preserve.
        let list = draft.kept.iter().enumerate().map(|(i, m)| format!("{} {}", i + 1, label(m.pair.0))).collect::<Vec<_>>().join(" · ");
        render(host, [Field::value("retained", tr!("align.kept"), &list).with_help(&list)]);
    } else {
        render(host, [Field::toggle("cumulative_snap", tr!("align.cumulative"), &mut enabled).with_help(tr!("align.tip"))]);
    }
    if enabled != d.align_matches.is_some() {
        d.align_matches = enabled.then(Box::<Draft>::default);
        let datum = crate::selection::AXES | crate::selection::CONSTRUCTION_POINTS;
        for input in d.inputs.iter_mut().skip(1).take(2) {
            if enabled {
                input.accept |= datum;
            } else {
                input.accept &= !datum;
            }
        }
        if !enabled {
            reset_picks(d);
        }
    }
    if d.align_matches.is_some() {
        enter = motion_rows(app, d, host);
    }
    let draft = d.align_matches.as_deref()?;
    let kept = !draft.kept.is_empty();
    let stale = draft.stale(app);
    let has_from = d.inputs.get(1).is_some_and(|i| !i.items.is_empty());
    let has_to = d.inputs.get(2).is_some_and(|i| !i.items.is_empty());
    let full = has_from && has_to;
    if full && !stale {
        let picks = sels(d, 1).first().zip(sels(d, 2).first());
        let kind = picks.and_then(|(a, b)| pair(app, d, a, b, draft.frame_axis)).map(|(r, _)| r);
        let frame = picks.is_some_and(|(a, b)| is_frame(a) || is_frame(b));
        let oriented = matches!(kind, Some(Reference::Line(..) | Reference::Plane(..)));
        let (mut axis, mut flip) = (draft.frame_axis, draft.flip && oriented);
        let shown = (axis, flip);
        if frame
            && oriented
            && let Some(r) = kind
        {
            let choices = if matches!(r, Reference::Plane(..)) { ["UV", "VW", "WU"] } else { ["W", "U", "V"] };
            render(host, [Field::segments("frame_axis", label(r), &mut axis, &choices, &[])]);
        }
        render(host, [Field::toggle("flip", "Flip", &mut flip).enabled(oriented)]);
        if (axis, flip) != shown {
            crate::dialog_drag_undo::before_change(d);
        }
        if let Some(draft) = d.align_matches.as_deref_mut() {
            (draft.frame_axis, draft.flip) = (axis, flip);
        }
    } else if kept && !has_from && !has_to && !stale {
        let mut about = draft.about;
        let pairs: Vec<_> = draft.kept.iter().map(|m| m.pair).collect();
        if draft.kept.last().is_some_and(|m| turns_over(&pairs, &m.pose)) {
            render(host, [Field::segments("flip_about", tr!("align.flip_about"), &mut about, &["U", "V"], &[])]);
        }
        let other_axis = about != draft.about;
        let mut replacement = None;
        for (i, m) in draft.kept.iter().enumerate() {
            if matches!(m.pair.0, Reference::Point(_)) {
                continue;
            }
            let reversed = draft.reversed(app, i);
            let mut flip = false;
            let id = if i == 0 { "flip_kept".to_owned() } else { format!("flip_kept_{}", i + 1) };
            let title = tr!("align.reverse", number = &(i + 1).to_string());
            render(host, [Field::action(&id, &title, reversed.is_some(), &mut flip)]);
            if flip {
                replacement = reversed;
            }
        }
        if let Some(kept) = replacement {
            crate::dialog_drag_undo::before_change(d);
            if let Some(draft) = d.align_matches.as_deref_mut() {
                draft.kept = kept;
            }
        }
        if other_axis {
            crate::dialog_drag_undo::before_change(d);
            if let Some(draft) = d.align_matches.as_deref_mut() {
                draft.about = about;
            }
        }
    }
    let draft = d.align_matches.as_deref()?;
    let motion = draft.current(app);
    let candidate = (!stale && full).then(|| draft.candidate(app, d));
    let next = match candidate {
        Some(Ok(next)) => Some(next),
        Some(Err(message)) => {
            render(host, [Field::warning("match_error", &message)]);
            None
        }
        None => None,
    };
    if stale {
        render(host, [Field::warning("stale", tr!("align.changed"))]);
    } else if let (Err(message), false) = (motion, full) {
        render(host, [Field::warning("motion_error", &message)]);
    } else if let Some(m) = next.as_ref().map(|(_, m)| m).or_else(|| draft.kept.last()) {
        let text = if m.pose.slides == 0 && m.pose.turns == 0 {
            tr!("align.locked").to_owned()
        } else {
            tr!("align.free", slides = &m.pose.slides.to_string(), turns = &m.pose.turns.to_string())
        };
        render(host, [Field::hint("motions", &text)]);
    } else if !full {
        let hint = if matches!(d.kind, Kind::Align { components: true, .. }) { tr!("align.frame_hint") } else { tr!("align.pick_pair") };
        render(host, [Field::hint("pair_hint", hint)]);
    }
    let (mut add, mut undo, mut clear) = (false, false, false);
    if kept && !full && !stale && draft.kept.last().is_some_and(|m| m.pose.slides + m.pose.turns > 0) {
        render(host, [Field::hint("next_pair", tr!("align.wrong_side"))]);
    }
    if !kept || next.is_some() {
        render(host, [Field::action("keep_match", tr!("align.keep"), next.is_some(), &mut add)]);
    }
    if kept {
        render(
            host,
            [Field::action("undo_match", tr!("align.undo"), !stale, &mut undo), Field::action("clear_matches", tr!("align.clear"), true, &mut clear)],
        );
    }
    if (add && next.is_some()) || undo || clear {
        crate::dialog_drag_undo::before_change(d);
        change(d, app.session.model_revision(), if add { next } else { None }, clear);
    }
    Some(enter)
}
