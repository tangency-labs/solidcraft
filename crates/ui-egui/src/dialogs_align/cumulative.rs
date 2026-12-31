//! Keep pairs only while Align is open. Preview and OK use the same single rigid
//! Move. A bad next pair may show the last valid placement but can never commit it.
use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{self, Dialog, Kind, sels};
use crate::tool_form::Field;
use cad_geom::plane_geom::PlaneGeom as _;
use cad_geom::rigid_match::{Placement, Reference, fit};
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
    pose: Placement,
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

// A frame contributes only the constraint picked on its other side. The
// remaining axes are free for subsequent matches. Two frames meet at the origin.
fn frame_reference(app: &SolveApp, sel: &Sel, other: Option<Reference>, axis: usize) -> Option<Reference> {
    let s = &app.session;
    let world = match sel {
        Sel::Occurrence { path } => s.occurrence_placement(path).ok()?.world,
        Sel::JointOrigin { name } => {
            let named = s.doc.assembly.origins.iter().find(|o| o.name == *name)?;
            s.placed_document().origin_world(&s.model.state(), &named.origin).ok()?
        }
        _ => return None,
    };
    let xyz = |[x, y, z, _]: [f64; 4]| [x, y, z];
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
            let b = &st.body(body)?.body;
            kernel::guard("Align reference", || {
                let line = |p: cad_values::Vec3, v| Reference::Line(p.into(), solidcraft_engine::doc::construct::canonical_dir(v).into());
                Ok(if matches!(sel, Sel::Edge { .. }) {
                    b.edge_line(*index)
                        .map(|e| line(e.start, e.direction))
                        .or_else(|| kernel::edge_circle(b, *index).map(|c| line(c.center, *c.axis)))
                } else {
                    match kernel::face_surface(b, *index) {
                        Some(FaceSurface::Plane { point, normal }) => Some(Reference::Plane(point.into(), (*normal).into())),
                        Some(FaceSurface::Cylinder { origin, axis, .. }) => Some(line(origin, *axis)),
                        Some(FaceSurface::Cone { apex, axis, .. }) => Some(line(apex, *axis)),
                        Some(FaceSurface::Torus { center, axis, .. }) => Some(line(center, *axis)),
                        Some(FaceSurface::Sphere { center, .. }) => Some(Reference::Point(center.into())),
                        _ => None,
                    }
                })
            })
            .ok()
            .flatten()
        }
        _ => crate::dialogs_move::sel_point(app, d, Some(sel)).map(|p| Reference::Point(p.into())),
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
        pairs.push((from, to));
        let lean = objects.lean(app);
        let pose = fit(&pairs, TOLERANCE_MM, lean).ok_or_else(|| {
            // Find the earliest prefix the new pair contradicts. Each accepted
            // match removes a freedom, so at most six prefixes are possible.
            let mut prefix = vec![(from, to)];
            let conflict = self.kept.iter().position(|m| {
                prefix.push(m.pair);
                fit(&prefix, TOLERANCE_MM, lean).is_none()
            });
            match conflict {
                Some(i) => tr!("align.conflict", number = &(i + 1).to_string()),
                None => tr!("align.pick_pair").to_owned(),
            }
        })?;
        if self.kept.last().is_some_and(|m| (m.pose.turns, m.pose.slides) == (pose.turns, pose.slides)) {
            return Err(tr!("align.redundant").to_owned());
        }
        Ok((objects, Match { pair: (from, to), pose }))
    }

    // Rebuild every affected prefix so Undo restores the inverted direction.
    // Refuse the entire change if even one later match would break.
    fn reversed(&self, app: &SolveApp, index: usize) -> Option<Vec<Match>> {
        let lean = self.moving.as_ref()?.lean(app);
        let mut kept = self.kept.clone();
        let m = kept.get_mut(index)?;
        if matches!(m.pair.0, Reference::Point(_)) {
            return None;
        }
        m.pair.1 = m.pair.1.reversed();
        let mut pairs = Vec::new();
        for (i, m) in kept.iter_mut().enumerate() {
            pairs.push(m.pair);
            if i >= index {
                m.pose = fit(&pairs, TOLERANCE_MM, lean)?;
            }
        }
        Some(kept)
    }

    fn placement(&self, app: &SolveApp, d: &Dialog, preview: bool) -> Result<(Moving, Mat), String> {
        if self.stale(app) {
            return Err(tr!("align.changed").to_owned());
        }
        let retained = self.moving.clone().zip(self.kept.last().map(|m| m.pose.matrix));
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
            return app
                .session
                .without_carried_copies(moving.paths.clone())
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

pub(crate) fn rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    // A match is one From/To pair. An editor or a dialog with extra pick slots owns its own inputs.
    if d.editing.is_some() || d.inputs.len() != 3 {
        return false;
    }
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
        // From and To take construction points without it too.
        for input in d.inputs.iter_mut().skip(1).take(2) {
            if enabled {
                input.accept |= crate::selection::AXES;
            } else {
                input.accept &= !crate::selection::AXES;
            }
        }
        if !enabled {
            reset_picks(d);
        }
    }
    let Some(draft) = d.align_matches.as_deref() else { return false };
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
    }
    let Some(draft) = d.align_matches.as_deref() else { return false };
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
    true
}
