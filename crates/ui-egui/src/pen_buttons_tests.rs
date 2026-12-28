use super::*;
use crate::input_sources::PointerFrame;
use crate::scenario::Harness;
use egui::{Modifiers, pos2};

const AT: Pos2 = pos2(400.0, 300.0);

/// A pen event at `pos` with these buttons held.
fn pen(phase: Phase, pos: Pos2, buttons: u16) -> PointerEvent {
    PointerEvent { buttons, on_canvas: true, ..PointerEvent::new(Source::Pen, 1, phase, pos, 0.0) }
}

fn stream(events: Vec<PointerEvent>) -> PointerFrame {
    let mut frame = PointerFrame::default();
    for e in events {
        frame.push(e);
    }
    frame
}

fn button(button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton { pos: AT, button, pressed, modifiers: Modifiers::NONE }
}

/// Run the jobs on one frame: the platform's pen events and the egui events it made of them.
/// Returns the egui events after the jobs.
fn run(h: &mut Harness, pens: Vec<PointerEvent>, events: Vec<Event>) -> Vec<Event> {
    let mut raw = RawInput { events, ..Default::default() };
    h.app.pointers.begin_frame(stream(pens), &raw.events);
    apply(&mut h.app, &h.ctx, &mut raw);
    raw.events
}

/// The pen has shown both side buttons, so neither gets the one-button default.
fn two_side_buttons(h: &mut Harness) {
    h.app.pointers.begin_frame(stream(vec![pen(Phase::Move, AT, 2 | 4), pen(Phase::Move, AT, 0)]), &[]);
}

fn with_job(button: PenButton, job: PenJob) -> Harness {
    let mut h = Harness::new();
    h.app.preferences.pen_buttons.insert(button, job);
    h
}

fn presses(events: &[Event], which: PointerButton) -> Vec<bool> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::PointerButton { button, pressed, .. } if *button == which => Some(*pressed),
            _ => None,
        })
        .collect()
}

/// With no job set on a pen with two side buttons, the frame is left exactly as the platform
/// made it.
#[test]
fn no_job_leaves_the_frame_alone() {
    let mut h = Harness::new();
    two_side_buttons(&mut h);
    let events = vec![Event::PointerMoved(AT), button(PointerButton::Secondary, true)];
    assert_eq!(run(&mut h, vec![pen(Phase::Down, AT, 2)], events.clone()), events);
}

/// Right-click: the platform's middle press for the barrel (as some readers report it) becomes a
/// right press where the pen is, and a right release when the barrel is let go.
#[test]
fn right_click_presses_and_releases_the_right_button() {
    let mut h = with_job(PenButton::Barrel, PenJob::RightClick);
    let down = run(&mut h, vec![pen(Phase::Down, AT, 2)], vec![button(PointerButton::Middle, true)]);
    assert!(presses(&down, PointerButton::Middle).is_empty());
    assert_eq!(presses(&down, PointerButton::Secondary), [true]);
    let up = run(&mut h, vec![pen(Phase::Up, AT, 0)], vec![button(PointerButton::Middle, false)]);
    assert!(presses(&up, PointerButton::Middle).is_empty());
    assert_eq!(presses(&up, PointerButton::Secondary), [false]);
}

/// Nothing: the barrel's right-click is gone and nothing takes its place.
#[test]
fn nothing_drops_the_platforms_click() {
    let mut h = with_job(PenButton::Barrel, PenJob::Nothing);
    let events = run(&mut h, vec![pen(Phase::Down, AT, 2)], vec![button(PointerButton::Secondary, true)]);
    assert!(events.iter().all(|e| !matches!(e, Event::PointerButton { .. })), "{events:?}");
}

/// A 3D mouse job runs once per press: the eraser set to Esc sends one Esc per touch, and its
/// touch clicks nothing.
#[test]
fn eraser_runs_a_key_job_once_per_touch() {
    let mut h = with_job(PenButton::Eraser, PenJob::Run(ButtonJob::Key(crate::space_mouse::ButtonKey::Esc)));
    let eraser = |phase, buttons| PointerEvent { source: Source::Eraser, ..pen(phase, AT, buttons) };
    let escapes = |events: &[Event]| events.iter().filter(|e| matches!(e, Event::Key { key: egui::Key::Escape, pressed: true, .. })).count();
    for _ in 0..2 {
        let down = run(&mut h, vec![eraser(Phase::Down, 32)], vec![button(PointerButton::Primary, true)]);
        assert_eq!(escapes(&down), 1);
        assert!(presses(&down, PointerButton::Primary).is_empty());
        let moved = run(&mut h, vec![eraser(Phase::Move, 32)], vec![]);
        assert_eq!(escapes(&moved), 0, "held is not pressed again");
        run(&mut h, vec![eraser(Phase::Up, 0)], vec![button(PointerButton::Primary, false)]);
    }
}

