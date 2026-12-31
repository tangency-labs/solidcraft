//! In-View Annotation: a still picture of the view, the tools in the Browser's place, and where the
//! picture goes.

use super::*;
use crate::scenario::Harness;
use egui::Color32;

const GREY: Color32 = Color32::from_rgb(90, 90, 90);

fn boxed() -> Harness {
    let mut h = Harness::new();
    h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 20, "width": 20, "height": 20}}));
    h.settle();
    h
}

/// The tests' window presents no frames: a grey one stands in for the one asked for.
fn arrives(h: &mut Harness) {
    h.frames(1);
    let Some(Frame::Asked { token, .. }) = markup::open(&h.app).map(|markup| markup.frame.clone()) else { panic!("a frame is asked for") };
    let size = h.ctx.content_rect().size() * h.app.viewport.pixels_per_point();
    let window = ColorImage::filled([size.x as usize, size.y as usize], GREY);
    receive(&mut h.app, token.wrapping_add(1), &Arc::new(window.clone()));
    assert!(pending(&h.app), "another screenshot is not ours");
    receive(&mut h.app, token, &Arc::new(window));
    h.frames(3);
}

fn opened(h: &mut Harness, command: &str) {
    h.app.start(command);
    h.frames(4);
    arrives(h);
}

fn click(h: &mut Harness, target: &str) {
    let at = solidcraft_ui_registry::handle_at(target).unwrap_or_else(|| panic!("{target} is there"));
    h.call("ui.click", json!({"x": at.x, "y": at.y}));
}

fn picture_rect() -> Rect {
    solidcraft_ui_registry::rect_of("viewport:annotate").expect("the picture is drawn")
}

fn drag(h: &mut Harness, from: [f32; 2], to: [f32; 2]) {
    let view = picture_rect();
    let (a, b) = (view.lerp_inside(egui::Vec2::from(from)), view.lerp_inside(egui::Vec2::from(to)));
    h.call("ui.drag", json!({"x0": a.x, "y0": a.y, "x1": b.x, "y1": b.y, "steps": 8}));
    h.frames(2);
}

fn marks(h: &Harness) -> usize {
    markup::open(&h.app).expect("the tool is open").marks().len()
}

/// Press the button `target`; the picture one of the next frames gives the clipboard.
fn copied(h: &mut Harness, target: &str) -> ColorImage {
    let at = solidcraft_ui_registry::handle_at(target).unwrap_or_else(|| panic!("{target} is there"));
    let (press, _) = crate::control::ControlRequest::new("ui.click", json!({"x": at.x, "y": at.y}));
    crate::control::handle(&mut h.app, &h.ctx, &press);
    for _ in 0..30 {
        h.frames(1);
        if let Some(egui::OutputCommand::CopyImage(image)) = h.output.commands.iter().find(|c| matches!(c, egui::OutputCommand::CopyImage(_))) {
            return image.clone();
        }
    }
    panic!("nothing was copied: {:?}", h.app.status)
}

/// The tools take the tree's place, the marks land in the copied picture where they were drawn, and
/// the Browser, the camera and the design are as they were.
#[test]
fn the_browser_shows_the_tools_until_the_marked_picture_is_copied() {
    let mut h = boxed();
    h.frames(2);
    let tree = |h: &Harness| (h.widget("Eraser").is_some(), solidcraft_ui_registry::handle_at("browser:magnifier").is_some());
    let camera = format!("{:?}", h.app.cam);
    assert_eq!(tree(&h), (false, true));
    opened(&mut h, COMMAND);
    assert_eq!(tree(&h), (true, false), "the tools are in the tree's place");
    assert!(h.app.viewport.dialog_rect.is_none(), "no card over the view");
    let view = picture_rect();
    let panels = crate::shell::left_panels(&h.app);
    assert!(!panels.is_empty() && panels.iter().all(|panel| !panel.intersect(view).is_positive()), "no panel is in the picture: {panels:?} {view:?}");

    click(&mut h, "annotate:rectangle");
    click(&mut h, "annotate:color.blue");
    h.frames(2);
    drag(&mut h, [0.3, 0.3], [0.7, 0.7]);
    assert_eq!(marks(&h), 1);
    assert_eq!(format!("{:?}", h.app.cam), camera, "the pointer drew and did not orbit");
    // The design changes under the still picture, as an agent would change it.
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0]})).unwrap();
    h.frames(2);
    assert_eq!(marks(&h), 1);
    let design = (h.app.session.doc.to_json(), h.app.session.undo.len());

    let picture = copied(&mut h, "annotate:copy");
    let [width, height] = picture.resolution();
    let at = |u: f32, v: f32| picture.pixels()[(v * height as f32) as usize * width + (u * width as f32) as usize];
    assert_eq!((at(0.3, 0.5), at(0.5, 0.7)), (Color32::from_rgb(59, 130, 246), Color32::from_rgb(59, 130, 246)), "on the frame");
    assert_eq!((at(0.5, 0.5), at(0.1, 0.1)), (GREY, GREY), "the view beside it");
    h.frames(3);
    assert!(h.app.dialog.is_none() && tree(&h) == (false, true), "the tree is back");
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), design);
    // The colour and the tool are kept for the next picture.
    opened(&mut h, COMMAND);
    drag(&mut h, [0.3, 0.3], [0.7, 0.7]);
    let mark = markup::open(&h.app).unwrap().marks()[0].clone();
    assert_eq!((mark.kind, mark.color.as_deref()), (solidcraft_engine::schema::edit::MarkKind::Rectangle, Some("#3b82f6")));
}

