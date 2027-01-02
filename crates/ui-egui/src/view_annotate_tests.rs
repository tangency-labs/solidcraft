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
    assert!(!markup::drawing(&h.app) && tree(&h) == (false, true), "the tree is back");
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
    assert!(!markup::drawing(&h.app) && !crate::browser::panel_open(&h.app));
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
    assert!(!markup::drawing(&h.app));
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
            let error = window(&h.app).and_then(|d| d.error.clone()).expect("the tools say why");
            assert!(h.widget(&error).is_some() && markup::files(&h.app) == full, "{error}");
            break;
        }
        click(&mut h, "annotate:assistant");
        h.frames(3);
        assert!(!markup::drawing(&h.app));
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
    let view = free_part(&h.app, h.app.viewport.rect.unwrap()).unwrap();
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
    assert!(h.app.dialog.is_none() && !markup::drawing(&h.app));
}

/// Split views, each with its own angle: the focused view, the layout and every camera.
fn split(h: &mut Harness, preset: solidcraft_views::Preset) -> impl Fn(&Harness) -> String + use<> {
    let views = crate::documents::view_layout(&mut h.app, preset);
    assert_eq!(views, preset.tiles());
    h.frames(4);
    |h: &Harness| {
        let views = &h.app.docs.views;
        let cameras: Vec<_> = views.views().iter().map(|view| (view.id, view.spec.map(|spec| spec.camera))).collect();
        format!("{:?} {:?} {:?} {cameras:?}", views.active().id, views.tiles(), h.app.cam)
    }
}

/// Split views are one picture: a mark crosses from one view to the next, and neither the views nor
/// the splitter between them take what the pointer does.
#[test]
fn split_views_are_one_picture_a_mark_can_cross() {
    for preset in [solidcraft_views::Preset::SideBySide, solidcraft_views::Preset::Grid] {
        let mut h = boxed();
        let stands = split(&mut h, preset);
        let before = stands(&h);
        opened(&mut h, COMMAND);
        let picture = picture_rect();
        let views: Vec<Rect> = h.app.viewport.cards.iter().map(|(_, rect)| *rect).chain(h.app.viewport.rect).collect();
        // All of every view but what the drawing tools cover, on the left.
        let shown = |view: &Rect| picture.expand(1.0).contains_rect(view.with_min_x(view.left().max(picture.left())));
        assert!(views.len() == preset.tiles() && views.iter().all(shown), "{picture:?} {views:?}");
        click(&mut h, "annotate:line");
        h.frames(2);
        // From the middle of one view, over the gap, to the middle of another; then along the gap.
        let at = |p: egui::Pos2| <[f32; 2]>::from((p - picture.min) / picture.size());
        for [from, to] in [[views[0].center(), views[1].center()], [picture.center(), picture.center() + vec2(90.0, 60.0)]] {
            drag(&mut h, at(from), at(to));
        }
        assert_eq!(marks(&h), 2, "one mark for each drag");
        let over = views[0].center();
        h.call("ui.scroll", json!({"x": over.x, "y": over.y, "delta": 120.0}));
        // Until the wheel's smooth scrolling has ended.
        h.frames(40);
        assert_eq!(stands(&h), before, "{preset:?}: focus, layout and cameras");
        let copy = copied(&mut h, "annotate:copy");
        assert_eq!(copy.resolution(), [picture.width().round() as usize, picture.height().round() as usize]);
        h.frames(3);
        assert_eq!(stands(&h), before);
    }
}

/// Without a frame of the window there is a picture of the focused view, and the marks go there.
#[test]
fn split_views_without_a_frame_are_drawn_on_the_focused_one() {
    let mut h = boxed();
    let stands = split(&mut h, solidcraft_views::Preset::SideBySide);
    let before = stands(&h);
    h.app.start(COMMAND);
    h.frames(2);
    markup::open_mut(&mut h.app).unwrap().frame = Frame::Live;
    h.frames(2);
    assert!(h.app.viewport.rect.unwrap().expand(1.0).contains_rect(picture_rect()));
    let card = h.app.viewport.cards[0].1.center();
    h.call("ui.click", json!({"x": card.x, "y": card.y}));
    h.frames(3);
    assert_eq!((marks(&h), stands(&h)), (0, before), "a click on the other view neither draws nor focuses it");
}

