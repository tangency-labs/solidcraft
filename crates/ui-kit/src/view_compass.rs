//! The view compass as a component: the six signed world axes drawn as the camera's view axes
//! pose them, Home and optional Turn Around chips, and a drag anywhere on it to orbit. It takes plain inputs
//! ([`Compass`], [`ViewAxes`]) and returns the [`ViewAction`] chosen, and [`orbit`] returns a drag's
//! [`OrbitStep`]; the app turns the camera.
//! Every tip publishes its handle (`axis_view:<axis>`) to the widget registry while it is drawn.
use crate::BackingTooltipExt as _;
use egui::{Color32, Pos2, Rect, Sense, Stroke, vec2};
use solidcraft_theme::{CompassInks, Tokens};

/// How far a tip is from the centre, before [`ART_SCALE`].
const AXIS_LENGTH: f64 = 38.0;
/// The artwork sits inside the pointer reach so the compass keeps breathing room in its circle.
const ART_SCALE: f64 = 0.84;
/// The compass circle's radius: anywhere inside drags the view.
const RADIUS: f32 = 49.5;
/// Home's (left) and Turn Around's (right) centres are this far beside and above the compass's.
const CHIP_OFFSET: f32 = 37.0;
/// The side of a chip's icon and click target.
const CHIP_SIDE: f32 = 18.0;
/// The radius of the round chip behind the icon.
const CHIP_RADIUS: f32 = 12.0;

/// The six signed world axes, by name.
pub const AXES: [(&str, [f64; 3]); 6] = [
    ("x", [1.0, 0.0, 0.0]),
    ("-x", [-1.0, 0.0, 0.0]),
    ("y", [0.0, 1.0, 0.0]),
    ("-y", [0.0, -1.0, 0.0]),
    ("z", [0.0, 0.0, 1.0]),
    ("-z", [0.0, 0.0, -1.0]),
];

/// The camera's view axes in world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewAxes {
    pub right: [f64; 3],
    pub up: [f64; 3],
    /// Toward the viewer.
    pub back: [f64; 3],
}