/// It is beside the 3D Brush on the Annotate tab, and unlike the tab's other tools it neither enters
/// Annotate mode nor leaves it.
#[test]
fn it_starts_from_the_annotate_tab_without_annotate_mode() {
    let homes: Vec<_> = crate::workspace::SECTIONS.iter().filter(|s| s.ids.contains(&COMMAND)).map(|s| (s.tab, s.panel)).collect();
    assert_eq!(homes, [("ANNOTATE", "MARKUP")]);
    let mut h = boxed();
    h.app.ui.tab = "ANNOTATE".into();
    let design = (h.app.session.doc.to_json(), h.app.session.undo.len());
    opened(&mut h, COMMAND);
    assert!(markup::drawing(&h.app) && !h.app.session.annotating());
    click(&mut h, "annotate:cancel");
    h.frames(3);
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), design);
    assert_eq!(h.app.ui.tab, "ANNOTATE");
    h.app.run("annotation.begin", json!({})).unwrap();
    opened(&mut h, COMMAND);
    assert!(markup::drawing(&h.app) && h.app.session.annotating(), "an open Annotate mode stays open");
}

/// A Browser that was closed is opened for the tools and closed after them, by Cancel too.
#[test]
fn a_closed_browser_opens_for_the_tools_only() {
    let mut h = boxed();
    h.app.run("view.browser", json!({"visible": false})).unwrap();
    h.frames(3);
    opened(&mut h, COMMAND);
    assert!(crate::browser::panel_open(&h.app) && h.widget("Eraser").is_some());
    click(&mut h, "annotate:cancel");
    h.frames(4);
    assert!(h.app.dialog.is_none() && !crate::browser::panel_open(&h.app));
}

/// In a window with no room for the Browser the same tools are in a card over the view.
#[test]
fn a_small_window_has_the_tools_in_a_card() {
    let mut h = boxed();
    h.call("ui.resize", json!({"width": 480, "height": 640}));
    h.frames(4);
    assert!(h.app.shell.small_window.hides("browser"));
    opened(&mut h, COMMAND);
    assert!(h.app.viewport.dialog_rect.is_some() && h.widget("Eraser").is_some());
    let picture = copied(&mut h, "dialog:ok");
    assert!(picture.pixels().iter().all(|pixel| *pixel == GREY), "a picture of the view needs no mark");
}

/// Words are typed where they stand. Enter ends them; Esc takes back the words being typed, then
/// closes the tool.
#[test]
fn words_are_typed_in_the_view_and_the_eraser_takes_them() {
    let mut h = boxed();
    opened(&mut h, COMMAND);
    let press = |h: &mut Harness, u: f32, v: f32| {
        let at = picture_rect().lerp_inside(vec2(u, v));
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(3);
    };
    click(&mut h, "annotate:text");
    h.frames(2);
    press(&mut h, 0.4, 0.4);
    h.call("ui.text", json!({"text": "too thin"}));
    h.frames(2);
    h.call("ui.key", json!({"key": "Enter"}));
    h.frames(3);
    let said = markup::open(&h.app).unwrap().marks().first().and_then(|mark| mark.text.clone());
    assert_eq!(said.as_deref(), Some("too thin"));
    press(&mut h, 0.6, 0.6);
    h.call("ui.text", json!({"text": "no"}));
    h.frames(2);
    h.call("ui.key", json!({"key": "Escape"}));
    h.frames(3);
    assert_eq!(marks(&h), 1, "the tool is still open, without the second words");
    click(&mut h, "annotate:eraser");
    h.frames(2);
    press(&mut h, 0.405, 0.41);
    assert_eq!(marks(&h), 0);
    h.call("ui.key", json!({"key": "Z", "cmd": true}));
    h.frames(2);
    assert_eq!(marks(&h), 1, "Undo gives an erased mark back");
    h.call("ui.key", json!({"key": "Escape"}));
    h.frames(3);
    assert!(h.app.dialog.is_none());
}

