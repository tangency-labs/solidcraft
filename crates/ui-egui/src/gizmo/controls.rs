//! Captured spatial controls. The host supplies a declaration and owns
//! the edit transaction. Motion, selection and navigation own admission.
use super::{Change, Drag, Handle, Proj, Style, Triad, interact, mm_per_px, view_plane_basis};
use crate::{
    input_sources::Pointers,
    viewport_manipulation::input::{self, Contact},
};
use cad_geom::{affine, det, displacement::Pair, vector};
use cad_values::Vec3;
use egui::{Context, Id, Painter, Pos2, Response, Stroke, Ui};
use solidcraft_engine::geom::prelude::*;
use solidcraft_manipulation::{Resolver, Sample, Snap};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::{
    NodeId,
    manipulation::{Candidate, ManipulationSet},
};

pub(super) fn xyz(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn ray(proj: &Proj, p: Pos2) -> Sample {
    let (o, d) = proj.ray(p);
    Sample::Ray { origin: xyz(o), direction: xyz(d) }
}

pub(super) fn plane_available(proj: &Proj, t: &Triad, point: Pos2, axis: usize) -> bool {
    let (u, v) = t.basis(axis);
    Pair::new(xyz(t.center), [xyz(u), xyz(v)], ray(proj, point), solidcraft_kernel::lines::line_line_closest).is_some()
}

pub(super) fn guide(painter: &Painter, proj: &Proj, from: Pos2, to: Pos2) {
    let delta = to - from;
    let Some([x, y, _]) = vector::unit([delta.x.into(), delta.y.into(), 0.]) else { return };
    let reach = egui::vec2(x as f32, y as f32) * (proj.rect.width() + proj.rect.height());
    let t = Tokens::get();
    let clip = painter.clip_rect().intersect(proj.rect);
    painter.extend(crate::ui_kit::dashed_line(&[from - reach, from + reach], clip, Stroke::new(t.space_2, t.accent), t.space_2, t.space_4));
}

/// Keep the exact picked point and plane from pointer-down. The ray
/// follows the live camera so the grab survives zoom during a drag.
#[derive(Clone, Debug)]
pub(crate) struct ViewDrag {
    origin: Vec3,
    axes: [Vec3; 2],
    pair: Pair,
}

impl ViewDrag {
    pub(crate) fn begin(proj: &Proj, at: Pos2, origin: Vec3) -> Option<Self> {
        let axes = view_plane_basis(proj, at)?;
        let pair = Pair::new(xyz(origin), axes.map(xyz), ray(proj, at), solidcraft_kernel::lines::line_line_closest)?;
        Some(Self { origin, axes, pair })
    }

    pub(crate) fn target(&self, proj: &Proj, p: Pos2) -> Option<Vec3> {
        let [a, b] = self.pair.travel(ray(proj, p))?;
        let [u, v] = self.axes.map(xyz);
        let point: Vec3 = affine::parallelogram_point(xyz(self.origin), u, v, a, b).into();
        point.is_finite().then_some(point)
    }
}

type Declaration = (ManipulationSet, NodeId, Candidate);

pub(crate) struct Controls<'a> {
    pub pointers: &'a Pointers,
    pub epoch: u64,
    pub declare: &'a dyn Fn(Handle, [Vec3; 2]) -> Option<Declaration>,
}

/// Convert the reducer's accepted absolute values to the displacement
/// expected by clients that already accumulate from a captured pose.
pub(crate) fn change(handle: Handle, basis: [Vec3; 2], initial: Candidate, next: Candidate) -> Option<Change> {
    let [u, v] = basis.map(xyz);
    let delta: Vec3 = match (handle, initial, next) {
        (Handle::Axis(_), Candidate::Span(a), Candidate::Span(b)) => vector::scaled(u, b - a).into(),
        (Handle::Plane(_) | Handle::Ball, Candidate::Translate([a, b]), Candidate::Translate([x, y])) => {
            affine::parallelogram_point([0.; 3], u, v, x - a, y - b).into()
        }
        (Handle::Ring(axis), Candidate::Turn(a), Candidate::Turn(b)) => {
            let angle = b - a;
            return angle.is_finite().then_some(Change::Rotate { axis, angle });
        }
        _ => return None,
    };
    delta.is_finite().then_some(Change::Translate(delta))
}