/// Extrude with its profile picked and a distance typed.
fn extruding() -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.start("solid.extrude");
    h.frames(4);
    if let Some(Kind::Extrude { distance, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *distance = "37.5".into();
    }
    h.frames(10);
    assert!(card(&h), "its card is open");
    h
}

/// The open tool's card is on the screen.
fn card(h: &Harness) -> bool {
    h.app.viewport.dialog_rect.is_some() || solidcraft_ui_registry::handle_at("dialog:OK").is_some()
}

/// All of the open tool: its values, its picks, the active input, and the design under it.
fn tool(h: &Harness) -> String {
    let dialog = h.app.dialog.as_ref().map(|d| (d.opened, format!("{:?}", d.kind), format!("{:?}", d.inputs), d.active, d.editing, d.error.clone()));
    let line = h.app.tool.as_ref().map(|t| (t.cmd, format!("{:?}", t.pts), format!("{:?}", t.picks)));
    let design = (h.app.session.undo.len(), h.app.session.redo.len(), h.app.session.doc.marker, h.app.session.active_sketch);
    let waits = (h.app.editing_state.is_some(), h.app.inline_sketch.is_some());
    format!("{dialog:?} {line:?} {design:?} {waits:?} {}", h.app.session.doc.to_json())
}

/// Draw on the view over the open tool and close with each of its buttons and with Esc, also before
/// the picture is there; the tool is as it was each time.
fn drawn_over(h: &mut Harness) {
    let before = tool(h);
    for end in ["annotate:copy", "annotate:cancel", "Escape", "early"] {
        h.app.start(COMMAND);
        h.frames(2);
        assert!(waiting(&h.app) && !card(h), "{end}: the frame that is taken has no card");
        assert_eq!(tool(h), before);
        if end != "early" {
            arrives(h);
            assert!(!card(h));
            click(h, "annotate:pen");
            h.frames(2);
            drag(h, [0.4, 0.4], [0.6, 0.6]);
            // Typed keys are not the tool's, and Undo takes back the mark.
            h.call("ui.key", json!({"key": "Z", "cmd": true}));
            h.frames(2);
            assert_eq!(marks(h), 0);
            drag(h, [0.4, 0.4], [0.6, 0.6]);
            assert_eq!((marks(h), tool(h)), (1, before.clone()), "{end}");
        }
        match end {
            "annotate:copy" => drop(copied(h, end)),
            "annotate:cancel" => click(h, end),
            _ => drop(h.call("ui.key", json!({"key": "Escape"}))),
        }
        h.frames(4);
        assert!(!markup::drawing(&h.app), "{end}");
        assert_eq!(tool(h), before, "{end}");
    }
}

/// An open Extrude waits under the drawing, with its preview shown and its card not, and goes on with
/// the distance typed and the profile picked.
#[test]
fn an_open_extrude_waits_under_the_drawing_and_goes_on() {
    let mut h = extruding();
    drawn_over(&mut h);
    assert!(card(&h), "its card is back");
    let undo = h.app.session.undo.len();
    click(&mut h, "dialog:OK");
    h.settle();
    assert_eq!((h.app.dialog.is_none(), h.app.session.undo.len()), (true, undo + 1));
    assert!(h.app.session.doc.to_json().to_string().contains("37.5"), "OK used the distance typed before the drawing");
}

/// An edit of an earlier feature keeps the design rolled back under the drawing, and its Cancel
/// still puts the design back. A feature a program deletes meanwhile ends its edit, not the drawing.
#[test]
fn a_feature_edit_waits_under_the_drawing_and_cancels_as_before() {
    let mut h = boxed();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 30})).unwrap();
    let whole = (h.app.session.doc.features.len(), h.app.session.doc.marker, h.app.session.undo.len());
    let first = h.app.session.doc.features.first().unwrap().id;
    let edit = |h: &mut Harness| {
        h.call("ui.editFeature", json!({"feature": first}));
        h.frames(4);
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some()));
    };
    edit(&mut h);
    drawn_over(&mut h);
    crate::dialogs::cancel(&mut h.app);
    h.frames(2);
    assert_eq!((h.app.session.doc.features.len(), h.app.session.doc.marker, h.app.session.undo.len()), whole);

    // Ctrl+N leaves for another design: without the preference to keep an open tool, the edit under
    // the drawing is cancelled as one without a drawing is.
    h.app.preferences.keep_work_on_tab_switch = false;
    edit(&mut h);
    opened(&mut h, COMMAND);
    h.call("ui.key", json!({"key": "N", "cmd": true}));
    h.frames(3);
    assert!(h.app.session.doc.features.is_empty() && !markup::drawing(&h.app));
    crate::documents::switch(&mut h.app, 0);
    h.frames(3);
    assert!(h.app.dialog.is_none() && !markup::drawing(&h.app));
    assert_eq!((h.app.session.doc.features.len(), h.app.session.doc.marker, h.app.session.undo.len()), whole);

    edit(&mut h);
    opened(&mut h, COMMAND);
    drag(&mut h, [0.4, 0.4], [0.6, 0.6]);
    h.app.run("timeline.delete", json!({"feature": first})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none() && h.app.editing_state.is_none() && marks(&h) == 1);
}