/// Orbit: the view turns by the pen's motion once it has moved past the slop, and a still press
/// turns nothing.
#[test]
fn orbit_turns_by_the_pens_motion_past_the_slop() {
    let mut h = with_job(PenButton::Barrel, PenJob::Orbit);
    run(&mut h, vec![pen(Phase::Move, AT, 2)], vec![]);
    run(&mut h, vec![pen(Phase::Move, AT + egui::vec2(2.0, 0.0), 2)], vec![]);
    assert_eq!(h.app.pen_buttons.orbit, Vec2::ZERO, "a wobble is no drag");
    run(&mut h, vec![pen(Phase::Move, AT + egui::vec2(30.0, 0.0), 2)], vec![]);
    assert_eq!(h.app.pen_buttons.orbit, egui::vec2(28.0, 0.0));
    run(&mut h, vec![pen(Phase::Move, AT + egui::vec2(40.0, 0.0), 0)], vec![]);
    assert_eq!(h.app.pen_buttons.orbit, Vec2::ZERO, "let go");
}

/// The whole frame: a barrel held on Orbit and dragged across the view turns it.
#[test]
fn orbit_turns_the_view_in_the_app() {
    let mut h = with_job(PenButton::Barrel, PenJob::Orbit);
    h.app.home.open = false;
    h.frames(3);
    let before = h.app.cam.back();
    let centre = h.app.viewport.rect.map_or(AT, |r| r.center());
    for x in [0.0, 30.0, 60.0, 90.0] {
        let at = centre + egui::vec2(x, 0.0);
        h.frame_with_input(vec![Event::PointerMoved(at)], stream(vec![pen(Phase::Move, at, 2)]));
    }
    assert_ne!(h.app.cam.back(), before, "the view turned");
}

/// A wild frame with every button on Orbit leaves the motion finite.
#[test]
fn hostile_positions_never_make_a_wild_orbit() {
    let mut h = Harness::new();
    for b in PenButton::ALL {
        h.app.preferences.pen_buttons.insert(b, PenJob::Orbit);
    }
    run(&mut h, vec![pen(Phase::Move, AT, 2 | 4)], vec![]);
    run(&mut h, vec![pen(Phase::Move, pos2(f32::MAX, -f32::MAX), 2 | 4)], vec![]);
    assert!(h.app.pen_buttons.orbit.is_finite());
}

/// Saved jobs read leniently: a button or a job this version doesn't know is dropped.
#[test]
fn saved_jobs_read_leniently() {
    let saved = serde_json::json!({"pen_buttons": {"barrel": "orbit", "eraser": {"run": {"key": "esc"}}, "squeeze": "orbit", "side": "fly"}});
    let prefs: crate::prefs::Prefs = serde_json::from_value(saved).unwrap();
    assert_eq!(
        prefs.pen_buttons,
        [(PenButton::Barrel, PenJob::Orbit), (PenButton::Eraser, PenJob::Run(ButtonJob::Key(crate::space_mouse::ButtonKey::Esc)))].into()
    );
}

/// The Pen page lists a button only once the pen has shown it, or once it has a job.
#[test]
fn pen_page_lists_only_the_buttons_the_pen_has() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.prefs", serde_json::json!({"language": "en"}));
    h.call("ui.resize", serde_json::json!({"width": 1600, "height": 2000}));
    crate::prefs::open_at(&mut h.app, crate::prefs::PAGE_PEN);
    h.frames(5);
    assert!(crate::scenario::rect_of("dialog:row:Barrel button").is_none());
    assert!(crate::scenario::rect_of("dialog:row:Tip held still, then moved").is_none());
    h.app.pointers.begin_frame(stream(vec![pen(Phase::Move, AT, 2)]), &[]);
    h.frames(5);
    assert!(crate::scenario::rect_of("dialog:row:Barrel button").is_some());
    assert!(crate::scenario::rect_of("dialog:row:Tip held still, then moved").is_some(), "every pen has the hold");
    assert!(crate::scenario::rect_of("dialog:row:Eraser (end or button)").is_none());
    h.app.preferences.pen_buttons.insert(PenButton::Eraser, PenJob::Nothing);
    h.frames(5);
    assert!(crate::scenario::rect_of("dialog:row:Eraser (end or button)").is_some());
}