#[derive(Clone)]
struct Capture {
    epoch: u64,
    proj: Proj,
    triad: Triad,
    handle: Handle,
    basis: [Vec3; 2],
    initial: Candidate,
    last: Candidate,
    solver: Resolver,
    contact: Option<Contact>,
    head: Option<(Pos2, egui::Vec2, f64)>,
}

impl Capture {
    fn begin(controls: &Controls<'_>, proj: &Proj, t: &Triad, handle: Handle, from: Pos2, shapes: &super::Shapes) -> Option<Self> {
        let basis = match handle {
            Handle::Axis(i) | Handle::Ring(i) => [*t.frame.get(i)?, Vec3::ZERO],
            Handle::Plane(i) => {
                let (u, v) = t.basis(i);
                [u, v]
            }
            Handle::Ball => {
                if let Some(i) = t.ball_plane() {
                    let (u, v) = t.basis(i);
                    [u, v]
                } else {
                    view_plane_basis(proj, shapes.ball)?
                }
            }
        };
        let head = if let Handle::Axis(i) = handle
            && let Some(direction) = shapes.arrows.iter().find(|a| a.0 == i)?.3
        {
            Some((from, direction, mm_per_px(proj, t.center)?))
        } else {
            None
        };
        let (set, operation, initial) = (controls.declare)(handle, basis)?;
        let sample = if head.is_some() { Sample::Point(xyz(t.center)) } else { ray(proj, from) };
        let solver = Resolver::begin(&set, &operation, initial.clone(), sample).ok()?;
        Some(Self {
            epoch: controls.epoch,
            proj: *proj,
            triad: *t,
            handle,
            basis,
            initial: initial.clone(),
            last: initial,
            solver,
            head,
            contact: input::grabbed(controls.pointers, from),
        })
    }

    fn sample(&mut self, point: Pos2, step: f64) -> Option<(Change, Candidate)> {
        let sample = match self.head {
            Some((from, dir, scale)) => {
                let px = solidcraft_kernel::form_maths::pixel_component((point - from).into(), dir.into());
                Sample::Point(affine::translated_point(xyz(self.triad.center), vector::scaled(xyz(self.basis[0]), f64::from(px) * scale)))
            }
            None => ray(&self.proj, point),
        };
        let step = if matches!(self.handle, Handle::Ring(_)) { 5f64.to_radians() } else { step };
        let snap = if crate::tool_modifiers::manipulator_free() { Snap::Free } else { Snap::Step(step) };
        // A ray through the pivot carries no direction. Preserve the last
        // accepted turn even on Up; the solver keeps the previous winding.
        let ring = matches!(self.handle, Handle::Ring(_));
        if !ring || self.proj.to_screen(self.triad.center) != Some(point) {
            match self.solver.resolve(sample, snap) {
                Ok(next) => self.last = next,
                Err(solidcraft_manipulation::ResolveError::Unavailable) if ring => {}
                Err(_) => return None,
            }
        }
        Some((change(self.handle, self.basis, self.initial.clone(), self.last.clone())?, self.last.clone()))
    }

    fn valid(&self, t: &Triad, epoch: u64) -> bool {
        self.epoch == epoch
            && self.triad.frame == t.frame
            && self.triad.axes == t.axes
            && self.triad.rings == t.rings
            && self.triad.translate == t.translate
            && self.triad.rotate == t.rotate
    }
}