/// A sketch's Line with one point placed waits, and so does the Extrude whose New Sketch is open.
#[test]
fn a_half_drawn_line_and_a_waiting_extrude_go_on() {
    let mut h = extruding();
    crate::dialogs::cancel(&mut h.app);
    h.app.run("select.clear", json!({})).unwrap();
    h.app.start("solid.extrude");
    h.frames(3);
    let d = h.app.dialog.take().unwrap();
    crate::command_sketch::begin(&mut h.app, d, Some(solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }));
    h.frames(3);
    assert!(h.app.session.active_sketch.is_some() && h.app.inline_sketch.is_some(), "its sketch is open");
    h.app.start("sketch.line");
    h.frames(2);
    h.step(&json!({"click": {"sketch": [30, 30]}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1));
    // Its length and angle boxes and the pointer's coordinates are not in the frame that is taken, and come back after it.
    let box_shown = |h: &Harness| {
        let area = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique(("sc_dim_area", 0usize)));
        let boxes = h.ctx.memory(|m| m.areas().visible_layer_ids().iter().any(|layer| layer.id == area.id));
        assert_eq!(boxes, crate::scenario::rect_of("viewport:readout").is_some(), "they come and go together");
        boxes
    };
    h.call("ui.move", json!({"x": 700.0, "y": 500.0}));
    h.frames(2);
    assert!(box_shown(&h));
    h.app.start(COMMAND);
    h.frames(3);
    assert!(waiting(&h.app) && !box_shown(&h));
    close(&mut h.app);
    h.frames(3);
    assert!(box_shown(&h));
    drawn_over(&mut h);
    h.app.tool = None;
    h.app.finish_sketch();
    h.frames(3);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Extrude { .. })), "the Extrude is back after its sketch");
}

/// Another design's tab leaves the drawing and the tool under it with their own design.
#[test]
fn another_tab_leaves_the_drawing_with_its_tool() {
    let mut h = extruding();
    h.app.preferences.keep_work_on_tab_switch = true;
    let before = tool(&h);
    opened(&mut h, COMMAND);
    drag(&mut h, [0.4, 0.4], [0.6, 0.6]);
    crate::documents::new_design(&mut h.app);
    h.frames(3);
    assert!(!markup::drawing(&h.app) && h.app.dialog.is_none() && h.app.session.doc.features.is_empty());
    crate::documents::switch(&mut h.app, 0);
    h.frames(3);
    assert_eq!((marks(&h), tool(&h)), (1, before.clone()));
    h.call("ui.key", json!({"key": "Escape"}));
    h.frames(3);
    // The Extrude works out its automatic operation again in the design it came back to.
    let kept = |tool: &str| {
        tool.split_once("profiles_chosen").map(|(values, rest)| (values.to_string(), rest.split_once("point_cut").map(|(_, rest)| rest.to_string())))
    };
    assert!(kept(&before).is_some_and(|(values, rest)| values.contains("37.5") && rest.is_some()));
    assert_eq!((markup::drawing(&h.app), kept(&tool(&h))), (false, kept(&before)));
}