/// On the desktop, Pencil mode is offered once the platform has reported a pen: where a pen
/// still arrives as a finger, Pencil mode would take it for one.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn pencil_mode_is_offered_once_a_pen_is_seen() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.prefs", serde_json::json!({"language": "en"}));
    h.call("ui.resize", serde_json::json!({"width": 1600, "height": 2000}));
    crate::prefs::open_at(&mut h.app, crate::prefs::PAGE_PEN);
    h.frames(5);
    assert!(crate::scenario::rect_of("prefs:pencil_mode").is_none());
    h.app.pointers.begin_frame(stream(vec![pen(Phase::Move, AT, 0)]), &[]);
    h.frames(5);
    assert!(crate::scenario::rect_of("prefs:pencil_mode").is_some());
}

/// The desktop and web hook hands a barrel press to its job: the platform's middle press becomes
/// the right press of Right-click.
#[test]
fn a_barrel_press_reaches_its_job_through_the_hook() {
    let mut h = with_job(PenButton::Barrel, PenJob::RightClick);
    let ctx = h.ctx.clone();
    let mut raw = RawInput { events: vec![button(PointerButton::Middle, true)], ..Default::default() };
    h.app.raw_input_hook_with_input(&ctx, &mut raw, stream(vec![pen(Phase::Down, AT, 2)]));
    assert!(presses(&raw.events, PointerButton::Middle).is_empty(), "{:?}", raw.events);
    assert_eq!(presses(&raw.events, PointerButton::Secondary), [true]);
}

/// Clearing the last job while its button holds the synthetic right button lets go of it.
#[test]
fn clearing_the_jobs_releases_a_held_right_click() {
    let mut h = with_job(PenButton::Barrel, PenJob::RightClick);
    two_side_buttons(&mut h);
    let down = run(&mut h, vec![pen(Phase::Down, AT, 2)], vec![]);
    assert_eq!(presses(&down, PointerButton::Secondary), [true]);
    h.app.preferences.pen_buttons.clear();
    let after = run(&mut h, vec![pen(Phase::Move, AT, 2)], vec![]);
    assert_eq!(presses(&after, PointerButton::Secondary), [false]);
}

/// A held button whose job is removed ends its hold: its right press is let go, and the mouse's
/// own right and middle clicks are no longer dropped.
#[test]
fn removing_a_held_buttons_job_ends_its_hold() {
    let mut h = with_job(PenButton::Barrel, PenJob::RightClick);
    h.app.preferences.pen_buttons.insert(PenButton::Side, PenJob::Orbit);
    two_side_buttons(&mut h);
    run(&mut h, vec![pen(Phase::Down, AT, 2)], vec![]);
    h.app.preferences.pen_buttons.remove(&PenButton::Barrel);
    let after = run(&mut h, vec![], vec![button(PointerButton::Secondary, true)]);
    assert_eq!(presses(&after, PointerButton::Secondary), [false, true], "the synthetic release, then the mouse's own press");
}

/// A lost frame (the window lost focus, the page was hidden) ends every hold: no release comes.
#[test]
fn a_lost_frame_ends_the_holds() {
    let mut h = with_job(PenButton::Barrel, PenJob::RightClick);
    run(&mut h, vec![pen(Phase::Down, AT, 2)], vec![]);
    let mut raw = RawInput::default();
    h.app.pointers.begin_frame(PointerFrame { lost: true, ..PointerFrame::default() }, &raw.events);
    apply(&mut h.app, &h.ctx, &mut raw);
    assert_eq!(presses(&raw.events, PointerButton::Secondary), [false]);
    let mouse = run(&mut h, vec![], vec![button(PointerButton::Middle, true)]);
    assert_eq!(presses(&mouse, PointerButton::Middle), [true], "the mouse's middle click is its own again");
}

