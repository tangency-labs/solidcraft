//! Adapter for the shared viewport controls. A host builds one index per
//! view from the canvases it presents. No model selection, key or camera
//! events are read here. Only the owner of the primary gesture may begin.
pub mod input;
mod picking;

use crate::viewport::Proj;
use cad_geom::{affine, det, vector};
use cad_values::Vec3;
use egui::{Id, Painter, Pos2, Stroke};
use solidcraft_manipulation::surface::Scene;
use solidcraft_manipulation::{Resolver, Sample, Snap, SpanMap};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::manipulation::surface::Location;
use solidcraft_ui_intent::manipulation::{Candidate, Capture, Edit, Frame, ManipulationSet, Motion, Operation, TurnDomain};
use solidcraft_ui_intent::{CanvasKind, InstanceEpoch, IntentSink, Node, NodeId, NodeKind, PointerPrecision, ValueData};
use solidcraft_ui_kit::manipulations::Mark;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub instance: InstanceEpoch,
    pub canvas: NodeId,
    pub operation: NodeId,
}

impl Key {
    fn send(&self, sink: &IntentSink, edit: Edit) -> Result<(), String> {
        sink.post(edit.intent(self.instance.clone(), self.canvas.clone())?).map_err(|e| e.to_string())
    }
}

struct Target {
    key: Key,
    surface: Option<Arc<Scene>>,
    set: Arc<ManipulationSet>,
    revision: u64,
    initial: Candidate,
    span: Option<Span>,
    turn: Option<[f64; 3]>,
    mark: Option<Mark>,
}

/// The host chooses face stops. The resolver owns endpoint conversion,
/// snapping and bounds for both pointer rays and woken points.
#[derive(Clone)]
struct Span {
    map: SpanMap,
    stem: fn(Pos2, Pos2, Pos2) -> bool,
    reserved: Option<egui::Rect>,
    nearest: Arc<dyn Fn(f64) -> Option<f64> + Send + Sync>,
}

fn project(proj: &Proj, op: &Operation, initial: Candidate, zero: Option<[f64; 3]>) -> Option<Mark> {
    let origin = op.datum.origin_mm;
    let screen = |p| proj.on_screen_at(p).filter(|p| p.is_finite());
    let center = Vec3::new(origin[0], origin[1], origin[2]);
    let t = Tokens::get();
    let color = |dir: [f64; 3]| match (&op.datum.frame, dir.map(f64::abs)) {
        (Frame::World, [_, 0.0, 0.0]) => t.axis_x,
        (Frame::World, [0.0, _, 0.0]) => t.axis_y,
        (Frame::World, [0.0, 0.0, _]) => t.axis_z,
        _ => t.manipulator,
    };
    let direction = |base, dir| {
        let v = screen(affine::translated_point(base, dir))? - screen(base)?;
        let [x, y, _] = vector::unit([v.x.into(), v.y.into(), 0.0])?;
        Some(egui::vec2(x as f32, y as f32))
    };
    match (&op.motion, initial) {
        (Motion::Surface(_), Candidate::Surface(location)) => Some(Mark::Surface { pivot: screen(location.point_mm)?, color: t.manipulator }),
        (Motion::Span { direction: dir, .. }, Candidate::Span(n)) => {
            let u = affine::directed_unit(*dir)?;
            let pivot = screen(origin)?;
            let end = screen(affine::translated_point(origin, vector::scaled(u, n)))?;
            let axis = direction(origin, u)? * if n < 0.0 { -1.0 } else { 1.0 };
            Some(Mark::Span { pivot, end, axis, color: color(*dir) })
        }
        (Motion::Translate { directions: [u, v], .. }, Candidate::Translate([x, y])) => {
            let (a, b) = (affine::directed_unit(*u)?, affine::directed_unit(*v)?);
            let at = affine::parallelogram_point(origin, a, b, x, y);
            let axes = [direction(at, a)?, direction(at, b)?];
            let [a, b] = axes.map(|v| [v.x.into(), v.y.into(), 0.0]);
            if vector::cross(a, b)[2].abs() < 0.1 {
                return None;
            }
            Some(Mark::Plane { pivot: screen(at)?, axes, colors: [color(*u), color(*v)] })
        }
        (Motion::Turn { axis, domain, .. }, Candidate::Turn(angle)) => {
            let [_, u, v] = vector::unit_ortho_vectors(*axis, zero).ok()?;
            let radius = crate::gizmo::ring_radius(proj, center)?;
            let sweep = match domain {
                TurnDomain::Sweep if zero.is_none() => angle.clamp(-std::f64::consts::TAU, std::f64::consts::TAU),
                _ => std::f64::consts::FRAC_PI_2,
            };
            let arc = (0..=48)
                .map(|i| {
                    let (s, c) = det::sin_cos(angle - sweep * f64::from(48 - i) / 48.0);
                    screen(affine::parallelogram_point(origin, u, v, radius * c, radius * s))
                })
                .collect::<Option<Vec<_>>>()?;
            // Only advertise turns the grab ray can actually resolve.
            cad_geom::displacement::Turn::new(origin, *axis, sample(proj, *arc.last()?))?;
            Some(Mark::Turn { pivot: screen(origin)?, arc, color: color(*axis) })
        }
        _ => None,
    }
}