/// Another command closes the drawing and does to the open tool what it does without one. A look at
/// the model closes nothing.
#[test]
fn another_command_closes_the_drawing_and_takes_over_from_the_tool() {
    let after = |command: &str, draw: bool, key: bool| {
        let mut h = extruding();
        if draw {
            opened(&mut h, COMMAND);
        }
        if key {
            h.call("ui.key", json!({"key": "Q"}));
        } else {
            h.app.start(command);
        }
        h.frames(4);
        let kind = h.app.dialog.as_ref().map(|d| std::mem::discriminant(&d.kind));
        (markup::drawing(&h.app), kind, h.app.tool.as_ref().map(|t| t.cmd), h.app.session.undo.len())
    };
    for command in ["solid.fillet", "solid.box", "sketch.create", "solid.press_pull"] {
        assert_eq!(after(command, true, false), after(command, false, false), "{command}");
    }
    assert_eq!(after("", true, true), after("", false, true), "a shortcut");
    let mut h = extruding();
    let before = tool(&h);
    opened(&mut h, COMMAND);
    h.app.start("view.fit");
    h.frames(3);
    assert_eq!((markup::drawing(&h.app), tool(&h)), (true, before));
}

/// A tool computing its OK can't wait, so nothing starts and the status line says so.
#[test]
fn a_tool_that_is_computing_is_not_drawn_over() {
    let mut h = extruding();
    let (_finish, done) = std::sync::mpsc::channel();
    h.app.applying = Some(crate::dialogs::Applying {
        done,
        ready: None,
        seen: true,
        started: crate::now_ms(),
        cmds: Vec::new(),
        progress: Default::default(),
        quality: Default::default(),
    });
    h.app.start(COMMAND);
    assert!(!markup::drawing(&h.app) && h.app.applying.is_some());
    assert_eq!(h.app.status.as_ref().map(|(text, ..)| text.as_str()), Some("Finish the open tool first, then draw on the view"));
}

/// So does one whose OK waits for a weld's bead: it would be applied once the drawing closed.
#[test]
fn a_tool_whose_ok_waits_is_not_drawn_over() {
    let mut h = extruding();
    h.app.dialog.as_mut().unwrap().op_auto.ok_waiting = Some(false);
    h.app.start(COMMAND);
    assert!(!markup::drawing(&h.app));
    h.app.dialog.as_mut().unwrap().op_auto.ok_waiting = None;
    h.app.start(COMMAND);
    assert!(markup::drawing(&h.app));
}

/// The Undo and Redo buttons, menu items and commands take back a mark, never a pick or a drag of the
/// Extrude that waits under the drawing.
#[test]
fn undo_takes_back_a_mark_and_not_a_step_of_the_tool_under_it() {
    use crate::toolbar::FileAction;
    let mut h = extruding();
    let dialog = h.app.dialog.as_mut().unwrap();
    crate::dialog_drag_undo::before_change(dialog);
    if let Kind::Extrude { distance, .. } = &mut dialog.kind {
        *distance = "12.5".into();
    }
    let before = tool(&h);
    assert!(FileAction::Undo.enabled(&h.app), "the Extrude has a step to take back");
    h.app.start(COMMAND);
    h.frames(2);
    arrives(&mut h);
    assert!(!FileAction::Undo.enabled(&h.app) && !FileAction::Redo.enabled(&h.app), "no mark yet");
    FileAction::Undo.run(&mut h.app);
    h.app.start("edit.undo");
    assert_eq!(tool(&h), before);
    for by_command in [false, true] {
        let step = |h: &mut Harness, action: FileAction, id: &str| if by_command { h.app.start(id) } else { action.run(&mut h.app) };
        click(&mut h, "annotate:pen");
        h.frames(2);
        drag(&mut h, [0.4, 0.4], [0.6, 0.6]);
        let drawn = marks(&h);
        assert!(drawn > 0 && FileAction::Undo.enabled(&h.app));
        step(&mut h, FileAction::Undo, "edit.undo");
        assert_eq!(marks(&h), drawn - 1);
        step(&mut h, FileAction::Redo, "edit.redo");
        assert_eq!(marks(&h), drawn);
    }
    assert_eq!(tool(&h), before);
    close(&mut h.app);
    FileAction::Undo.run(&mut h.app);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Extrude { distance, .. } if distance == "37.5"), "its own step is still there");
}