pub(super) fn edge(ctx: &Context, down: bool) -> Option<Pos2> {
    ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed, pos, .. } if *pressed == down => Some(*pos),
            _ => None,
        })
    })
}

pub(super) fn cancel(ctx: &Context, id: Id) {
    ctx.data_mut(|d| {
        d.remove::<Capture>(id);
        d.remove::<Rotation>(id);
        d.remove::<bool>(id.with("cancelled"));
    });
}

fn lost(ctx: &Context, id: Id) {
    cancel(ctx, id);
    ctx.data_mut(|d| d.insert_temp(id.with("cancelled"), true));
}

pub(crate) fn take_cancel(ctx: &Context, id: Id) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(id.with("cancelled")).unwrap_or_default())
}

fn position(response: &Response, started: bool, pointers: &Pointers, contact: Option<Contact>) -> Option<(Pos2, bool)> {
    let ctx = &response.ctx;
    // A native cancellation may be paired with a synthetic egui Up while focused.
    let frame = pointers.frame();
    if !ctx.input(|i| i.focused) || frame.lost || frame.dropped != 0 {
        return None;
    }
    let release = edge(ctx, false);
    if release.is_none() && ((!started && !response.dragged()) || !ctx.input(|i| i.pointer.primary_down())) {
        return None;
    }
    let merged = response.interact_pointer_pos().or_else(|| ctx.input(|i| i.pointer.interact_pos()));
    let at = input::tracked_point(pointers, contact, release, merged, false)?;
    at.is_finite().then_some((at, release.is_some()))
}

/// The projection and support frame are fixed until Up. Recomputing a
/// shape for the travelling preview cannot change the active operation.
pub(crate) fn show_controls(
    ui: &Ui,
    painter: &Painter,
    proj: &Proj,
    id: Id,
    t: &Triad,
    step: f64,
    controls: Controls<'_>,
) -> Option<(Drag, Candidate, [Vec3; 2])> {
    let ctx = ui.ctx();
    let saved = ctx.data(|d| d.get_temp::<Capture>(id));
    let active = saved.as_ref().map(|s| s.handle);
    if saved.as_ref().is_some_and(|s| !s.valid(t, controls.epoch)) {
        lost(ctx, id);
        return None;
    }
    let Some((r, handle, point, shapes)) = interact(ui, painter, proj, id, t, active, Style::Declared) else {
        if saved.is_some() {
            lost(ctx, id)
        }
        return None;
    };
    let started = saved.is_none();
    let mut capture = match saved {
        Some(s) => s,
        None => {
            let from = ctx.input(|i| i.pointer.press_origin()).or_else(|| edge(ctx, true)).unwrap_or(point);
            Capture::begin(&controls, proj, t, handle, from, &shapes)?
        }
    };
    let Some((at, done)) = position(&r, started, controls.pointers, capture.contact) else {
        lost(ctx, id);
        return None;
    };
    if matches!(handle, Handle::Ring(_)) {
        input::wind(ctx, controls.pointers, capture.contact, at, |p| {
            let _ = capture.sample(p, step);
        });
    }
    let Some((change, next)) = capture.sample(at, step) else {
        lost(ctx, id);
        return None;
    };
    crate::tool_modifiers::set_manipulator_dragging(true);
    if let Change::Translate(delta) = change {
        let origin = xyz(capture.triad.center);
        let dest = affine::translated_point(origin, xyz(delta));
        if let (Some(a), Some(b)) = (capture.proj.on_screen_at(origin), capture.proj.on_screen_at(dest)) {
            let tk = Tokens::get();
            painter.line_segment([a, b], Stroke::new(tk.space_2, tk.accent));
        }
    }
    let basis = capture.basis;
    if done {
        cancel(ctx, id);
    } else {
        ctx.data_mut(|d| d.insert_temp(id, capture));
    }
    Some((Drag { handle, started, done, change }, next, basis))
}