/// Supplied by the existing viewport router after navigation::handle,
/// overlays, tool keys, pen gestures and touch filtering have had priority.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Primary,
    Navigation,
    Selection,
    Tool,
    Overlay,
    PendingTouch,
}

impl From<&crate::navigation::CameraInput> for Owner {
    fn from(input: &crate::navigation::CameraInput) -> Self {
        if input.primary_nav.is_some() || input.mode.is_some() || input.middle || input.secondary_down {
            Self::Navigation
        } else if !input.inside || input.hover.is_some_and(|p| input.axes.contains(p)) {
            Self::Overlay
        } else {
            Self::Primary
        }
    }
}

pub struct Index {
    view: Id,
    proj: Proj,
    targets: Vec<Target>,
}

impl Index {
    pub fn new(view: Id, proj: Proj) -> Self {
        Self { view, proj, targets: Vec::new() }
    }

    /// The canonical fallback stays available even when a projection is singular.
    pub fn add(&mut self, instance: &InstanceEpoch, canvas: &Node) -> Result<(), String> {
        let NodeKind::Canvas { kind: CanvasKind::ManipulationSet, data, fallback } = &canvas.kind else {
            return Err("expected manipulation canvas".into());
        };
        let set = Arc::new(ManipulationSet::decode_canvas(&canvas.id, data, fallback)?);
        if self.targets.iter().any(|t| t.key.instance == *instance && t.key.canvas == canvas.id) {
            return Err("duplicate manipulation canvas".into());
        }
        let NodeKind::Group { children, .. } = &fallback.kind else { return Err("missing fallback".into()) };
        let field = |id: &NodeId| {
            let Some(NodeKind::Value(v)) = children.iter().find(|f| f.id == *id).map(|f| &f.kind) else { return Err("missing value") };
            match v.value {
                ValueData::Length(n) | ValueData::Angle(n) => Ok((n, v.revision)),
                _ => Err("expected quantity"),
            }
        };
        for op in &set.operations {
            let (initial, revision) = match &op.motion {
                Motion::Surface(surface) => {
                    if &surface.recipe.revision.instance != instance {
                        return Err("wrong surface instance".into());
                    }
                    let [a, b, c] = &surface.binding.coordinates;
                    let (x, revision) = field(a)?;
                    (Candidate::Surface(Location { support: 0, point_mm: [x, field(b)?.0, field(c)?.0], attachment: None }), revision)
                }
                Motion::Span { length, .. } => {
                    let (n, r) = field(length)?;
                    (Candidate::Span(n), r)
                }
                Motion::Turn { angle, .. } => {
                    let (n, r) = field(angle)?;
                    (Candidate::Turn(n), r)
                }
                Motion::Translate { offsets: [a, b], .. } => {
                    let (x, r) = field(a)?;
                    (Candidate::Translate([x, field(b)?.0]), r)
                }
            };
            // The authored endpoint can be behind the eye while the
            // displayed endpoint (e.g. half of a total span) is visible.
            let mark = if matches!(op.motion, Motion::Surface(_)) { None } else { project(&self.proj, op, initial.clone(), None) };
            let key = Key { instance: instance.clone(), canvas: canvas.id.clone(), operation: op.id.clone() };
            self.targets.push(Target { key, set: Arc::clone(&set), revision, initial, surface: None, span: None, turn: None, mark });
        }
        Ok(())
    }