/// Two buttons on Right-click make one right press: it lasts until the last of them is let go.
#[test]
fn two_buttons_on_right_click_share_one_press() {
    let mut h = with_job(PenButton::Barrel, PenJob::RightClick);
    h.app.preferences.pen_buttons.insert(PenButton::Side, PenJob::RightClick);
    let mut all = run(&mut h, vec![pen(Phase::Down, AT, 2)], vec![]);
    all.extend(run(&mut h, vec![pen(Phase::Move, AT, 2 | 4)], vec![]));
    all.extend(run(&mut h, vec![pen(Phase::Move, AT, 4)], vec![]));
    assert_eq!(presses(&all, PointerButton::Secondary), [true], "still held by the side button");
    let up = run(&mut h, vec![pen(Phase::Up, AT, 0)], vec![]);
    assert_eq!(presses(&up, PointerButton::Secondary), [false]);
}

/// A key job carries the keyboard's modifiers even in a frame where they didn't change.
#[test]
fn a_key_job_keeps_the_held_modifiers() {
    let mut h = with_job(PenButton::Barrel, PenJob::Run(ButtonJob::Key(crate::space_mouse::ButtonKey::Tab)));
    run(&mut h, vec![], vec![Event::ModifiersChanged(Modifiers::SHIFT)]);
    let events = run(&mut h, vec![pen(Phase::Down, AT, 2)], vec![]);
    let tab = events.iter().find_map(|e| match e {
        Event::Key { key: egui::Key::Tab, pressed: true, modifiers, .. } => Some(*modifiers),
        _ => None,
    });
    assert_eq!(tab, Some(Modifiers::SHIFT), "Shift+Tab stays Shift+Tab");
}

/// An Orbit hold that starts off the view, over the toolbar, turns nothing.
#[test]
fn orbit_turns_only_the_view_the_hold_started_on() {
    let mut h = with_job(PenButton::Barrel, PenJob::Orbit);
    h.app.home.open = false;
    h.frames(3);
    let before = h.app.cam.back();
    for x in [0.0, 30.0, 60.0, 90.0] {
        let at = pos2(40.0 + x, 8.0);
        h.frame_with_input(vec![Event::PointerMoved(at)], stream(vec![pen(Phase::Move, at, 2)]));
    }
    assert_eq!(h.app.cam.back(), before, "a hold started over the toolbar");
}

#[test]
fn cursor_orbit_pivots_under_the_pen_hold_start() {
    let mut h = with_job(PenButton::Barrel, PenJob::Orbit);
    h.app.home.open = false;
    h.app.run("solid.box", serde_json::json!({"length": 40, "width": 40, "height": 20})).unwrap();
    h.call("ui.view", serde_json::json!({"view": "top"}));
    h.call("ui.camera", serde_json::json!({"target": [20, 20, 0], "distance": 200}));
    h.settle();
    h.app.preferences.navigation.orbit_around = crate::prefs::OrbitAround::Cursor;
    let [x, y] = h.at(&serde_json::json!({"world": [30, 25, 20]})).unwrap();
    let from = pos2(x as f32, y as f32);
    h.frame_with_input(vec![Event::PointerMoved(from)], stream(vec![pen(Phase::Down, from, 2)]));
    let rect = h.app.viewport.rect.unwrap();
    let proj = crate::viewport::projection(&h.app, rect);
    let pivot = crate::prefs::pivot_under(&h.app, &proj, from);
    assert_ne!(pivot, crate::prefs::pivot_under(&h.app, &proj, rect.center()));
    let before = h.app.cam;
    let to = from + egui::vec2(30.0, 10.0);
    h.frame_with_input(vec![Event::PointerMoved(to)], stream(vec![pen(Phase::Move, to, 2)]));
    let actual = h.app.cam;
    h.app.cam = before;
    crate::navigation::orbit(&mut h.app, rect, 30.0, 10.0, Some(from));
    assert_eq!(actual, h.app.cam, "the pen uses the point under its press");
}

#[test]
fn orbit_keeps_motion_and_origin_when_released_in_the_same_frame() {
    let mut h = with_job(PenButton::Barrel, PenJob::Orbit);
    run(&mut h, vec![pen(Phase::Down, AT, 2)], vec![]);
    let to = AT + egui::vec2(30.0, 10.0);
    run(&mut h, vec![pen(Phase::Move, to, 2), pen(Phase::Up, to, 0)], vec![]);
    assert_eq!(h.app.pen_buttons.orbit_from(), Some(AT));
    assert_eq!(h.app.pen_buttons.take_orbit(), egui::vec2(30.0, 10.0));
    assert_eq!(h.app.pen_buttons.orbit_from(), None);
    assert_eq!(h.app.pen_buttons.orbit, Vec2::ZERO);
}