impl ViewAxes {
    /// World direction `d` as the camera poses it: its parts along the screen's right and down,
    /// and its depth toward the viewer.
    pub fn pose(&self, d: [f64; 3]) -> ([f64; 2], f64) {
        ([dot(d, self.right), -dot(d, self.up)], dot(d, self.back))
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// One signed axis as drawn: its name (`"x"`, `"-x"`, ... `"-z"`), world direction, tip on screen
/// and depth along the camera's back.
pub type Tip = (&'static str, [f64; 3], Pos2, f64);

/// What the user chose on the compass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ViewAction {
    /// Look along an axis: a tip was clicked (`direction`: the tip's world direction).
    Snap { axis: &'static str, direction: [f64; 3] },
    /// The Home chip was clicked.
    Home,
    /// Turn the view half a turn about its screen's vertical axis.
    TurnAround,
}

/// One frame's step of a drag on a view navigator: `(dx, dy)` screen points (`snap`: Shift was
/// held).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OrbitStep {
    pub dx: f64,
    pub dy: f64,
    pub snap: bool,
}

/// One frame of the compass.
#[derive(Clone, Debug)]
pub struct Compass {
    /// The area it may paint in.
    pub clip: Rect,
    pub centre: Pos2,
    /// The paper and the ink of the drawing sheet it stands on. Its colours then read on that paper and it
    /// has no circle. None in the model space.
    pub sheet: Option<(Color32, Color32)>,
    /// How large it is drawn, its targets with it (1: its own size).
    pub scale: f32,
    pub axes: ViewAxes,
    /// The pointer, when it may act on the compass (the app leaves out a pointer over a floating
    /// window or with the view disabled).
    pub hover: Option<Pos2>,
    /// A drag on it is turning the view (no tip lights while it does).
    pub orbiting: bool,
    /// The tip's hover text mentions holding Shift to snap.
    pub snap_hint: bool,
    pub home_label: String,
    /// Show a Turn Around chip when the host supplies its translated hover text.
    pub turn_around_label: Option<String>,
}

/// Where a tip is drawn from the centre, for a direction posed on screen as `[right, down]`
/// ([`ViewAxes::pose`]); a figure of the compass scales it.
pub fn tip_offset([x, y]: [f64; 2]) -> egui::Vec2 {
    vec2((x * AXIS_LENGTH * ART_SCALE) as f32, (y * AXIS_LENGTH * ART_SCALE) as f32)
}

/// The six signed axes as `axes` poses them around `c` on a compass of `scale`, back to front so
/// overlapping tips have one owner.
pub fn tips(axes: &ViewAxes, c: Pos2, scale: f32) -> Vec<Tip> {
    let mut tips: Vec<Tip> = AXES
        .into_iter()
        .map(|(name, d)| {
            let (screen, depth) = axes.pose(d);
            (name, d, c + tip_offset(screen) * scale, depth)
        })
        .collect();
    tips.sort_by(|a, b| a.3.total_cmp(&b.3));
    tips
}

/// The front-most tip within reach of `p` on a compass of `scale`.
pub fn hit(tips: &[Tip], p: Pos2, scale: f32) -> Option<usize> {
    let reach = crate::icons::glyphs::axis_radius() * scale;
    tips.iter().enumerate().rev().find(|(_, (_, _, at, _))| at.distance(p) <= reach).map(|(i, _)| i)
}

/// Draw the compass; a tip or Home clicked this frame (a drag on it is [`orbit`]'s).
pub fn show(ui: &mut egui::Ui, compass: &Compass) -> Option<ViewAction> {
    let t = Tokens::get();
    let (c, scale) = (compass.centre, compass.scale);
    let tips = tips(&compass.axes, c, scale);
    let hover = compass.hover;
    let hovered = if compass.orbiting { None } else { hover.and_then(|p| hit(&tips, p, scale)) };
    let painter = ui.painter_at(compass.clip);
    let mut action = None;
    let in_circle = hover.is_some_and(|p| p.distance(c) <= RADIUS * scale);
    let inks = match compass.sheet {
        Some(sheet) => CompassInks::on_sheet(&t, sheet),
        None => {
            // The circle turns fully opaque under the pointer.
            let fill = if in_circle || compass.orbiting { 1.0 } else { 0.35 };
            painter.circle(c, RADIUS * scale, t.overlay.gamma_multiply(fill), Stroke::new(1.0, t.border.gamma_multiply(0.75)));
            CompassInks::of(&t)
        }
    };
    // A chip on a sheet is always filled: a view's lines may run behind it.
    let chip_fill = |hovered: bool| t.overlay.gamma_multiply(if hovered || compass.sheet.is_some() { 0.9 } else { 0.5 });
    for (i, (name, d, at, depth)) in tips.iter().enumerate() {
        if i == 3 {
            // The origin dot sits behind the three front axes and over the three back ones.
            let [dot, rim] = inks.origin;
            painter.circle(c, 3.6 * scale, dot, Stroke::new(1.4 * scale, rim));
        }
        crate::icons::glyphs::axis_tip_scaled(&painter, c, name, *d, *at, *depth, hovered == Some(i), &inks, scale);
        solidcraft_ui_registry::publish_handle(&format!("axis_view:{name}"), *at);
    }
    solidcraft_ui_registry::publish_count("axis_view_highlights", f64::from(u8::from(hovered.is_some())));
    if let Some(i) = hovered
        && let Some((name, d, _, _)) = tips.get(i)
    {
        solidcraft_ui_registry::publish_handle(&format!("axis_view_hover:{name}"), hover.unwrap_or(c));
        ui.interact(Rect::from_center_size(hover.unwrap_or(c), vec2(2.0, 2.0)), ui.scope_id().with("axis_view_tip"), Sense::hover())
            .backing_on_hover_text(solidcraft_ui_text::format(
                if compass.snap_hint { "ui.view_compass_tip_snap" } else { "ui.view_compass_tip" },
                &[("axis", &name.to_uppercase())],
            ));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if ui.input(|i| i.pointer.primary_clicked()) {
            action = Some(ViewAction::Snap { axis: name, direction: *d });
        }
    }
    let may_hover = hover.is_some() && !compass.orbiting;
    let chip = |side: f32| Rect::from_center_size(c + vec2(side, -1.0) * (CHIP_OFFSET * scale), egui::Vec2::splat(CHIP_SIDE * scale));
    let home = chip(-1.0);
    solidcraft_ui_registry::publish_target("axis_view:home", home);
    let hr = ui.interact(home, ui.scope_id().with("axis_view_home"), Sense::click());
    let home_hovered = may_hover && hr.hovered();
    // The home button sits in its own small round chip.
    painter.circle(home.center(), CHIP_RADIUS * scale, chip_fill(home_hovered), Stroke::new(1.0, t.border));
    crate::icons::paint_icon(&painter, home, "home", f32::from(t.icon.a()) / 255.0);
    // Cursors: a grabbing hand while orbiting, an open hand over the circle, a pointer on the home
    // chip (the axis ends keep their pointing hand).
    if home_hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    } else if compass.orbiting {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if in_circle && hovered.is_none() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    let hr = if may_hover { hr.backing_on_hover_text(&compass.home_label) } else { hr };
    if hr.clicked() {
        action = Some(ViewAction::Home);
    }
    if let Some(label) = &compass.turn_around_label {
        let turn = chip(1.0);
        solidcraft_ui_registry::publish_target("axis_view:turn_around", turn);
        let may_act = hover.is_some() && !compass.orbiting;
        // Register the click target before movement and press can arrive together next frame.
        let response = ui.interact(turn, ui.scope_id().with("axis_view_turn_around"), Sense::click());
        let hovered = may_act && response.hovered();
        painter.circle(turn.center(), CHIP_RADIUS * scale, chip_fill(hovered), Stroke::new(1.0, t.border));
        crate::icons::paint_icon(&painter, turn, "turn_around", f32::from(t.icon.a()) / 255.0);
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if may_act && response.backing_on_hover_text(label).clicked() {
            action = Some(ViewAction::TurnAround);
        }
    }
    action
}

/// Where a drag on a view navigator stands between frames: the pointer at the last step, and
/// where the cursor was warped back to (if it hit the screen's edge).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Drag {
    pub at: Option<Pos2>,
    pub warp: Option<Pos2>,
}

/// One frame of a drag on a view navigator: whether it started or ended, whether it is turning
/// the view, and this frame's step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Orbit {
    /// A press landed on the navigator and holds it.
    pub grabbed: bool,
    /// The button was let go of a held navigator.
    pub released: bool,
    /// The navigator is held, from the frame it is pressed to the frame it is let go.
    pub held: bool,
    /// The drag is turning the view.
    pub orbiting: bool,
    pub step: Option<OrbitStep>,
}