    /// Install the model owner's evaluated support provider. No mark is
    /// interactive until the exact geometry can be resolved.
    pub fn surface(&mut self, key: &Key, scene: Arc<Scene>) -> Result<(), String> {
        let target = self.targets.iter_mut().find(|t| t.key == *key).ok_or("missing target")?;
        let op = target.set.operations.iter().find(|op| op.id == key.operation).ok_or("missing operation")?;
        let Motion::Surface(surface) = &op.motion else { return Err("expected surface".into()) };
        let Candidate::Surface(initial) = &target.initial else { return Err("missing location".into()) };
        let current = scene.location(surface, Sample::Point(initial.point_mm), Some(initial.support)).map_err(|e| e.to_string())?;
        if current.support != initial.support || !surface.accepts(&current) {
            return Err("invalid current support".into());
        }
        target.initial = Candidate::Surface(current.clone());
        target.surface = Some(scene);
        target.mark = project(&self.proj, op, Candidate::Surface(current), None);
        Ok(())
    }

    /// Reuse the validated operation for presentation and exact entry.
    /// The initial grip may be outside the pane before its zero direction
    /// is assigned, so this lookup does not depend on screen visibility.
    pub(crate) fn motion(&self, key: &Key) -> Option<&Motion> {
        let target = self.targets.iter().find(|t| t.key == *key)?;
        target.set.operations.iter().find(|op| op.id == key.operation).map(|op| &op.motion)
    }

    /// Associate the host's stem and optional face stops with this span.
    pub(crate) fn span(
        &mut self,
        key: &Key,
        map: SpanMap,
        stem: fn(Pos2, Pos2, Pos2) -> bool,
        reserved: Option<egui::Rect>,
        nearest: impl Fn(f64) -> Option<f64> + Send + Sync + 'static,
    ) -> Result<(), String> {
        let target = self.targets.iter_mut().find(|t| t.key == *key).ok_or("missing target")?;
        let op = target.set.operations.iter().find(|op| op.id == key.operation).ok_or("missing operation")?;
        let Candidate::Span(n) = target.initial else { return Err("expected span".into()) };
        let shown = map.display(n).ok_or("invalid span")?;
        target.mark = project(&self.proj, op, Candidate::Span(shown), None);
        target.mark.as_ref().ok_or("projection unavailable")?;
        target.span = Some(Span { map, stem, reserved, nearest: Arc::new(nearest) });
        Ok(())
    }

    /// Zero angle follows the tool's evaluated neutral direction.
    pub(crate) fn turn_zero(&mut self, key: &Key, zero: [f64; 3]) -> Result<(), String> {
        let target = self.targets.iter_mut().find(|t| t.key == *key).ok_or("missing target")?;
        let op = target.set.operations.iter().find(|op| op.id == key.operation).ok_or("missing operation")?;
        if !matches!(op.motion, Motion::Turn { .. }) {
            return Err("expected turn".into());
        }
        target.mark = project(&self.proj, op, target.initial.clone(), Some(zero));
        target.mark.as_ref().ok_or("projection unavailable")?;
        target.turn = Some(zero);
        Ok(())
    }

    pub fn marks(&self) -> impl Iterator<Item = (&Key, &Mark)> {
        self.targets.iter().filter_map(|t| {
            let mark = t.mark.as_ref()?;
            self.proj.rect.contains(mark.grip()?).then_some((&t.key, mark))
        })
    }

    pub fn paint(&self, p: &Painter, focus: Option<&Key>, drag: Option<&Drag>) {
        let p = p.with_clip_rect(self.proj.rect);
        let drag = drag.filter(|d| d.belongs_to(self));
        for (key, mark) in self.marks() {
            if drag.is_none_or(|d| d.key != *key) {
                mark.paint(&p, drag.is_none() && focus == Some(key), None);
            }
        }
        if let Some(d) = drag
            && let Some(grip) = d.mark.grip()
        {
            let t = Tokens::get();
            p.line_segment([d.start, grip], Stroke::new(t.space_2, t.accent));
            d.mark.paint(&p, false, Some(grip));
        }
    }