#[derive(Clone, Copy)]
pub(crate) struct Dial {
    pub centre: Vec3,
    pub axis: Vec3,
    pub radius: f64,
    pub epoch: u64,
}

#[derive(Clone)]
struct Rotation {
    dial: Dial,
    proj: Proj,
    solver: Resolver,
    last: f64,
    projected: bool,
    contact: Option<Contact>,
    grab: (Pos2, Sample),
}

impl Rotation {
    fn advance(&mut self, at: Pos2, snap: Snap<'_>) -> Option<f64> {
        // Keep the original branch when returning to an edge-on grab.
        let point = if at == self.grab.0 { self.grab.1 } else { self.dial.point(&self.proj, at, self.last, self.projected)? };
        if !self.projected && self.proj.to_screen(self.dial.centre) == Some(at) {
            return Some(self.last);
        }
        match self.solver.resolve_dial(point, snap) {
            Ok(Candidate::Turn(angle)) => self.last = angle,
            Err(solidcraft_manipulation::ResolveError::Unavailable) => {}
            _ => return None,
        }
        Some(self.last)
    }
}

impl Dial {
    fn point(&self, proj: &Proj, at: Pos2, last: f64, projected: bool) -> Option<Sample> {
        if !projected {
            return Some(ray(proj, at));
        }
        let e1 = self.axis.any_perp();
        let e2 = vector::cross(xyz(self.axis), xyz(e1));
        let pi = std::f64::consts::PI;
        let angle = crate::canvas::projected_rotation_angle(proj, at, self.centre, e1, e2.into(), self.radius, last, (last - pi, last + pi))?;
        let (s, c) = det::sin_cos(angle);
        Some(Sample::Point(affine::parallelogram_point(xyz(self.centre), xyz(e1), e2, self.radius * c, self.radius * s)))
    }

    /// The caller paints and admits the grip; retain its projected branch
    /// through edge-on views and count turns in the common angular resolver.
    pub(crate) fn sample(
        &self,
        proj: &Proj,
        response: &Response,
        pointers: &Pointers,
        declare: impl FnOnce() -> Option<Declaration>,
    ) -> Option<(Candidate, bool, bool)> {
        let ctx = &response.ctx;
        let id = response.id;
        let saved = ctx.data(|d| d.get_temp::<Rotation>(id));
        let started = saved.is_none();
        let mut state = match saved {
            Some(s) if self.epoch == s.dial.epoch && self.axis == s.dial.axis && self.centre == s.dial.centre => s,
            Some(_) => {
                lost(ctx, id);
                return None;
            }
            None => {
                if !response.drag_started() {
                    return None;
                }
                let from = ctx.input(|i| i.pointer.press_origin()).or_else(|| edge(ctx, true))?;
                let (set, operation, Candidate::Turn(last)) = declare()? else { return None };
                let projected = affine::direction_cosine(xyz(self.axis), xyz(proj.ray(from).1))?.abs() <= 0.05;
                let sample = self.point(proj, from, last, projected)?;
                let solver = Resolver::begin(&set, &operation, Candidate::Turn(last), sample).ok()?;
                Rotation { dial: *self, proj: *proj, solver, last, projected, grab: (from, sample), contact: input::grabbed(pointers, from) }
            }
        };
        let Some((at, done)) = position(response, started, pointers, state.contact) else {
            lost(ctx, id);
            return None;
        };
        let snap = if crate::tool_modifiers::manipulator_free() { Snap::Free } else { Snap::Step(5f64.to_radians()) };
        input::wind(ctx, pointers, state.contact, at, |p| {
            let _ = state.advance(p, snap);
        });
        let Some(angle) = state.advance(at, snap) else {
            lost(ctx, id);
            return None;
        };
        crate::tool_modifiers::set_manipulator_dragging(true);
        if done {
            cancel(ctx, id)
        } else {
            ctx.data_mut(|d| d.insert_temp(id, state));
        }
        Some((Candidate::Turn(angle), started, done))
    }
}