/// The key for Dialog OK presses the drawing's first button, and the one for Dialog Apply nothing. The
/// Extrude under it is not applied, then or later.
#[test]
fn dialog_ok_finishes_the_drawing_and_not_the_tool_under_it() {
    let mut h = extruding();
    let before = tool(&h);
    h.app.start(COMMAND);
    h.frames(2);
    h.app.start("ui.dialog_ok");
    h.frames(2);
    assert!(waiting(&h.app), "there is no picture yet");
    arrives(&mut h);
    h.app.start("ui.dialog_apply");
    h.frames(2);
    assert!(markup::drawing(&h.app), "the drawing has no Apply");
    h.app.start("ui.dialog_ok");
    h.frames(4);
    assert!(!markup::drawing(&h.app));
    assert_eq!(h.app.status.as_ref().map(|(text, ..)| text.as_str()), Some(tr!(h.app, "ui.annotate.copied")));
    h.settle();
    assert_eq!(tool(&h), before);
}

/// Ctrl+S while words are typed on the picture saves the design. The words, and the Extrude under
/// them, go on.
#[test]
fn a_save_from_the_words_being_typed_leaves_them_open() {
    let mut h = extruding();
    h.app.home.open = false;
    let path = h.dir.join("block.sc");
    h.app.run("file.save_as", json!({"path": path})).unwrap();
    h.app.session.doc_mut().name.push('2');
    assert!(h.app.session.is_dirty());
    opened(&mut h, COMMAND);
    click(&mut h, "annotate:text");
    h.frames(2);
    let at = picture_rect().lerp_inside(vec2(0.4, 0.4));
    h.call("ui.click", json!({"x": at.x, "y": at.y}));
    h.frames(3);
    h.call("ui.text", json!({"text": "too"}));
    h.frames(2);
    h.call("ui.key", json!({"key": "S", "cmd": true}));
    h.frames(6);
    h.settle();
    assert!(!h.app.session.is_dirty(), "{:?}", h.app.status);
    h.call("ui.text", json!({"text": " thin"}));
    h.frames(2);
    h.call("ui.key", json!({"key": "Enter"}));
    h.frames(3);
    let said = markup::open(&h.app).unwrap().marks().first().and_then(|mark| mark.text.clone());
    assert_eq!(said.as_deref(), Some("too thin"));
    close(&mut h.app);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Extrude { distance, .. } if distance == "37.5"));
}

/// While the picture is awaited the compass is in it and turns nothing, and a trackpad gesture that was
/// under way is over when the drawing closes.
#[test]
fn nothing_moves_the_view_while_its_picture_is_awaited() {
    let mut h = boxed();
    h.frames(3);
    let camera = |h: &Harness| format!("{:?} {:?}", h.app.cam, h.app.cam_anim.is_some());
    let compass = crate::scenario::rect_of("axis_view:outer").expect("the compass is shown");
    let turn = |h: &mut Harness| {
        let (a, b) = (compass.center(), compass.center() + vec2(-60.0, 30.0));
        h.call("ui.drag", json!({"x0": a.x, "y0": a.y, "x1": b.x, "y1": b.y, "steps": 6}));
        h.frames(1);
    };
    h.app.viewport.trackpad_gesture = true;
    h.app.viewport.trackpad_gesture_bracketed = true;
    let before = camera(&h);
    h.app.start(COMMAND);
    h.frames(2);
    turn(&mut h);
    assert!(waiting(&h.app));
    assert_eq!(camera(&h), before);
    close(&mut h.app);
    h.frames(2);
    assert!(!h.app.viewport.trackpad_gesture && !h.app.viewport.trackpad_gesture_bracketed);
    turn(&mut h);
    assert_ne!(camera(&h), before, "the same drag turns the view without the drawing");
}

/// A section stays in the picture; the bar that floats over the view to name and close it does not.
#[test]
fn the_bar_of_a_section_gives_way_to_the_drawing() {
    let mut h = boxed();
    h.app.run("inspect.section", json!({"plane": "XZ", "at": 1})).unwrap();
    h.frames(4);
    let bar = || solidcraft_ui_registry::handle_at("viewport_status:Section:inspect.section:close").is_some();
    assert!(bar(), "the bar is there without the drawing");
    h.app.start(COMMAND);
    h.frames(3);
    assert!(waiting(&h.app) && !bar());
    arrives(&mut h);
    assert!(!bar());
    h.call("ui.key", json!({"key": "Escape"}));
    h.frames(3);
    assert!(bar(), "it is back, and the section with it");
}
