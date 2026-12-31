//! 3D sketching in the viewport (the Sketch Palette's 3D Sketch option): the Line, Arc, Spline,
//! Control Point Spline and Point tools take points off the sketch plane by snapping to model
//! vertices, edges and faces and to points already drawn in 3D; segments that stay on the plane
//! are ordinary sketch lines and arcs. The 3D Line, Arc, Spline, Control Point Spline and Point
//! commands have their own tools: every point they take is a world point, with no on-plane
//! downgrade.
//! A click of the 3D Line tool that snaps to nothing lands on its drawing plane: the plane
//! through the last point taken (the sketch origin before the first) that Tab steps through XY,
//! YZ and ZX. Until Tab is pressed it is parallel to the sketch plane.
//! With the Sketch Palette's option on, two rings at the last point turn that plane about its own x
//! and y ([`plane_rings`]); the turn stays for the next points until Tab takes it back.
//! Near the X, Y or Z line through its last point (the axes of the sketch's 3D space), the 3D
//! Line tool's next point snaps onto that line, and the segment is made with an Along Axis
//! constraint on it. Points, vertices and edges under the cursor come first, and the
//! suppress-snap keys turn the axis snap off.
//! A drawn 3D point drags in the plane of the view (the plane through the point that faces the
//! camera), as the centre ball of Move/Copy's triad does, so it follows the pointer from every
//! view direction (#27651); moving along X, Y or Z is Move/Copy's job (its triad, `sketch.move`
//! with `z`). A control point spline drawn
//! in 3D shows its control polygon, dashed: its inner control points lie off the curve.
//! The 3D Blend Curve tool takes two curve ends instead of points: an end of a curve drawn in 3D
//! or of a model edge included in the sketch, each picked near where it is on screen, and it shows
//! the curve the second click would make (`sketch.blend_curve3d`).
//! Everything else runs `sketch.line3d`, `sketch.arc3d`, `sketch.spline3d`,
//! `sketch.spline3d.control_point`, `sketch.point3d`, `sketch.move3d`, `sketch.move_point`,
//! `sketch.line`, `sketch.arc.three_point`, `sketch.spline.fit_point` and
//! `sketch.spline.control_point`.
//! The Older sketch move handles preference gives a clicked drawn point arrows of its own instead.
//! In a sketch started by 3D Sketch, a click of a dedicated 3D tool that snaps to nothing lands on
//! a drawing plane through the last point placed: whichever of the sketch frame's XY, YZ and ZX
//! planes faces the view most squarely, the sketch plane on a near tie (#19426), until Tab chooses
//! one for 3D Line. The planar tools,
//! every sketch on a picked plane and every 2D sketch keep the sketch plane.

use solidcraft_engine::geom::prelude::*;
use std::cell::{Cell, RefCell};

use cad_geom::plane_geom::{TurnedAxes, square_corners};
use cad_values::{Plane, Vec2, Vec3};
use egui::{Pos2, Rect, Shape, Stroke, vec2};
use serde_json::{Value, json};

use crate::SolveApp;
use crate::tools::Tool;
use crate::viewport::{Hit, Proj, pick_3d};
use solidcraft_engine::sketch::WireEnd;
use solidcraft_theme::Tokens;

thread_local! {
    /// Points of the curve being drawn in 3D (with the tool they belong to).
    static CHAIN: RefCell<(Option<&'static str>, Vec<Vec3>)> = const { RefCell::new((None, Vec::new())) };
    /// The last point a finished curve of a dedicated 3D tool placed, for the drawing plane.
    static LAST: RefCell<Option<Picked>> = const { RefCell::new(None) };
    /// The selected drawn 3D point, for Delete and Move/Copy.
    static SELECTED: RefCell<Option<Picked>> = const { RefCell::new(None) };
    /// A drawn point being dragged.
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
    /// Where the cursor would put a point (for the rubber band), and its snap label.
    static HOVER: RefCell<Option<(Vec3, &'static str)>> = const { RefCell::new(None) };
    /// Where the pointer was when [`HOVER`] was worked out, and whether Tab has changed the
    /// drawing plane since: the rubber band then follows without waiting for the pointer to move.
    static HOVER_AT: Cell<(Option<Pos2>, bool)> = const { Cell::new((None, false)) };
    /// The drawing plane Tab chose for the 3D Line tool; none until Tab is pressed.
    static PLANE: Cell<Option<DrawPlane>> = const { Cell::new(None) };
    /// How the 3D Line tool's rings have turned its drawing plane; none while it is not turned.
    static TURN: Cell<Option<PlaneTurn>> = const { Cell::new(None) };
    /// The turn a drag on a ring began with.
    static TURN_FROM: Cell<Option<PlaneTurn>> = const { Cell::new(None) };
    /// The 3D Line tool's plane the status bar named last.
    static SAID: Cell<Option<DrawPlane>> = const { Cell::new(None) };
    /// The 3D Line segments whose end the axis snap put on an X, Y or Z line through their start:
    /// (start, end, axis label). They are held along that axis when the line is made.
    static ON_AXIS: RefCell<Vec<(Vec3, Vec3, &'static str)>> = const { RefCell::new(Vec::new()) };
    /// The curve end the 3D Blend Curve tool took first.
    static BLEND_FIRST: RefCell<Option<CurveEnd>> = const { RefCell::new(None) };
    /// The curve end under the cursor while the 3D Blend Curve tool is on.
    static BLEND_HOVER: RefCell<Option<CurveEnd>> = const { RefCell::new(None) };
}

/// The 3D Line command: its tool draws in a plane that Tab steps through.
pub(crate) const LINE3D: &str = "sketch.line3d";

/// The least cosine between a sketch plane's normal and an axis for the plane to count as
/// square to that axis: a millionth of a radian, since cos t is about 1 - t*t/2. A plane that
/// near to XY is drawn on as XY, which leaves the sketch plane by up to a micrometre per metre from
/// the last point.
const ALONG: f64 = 1.0 - 0.5e-12;

/// A plane the 3D Line tool draws in: parallel to two of the active component's X, Y and Z axes
/// ([`sketch_axes`]), the ones the axis snap follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DrawPlane {
    Xy,
    Yz,
    Zx,
}

impl DrawPlane {
    /// In the order the kernel numbers a sketch frame's planes.
    const ALL: [Self; 3] = [Self::Xy, Self::Yz, Self::Zx];

    /// Its name, as shown: axis letters, the same in every language.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Xy => "XY",
            Self::Yz => "YZ",
            Self::Zx => "ZX",
        }
    }

    /// The plane Tab goes to from this one.
    fn next(self) -> Self {
        match self {
            Self::Xy => Self::Yz,
            Self::Yz => Self::Zx,
            Self::Zx => Self::Xy,
        }
    }

    /// The world directions of the two axes it is parallel to.
    fn axes(self, app: &SolveApp) -> Option<(Vec3, Vec3)> {
        let (x, y) = match self {
            Self::Xy => ("X", "Y"),
            Self::Yz => ("Y", "Z"),
            Self::Zx => ("Z", "X"),
        };
        Some((axis_dir(app, x)?, axis_dir(app, y)?))
    }

    /// The one a plane with unit normal `n` is parallel to, if it is parallel to any: the kernel
    /// says whether the normal runs along the plane's own axis, either way round.
    fn parallel_to(app: &SolveApp, n: Vec3) -> Option<Self> {
        [(Self::Xy, "Z"), (Self::Yz, "X"), (Self::Zx, "Y")]
            .into_iter()
            .find(|(_, axis)| {
                axis_dir(app, axis).is_some_and(|a| solidcraft_kernel::directions_aligned([n.x, n.y, n.z], [a.x, a.y, a.z], ALONG, true))
            })
            .map(|(plane, _)| plane)
    }
}

/// A drawing plane turned by its rings (#11935): the directions it had before, and the two angles
/// in degrees, about its x and then about its y as the first turn left it. Two reach every plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlaneTurn {
    x: Vec3,
    y: Vec3,
    angles: [f64; 2],
}

impl PlaneTurn {
    /// The plane's directions as the angles leave them, and those its rings turn about.
    fn axes(&self) -> TurnedAxes {
        TurnedAxes::new(self.x, self.y, self.angles.map(f64::to_radians))
    }
}

/// The turn of the drawing plane while the 3D Line tool runs: the plane as it is, by no angle,
/// until a ring or an angle has turned it.
fn plane_turn(app: &SolveApp, proj: &Proj) -> Option<PlaneTurn> {
    TURN.get().or_else(|| unturned_plane(app, LINE3D, proj).map(|(plane, _)| PlaneTurn { x: plane.x, y: plane.y, angles: [0.0; 2] }))
}