/// Track a drag on a view navigator. A press may start one (`may_start`: the pointer is over the
/// view and free to act) where `starts_at` says the navigator is; once the drag is decided each
/// frame's motion is an [`OrbitStep`]. The custom body uses it.
pub fn orbit(ui: &egui::Ui, drag: &mut Drag, may_start: bool, starts_at: impl Fn(Pos2) -> bool) -> Orbit {
    let mut out = Orbit { held: drag.at.is_some(), ..Default::default() };
    let (pressed, down, decided, origin, pos, shift) = ui.input(|i| {
        let p = &i.pointer;
        (p.primary_pressed(), p.primary_down(), p.is_decidedly_dragging(), p.press_origin(), p.interact_pos(), i.modifiers.shift)
    });
    if pressed && may_start {
        drag.at = origin.filter(|p| starts_at(*p));
        drag.warp = None;
        out.grabbed = drag.at.is_some();
        out.held |= out.grabbed;
    }
    if !down && drag.at.take().is_some() {
        drag.warp = None;
        out.released = true;
    }
    let Some(last) = drag.at.filter(|_| decided) else { return out };
    out.orbiting = true;
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    if let Some(p) = pos {
        // While a warp is pending the pointer may still sit at the edge it hit (the OS has not
        // echoed the warp, or cannot), have landed at the centre (the echo), or have moved past
        // it (the echo plus a fast flick): measure each step from whichever reference the
        // pointer is nearer to, so the view never jumps by the warp distance and a platform
        // that ignores warps keeps orbiting from the real pointer instead of freezing.
        let from = match drag.warp {
            Some(w) if p.distance(w) <= p.distance(last) => {
                drag.warp = None;
                w
            }
            _ => last,
        };
        out.step = Some(OrbitStep { dx: f64::from(p.x - from.x), dy: f64::from(p.y - from.y), snap: shift });
        drag.at = Some(p);
        // The OS stops feeding movement once the cursor is pinned at the screen edge, so an
        // orbit toward that edge would stall: warp the cursor back to the window centre and
        // measure the next steps from there, keeping the orbit tracking while the button is held (#9943).
        let screen = ui.ctx().viewport_rect();
        let edge = 6.0;
        if drag.warp.is_none()
            && (p.x <= screen.min.x + edge || p.x >= screen.max.x - edge || p.y <= screen.min.y + edge || p.y >= screen.max.y - edge)
        {
            let home = screen.center();
            drag.warp = Some(home);
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::CursorPosition(home));
        }
        ui.ctx().request_repaint();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, RawInput, pos2};

    /// Looking at the front: X to the right, Z up, -Y toward the viewer.
    const FRONT: ViewAxes = ViewAxes { right: [1.0, 0.0, 0.0], up: [0.0, 0.0, 1.0], back: [0.0, -1.0, 0.0] };

    fn run(ctx: &egui::Context, events: Vec<Event>, hover: Option<Pos2>, drag: &mut Drag) -> (Option<ViewAction>, Orbit) {
        run_with_button(ctx, events, hover, drag, true)
    }

    fn run_with_button(ctx: &egui::Context, events: Vec<Event>, hover: Option<Pos2>, drag: &mut Drag, shown: bool) -> (Option<ViewAction>, Orbit) {
        let mut out = (None, Orbit::default());
        crate::test_support::raw_frame(
            ctx,
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0))), events, focused: true, ..Default::default() },
            |ui| {
                let orbit = super::orbit(ui, drag, true, |p| p.distance(pos2(200.0, 200.0)) <= RADIUS);
                let compass = Compass {
                    clip: ui.max_rect(),
                    centre: pos2(200.0, 200.0),
                    sheet: None,
                    scale: 1.0,
                    axes: FRONT,
                    hover,
                    orbiting: orbit.orbiting,
                    snap_hint: true,
                    home_label: "Home".into(),
                    turn_around_label: shown.then(|| "Turn around".into()),
                };
                out = (show(ui, &compass), orbit);
            },
        );
        out
    }

    fn click(ctx: &egui::Context, at: Pos2) -> Option<ViewAction> {
        let mut drag = Drag::default();
        run(ctx, vec![Event::PointerMoved(at)], Some(at), &mut drag);
        let pressed = run(ctx, crate::test_support::pointer(at, true), Some(at), &mut drag).0;
        pressed.or(run(ctx, crate::test_support::pointer(at, false), Some(at), &mut drag).0)
    }

    #[test]
    fn a_click_on_a_tip_or_home_returns_its_view_from_plain_axes() {
        let ctx = crate::test_support::context();
        let tips = tips(&FRONT, pos2(200.0, 200.0), 1.0);
        let x = tips.iter().find(|t| t.0 == "x").map(|t| t.2).unwrap();
        assert_eq!(x, pos2(200.0 + (38.0 * 0.84) as f32, 200.0), "X points right");
        assert_eq!(click(&ctx, x), Some(ViewAction::Snap { axis: "x", direction: [1.0, 0.0, 0.0] }));
        let z = tips.iter().find(|t| t.0 == "z").map(|t| t.2).unwrap();
        assert_eq!(click(&ctx, z), Some(ViewAction::Snap { axis: "z", direction: [0.0, 0.0, 1.0] }));
        assert_eq!(click(&ctx, pos2(163.0, 163.0)), Some(ViewAction::Home));
        assert_eq!(click(&ctx, pos2(237.0, 163.0)), Some(ViewAction::TurnAround));
        assert_eq!(click(&ctx, pos2(20.0, 20.0)), None, "outside the compass");
    }

    #[test]
    fn a_scaled_compass_takes_clicks_where_it_is_drawn() {
        let centre = pos2(200.0, 200.0);
        let click = |scale: f32, at: Pos2| {
            let ctx = crate::test_support::context();
            let mut chosen = None;
            for events in [vec![Event::PointerMoved(at)], crate::test_support::pointer(at, true), crate::test_support::pointer(at, false)] {
                let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0)));
                crate::test_support::raw_frame(&ctx, RawInput { screen_rect, events, focused: true, ..Default::default() }, |ui| {
                    let compass = Compass {
                        clip: ui.max_rect(),
                        centre,
                        sheet: None,
                        scale,
                        axes: FRONT,
                        hover: Some(at),
                        orbiting: false,
                        snap_hint: true,
                        home_label: "Home".into(),
                        turn_around_label: Some("Turn around".into()),
                    };
                    chosen = chosen.or(show(ui, &compass));
                });
            }
            chosen
        };
        for scale in [0.8, 1.0, 1.5, 2.0] {
            let z = tips(&FRONT, centre, scale).iter().find(|t| t.0 == "z").map(|t| t.2).unwrap();
            assert!((centre.y - z.y - 38.0 * 0.84 * scale).abs() < 1e-3, "{scale}: {z:?}");
            assert_eq!(click(scale, z), Some(ViewAction::Snap { axis: "z", direction: [0.0, 0.0, 1.0] }), "{scale}");
            assert_eq!(click(scale, centre + vec2(-37.0, -37.0) * scale), Some(ViewAction::Home), "{scale}");
            assert_eq!(click(scale, centre + vec2(37.0, -37.0) * scale), Some(ViewAction::TurnAround), "{scale}");
        }
    }

    #[test]
    fn turn_around_is_inactive_when_hidden_or_covered() {
        for (shown, hover) in [(false, Some(pos2(237.0, 163.0))), (true, None)] {
            let ctx = crate::test_support::context();
            let mut drag = Drag::default();
            let at = pos2(237.0, 163.0);
            run_with_button(&ctx, vec![Event::PointerMoved(at)], hover, &mut drag, shown);
            for pressed in [true, false] {
                assert_eq!(run_with_button(&ctx, crate::test_support::pointer(at, pressed), hover, &mut drag, shown).0, None);
            }
        }
    }

    #[test]
    fn home_clicks_without_pointer_hover_while_keeping_hover_styling_quiet() {
        let ctx = crate::test_support::context();
        let at = pos2(163.0, 163.0);
        let draw = |events, hover| {
            let mut action = None;
            let output = crate::test_support::raw_frame(
                &ctx,
                RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0))), events, focused: true, ..Default::default() },
                |ui| {
                    let compass = Compass {
                        clip: ui.max_rect(),
                        centre: pos2(200.0, 200.0),
                        sheet: None,
                        scale: 1.0,
                        axes: FRONT,
                        hover,
                        orbiting: false,
                        snap_hint: true,
                        home_label: "Home".into(),
                        turn_around_label: None,
                    };
                    action = show(ui, &compass);
                },
            );
            (action, output)
        };

        let (_, hover_out) = draw(vec![Event::PointerMoved(at)], None);
        assert_ne!(hover_out.platform_output.cursor_icon, egui::CursorIcon::PointingHand);

        let _ = draw(crate::test_support::pointer(at, true), Some(at));
        let mut release = crate::test_support::pointer(at, false);
        release.push(Event::PointerGone);
        let (action, _) = draw(release, None);
        assert_eq!(action, Some(ViewAction::Home));
    }

    /// On a sheet the compass has no circle, at rest, under the pointer or in a drag, and its chips cover
    /// the lines behind them, so their icons read on every paper.
    #[test]
    fn a_compass_on_a_sheet_has_no_circle_and_filled_chips() {
        let ctx = crate::test_support::context();
        let t = Tokens::get();
        let centre = pos2(200.0, 200.0);
        let sheets = [(t.paper_white, t.paper_ink), (t.paper_dark, t.paper_dark_ink), (t.paper_blueprint, t.paper_blueprint_ink)];
        for sheet in sheets.map(Some).into_iter().chain([None]) {
            for (hover, orbiting) in [(None, false), (Some(centre + vec2(20.0, 20.0)), false), (Some(centre), true)] {
                let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0))), focused: true, ..Default::default() };
                let output = crate::test_support::raw_frame(&ctx, input, |ui| {
                    let compass = Compass {
                        clip: ui.max_rect(),
                        centre,
                        sheet,
                        scale: 1.0,
                        axes: FRONT,
                        hover,
                        orbiting,
                        snap_hint: true,
                        home_label: "Home".into(),
                        turn_around_label: Some("Turn around".into()),
                    };
                    show(ui, &compass);
                });
                let circles: Vec<_> =
                    output.shapes.iter().filter_map(|s| if let egui::Shape::Circle(circle) = &s.shape { Some(*circle) } else { None }).collect();
                let around = circles.iter().filter(|circle| circle.radius >= RADIUS).count();
                assert_eq!(around, usize::from(sheet.is_none()), "sheet {sheet:?}, pointer {hover:?}, turning {orbiting}");
                let Some((paper, _)) = sheet else { continue };
                let chips: Vec<_> = circles.iter().filter(|circle| circle.radius == CHIP_RADIUS).collect();
                assert_eq!(chips.len(), 2);
                for chip in chips {
                    let ratio = solidcraft_theme::contrast_ratio(t.icon, solidcraft_theme::composite(chip.fill, paper));
                    assert!(ratio >= 4.5, "on {paper:?}: {ratio}");
                }
            }
        }
    }

    #[test]
    fn a_drag_on_the_compass_returns_orbit_steps_and_ends_on_release() {
        let ctx = crate::test_support::context();
        let mut drag = Drag::default();
        let start = pos2(180.0, 215.0);
        run(&ctx, vec![Event::PointerMoved(start)], Some(start), &mut drag);
        let (_, pressed) = run(&ctx, crate::test_support::pointer(start, true), Some(start), &mut drag);
        assert!(pressed.grabbed && pressed.step.is_none());
        let mut steps = Vec::new();
        for x in [190.0, 200.0, 230.0] {
            let at = pos2(x, 205.0);
            let (snap, orbit) = run(&ctx, vec![Event::PointerMoved(at)], Some(at), &mut drag);
            assert_eq!(snap, None, "dragging over a tip does not snap");
            steps.extend(orbit.step);
        }
        let travel = steps.iter().fold((0.0, 0.0, false), |(x, y, held), s| (x + s.dx, y + s.dy, held || s.snap));
        assert!(!steps.is_empty());
        assert_eq!(travel, (50.0, -10.0, false), "the steps add up to the pointer's travel once the drag is decided");
        let end = pos2(230.0, 205.0);
        let (_, released) = run(&ctx, crate::test_support::pointer(end, false), Some(end), &mut drag);
        assert!(released.released && drag.at.is_none());
    }
}