/// The picture goes on the Assistant's next message, whichever way the tool was opened; with the
/// Assistant off there is no button for it.
#[test]
fn the_picture_goes_on_the_assistants_next_message() {
    let mut h = boxed();
    h.call("ui.agent_chat", json!({"features": false}));
    opened(&mut h, COMMAND);
    assert!(solidcraft_ui_registry::rect_of("annotate:copy").is_some() && solidcraft_ui_registry::rect_of("annotate:assistant").is_none());
    crate::dialogs::cancel(&mut h.app);
    h.call("ui.agent_chat", json!({"features": true}));
    h.frames(3);
    for command in [COMMAND, markup::COMMAND] {
        let files = markup::files(&h.app);
        opened(&mut h, command);
        drag(&mut h, [0.3, 0.4], [0.5, 0.6]);
        markup::takes_pictures(&mut h.app, false);
        h.frames(2);
        click(&mut h, "annotate:assistant");
        h.frames(2);
        assert_eq!(marks(&h), 1, "an Assistant that takes no picture gets none");
        markup::takes_pictures(&mut h.app, true);
        h.frames(2);
        if command == markup::COMMAND {
            // A message that is full takes no more, and the tools say so and stay.
            let picture = vec![0; 4];
            while markup::attach_to_message(&mut h.app, 1, 1, &picture).is_ok() {}
            let full = markup::files(&h.app);
            click(&mut h, "annotate:assistant");
            h.frames(2);
            let error = h.app.dialog.as_ref().and_then(|d| d.error.clone()).expect("the tools say why");
            assert!(h.widget(&error).is_some() && markup::files(&h.app) == full, "{error}");
            break;
        }
        click(&mut h, "annotate:assistant");
        h.frames(3);
        assert!(h.app.dialog.is_none());
        assert_eq!(markup::files(&h.app), files + 1);
    }
}

/// A window that gives no frame is drawn on as it is, after a while.
#[test]
fn a_window_without_a_frame_is_drawn_on_itself() {
    let mut h = boxed();
    h.app.start(COMMAND);
    h.frames(3);
    drag_nothing(&mut h);
    if let Some(markup) = markup::open_mut(&mut h.app)
        && let Frame::Asked { until, .. } = &mut markup.frame
    {
        *until = 0.0;
    }
    h.frames(3);
    drag(&mut h, [0.3, 0.4], [0.5, 0.6]);
    assert_eq!(marks(&h), 1);
}

fn drag_nothing(h: &mut Harness) {
    let view = free_part(&h.app).unwrap();
    let (a, b) = (view.lerp_inside(vec2(0.3, 0.3)), view.lerp_inside(vec2(0.5, 0.5)));
    h.call("ui.drag", json!({"x0": a.x, "y0": a.y, "x1": b.x, "y1": b.y, "steps": 4}));
    h.frames(1);
    assert_eq!(marks(h), 0, "nothing is drawn before the picture is there");
}

/// The picture stands where it was taken, and fits a view that has changed since.
#[test]
fn the_picture_stands_on_the_views_pixels_or_fits_a_changed_view() {
    let part = Rect::from_min_size(egui::pos2(250.3, 80.0), vec2(800.0, 400.0));
    assert_eq!(place(part, vec2(800.0, 400.0), 1.0).min, egui::pos2(250.0, 80.0));
    let halved = place(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 400.0)), vec2(800.0, 400.0), 1.0);
    assert_eq!(halved, Rect::from_min_size(egui::pos2(0.0, 100.0), vec2(400.0, 200.0)));
}

/// A program's call opens nothing and tells of wrong marks as without a window.
#[test]
fn a_programs_call_copies_a_picture_and_opens_no_tool() {
    let mut h = boxed();
    let error = h.app.run(COMMAND, json!({"marks": [{"kind": "text", "points": [[0, 0]]}]})).unwrap_err();
    assert!(error.contains("marks[0].text: give 1 to 500 characters"), "{error}");
    let marks = json!({"marks": [{"kind": "arrow", "points": [[0.1, 0.1], [0.5, 0.5]]}, {"kind": "text", "points": [[0.5, 0.5]], "text": "Here"}]});
    // A machine without a picture renderer says so; with one the picture is for the clipboard.
    let reply = h.app.run(COMMAND, marks);
    let size = h.app.annotate.clipboard.as_ref().map(|image| image.resolution());
    assert_eq!(reply.ok(), size.map(|[width, height]| json!({"marks": 2, "width": width, "height": height})));
    assert!(h.app.dialog.is_none());
}