/// Turn the drawing plane to `turn`; by no angle it is the plane it was before, which follows the
/// view or Tab again.
fn set_turn(app: &mut SolveApp, turn: PlaneTurn) {
    let was = TURN.get();
    TURN.set((turn.angles != [0.0; 2]).then_some(turn));
    HOVER_AT.set((HOVER_AT.get().0, true));
    if was.is_some() != TURN.get().is_some() {
        say_plane(app);
    }
}

/// The two angles (degrees) the drawing plane is turned by, for the Sketch Palette.
pub(crate) fn plane_angles() -> [f64; 2] {
    TURN.get().map_or([0.0; 2], |turn| turn.angles)
}

/// The Sketch Palette's angles: turn the drawing plane by them.
pub(crate) fn set_plane_angles(app: &mut SolveApp, angles: [f64; 2]) {
    let Some(proj) = app.viewport.rect.map(|rect| crate::viewport::projection(app, rect)) else { return };
    if let Some(turn) = plane_turn(app, &proj).filter(|_| angles.iter().all(|a| a.is_finite())) {
        set_turn(app, PlaneTurn { angles, ..turn });
    }
}

/// Show the rings or not; without them the plane is not turned.
pub(crate) fn show_plane_rings(app: &mut SolveApp, on: bool) {
    app.preferences.sketch_plane_rings = on;
    if !on && TURN.take().is_some() {
        HOVER_AT.set((HOVER_AT.get().0, true));
        say_plane(app);
    }
}

/// The rings that turn the 3D Line tool's drawing plane, about its x and its y, where the plane
/// passes through the last point. None unless the Sketch Palette's option is on.
fn plane_triad(app: &SolveApp, cmd: &str, proj: &Proj) -> Option<crate::gizmo::Triad> {
    if !app.preferences.sketch_plane_rings || cmd != LINE3D || app.dialog.is_some() || !active(app) {
        return None;
    }
    // While a ring is dragged both keep the place they had when the drag began: a ring drawn on a
    // frame that turns with its own angle follows the pointer only half way.
    let turn = TURN_FROM.get().or_else(|| plane_turn(app, proj))?;
    Some(crate::gizmo::Triad {
        center: drawing_plane(app, LINE3D, proj)?.0.origin,
        translate: false,
        rotate: true,
        frame: turn.axes().about,
        axes: [false; 3],
        rings: [true, true, false],
        ball: false,
    })
}

/// The drawing plane of a design's 3D Line tool, kept with the tool while another design is open.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct KeptPlane {
    chosen: Option<DrawPlane>,
    turn: Option<PlaneTurn>,
}

/// Take the drawing plane of the design being left; a ring still held lets go.
pub(crate) fn take_plane() -> KeptPlane {
    TURN_FROM.set(None);
    KeptPlane { chosen: PLANE.take(), turn: TURN.take() }
}

/// Give the design being shown its drawing plane back.
pub(crate) fn put_plane(kept: KeptPlane) {
    TURN_FROM.set(None);
    PLANE.set(kept.chosen);
    TURN.set(kept.turn);
}

/// Whether `pos` is on a ring of the drawing plane: a press there turns the plane, and draws nothing.
pub(crate) fn on_plane_ring(app: &SolveApp, proj: &Proj, pos: Pos2) -> bool {
    app.tool.as_ref().is_some_and(|t| on_ring_of(app, t.cmd, proj, pos))
}

/// [`on_plane_ring`] for the tool of `cmd`.
fn on_ring_of(app: &SolveApp, cmd: &str, proj: &Proj, pos: Pos2) -> bool {
    plane_triad(app, cmd, proj).is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, pos))
}

/// Draw the drawing plane's rings and follow a drag on them, with the angle beside the pointer.
pub(crate) fn plane_rings(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj) {
    let id = egui::Id::unique("sc_sketch_plane_rings");
    let Some(triad) = app.tool.as_ref().and_then(|t| plane_triad(app, t.cmd, proj)) else {
        if TURN_FROM.take().is_some() {
            crate::gizmo::cancel(ui.ctx(), id);
        }
        return;
    };
    let Some(drag) = crate::gizmo::show_sticky_rings(ui, painter, proj, id, &triad, 0.0) else { return };
    let crate::gizmo::Change::Rotate { axis, angle } = drag.change else { return };
    let from = if drag.started { plane_turn(app, proj) } else { TURN_FROM.get() };
    // Tab, a restart of the tool or another design took the turn back while a ring was held: the
    // rest of that drag turns nothing.
    let Some(from) = from else {
        crate::gizmo::cancel(ui.ctx(), id);
        return;
    };
    TURN_FROM.set((!drag.done).then_some(from));
    let mut turn = from;
    if let Some(value) = turn.angles.get_mut(axis) {
        // Any angle, held at a multiple of 5° within a degree of it (free with the modifier).
        let to = value.to_radians() + angle;
        let to = if crate::tool_modifiers::manipulator_free() { to } else { crate::gizmo::sticky_angle(to) };
        // To a ten-thousandth of a degree, as the angle shows.
        *value = (crate::gizmo::within_turn(to).to_degrees() * 1e4).round() / 1e4;
        if let Some(p) = ui.input(|i| i.pointer.hover_pos()).filter(|_| !drag.done) {
            let tk = Tokens::get();
            let galley = painter.layout_no_wrap(format!("{value}°"), egui::FontId::monospace(tk.font_small), tk.text);
            let rect = Rect::from_min_size(p + vec2(18.0, -18.0 - galley.size().y), galley.size()).expand(4.0);
            painter.rect_filled(rect, 4.0, tk.panel);
            painter.galley(rect.min + vec2(4.0, 4.0), galley, tk.text);
        }
    }
    set_turn(app, turn);
    ui.ctx().request_repaint();
}

/// The command whose tool `id` runs as. A sketch started by 3D Sketch opens with 3D Line in it, so
/// Line there, from the ribbon, a menu or a key, is that tool again, with its drawing plane (#37399).
/// A sketch on a picked plane keeps Line as it is, also with 3D Sketch on.
pub(crate) fn tool_command<'a>(app: &SolveApp, id: &'a str) -> &'a str {
    if id != "sketch.line" {
        return id;
    }
    let Some(sketch) = app.session.active_sketch else { return id };
    let st = crate::open_meshing::session_world(&app.session);
    let no_plane = st.sketch(sketch).is_some_and(|ss| ss.sketch.view.three_d && ss.sketch.view.no_plane_chosen);
    if no_plane { LINE3D } else { id }
}

/// The drawing plane of `cmd`'s tool in a sketch whose plane has the unit normal `normal`: Tab's
/// choice, or else the one the sketch plane is parallel to. None for every tool but 3D Line, and
/// for a tilted sketch plane until Tab is pressed: clicks then land parallel to the sketch plane.
fn plane_choice(app: &SolveApp, cmd: &str, normal: Vec3) -> Option<DrawPlane> {
    (cmd == LINE3D).then(|| PLANE.get().or_else(|| DrawPlane::parallel_to(app, normal))).flatten()
}

/// The drawing plane the 3D Line tool shows, while that tool is active in a 3D sketch.
pub(crate) fn draw_plane(app: &SolveApp) -> Option<DrawPlane> {
    draw_plane_of(app, app.tool.as_ref().map(|t| t.cmd)?)
}

/// [`draw_plane`] for the tool of `cmd`.
fn draw_plane_of(app: &SolveApp, cmd: &str) -> Option<DrawPlane> {
    let st = crate::open_meshing::session_world(&app.session);
    let ss = app.session.active_sketch.and_then(|s| st.sketch(s)).filter(|ss| ss.sketch.view.three_d)?;
    if ss.sketch.view.no_plane_chosen && cmd == LINE3D && PLANE.get().is_none() {
        // The plane facing the view, until Tab chooses one.
        let (which, _) = cad_geom::sketch::plane_frame_facing(&ss.plane, app.cam.back(), ss.plane.origin, SIDE_MARGIN)?;
        return DrawPlane::ALL.get(which).copied();
    }
    plane_choice(app, cmd, ss.plane.normal())
}

/// What the status bar says of the 3D Line tool's drawing plane.
fn plane_hint(app: &SolveApp) -> String {
    if TURN.get().is_some() {
        return tr!(app, "sketch.hint.line3d_turned_plane").into();
    }
    match draw_plane(app) {
        Some(plane) => tr!(app, "sketch.hint.line3d_plane", plane = plane.name()),
        None => tr!(app, "sketch.hint.line3d_sketch_plane").into(),
    }
}

/// A tool was started: 3D Line begins in the plane it has before Tab is pressed, and says which.
pub(crate) fn tool_started(app: &mut SolveApp) {
    PLANE.set(None);
    TURN.set(None);
    TURN_FROM.set(None);
    if app.tool.as_ref().is_some_and(|t| t.cmd == LINE3D) && active(app) {
        say_plane(app);
    }
}