#[test]
fn two_buttons_on_orbit_count_each_movement_once() {
    let mut h = with_job(PenButton::Barrel, PenJob::Orbit);
    h.app.preferences.pen_buttons.insert(PenButton::Side, PenJob::Orbit);
    run(&mut h, vec![pen(Phase::Down, AT, 2 | 4)], vec![]);
    run(&mut h, vec![pen(Phase::Move, AT + egui::vec2(30.0, 10.0), 2 | 4)], vec![]);
    assert_eq!(h.app.pen_buttons.orbit, egui::vec2(30.0, 10.0));
}

/// A pen that has shown one side button gets Right-click on it, whichever bit the platform
/// reports it as: the platform's own press for it (a middle click, for bit 4) is replaced by a
/// right press and release where the pen is. A pen with two side buttons gets no default.
#[test]
fn a_pens_only_side_button_is_a_right_click() {
    for bit in [2, 4] {
        let mut h = Harness::new();
        let down = run(&mut h, vec![pen(Phase::Down, AT, bit)], vec![button(PointerButton::Middle, true)]);
        assert!(presses(&down, PointerButton::Middle).is_empty(), "bit {bit}");
        assert_eq!(presses(&down, PointerButton::Secondary), [true], "bit {bit}");
        let up = run(&mut h, vec![pen(Phase::Up, AT, 0)], vec![button(PointerButton::Middle, false)]);
        assert_eq!(presses(&up, PointerButton::Secondary), [false], "bit {bit}");
    }
    let mut h = Harness::new();
    two_side_buttons(&mut h);
    let events = vec![button(PointerButton::Middle, true)];
    assert_eq!(run(&mut h, vec![pen(Phase::Down, AT, 4)], events.clone()), events, "two buttons: as reported");
    let mut mouse = Harness::new();
    let events = vec![button(PointerButton::Middle, true)];
    let wheel = PointerEvent { buttons: 4, ..PointerEvent::new(Source::Mouse, 1, Phase::Down, AT, 0.0) };
    assert_eq!(run(&mut mouse, vec![wheel], events.clone()), events, "a mouse's middle button is no pen's");
}

/// Every way a Right-click hold can end lets go of the right button egui holds, and the next
/// right click (the mouse's own) passes through again: the pen's `pointerup` even while it still
/// reports the bit, a cancel (a lost capture with a button held reads as one), the pen leaving,
/// a release reported under the other bit, a mouse's `pointerup` (a pen some systems report as a
/// mouse) and a lost frame (blur, a hidden page). The one-button default ends the same way.
#[test]
fn every_end_of_a_hold_lets_go_of_the_right_button() {
    let mouse_up = PointerEvent { buttons: 0, ..PointerEvent::new(Source::Mouse, 1, Phase::Up, AT, 0.0) };
    let ends: [(&str, Vec<PointerEvent>, bool); 7] = [
        ("pen up, bit still set", vec![pen(Phase::Up, AT, 2)], false),
        ("pen up", vec![pen(Phase::Up, AT, 0)], false),
        ("cancel", vec![pen(Phase::Cancel, AT, 2)], false),
        ("leave", vec![pen(Phase::Leave, AT, 2)], false),
        ("the other bit", vec![pen(Phase::Move, AT, 4)], false),
        ("mouse up", vec![mouse_up], false),
        ("lost frame", vec![], true),
    ];
    for saved in [true, false] {
        for (name, end, lost) in &ends {
            let mut h = Harness::new();
            if saved {
                h.app.preferences.pen_buttons.insert(PenButton::Barrel, PenJob::RightClick);
            }
            let down = run(&mut h, vec![pen(Phase::Down, AT, 2)], vec![button(PointerButton::Secondary, true)]);
            assert_eq!(presses(&down, PointerButton::Secondary), [true], "{name}");
            let mut frame = stream(end.clone());
            frame.lost = *lost;
            let mut raw = RawInput::default();
            h.app.pointers.begin_frame(frame, &raw.events);
            apply(&mut h.app, &h.ctx, &mut raw);
            assert_eq!(presses(&raw.events, PointerButton::Secondary), [false], "{name}, saved {saved}");
            let mouse = run(&mut h, vec![], vec![button(PointerButton::Secondary, true)]);
            assert_eq!(presses(&mouse, PointerButton::Secondary), [true], "{name}, saved {saved}: the next right click is the mouse's");
        }
    }
}