    /// Pass all close candidates back to Select Other in declaration order.
    /// The host applies its existing occlusion and crossing-selection rules.
    pub fn hits(&self, press: Press, visible: impl Fn(&Key) -> bool) -> Vec<&Key> {
        if press.view != self.view || press.owner != Owner::Primary || !self.proj.rect.contains(press.point) {
            return Vec::new();
        }
        let eligible = |t: &&Target| !t.span.as_ref().and_then(|s| s.reserved).is_some_and(|r| r.contains(press.point));
        let grips: Vec<_> = self
            .targets
            .iter()
            .filter(eligible)
            .filter_map(|t| {
                let m = t.mark.as_ref()?;
                (self.proj.rect.contains(m.grip()?) && m.hit(press.point, press.precision) && visible(&t.key)).then_some(&t.key)
            })
            .collect();
        if !grips.is_empty() {
            return grips;
        }
        // A shorter stem superimposed on a longer one owns the shared
        // segment. The host chooses whether a span responds along its line.
        self.targets
            .iter()
            .filter(eligible)
            .filter_map(|t| {
                let span = t.span.as_ref()?;
                let mark = t.mark.as_ref()?;
                let a = mark.pivot();
                let b = mark.grip()?;
                (self.proj.rect.contains(b) && (span.stem)(press.point, a, b) && visible(&t.key)).then_some((&t.key, mark.stem_length()?))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(key, _)| key)
            .into_iter()
            .collect()
    }

    /// Require the host's explicit choice, including for overlapping targets.
    pub fn begin(&self, press: Press, key: &Key, serial: u64, sink: &IntentSink, visible: impl Fn(&Key) -> bool) -> Result<Drag, String> {
        // A selection menu may outlive the hit list it displayed. Recheck
        // occlusion and ownership before posting anything to the runtime.
        if !self.hits(press, visible).contains(&key) {
            return Err("gesture unavailable".into());
        }
        let target = self.targets.iter().find(|t| t.key == *key).ok_or("missing operation")?;
        let operation = target.set.operations.iter().find(|op| op.id == key.operation).ok_or("missing operation")?.clone();
        let mark = target.mark.as_ref().ok_or("grip unavailable")?;
        let start = mark.grip().ok_or("grip unavailable")?;
        // An extended short arrow snaps its tip to the pointer as soon as
        // the drag begins. A stem press preserves its distance to the tip.
        let grab = match (&target.span, &operation.motion, target.initial.clone()) {
            (Some(span), Motion::Span { direction, .. }, Candidate::Span(n)) if mark.hit(press.point, press.precision) => {
                let axis = affine::directed_unit(*direction).ok_or("invalid span direction")?;
                Sample::Point(affine::translated_point(operation.datum.origin_mm, vector::scaled(axis, span.map.display(n).ok_or("invalid span")?)))
            }
            _ => sample(&self.proj, press.point),
        };
        let resolver = match &target.surface {
            Some(scene) => DragResolver::Surface { scene: Arc::clone(scene), offset: start - press.point },
            None => {
                DragResolver::Linear(Box::new(Resolver::begin(&target.set, &key.operation, target.initial.clone(), grab).map_err(|e| e.to_string())?))
            }
        };
        let capture = Capture { id: serial, revision: target.revision };
        key.send(sink, Edit::Begin { operation: key.operation.clone(), capture })?;
        Ok(Drag {
            view: self.view,
            proj: self.proj,
            key: key.clone(),
            sink: sink.clone(),
            capture,
            resolver,
            span: target.span.clone(),
            zero: target.turn,
            sequence: 0,
            mark: mark.clone(),
            last: target.initial.clone(),
            operation,
            start,
            active: true,
        })
    }
}

#[derive(Clone, Copy)]
pub struct Press {
    pub view: Id,
    pub point: Pos2,
    pub precision: PointerPrecision,
    pub owner: Owner,
}

fn sample(proj: &Proj, point: Pos2) -> Sample {
    let (o, d) = proj.ray(point);
    Sample::Ray { origin: [o.x, o.y, o.z], direction: [d.x, d.y, d.z] }
}

enum DragResolver {
    Linear(Box<Resolver>),
    Surface { scene: Arc<Scene>, offset: egui::Vec2 },
}

/// Keep the projection, owner and resolver fixed until release. A dropped
/// capture (tool teardown, lost contact, split closed) cancels the draft.
#[must_use]
pub struct Drag {
    view: Id,
    proj: Proj,
    key: Key,
    sink: IntentSink,
    capture: Capture,
    resolver: DragResolver,
    span: Option<Span>,
    zero: Option<[f64; 3]>,
    sequence: u64,
    last: Candidate,
    mark: Mark,
    operation: Operation,
    start: Pos2,
    active: bool,
}

impl Drag {
    /// Route updates to the original operation, never to the current hover.
    pub fn active_key(&self) -> Option<&Key> {
        self.active.then_some(&self.key)
    }

    pub fn mark(&self) -> &Mark {
        &self.mark
    }