/// Name the 3D Line tool's drawing plane in the status bar.
fn say_plane(app: &mut SolveApp) {
    SAID.set(draw_plane(app));
    let hint = plane_hint(app);
    app.set_tool_hint(hint);
}

/// Each frame: the view was turned to face another side, so the plane 3D Line draws in, which
/// follows the view until Tab chooses one, has another name to show.
pub(crate) fn follow_view(app: &mut SolveApp) {
    if PLANE.get().is_none() && app.tool.as_ref().is_some_and(|t| t.cmd == LINE3D) && active(app) && SAID.get() != draw_plane(app) {
        say_plane(app);
    }
}

/// Tab while the 3D Line tool is active in a 3D sketch, with the keyboard in no box and no shortcut
/// being recorded: the next drawing plane, or for a turned one the plane it was before. Everywhere else Tab is left as it is. Only Tab is taken:
/// the other keys of the frame go on to their own handlers.
pub(crate) fn tab_shortcut(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.tool.as_ref().is_some_and(|t| t.cmd == LINE3D)
        || app.dialog.is_some()
        || !active(app)
        || ctx.memory(|memory| memory.focused().is_some())
        || crate::ui_kit::input_blocked()
        || crate::ui_kit::Container::modal_input_blocked(ctx)
        || crate::keymap::capturing(app)
        || !ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Tab))
    {
        return;
    }
    // egui would otherwise move the keyboard into the first panel control.
    ctx.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    // A ring still held lets go, or its drag would turn the plane again.
    TURN_FROM.set(None);
    if TURN.take().is_none() {
        PLANE.set(Some(draw_plane(app).map_or(DrawPlane::Xy, DrawPlane::next)));
    }
    HOVER_AT.set((HOVER_AT.get().0, true));
    say_plane(app);
    ctx.request_repaint();
}

/// How near the cursor an X, Y or Z line through the 3D Line tool's last point is taken (screen
/// px), as near as a curve end is for the 3D Blend Curve tool.
const AXIS_REACH: f32 = END_REACH;

/// How far along an axis from the last point the axis snap reaches (mm): a kilometre each way.
const AXIS_SPAN: f64 = 1.0e6;

/// An axis whose direction is this close to the view's (|cos|) is seen end on: it shows as a dot,
/// so the axis snap leaves it out.
const AXIS_END_ON: f64 = 0.999;

/// The 3D Blend Curve tool's command: it takes two curve ends, not points.
const BLEND: &str = "sketch.blend_curve3d";

/// How near the cursor a curve end is picked by the 3D Blend Curve tool (screen px).
const END_REACH: f32 = 10.0;

/// An end of a 3D curve of the sketch being edited: the sketch, the curve, which end, and where
/// it is.
#[derive(Clone, Debug, PartialEq)]
struct CurveEnd {
    sketch: u64,
    curve: String,
    end: WireEnd,
    at: Vec3,
}

impl CurveEnd {
    /// The end as `sketch.blend_curve3d` takes it: `w1.start`, `w1.end`.
    fn reference(&self) -> String {
        format!("{}.{}", self.curve, if self.end == WireEnd::End { "end" } else { "start" })
    }
}

/// A clicked drawn point's arrow length (screen px), under the Older sketch move handles preference.
const ARROW: f32 = 60.0;

/// Is the sketch being edited a 3D sketch?
pub fn active(app: &SolveApp) -> bool {
    // Asked at every frame: with no sketch open (a joint drag runs only then), the world is not
    // asked for, which would place a drag's frame, every moved body again (#6325).
    let Some(sketch) = app.session.active_sketch else { return false };
    crate::open_meshing::session_world(&app.session).sketch(sketch).is_some_and(|ss| ss.sketch.view.three_d)
}

fn takes(cmd: &str) -> bool {
    matches!(
        cmd,
        "sketch.line"
            | "sketch.arc.three_point"
            | "sketch.arc3d"
            | "sketch.spline.fit_point"
            | "sketch.point"
            | "sketch.line3d"
            | "sketch.spline3d"
            | "sketch.spline3d.control_point"
            | "sketch.point3d"
    )
}

/// The planar Control Point Spline tool: it is the planar tool, with all it does on the plane,
/// until a click lands off the sketch plane. From that click on, the points clicked are the
/// control points of a 3D curve.
fn lifts(cmd: &str) -> bool {
    cmd == "sketch.spline.control_point"
}

/// The two tools that draw a control point spline: the points clicked are its control points.
fn control_tool(cmd: &str) -> bool {
    lifts(cmd) || cmd == "sketch.spline3d.control_point"
}

/// Whether the curve `cmd`'s tool is drawing has left the plane: its points are in the chain.
fn lifted(cmd: &str) -> bool {
    CHAIN.with(|c| {
        let c = c.borrow();
        c.0 == Some(cmd) && !c.1.is_empty()
    })
}

/// The points a planar tool has taken so far, as world points on the sketch plane.
fn plane_points(app: &SolveApp, tool: &Tool) -> Vec<Vec3> {
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = app.session.active_sketch.and_then(|s| st.sketch(s)) else { return Vec::new() };
    tool.pts.iter().map(|(q, _)| ss.plane.to_world(*q)).collect()
}

/// Degree of the curve the control point spline tools draw, for their preview.
const CONTROL_DEGREE: u8 = 3;

/// Only 3D point-placing tools broaden sketch-point picking; ordinary selection stays local.
pub fn drawing(app: &SolveApp) -> bool {
    active(app) && app.tool.as_ref().is_some_and(|tool| takes(tool.cmd))
}

/// Points drawn in 3D: (wire id, fit index, point).
fn drawn_points(app: &SolveApp) -> Vec<(String, usize, Vec3)> {
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = app.session.active_sketch.and_then(|s| st.sketch(s)) else { return Vec::new() };
    ss.sketch.wires.iter().filter(|w| w.ink_diameter.is_none()).flat_map(|w| w.fit.iter().enumerate().map(|(i, p)| (w.id.clone(), i, *p))).collect()
}

/// Included 3D reference points in the active sketch: (point, link is lost).
fn linked_points(app: &SolveApp) -> Vec<(Vec3, bool)> {
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = app.session.active_sketch.and_then(|s| st.sketch(s)) else { return Vec::new() };
    let sk = &ss.sketch;
    if sk.view.hide_points || sk.view.hide_projected {
        return Vec::new();
    }
    sk.wires
        .iter()
        .filter(|w| w.ink_diameter.is_none() && w.fit.is_empty() && w.pts.len() == 1 && w.link.is_some())
        .filter_map(|w| {
            let link = w.link.as_deref().and_then(|l| sk.link(l));
            if link.is_some_and(|l| l.hidden) {
                return None;
            }
            w.pts.first().copied().map(|p| (p, link.is_some_and(|l| l.lost)))
        })
        .collect()
}

/// The control polygons of the control point splines drawn in 3D: each one's control points in
/// order.
pub fn control_polygons(app: &SolveApp) -> Vec<Vec<Vec3>> {
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = app.session.active_sketch.and_then(|s| st.sketch(s)) else { return Vec::new() };
    ss.sketch.wires.iter().filter(|w| w.control.is_some()).map(|w| w.fit.clone()).collect()
}

/// Closest point of segment a–b to the ray (o, d).
fn seg_ray_closest(a: Vec3, b: Vec3, o: Vec3, d: Vec3) -> Vec3 {
    let u = b - a;
    let w0 = a - o;
    let (aa, bb, cc) = (u.dot(u), u.dot(d), d.dot(d));
    let (dd, ee) = (u.dot(w0), d.dot(w0));
    let den = aa * cc - bb * bb;
    let s = if den.abs() < 1e-12 { 0.0 } else { ((bb * ee - cc * dd) / den).clamp(0.0, 1.0) };
    a + u * s
}

/// The X, Y and Z axes of the sketch's 3D space, as world directions, with their labels: the
/// active component's axes, which `sketch.constraint.along_axis` holds a line to.
fn sketch_axes(app: &SolveApp) -> Vec<(&'static str, Vec3)> {
    let frame = app.session.active_component_frame();
    [("X", Vec3::X), ("Y", Vec3::Y), ("Z", Vec3::Z)]
        .into_iter()
        .filter_map(|(label, axis)| {
            let d = cad_geom::affine::directed_unit(solidcraft_engine::doc::apply_vector(&frame, axis).into())?;
            Some((label, Vec3::from(d)))
        })
        .collect()
}

/// The world direction of the axis labelled `label` ("X", "Y" or "Z"), if it is one.
fn axis_dir(app: &SolveApp, label: &str) -> Option<Vec3> {
    sketch_axes(app).into_iter().find(|(name, _)| *name == label).map(|(_, d)| d)
}