/// The chord the beta's one-button pen made (#25502): the tip down, the side button pressed with
/// it, the tip lifted while the button stays held, then the `pointerup`. One right press, one
/// release, and nothing held after.
#[test]
fn a_chord_with_the_tip_ends_with_the_right_button_up() {
    let mut h = Harness::new();
    let mut all = run(&mut h, vec![pen(Phase::Down, AT, 1)], vec![button(PointerButton::Primary, true)]);
    all.extend(run(&mut h, vec![pen(Phase::Move, AT, 1 | 2)], vec![]));
    all.extend(run(&mut h, vec![pen(Phase::Move, AT, 2)], vec![button(PointerButton::Primary, false)]));
    all.extend(run(&mut h, vec![pen(Phase::Up, AT, 0)], vec![button(PointerButton::Middle, false), button(PointerButton::Secondary, false)]));
    assert_eq!(presses(&all, PointerButton::Secondary), [true, false]);
    assert_eq!(presses(&all, PointerButton::Primary), [true, false]);
    assert!(h.app.pen_buttons.held.iter().all(Option::is_none));
}

#[test]
fn a_shared_descriptor_does_not_remove_the_observed_buttons_automatic_right_click() {
    for (bits, which) in [(2, PenButton::Barrel), (4, PenButton::Side)] {
        let mut h = Harness::new();
        h.app.pointers.note_pen_descriptor(crate::pen_detection::Capabilities { barrel: true, secondary_barrel: true, ..Default::default() });
        let down = run(&mut h, vec![pen(Phase::Down, AT, bits)], vec![button(PointerButton::Middle, true)]);
        assert!(h.app.pointers.pen_caps().barrel && h.app.pointers.pen_caps().side);
        assert!(matches!(job(&h.app, which), Some(PenJob::RightClick)));
        assert_eq!(presses(&down, PointerButton::Secondary), [true]);
        let up = run(&mut h, vec![pen(Phase::Up, AT, 0)], vec![button(PointerButton::Middle, false)]);
        assert_eq!(presses(&up, PointerButton::Secondary), [false]);
    }
}

/// The Hold: nothing until Select Other hands it over, then the job presses where the tip was
/// held and lets go when the tip lifts. With no job, Select Other keeps it.
#[test]
fn hold_presses_where_the_tip_was_held_and_lets_go_on_the_lift() {
    let mut h = Harness::new();
    two_side_buttons(&mut h);
    assert!(!hold_moved(&mut h.app, AT), "no job: Select Other's box keeps the hold");
    let mut h = with_job(PenButton::Hold, PenJob::RightClick);
    two_side_buttons(&mut h);
    let to = AT + egui::vec2(40.0, 0.0);
    assert!(presses(&run(&mut h, vec![pen(Phase::Down, AT, 1)], vec![]), PointerButton::Secondary).is_empty(), "a tip press alone is no hold");
    assert!(hold_moved(&mut h.app, AT));
    let moved = run(&mut h, vec![pen(Phase::Move, to, 1)], vec![]);
    assert_eq!(presses(&moved, PointerButton::Secondary), [true]);
    assert!(moved.contains(&Event::PointerMoved(AT)), "pressed where the tip was held");
    assert_eq!(presses(&run(&mut h, vec![pen(Phase::Up, to, 0)], vec![]), PointerButton::Secondary), [false], "let go by the lift at the latest");
}

/// With no pen wheel to take the Hold's Right-click, it is let go the next frame where it was
/// pressed, before the frame's own moves, so egui sees a click (the menu, a tool's finish).
#[test]
fn hold_right_click_without_a_wheel_is_a_click() {
    let mut h = with_job(PenButton::Hold, PenJob::RightClick);
    two_side_buttons(&mut h);
    let to = AT + egui::vec2(40.0, 0.0);
    run(&mut h, vec![pen(Phase::Down, AT, 1)], vec![]);
    assert!(hold_moved(&mut h.app, AT));
    assert_eq!(presses(&run(&mut h, vec![pen(Phase::Move, to, 1)], vec![]), PointerButton::Secondary), [true]);
    let next = run(&mut h, vec![pen(Phase::Move, to, 1)], vec![Event::PointerMoved(to)]);
    assert_eq!(next.first(), Some(&Event::PointerMoved(AT)), "let go where it was pressed, before the move");
    assert_eq!(presses(&next, PointerButton::Secondary), [false]);
    assert!(presses(&run(&mut h, vec![pen(Phase::Up, to, 0)], vec![]), PointerButton::Secondary).is_empty(), "no second release on the lift");
}