    fn belongs_to(&self, index: &Index) -> bool {
        self.active
            && self.view == index.view
            && index.targets.iter().any(|target| {
                target.key == self.key
                    && target.mark.is_some()
                    && match (&self.resolver, &target.surface) {
                        (DragResolver::Surface { scene, .. }, Some(current)) => scene.revision.model == current.revision.model,
                        (DragResolver::Linear(_), None) => true,
                        _ => false,
                    }
            })
    }

    fn resolve_sample(&mut self, sample: Sample, snap: Snap<'_>) -> Result<Candidate, solidcraft_manipulation::ResolveError> {
        let DragResolver::Linear(resolver) = &mut self.resolver else {
            return Err(solidcraft_manipulation::ResolveError::InvalidOperation);
        };
        if let Some(span) = &self.span {
            resolver.resolve_endpoint(sample, span.map, snap, |end| (span.nearest)(end))
        } else if self.zero.is_some() && matches!(self.operation.motion, Motion::Turn { domain: TurnDomain::Sweep, .. }) {
            resolver.resolve_sweep(sample, snap)
        } else {
            resolver.resolve(sample, snap)
        }
    }

    fn send(&mut self, index: &Index, point: Pos2, snap: Snap<'_>, commit: bool, hover: Option<&crate::SolveApp>) -> Result<Candidate, String> {
        if !self.belongs_to(index) || !point.is_finite() {
            self.stop()?;
            return Err("capture lost".into());
        }
        // A projected pivot may unproject a fraction off the axis.
        // Never infer an arbitrary direction from that rounding error.
        if point == self.mark.pivot() && matches!(self.operation.motion, Motion::Turn { .. }) {
            if commit {
                return Err(solidcraft_manipulation::ResolveError::Unavailable.to_string());
            }
            return Ok(self.last.clone());
        }
        let value = if let (DragResolver::Surface { scene, offset }, Motion::Surface(surface)) = (&self.resolver, &self.operation.motion) {
            let at = point + *offset;
            let snap = hover.map(|app| self.surface_snap(index, app, at)).transpose()?.flatten();
            match scene.drag_location(surface, sample(&self.proj, at), snap.as_ref().map(|(id, point)| (id, *point))) {
                Ok(location) if surface.accepts(&location) => Candidate::Surface(location),
                Err(solidcraft_manipulation::ResolveError::Unavailable) if !commit => return Ok(self.last.clone()),
                Err(error) => return Err(error.to_string()),
                Ok(_) => return Err("invalid surface candidate".into()),
            }
        } else {
            match hover.and_then(|app| self.woken(index, app, point)) {
                Some(value) => value,
                None => match self.resolve_sample(sample(&self.proj, point), snap) {
                    Ok(value) => value,
                    // On the axis there is no angle. Keep the last published
                    // value and capture, without creating an edit or sequence.
                    Err(solidcraft_manipulation::ResolveError::Unavailable) if !commit && matches!(self.operation.motion, Motion::Turn { .. }) => {
                        return Ok(self.last.clone());
                    }
                    Err(error) => return Err(error.to_string()),
                },
            }
        };
        let display = match (&self.span, &value) {
            (Some(span), Candidate::Span(n)) => Candidate::Span(span.map.display(*n).ok_or("invalid span")?),
            _ => value.clone(),
        };
        let Some(mark) = project(&self.proj, &self.operation, display, self.zero).filter(|m| m.grip().is_some()) else {
            self.stop()?;
            return Err("projection unavailable".into());
        };
        let sequence = self.sequence.checked_add(1).ok_or("sequence overflow")?;
        let capture = self.capture;
        self.key.send(
            &self.sink,
            if commit { Edit::Commit { capture, sequence, value: value.clone() } } else { Edit::Update { capture, sequence, value: value.clone() } },
        )?;
        self.active = !commit;
        self.last = value.clone();
        self.mark = mark;
        self.sequence = sequence;
        Ok(value)
    }

    pub fn update(&mut self, index: &Index, point: Pos2, snap: Snap<'_>) -> Result<Candidate, String> {
        self.send(index, point, snap, false, None)
    }

    pub fn release(mut self, index: &Index, point: Pos2, snap: Snap<'_>) -> Result<Candidate, String> {
        self.send(index, point, snap, true, None)
    }

    pub fn cancel(mut self) -> Result<(), String> {
        self.stop()
    }

    fn stop(&mut self) -> Result<(), String> {
        if self.active {
            self.active = false;
            self.key.send(&self.sink, Edit::Cancel { capture: self.capture })?;
        }
        Ok(())
    }
}

impl Drop for Drag {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