/// The 3D Line tool's axis snap: the point under the cursor on the X, Y or Z line through `last`
/// that passes nearest the cursor on screen, within [`AXIS_REACH`], with the axis's label. None
/// while the suppress-snap keys are held, and for an axis seen end on.
fn axis_point(app: &SolveApp, proj: &Proj, pos: Pos2, last: Vec3) -> Option<(Vec3, &'static str)> {
    if crate::drag_snap::suppressed() {
        return None;
    }
    let (o, d) = proj.ray(pos);
    sketch_axes(app)
        .into_iter()
        .filter_map(|(label, axis)| {
            let p = cad_geom::vec_geom::axis_line_nearest_ray(last, axis, o, d, AXIS_END_ON, AXIS_SPAN)?;
            let s = proj.to_screen(p)?;
            let gap = cad_geom::dimension::screen_distance([s.x.into(), s.y.into()], [pos.x.into(), pos.y.into()]);
            (gap < f64::from(AXIS_REACH) && p != last).then_some((gap, p, label))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, p, label)| (p, label))
}

/// The 3D point under the cursor and what it snapped to: a drawn 3D point, a model vertex, a
/// point on a model edge or face, a sketch point, or the sketch plane.
pub fn point_at(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<(Vec3, &'static str)> {
    for (_, _, p) in drawn_points(app) {
        if proj.to_screen(p).is_some_and(|s| s.distance(pos) < 8.0) {
            return Some((p, "Pt"));
        }
    }
    for (p, _) in linked_points(app) {
        if proj.to_screen(p).is_some_and(|s| s.distance(pos) < 8.0) {
            return Some((p, "Pt"));
        }
    }
    let st = crate::open_meshing::session_world(&app.session);
    let ss = app.session.active_sketch.and_then(|s| st.sketch(s))?;
    let (o, d) = proj.ray(pos);
    for h in pick_3d(app, proj, pos) {
        match h {
            Hit::SketchPoint3d { at, .. } => return Some((at, "Pt")),
            Hit::SketchPoint { sketch, at, .. } => {
                if let Some(source) = st.sketch(sketch) {
                    return Some((source.plane.to_world(at), "Pt"));
                }
            }
            Hit::Vertex { point, .. } => return Some((point, "Vertex")),
            Hit::PointCloudPoint { point, .. } => return Some((point, "Cloud")),
            Hit::Edge { body, index, .. } => {
                let ws = crate::open_meshing::session_world(&app.session);
                let m = ws.body(&body)?.mesh();
                let e = m.edges.get(index)?;
                let best = e
                    .windows(2)
                    .map(|w| seg_ray_closest(w[0], w[1], o, d))
                    .min_by(|p, q| (*p - o).cross(d).len().total_cmp(&(*q - o).cross(d).len()))?;
                return Some((best, "Edge"));
            }
            Hit::Face { point, .. } => return Some((point, "Face")),
            _ => {}
        }
    }
    ss.plane.intersect_ray(o, d).map(|w| (w, "Plane"))
}

/// The dedicated 3D tools: every point they take is a world point. A click of one that snaps to
/// nothing lands on its drawing plane ([`drawing_plane`]), not on the sketch plane.
fn free_tool(cmd: &str) -> bool {
    matches!(cmd, "sketch.line3d" | "sketch.arc3d" | "sketch.spline3d" | "sketch.spline3d.control_point" | "sketch.point3d")
}

/// How much more squarely another of the sketch frame's planes must face the view than the
/// sketch plane itself to be drawn on: a cosine difference. The iso view faces all three alike,
/// so it keeps the sketch plane; a view turned clearly toward a side draws on that side.
pub(crate) const SIDE_MARGIN: f64 = 0.05;

/// The last point of the curve `cmd`'s tool is drawing.
fn chained(cmd: &str) -> Option<Vec3> {
    CHAIN.with(|c| {
        let c = c.borrow();
        c.1.last().copied().filter(|_| c.0 == Some(cmd))
    })
}

/// The plane a click of `cmd`'s tool lands on when it snaps to nothing, in the sketch being
/// edited, with its name as shown beside the cursor ("Plane" for the sketch plane, not shown).
///
/// For the dedicated 3D tools in a sketch started by 3D Sketch: through the last point placed (the
/// sketch origin before the first), the one of the sketch frame's XY, YZ and ZX planes that faces
/// the view most squarely ([`SIDE_MARGIN`]), so turning the view to look at a side draws on that
/// side (#19426). Once Tab has chosen a plane for 3D Line, that one, from any view.
///
/// On a sketch plane that was picked, 3D Line has Tab's plane, or else the sketch plane, through
/// the last point of its chain. Every other tool there, the planar tools, and every tool of a 2D
/// sketch have the sketch plane.
///
/// Once its rings have turned the plane, 3D Line has the turned one through that point.
pub(crate) fn drawing_plane(app: &SolveApp, cmd: &str, proj: &Proj) -> Option<(Plane, &'static str)> {
    let (mut plane, name) = unturned_plane(app, cmd, proj)?;
    let Some(turn) = TURN.get().filter(|_| cmd == LINE3D && active(app)) else { return Some((plane, name)) };
    let axes = turn.axes();
    (plane.x, plane.y) = (axes.x, axes.y);
    Some((plane, "Plane"))
}

/// [`drawing_plane`] without the turn by its rings.
fn unturned_plane(app: &SolveApp, cmd: &str, proj: &Proj) -> Option<(Plane, &'static str)> {
    let st = crate::open_meshing::session_world(&app.session);
    let ss = app.session.active_sketch.and_then(|s| st.sketch(s))?;
    let view = &ss.sketch.view;
    if !view.three_d || !free_tool(cmd) {
        return Some((ss.plane, "Plane"));
    }
    if view.no_plane_chosen {
        // The kernel says which of the sketch frame's planes faces the view, or is square to the
        // axis of Tab's plane, as the plane through the last point.
        let toward = match PLANE.get().filter(|_| cmd == LINE3D) {
            Some(DrawPlane::Xy) => ss.plane.normal(),
            Some(DrawPlane::Yz) => ss.plane.x,
            Some(DrawPlane::Zx) => ss.plane.y,
            None => proj.cam.back(),
        };
        let last = chained(cmd).or_else(|| last_placed(app)).unwrap_or(ss.plane.origin);
        let (which, plane) = cad_geom::sketch::plane_frame_facing(&ss.plane, toward, last, SIDE_MARGIN)?;
        return Some((plane, DrawPlane::ALL.get(which)?.name()));
    }
    let mut plane = ss.plane;
    if cmd != LINE3D {
        return Some((plane, "Plane"));
    }
    plane.origin = chained(cmd).unwrap_or(plane.origin);
    let choice = plane_choice(app, cmd, ss.plane.normal());
    if let Some(axes) = choice.and_then(|choice| choice.axes(app)) {
        (plane.x, plane.y) = axes;
    }
    Some((plane, choice.map_or("Plane", DrawPlane::name)))
}

/// Remember `p`, the last point clicked of the curve or point just made, by the drawn point it
/// became: it is followed when it moves, and forgotten when it is deleted or undone.
fn remember_last(app: &SolveApp, p: Vec3) {
    let made = drawn_points(app).into_iter().rev().find(|(_, _, q)| q.dist(p) < 1e-6).map(|(wire, index, _)| (wire, index));
    LAST.with(|l| *l.borrow_mut() = picked_as(app, made));
}

/// Where the last point placed is now, in the sketch being edited.
fn last_placed(app: &SolveApp) -> Option<Vec3> {
    let (wire, index) = in_open_sketch(app, LAST.with(|l| l.borrow().clone()))?;
    drawn_points(app).into_iter().find(|(id, k, _)| *id == wire && *k == index).map(|(_, _, p)| p)
}

/// The point `cmd`'s tool takes under the cursor: [`point_at`]'s snap, or where that snaps to
/// nothing, the point of the tool's [`drawing_plane`]. The 3D Line tool also snaps to an axis
/// through its last point.
fn tool_point(app: &SolveApp, cmd: &str, proj: &Proj, pos: Pos2) -> Option<(Vec3, &'static str)> {
    let snapped = point_at(app, proj, pos);
    if !free_tool(cmd) {
        return snapped;
    }
    // A point, a vertex or an edge under the cursor comes first; then an axis through the last
    // point; then a face or the drawing plane.
    if cmd == LINE3D
        && snapped.is_none_or(|(_, label)| matches!(label, "Plane" | "Face"))
        && let Some(on_axis) = chained(cmd).and_then(|last| axis_point(app, proj, pos, last))
    {
        return Some(on_axis);
    }
    if snapped.is_some_and(|(_, label)| label != "Plane") {
        return snapped;
    }
    let (plane, _) = drawing_plane(app, cmd, proj)?;
    let (o, d) = proj.ray(pos);
    plane.intersect_ray(o, d).map(|w| (w, "Plane"))
}

/// The sketch-plane coordinates of `p` when it lies on the plane.
fn on_plane(app: &SolveApp, p: Vec3) -> Option<Vec2> {
    let st = crate::open_meshing::session_world(&app.session);
    let ss = app.session.active_sketch.and_then(|s| st.sketch(s))?;
    let q = ss.plane.to_local(p);
    (ss.plane.to_world(q).dist(p) < 1e-6).then_some(q)
}

fn chain() -> Vec<Vec3> {
    CHAIN.with(|c| c.borrow().1.clone())
}

/// Forget the points of a 3D curve being drawn. They belong to the design that was open, so
/// switching designs drops them, and Undo in the next design cannot take one back.
pub fn clear_chain() {
    set_chain(None, Vec::new());
}

/// Set the chain being drawn. A new, empty chain forgets the axis snaps of the old one
/// ([`ON_AXIS`]): the two are kept and dropped together, so a chain kept across a restart of its
/// tool keeps the axes its segments snapped to.
fn set_chain(cmd: Option<&'static str>, pts: Vec<Vec3>) {
    if pts.is_empty() {
        ON_AXIS.with(|a| a.borrow_mut().clear());
    }
    CHAIN.with(|c| *c.borrow_mut() = (cmd, pts));
}

/// The end of a 3D curve of the sketch being edited that is nearest `pos`, within [`END_REACH`]:
/// an end of a curve drawn in 3D or of a model edge included in the sketch.
fn end_at(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<CurveEnd> {
    let st = crate::open_meshing::session_world(&app.session);
    let sketch = app.session.active_sketch?;
    let ss = st.sketch(sketch)?;
    ss.sketch
        .wires
        .iter()
        .filter(|w| w.pts.len() >= 2 && w.ink_diameter.is_none())
        .flat_map(|w| [(w, WireEnd::Start, w.pts.first()), (w, WireEnd::End, w.pts.last())])
        .filter_map(|(w, end, at)| {
            let at = *at?;
            let away = (proj.to_screen(at)? - pos).length();
            (away < END_REACH).then(|| (away, CurveEnd { sketch, curve: w.id.clone(), end, at }))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, end)| end)
}

/// The end the 3D Blend Curve tool took first, where it is now: its curve may have moved since
/// (an undo, a constraint solved). It is let go when its curve is gone or another sketch is being
/// edited, so the next click takes a first end again.
fn first_end(app: &SolveApp) -> Option<CurveEnd> {
    let first = BLEND_FIRST.with(|f| f.borrow().clone())?;
    let st = crate::open_meshing::session_world(&app.session);
    let ss = if app.session.active_sketch == Some(first.sketch) { st.sketch(first.sketch) } else { None };
    let at = ss.and_then(|ss| {
        let w = ss.sketch.wires.iter().find(|w| w.id == first.curve && w.pts.len() >= 2)?;
        if first.end == WireEnd::Start { w.pts.first().copied() } else { w.pts.last().copied() }
    });
    let now = at.map(|at| CurveEnd { at, ..first });
    BLEND_FIRST.with(|f| f.borrow_mut().clone_from(&now));
    now
}

/// The curve a 3D Blend Curve from `a` to `b` would be, as world points: what the command makes.
fn blend_polyline(app: &SolveApp, a: &CurveEnd, b: &CurveEnd) -> Vec<Vec3> {
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = app.session.active_sketch.and_then(|s| st.sketch(s)) else { return Vec::new() };
    match ss.sketch.blend_control_points((a.curve.as_str(), a.end), (b.curve.as_str(), b.end)) {
        Ok((control, _)) => solidcraft_engine::sketch::control_polyline(&control, CONTROL_DEGREE),
        Err(_) => Vec::new(),
    }
}

/// A click of the 3D Blend Curve tool: the first takes a curve end, the second takes another and
/// makes the curve. The tool stays for the next one.
fn blend_click(app: &mut SolveApp, proj: &Proj, pos: Pos2) {
    let Some(end) = end_at(app, proj, pos) else {
        app.set_status(tr!(app, "sketch.blend_curve3d.no_end"), true);
        return;
    };
    let first = first_end(app);
    BLEND_FIRST.with(|f| *f.borrow_mut() = None);
    match first {
        // A second click on the end just taken (a double-click, say) keeps it.
        Some(first) if first.curve != end.curve || first.end != end.end => {
            let r = app.run(BLEND, json!({"a": first.reference(), "b": end.reference()}));
            report(app, r);
        }
        _ => BLEND_FIRST.with(|f| *f.borrow_mut() = Some(end)),
    }
}

/// The 3D Blend Curve tool's preview: the end taken, the end under the cursor, and the curve a
/// click there would make.
fn blend_preview(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    // Drawn straight onto the view: its side's colours (#4146).
    let tk = Tokens::view();
    let stroke = Stroke::new(1.5, tk.sketch_accent);
    // What is being drawn is as thick as the sketch's curves (#12374).
    let drawn = Stroke::new(crate::prefs::sketch_line_width(&app.preferences, 1.5), tk.sketch_accent);
    let first = first_end(app);
    let hover = BLEND_HOVER.with(|h| h.borrow().clone());
    for end in first.iter().chain(&hover) {
        if let Some(s) = proj.to_screen(end.at) {
            painter.circle_stroke(s, 6.0, stroke);
        }
    }
    if let (Some(a), Some(b)) = (&first, &hover) {
        let curve: Vec<Pos2> = blend_polyline(app, a, b).into_iter().filter_map(|p| proj.to_screen(p)).collect();
        if curve.len() >= 2 {
            painter.add(Shape::line(curve, drawn));
        }
    }
}

/// The pointer moved: remember where a click would put the point.
pub fn on_hover(app: &SolveApp, proj: &Proj, pos: Pos2) {
    let blending = app.tool.as_ref().is_some_and(|t| t.cmd == BLEND) && active(app);
    BLEND_HOVER.with(|h| *h.borrow_mut() = if blending { end_at(app, proj, pos) } else { None });
    if !blending {
        // Another tool, or none: an end taken earlier is forgotten.
        BLEND_FIRST.with(|f| *f.borrow_mut() = None);
    }
    let h = app
        .tool
        .as_ref()
        .filter(|t| (takes(t.cmd) || lifts(t.cmd)) && active(app) && !on_plane_ring(app, proj, pos))
        .and_then(|t| tool_point(app, t.cmd, proj, pos));
    HOVER.with(|x| *x.borrow_mut() = h);
    HOVER_AT.set((Some(pos), false));
}

/// A click while a drawing tool is active in a 3D sketch (true: handled here).
pub fn on_click(app: &mut SolveApp, tool: &mut Tool, proj: &Proj, pos: Pos2) -> bool {
    if lifts(tool.cmd) && active(app) {
        // On the plane the planar tool takes the click, as in any sketch. The first click off
        // the plane lifts the curve: the points taken so far go with it.
        let Some((p, _)) = tool_point(app, tool.cmd, proj, pos) else { return false };
        let mut c = if lifted(tool.cmd) {
            chain()
        } else if on_plane(app, p).is_some() {
            return false;
        } else {
            let taken = plane_points(app, tool);
            tool.pts.clear();
            tool.picks.clear();
            crate::sketch_dims::reset(tool);
            taken
        };
        if !repeats(&c, p) {
            c.push(p);
        }
        set_chain(Some(tool.cmd), c);
        return true;
    }
    if tool.cmd == BLEND && active(app) {
        blend_click(app, proj, pos);
        return true;
    }
    if !takes(tool.cmd) || !active(app) {
        return false;
    }
    if on_ring_of(app, tool.cmd, proj, pos) {
        return true;
    }
    let Some((p, snap)) = tool_point(app, tool.cmd, proj, pos) else { return true };
    if CHAIN.with(|c| c.borrow().0) != Some(tool.cmd) {
        set_chain(Some(tool.cmd), Vec::new());
    }
    if tool.cmd == LINE3D
        && axis_dir(app, snap).is_some()
        && let Some(a) = chain().last().copied()
    {
        ON_AXIS.with(|on| on.borrow_mut().push((a, p, snap)));
    }
    // A second click on the point just taken (a double-click, say) adds nothing to a curve: the
    // commands refuse two neighbouring points that are the same (#22910). The point tools take it.
    if !matches!(tool.cmd, "sketch.point" | "sketch.point3d") && repeats(&chain(), p) {
        return true;
    }
    match tool.cmd {
        "sketch.point" => {
            let r = match on_plane(app, p) {
                Some(q) => app.run("sketch.point", json!({"point": [q.x, q.y]})),
                None => app.run("sketch.point3d", json!({"point": [p.x, p.y, p.z]})),
            };
            report(app, r);
        }
        "sketch.point3d" => {
            // The dedicated 3D Point tool: every click is a world point, and the tool stays.
            let r = app.run("sketch.point3d", json!({"point": [p.x, p.y, p.z]}));
            if r.is_ok() {
                remember_last(app, p);
            }
            report(app, r);
        }
        "sketch.line" => {
            if let Some(a) = chain().last().copied() {
                let r = match (on_plane(app, a), on_plane(app, p)) {
                    (Some(qa), Some(qb)) => {
                        let infer = app.preferences.sketch_infer_constraints;
                        app.run("sketch.line", json!({"points": [[qa.x, qa.y], [qb.x, qb.y]], "infer": infer}))
                    }
                    _ => app.run("sketch.line3d", json!({"points": [[a.x, a.y, a.z], [p.x, p.y, p.z]]})),
                };
                report(app, r);
            }
            let mut c = chain();
            c.push(p);
            set_chain(Some(tool.cmd), c);
        }
        "sketch.arc.three_point" | "sketch.arc3d" => {
            let mut c = chain();
            c.push(p);
            if c.len() >= 3 {
                // Same click order as the 2D tool: start, end, then a point on the arc.
                let (a, e, t) = (c[0], c[1], c[2]);
                let r = match (on_plane(app, a), on_plane(app, e), on_plane(app, t)) {
                    (Some(qa), Some(qe), Some(qt)) if tool.cmd == "sketch.arc.three_point" => {
                        app.run("sketch.arc.three_point", json!({"start": [qa.x, qa.y], "end": [qe.x, qe.y], "through": [qt.x, qt.y]}))
                    }
                    _ => app.run("sketch.arc3d", json!({"start": [a.x, a.y, a.z], "through": [t.x, t.y, t.z], "end": [e.x, e.y, e.z]})),
                };
                if r.is_ok() && free_tool(tool.cmd) {
                    remember_last(app, t);
                }
                report(app, r);
                c.clear();
            }
            set_chain(Some(tool.cmd), c);
        }
        _ => {
            let mut c = chain();
            c.push(p);
            set_chain(Some(tool.cmd), c);
        }
    }
    true
}

/// Take back the last point of a spline being placed in a 3D sketch (true: one was taken back).
/// The 3D Spline tools and a planar spline tool that has left the plane keep their points here,
/// not in the tool's own `pts`. A line or arc is not taken back here: each segment is drawn as it
/// is clicked, so Undo removes the segment.
pub fn undo_spline_point(app: &SolveApp) -> bool {
    // The chain is the app's, not a design's: only a 3D sketch that is open now owns a pending point.
    let Some(tool) = app.tool.as_ref().filter(|_| active(app)) else { return false };
    if !matches!(
        tool.cmd,
        "sketch.spline3d"
            | "sketch.spline3d.control_point"
            | "sketch.spline.fit_point"
            | "sketch.spline.control_point"
            | "sketch.spline.control_point_5"
    ) {
        return false;
    }
    let (cmd, mut pts) = CHAIN.with(|c| c.borrow().clone());
    if cmd != Some(tool.cmd) || pts.pop().is_none() {
        return false;
    }
    set_chain(cmd, pts);
    true
}

/// Is `p` the point the chain already ends at? The same click gives the very same point.
fn repeats(chain: &[Vec3], p: Vec3) -> bool {
    chain.last() == Some(&p)
}

fn report(app: &mut SolveApp, r: Result<Value, String>) {
    if let Err(e) = r {
        app.set_status(e, true);
    }
}

/// Right-click / Esc while drawing in 3D: a spline is made from its points (a control point
/// spline in 3D needs three), a line chain ends (true: handled here; the tool stays for the next
/// curve).
pub fn finish(app: &mut SolveApp) -> bool {
    if app.tool.as_ref().is_some_and(|t| t.cmd == BLEND) {
        // The 3D Blend Curve tool lets go of the end it took and stays; with none taken, it ends.
        return BLEND_FIRST.with(|f| f.borrow_mut().take()).is_some();
    }
    let (cmd, pts) = CHAIN.with(|c| c.borrow().clone());
    let Some(cmd) = cmd.filter(|c| app.tool.as_ref().is_some_and(|t| t.cmd == *c)) else {
        set_chain(None, Vec::new());
        return false;
    };
    if pts.is_empty() {
        set_chain(None, Vec::new());
        return false;
    }
    if cmd == "sketch.spline.fit_point" && pts.len() >= 2 {
        let r = if pts.iter().all(|p| on_plane(app, *p).is_some()) {
            let q: Vec<Value> = pts.iter().filter_map(|p| on_plane(app, *p)).map(|q| json!([q.x, q.y])).collect();
            app.run("sketch.spline.fit_point", json!({ "points": q }))
        } else {
            let q: Vec<Value> = pts.iter().map(|p| json!([p.x, p.y, p.z])).collect();
            app.run("sketch.spline3d", json!({ "points": q }))
        };
        report(app, r);
    }
    if lifts(cmd) && pts.len() >= 2 {
        // The planar tool's curve left the plane: it is the 3D control point spline.
        let q: Vec<Value> = pts.iter().map(|p| json!([p.x, p.y, p.z])).collect();
        let r = app.run("sketch.spline3d.control_point", json!({ "points": q }));
        // A 3D control point spline is a cubic: the Degree row applies on the plane (#12323).
        if r.is_ok() && app.tool.as_ref().is_some_and(|t| t.spline_degree != 3) {
            app.set_status(tr!(app, "ui.spline_degree_3d_cubic"), false);
        }
        report(app, r);
    }
    // The dedicated 3D tools keep every point as a world point: no on-plane downgrade.
    if cmd == LINE3D && pts.len() >= 2 {
        make_line(app, &pts);
    } else if matches!(cmd, "sketch.spline3d" | "sketch.spline3d.control_point") && pts.len() >= 2 {
        let q: Vec<Value> = pts.iter().map(|p| json!([p.x, p.y, p.z])).collect();
        let r = app.run(cmd, json!({ "points": q }));
        if let (true, Some(p)) = (r.is_ok(), pts.last()) {
            remember_last(app, *p);
        }
        report(app, r);
    }
    set_chain(Some(cmd), Vec::new());
    true
}

/// Make the 3D Line tool's chain through `pts`, and hold each segment the axis snap drew along
/// its axis (`sketch.constraint.along_axis`), in one undo step. The segments along one axis are
/// held by one call, so a chain adds at most three steps to merge, however long it is, and a
/// full history never drops the step that made the line before the merge.
fn make_line(app: &mut SolveApp, pts: &[Vec3]) {
    let (doc, mark) = (app.session.doc.clone(), crate::undo_merge::UndoMark::of(&app.session.undo));
    let q: Vec<Value> = pts.iter().map(|p| json!([p.x, p.y, p.z])).collect();
    let made = match app.run(LINE3D, json!({ "points": q })) {
        Ok(made) => made,
        Err(e) => {
            app.set_status(e, true);
            return;
        }
    };
    if let Some(p) = pts.last() {
        remember_last(app, *p);
    }
    let curves: Vec<&str> = made.get("curves").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    let on_axis = ON_AXIS.with(|a| a.borrow().clone());
    let mut held = false;
    for axis in ["X", "Y", "Z"] {
        let lines: Vec<&str> = pts
            .windows(2)
            .zip(&curves)
            .filter(|(w, _)| on_axis.iter().any(|(a, b, snapped)| *a == w[0] && *b == w[1] && *snapped == axis))
            .map(|(_, line)| *line)
            .collect();
        if lines.is_empty() {
            continue;
        }
        let r = app.run("sketch.constraint.along_axis", json!({ "lines": lines, "axis": axis.to_lowercase() }));
        held |= r.is_ok();
        report(app, r);
    }
    if held {
        crate::undo_merge::merge_undo(&mut app.session.undo, &doc, &mark, crate::command_label(LINE3D));
    }
}

/// Half the side of the square that shows the drawing plane (screen px, where the plane faces the view).
const PLANE_MARK_PX: f64 = 90.0;

/// The corners in the world of the square that shows where `cmd`'s tool draws: in its
/// [`drawing_plane`], round the point that plane passes through, and as large on screen at any zoom.
pub(crate) fn plane_mark_corners(app: &SolveApp, cmd: &str, proj: &Proj) -> Option<[Vec3; 4]> {
    let (plane, _) = drawing_plane(app, cmd, proj)?;
    let half = crate::gizmo::mm_per_px(proj, plane.origin)? * PLANE_MARK_PX;
    Some(square_corners(&plane, half))
}

/// Show the plane a dedicated 3D tool draws in (#41292), in the colours of the origin planes.
/// Under the rubber band. A plane seen edge on shows as a line.
fn plane_mark(app: &SolveApp, cmd: &str, painter: &egui::Painter, proj: &Proj, tk: &Tokens) {
    let Some(corners) = plane_mark_corners(app, cmd, proj) else { return };
    let quad: Option<Vec<Pos2>> = corners.into_iter().map(|p| proj.to_screen(p)).collect();
    if let Some(quad) = quad {
        painter.extend(crate::viewport::projected_polygon(&quad, tk.construction_plane, Stroke::new(1.0, tk.origin_plane_edge)));
    }
}

/// Rubber band and snap marker of the curve being drawn in 3D (true: drawn here).
pub fn preview(app: &SolveApp, t: &Tool, painter: &egui::Painter, proj: &Proj) -> bool {
    if t.cmd == BLEND && active(app) {
        blend_preview(app, painter, proj);
        return true;
    }
    if let (Some(pos), true) = HOVER_AT.get() {
        // Tab changed the drawing plane under a resting pointer: the point it is over moved.
        HOVER_AT.set((Some(pos), false));
        if t.cmd == LINE3D && active(app) {
            let h = tool_point(app, t.cmd, proj, pos);
            HOVER.with(|x| *x.borrow_mut() = h);
        }
    }
    let hover = HOVER.with(|h| *h.borrow());
    // The planar Control Point Spline tool draws its own preview until its curve has left the
    // plane, or the cursor is where a click would lift it.
    let lifting = lifts(t.cmd) && active(app) && (lifted(t.cmd) || hover.is_some_and(|(h, _)| on_plane(app, h).is_none()));
    if !lifting && (!takes(t.cmd) || !active(app)) {
        return false;
    }
    // Drawn straight onto the view: its side's colours (#4146).
    let tk = Tokens::view();
    if free_tool(t.cmd) {
        plane_mark(app, t.cmd, painter, proj, &tk);
    }
    let stroke = Stroke::new(1.5, tk.sketch_accent);
    // What is being drawn is as thick as the sketch's curves (#12374).
    let drawn = Stroke::new(crate::prefs::sketch_line_width(&app.preferences, 1.5), tk.sketch_accent);
    let pts = if lifts(t.cmd) && !lifted(t.cmd) {
        plane_points(app, t)
    } else if CHAIN.with(|c| c.borrow().0) == Some(t.cmd) {
        chain()
    } else {
        Vec::new()
    };
    let mut all: Vec<Pos2> = pts.iter().filter_map(|p| proj.to_screen(*p)).collect();
    if t.cmd == LINE3D
        && let (Some((h, label)), Some(a)) = (hover, pts.last().copied())
        && let Some(dir) = axis_dir(app, label)
    {
        // The axis the point snapped to, through the last point, in that axis's colour.
        let colour = match label {
            "X" => tk.axis_x,
            "Y" => tk.axis_y,
            _ => tk.axis_z,
        };
        let reach = 2.0 * h.dist(a);
        let ends: Vec<Pos2> = [a - dir * reach, a + dir * reach].into_iter().filter_map(|p| proj.to_screen(p)).collect();
        painter.extend(crate::ui_kit::dashed_line(&ends, painter.clip_rect(), Stroke::new(1.0, colour), 6.0, 4.0));
    }
    if let Some((h, label)) = hover
        && let Some(s) = proj.to_screen(h)
    {
        if t.cmd != "sketch.point" && !pts.is_empty() {
            all.push(s);
        }
        painter.circle_stroke(s, if label == "Plane" { 3.0 } else { 6.0 }, stroke);
        // Beside the cursor: what the point snapped to, or the plane a dedicated 3D tool draws in.
        let shown = if label == "Plane" { drawing_plane(app, t.cmd, proj).map(|(_, name)| name) } else { Some(label) };
        if let Some(label) = shown.filter(|label| *label != "Plane") {
            let galley = painter.layout_no_wrap(label.to_owned(), egui::FontId::proportional(solidcraft_theme::Tokens::get().font_micro), tk.text);
            let hint = egui::Align2::LEFT_BOTTOM.anchor_size(s + vec2(10.0, -14.0), galley.size());
            let hint = crate::tool_cursor::clear_of_badge(app, painter, proj.rect, hint);
            painter.galley(hint.min, galley, tk.text);
            crate::scenario::publish_rect("viewport:snap_hint", hint);
        }
        let start = crate::tool_cursor::readout_at(painter, proj.rect, s);
        let xyz = format!("{}, {}, {}", crate::prefs::show_mm(app, h.x, 1), crate::prefs::show_mm(app, h.y, 1), crate::prefs::show_mm(app, h.z, 1));
        crate::sketch_cursor_readout::paint(painter, start, xyz);
    }
    if matches!(t.cmd, "sketch.arc.three_point" | "sketch.arc3d") && pts.len() == 2 {
        // The arc the third click would finish: from the first point to the second, through the cursor.
        let poly = match hover.map(|(h, _)| h) {
            Some(h) => match solidcraft_engine::sketch::arc_from_3_points(pts[0], h, pts[1]) {
                Some(a) => solidcraft_engine::sketch::arc_polyline(&a, 0.2),
                None => vec![pts[0], h, pts[1]],
            },
            None => vec![pts[0], pts[1]],
        };
        let screen: Vec<Pos2> = poly.into_iter().filter_map(|p| proj.to_screen(p)).collect();
        painter.add(Shape::line(screen, drawn));
    } else if control_tool(t.cmd) && all.len() >= 2 {
        // The control polygon through the points clicked and the cursor, dashed, and the curve
        // they shape (two points: the polygon's one leg is the curve).
        let mut w: Vec<Vec3> = pts.clone();
        if let Some((h, _)) = hover {
            w.push(h);
        }
        let poly: Vec<Pos2> = solidcraft_engine::sketch::control_polyline(&w, CONTROL_DEGREE).into_iter().filter_map(|p| proj.to_screen(p)).collect();
        if poly.len() >= 2 && w.len() >= 3 {
            painter.extend(crate::ui_kit::dashed_line(&all, painter.clip_rect(), Stroke::new(1.0, tk.rubber_band), 4.0, 3.0));
            painter.add(Shape::line(poly, drawn));
        } else {
            painter.add(Shape::line(all, drawn));
        }
    } else if matches!(t.cmd, "sketch.spline.fit_point" | "sketch.spline3d") && all.len() >= 2 {
        let mut w: Vec<Vec3> = pts.clone();
        if let Some((h, _)) = hover {
            w.push(h);
        }
        let poly: Vec<Pos2> = solidcraft_engine::sketch::fit_polyline(&w).into_iter().filter_map(|p| proj.to_screen(p)).collect();
        painter.add(Shape::line(poly, drawn));
    } else {
        painter.add(Shape::line(all, drawn));
    }
    true
}

// ---------------------------------------------------------------------------------------------
// Dragging drawn points

/// The drawn 3D point under `pos`: (wire id, fit index, point).
pub(crate) fn drawn_at(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<(String, usize, Vec3)> {
    drawn_points(app).into_iter().find(|(_, _, p)| proj.to_screen(*p).is_some_and(|s| s.distance(pos) < 8.0))
}

/// A selected drawn 3D point: the design (`Session::uid`) and sketch it was picked in, its wire
/// id and fit index. Another sketch or design can have a wire of the same id, so the point
/// counts only while its own sketch is the one being edited (#29821).
#[derive(Clone, PartialEq, Eq)]
struct Picked {
    session: u64,
    sketch: u64,
    wire: String,
    index: usize,
}

/// Keep `(wire, index)` as the selected drawn point of the sketch being edited, or none.
pub(crate) fn pick(app: &SolveApp, point: Option<(String, usize)>) {
    SELECTED.with(|t| *t.borrow_mut() = picked_as(app, point));
}

/// `(wire, index)` as a point of the sketch being edited.
fn picked_as(app: &SolveApp, point: Option<(String, usize)>) -> Option<Picked> {
    point.zip(app.session.active_sketch).map(|((wire, index), sketch)| Picked { session: app.session.uid, sketch, wire, index })
}

/// `p`'s wire id and fit index when it is of the sketch being edited.
fn in_open_sketch(app: &SolveApp, p: Option<Picked>) -> Option<(String, usize)> {
    let p = p?;
    (p.session == app.session.uid && Some(p.sketch) == app.session.active_sketch).then_some((p.wire, p.index))
}

/// The selected drawn point (wire id, fit index) when it is of the sketch being edited.
fn picked(app: &SolveApp) -> Option<(String, usize)> {
    in_open_sketch(app, SELECTED.with(|t| t.borrow().clone()))
}

/// The selected drawn point and where it is now.
pub(crate) fn selected(app: &SolveApp) -> Option<(String, usize, Vec3)> {
    let (w, i) = picked(app)?;
    drawn_points(app).into_iter().find(|(id, k, _)| *id == w && *k == i)
}

fn unit(v: egui::Vec2) -> Option<egui::Vec2> {
    (v.length() > 1e-3).then(|| v / v.length())
}

/// The selected point's arrows (sketch_move_classic only): (axis or None for the square, tip, base).
fn handles(app: &SolveApp, proj: &Proj) -> Vec<(Option<Vec3>, Pos2, Pos2)> {
    if !app.preferences.sketch_move_classic {
        return Vec::new();
    }
    let Some((_, _, p)) = selected(app) else { return Vec::new() };
    let Some(base) = proj.to_screen(p) else { return Vec::new() };
    let mut out = Vec::new();
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        if let Some(t) = proj.to_screen(p + axis)
            && let Some(dir) = unit(t - base)
        {
            out.push((Some(axis), base + dir * ARROW, base));
        }
    }
    out.push((None, base + vec2(14.0, -14.0), base));
    out
}

/// A click without a tool: a drawn 3D point is selected (true: handled).
pub fn click(app: &mut SolveApp, proj: &Proj, pos: Pos2) -> bool {
    if handles(app, proj).iter().any(|(_, tip, _)| tip.distance(pos) < 9.0) {
        return true;
    }
    let hit = if active(app) { drawn_at(app, proj, pos) } else { None };
    pick(app, hit.as_ref().map(|(w, i, _)| (w.clone(), *i)));
    let Some((w, _, p)) = hit else { return false };
    let [x, y, z] = [p.x, p.y, p.z].map(|v| crate::prefs::show_mm(app, v, 1));
    let hint = if app.preferences.sketch_move_classic {
        tr!(app, "sketch.point_3d_hint_arrows", name = &w, x = &x, y = &y, z = &z)
    } else {
        tr!(app, "sketch.point_3d_hint", name = &w, x = &x, y = &y, z = &z)
    };
    app.set_tool_hint(hint);
    true
}

/// The selected drawn curve, for Delete.
pub fn delete_selected(app: &mut SolveApp) -> bool {
    let Some((w, _)) = picked(app) else { return false };
    SELECTED.with(|t| t.borrow_mut().take());
    let r = app.run("sketch.delete", json!({ "entities": [w] }));
    report(app, r);
    true
}

/// A drag in progress: its axis or its plane's normal, the undo history when it began and the
/// pointer's offset.
#[derive(Clone)]
struct Drag {
    axis: Option<Vec3>,
    /// The drag plane's normal when there is no axis: the view direction at the press, or the
    /// sketch plane's normal for the square of the older handles.
    normal: Vec3,
    start: crate::undo_merge::GestureStart,
    grab: Vec3,
}

/// A drag starting on a drawn 3D point (true: taken).
pub fn drag_start(app: &SolveApp, proj: &Proj, press: Pos2) -> bool {
    if !active(app) {
        return false;
    }
    // The view direction at the press: the drag plane faces the camera for the whole drag.
    let view = proj.ray(press).1;
    let (axis, normal, p) = if app.preferences.sketch_move_classic {
        let Some((axis, _, _)) = handles(app, proj).into_iter().find(|(_, tip, _)| tip.distance(press) < 9.0) else { return false };
        let Some((_, _, p)) = selected(app) else { return false };
        // The older handles' square stays in the sketch plane, as its hint says.
        (axis, sketch_normal(app).unwrap_or(view), p)
    } else {
        let Some((w, i, p)) = drawn_at(app, proj, press) else { return false };
        pick(app, Some((w, i)));
        (None, view, p)
    };
    let grab = target(proj, press, axis, normal, p).map(|g| p - g).unwrap_or(Vec3::ZERO);
    DRAG.with(|d| *d.borrow_mut() = Some(Drag { axis, normal, start: crate::undo_merge::GestureStart::of(&app.session.undo), grab }));
    true
}

/// The open sketch's plane normal, in the world.
fn sketch_normal(app: &SolveApp) -> Option<Vec3> {
    let st = crate::open_meshing::session_world(&app.session);
    Some(app.session.active_sketch.and_then(|s| st.sketch(s))?.plane.normal())
}

/// Where the pointer puts the point: along `axis` through `p`, or in the plane through `p` with
/// `normal` (the view direction: the plane faces the camera, so the pointer's ray always meets it).
fn target(proj: &Proj, pos: Pos2, axis: Option<Vec3>, normal: Vec3, p: Vec3) -> Option<Vec3> {
    let Some(u) = axis else { return crate::gizmo::on_plane(proj, pos, p, normal) };
    let (o, d) = proj.ray(pos);
    let w0 = p - o;
    let (a, b, c) = (u.dot(u), u.dot(d), d.dot(d));
    let den = a * c - b * b;
    (den.abs() >= 1e-12).then(|| p + u * ((b * d.dot(w0) - c * u.dot(w0)) / den))
}

pub fn dragging() -> bool {
    DRAG.with(|d| d.borrow().is_some())
}

pub fn drag_to(app: &mut SolveApp, proj: &Proj, pos: Pos2) {
    let Some(Drag { axis, normal, start, grab }) = DRAG.with(|d| d.borrow().clone()) else { return };
    let Some((w, i, p)) = selected(app) else { return };
    let Some(to) = target(proj, pos, axis, normal, p).map(|t| t + grab) else { return };
    if app.session.execute("sketch.move3d", &json!({"wire": w, "index": i, "to": [to.x, to.y, to.z]})).is_ok() {
        start.fold(&mut app.session.undo);
    }
}

pub fn drag_end() {
    DRAG.with(|d| *d.borrow_mut() = None);
}

/// Draw the drawn 3D points (the selected one in the accent colour).
pub fn show(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    if app.session.active_sketch.is_none() || crate::brush_3d::active(app) {
        return;
    }
    // Drawn straight onto the view: its side's colours (#4146).
    let tk = Tokens::view();
    // A control point spline's control polygon, under its points: which points shape which curve.
    for polygon in control_polygons(app) {
        let legs: Vec<Pos2> = polygon.iter().filter_map(|p| proj.to_screen(*p)).collect();
        if legs.len() == polygon.len() {
            painter.extend(crate::ui_kit::dashed_line(&legs, painter.clip_rect(), Stroke::new(1.0, tk.rubber_band), 4.0, 3.0));
        }
    }
    let sel = picked(app);
    for (w, i, p) in drawn_points(app) {
        if let Some(s) = proj.to_screen(p) {
            let on = sel.as_ref().is_some_and(|(sw, si)| *sw == w && *si == i);
            painter.rect_filled(Rect::from_center_size(s, vec2(6.0, 6.0)), 0.0, if on { tk.accent } else { tk.sketch_point_free });
            // The selected point wears the ring a planar sketch point's selection wears (#26634),
            // so a click on it reads as selected from any distance.
            if on {
                painter.circle_stroke(s, 6.0, Stroke::new(2.0, tk.sel_edge));
            }
        }
    }
    for (p, lost) in linked_points(app) {
        if let Some(s) = proj.to_screen(p) {
            painter.rect_filled(Rect::from_center_size(s, vec2(6.0, 6.0)), 0.0, if lost { tk.sketch_lost } else { tk.sketch_projected });
        }
    }
    if !active(app) {
        return;
    }
    for (name, tip) in handle_points(app, proj) {
        crate::scenario::publish_handle(&format!("triad_{name}"), tip);
    }
    for (axis, tip, base) in handles(app, proj) {
        match axis {
            Some(a) => {
                let col = if a == Vec3::X {
                    tk.axis_x
                } else if a == Vec3::Y {
                    tk.axis_y
                } else {
                    tk.axis_z
                };
                painter.line_segment([base, tip], Stroke::new(2.0, col));
                if let Some(dir) = unit(tip - base) {
                    let n = vec2(-dir.y, dir.x);
                    painter.add(Shape::convex_polygon(vec![tip + dir * 8.0, tip + n * 4.0, tip - n * 4.0], col, Stroke::NONE));
                }
            }
            None => {
                painter.rect_stroke(Rect::from_center_size(tip, vec2(10.0, 10.0)), 0.0, Stroke::new(1.5, tk.accent), egui::StrokeKind::Inside);
            }
        }
    }
}

/// Test hook: screen positions of a clicked point's arrows (axis name or "plane", tip).
pub fn handle_points(app: &SolveApp, proj: &Proj) -> Vec<(&'static str, Pos2)> {
    handles(app, proj)
        .into_iter()
        .map(|(a, tip, _)| {
            let name = match a {
                Some(v) if v == Vec3::X => "x",
                Some(v) if v == Vec3::Y => "y",
                Some(_) => "z",
                None => "plane",
            };
            (name, tip)
        })
        .collect()
}
