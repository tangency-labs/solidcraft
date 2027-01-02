//! The marks drawn over the view (#16585).

use super::*;
use crate::scenario::Harness;

fn mark(kind: MarkKind, points: &[[f64; 2]]) -> MarkupMark {
    MarkupMark::new(kind, points.to_vec())
}

fn open_chat() -> Harness {
    let mut h = Harness::new();
    h.call("ui.agent_chat", json!({"open": true}));
    h.frames(3);
    h
}

fn markup(h: &Harness) -> &Markup {
    open(&h.app).expect("the tool is open")
}

fn drag(h: &mut Harness, from: [f32; 2], to: [f32; 2]) {
    let view = solidcraft_ui_registry::rect_of("viewport:annotate").unwrap();
    let (a, b) = (view.lerp_inside(egui::Vec2::from(from)), view.lerp_inside(egui::Vec2::from(to)));
    h.call("ui.drag", json!({"x0": a.x, "y0": a.y, "x1": b.x, "y1": b.y, "steps": 12}));
    h.frames(2);
}

/// Each mark covers its own line and leaves the rest of the picture as it was.
#[test]
fn a_picture_carries_each_mark_where_it_was_drawn_and_nothing_else() {
    let (w, h) = (200u32, 100u32);
    let grey = [90u8, 90, 90, 255];
    let ink = [220u8, 30, 30, 255];
    let ctx = crate::fonts::test_context();
    let picture = |marks: &[MarkupMark]| {
        let mut rgba = grey.repeat((w * h) as usize);
        let marks: Marks = marks.iter().map(|mark| Arc::new(MarkupMark { color: Some("#dc1e1e".into()), ..mark.clone() })).collect();
        paint(&mut rgba, w, h, 1.0, &marks, &ctx);
        rgba
    };
    let at = |rgba: &[u8], x: u32, y: u32| <[u8; 4]>::try_from(&rgba[((y * w + x) * 4) as usize..][..4]).unwrap();
    assert_eq!(picture(&[]), grey.repeat((w * h) as usize));

    let line = picture(&[mark(MarkKind::Pen, &[[0.1, 0.5], [0.5, 0.5], [0.5, 0.9]])]);
    for (x, y) in [(20, 50), (60, 50), (99, 50), (100, 70), (100, 89)] {
        assert_eq!(at(&line, x, y), ink, "on the line at {x}, {y}");
    }
    assert_eq!(at(&line, 60, 47), [255, 255, 255, 255], "its light edge");
    for (x, y) in [(60, 40), (60, 60), (150, 50), (10, 50), (100, 97)] {
        assert_eq!(at(&line, x, y), grey, "beside the line at {x}, {y}");
    }

    // Drawn from the lower right to the upper left: the box is the same.
    let frame = picture(&[mark(MarkKind::Rectangle, &[[0.75, 0.8], [0.25, 0.2]])]);
    for (x, y) in [(50, 20), (100, 20), (150, 50), (100, 80), (50, 50)] {
        assert_eq!(at(&frame, x, y), ink, "on the frame at {x}, {y}");
    }
    assert_eq!(at(&frame, 100, 50), grey, "nothing fills it");

    // An ellipse touches the middle of each side and stays out of the corners.
    let oval = picture(&[mark(MarkKind::Ellipse, &[[0.25, 0.2], [0.75, 0.8]])]);
    for (x, y) in [(100, 20), (150, 50), (100, 80), (50, 50)] {
        assert_eq!(at(&oval, x, y), ink, "on the ellipse at {x}, {y}");
    }
    assert_eq!((at(&oval, 52, 22), at(&oval, 100, 50)), (grey, grey));

    // The arrow's head is at its second point.
    let arrow = picture(&[mark(MarkKind::Arrow, &[[0.1, 0.5], [0.9, 0.5]])]);
    assert_eq!(at(&arrow, 100, 50), ink);
    let marked = |x: u32| (0..h).filter(|&y| at(&arrow, x, y) != grey).count();
    assert!(marked(168) > 2 * marked(100) && marked(25) <= marked(100), "{} {} {}", marked(168), marked(100), marked(25));

    // A wide line is as wide as it says, and a light one has a dark edge.
    let wide = MarkupMark { width: Some(20.0), ..mark(MarkKind::Line, &[[0.1, 0.5], [0.9, 0.5]]) };
    let band = picture(std::slice::from_ref(&wide));
    assert_eq!((at(&band, 100, 41), at(&band, 100, 58), at(&band, 100, 37)), (ink, ink, grey));
    let mut light = grey.repeat((w * h) as usize);
    paint(&mut light, w, h, 1.0, &[Arc::new(MarkupMark { color: Some("#ffffff".into()), ..wide })], &ctx);
    assert_eq!((at(&light, 100, 50), at(&light, 100, 39)), ([255; 4], [0, 0, 0, 255]));

    // Words start at their place, in their own ink, and stay on their line.
    let words = picture(&[MarkupMark { text: Some("Wall".into()), ..mark(MarkKind::Text, &[[0.25, 0.3]]) }]);
    let inked = |x: std::ops::Range<u32>, y: std::ops::Range<u32>| {
        y.flat_map(|y| x.clone().map(move |x| (x, y))).filter(|&(x, y)| at(&words, x, y) == ink).count()
    };
    assert!(inked(50..110, 30..60) > 60, "{}", inked(50..110, 30..60));
    assert_eq!(inked(0..48, 0..h) + inked(0..w, 0..28) + inked(0..w, 65..h), 0);

    // Marks that reach the edge, or have no length, are no fault.
    picture(&[mark(MarkKind::Ellipse, &[[0.0, 0.0], [1.0, 1.0]]), mark(MarkKind::Arrow, &[[0.3, 0.3], [0.3, 0.3]])]);
    picture(&[MarkupMark { text: Some("Off the edge".into()), ..mark(MarkKind::Text, &[[1.0, 1.0]]) }]);
}

/// A line goes only over the pixels near it, and covers what going over all of them does.
#[test]
fn a_line_covers_the_same_pixels_as_a_look_at_the_whole_picture() {
    let picture = Rect::from_min_size(Pos2::ZERO, vec2(60.0, 40.0));
    let ends = [
        [5.0, 5.0, 55.0, 35.0],
        [55.0, 8.0, 5.0, 9.0],
        [30.0, 38.0, 31.0, 2.0],
        [10.0, 20.0, 50.0, 20.0],
        [7.5, 7.5, 7.5, 7.5],
        [0.0, 40.0, 60.0, 0.0],
    ];
    for [x0, y0, x1, y1] in ends {
        for half in [0.5_f32, 3.0, 12.0] {
            let (a, b) = (pos2(x0, y0), pos2(x1, y1));
            let mut cover = Cover::new(picture, picture).unwrap();
            cover.line(a, b, half);
            let whole: Vec<u8> = (0..40 * 60)
                .map(|n| crate::canvas::to_segment(pos2((n % 60) as f32 + 0.5, (n / 60) as f32 + 0.5), a, b))
                .map(|away| ((half + 0.5 - away).clamp(0.0, 1.0) * 255.0) as u8)
                .collect();
            assert!(cover.share == whole, "{a:?} to {b:?}, {half} to each side");
        }
    }
}

/// What a person draws is far below the limit on a program's marks. The largest call the parameters
/// allow is far over it, and is refused before anything is drawn.
#[test]
fn marks_that_would_hold_the_window_are_refused() {
    let size = vec2(2048.0, 2048.0);
    let there_and_back: Vec<[f64; 2]> = (0..MAX_POINTS).map(|n| [(n % 2) as f64; 2]).collect();
    let longest = mark(MarkKind::Pen, &there_and_back);
    let words = MarkupMark { text: Some("W".repeat(MAX_MARK_TEXT)), width: Some(MAX_MARK_WIDTH), ..mark(MarkKind::Text, &[[0.0, 0.0]]) };
    for each in [&longest, &words] {
        assert!(work(each, size, 2.0) * MAX_MARKS as f64 > 10.0 * MAX_WORK, "{:?}", each.kind);
    }
    assert!(work(&longest, vec2(1280.0, 720.0), 1.0) * 2.0 > MAX_WORK, "a second's work on a usual view");
    let drawn: Vec<[f64; 2]> = (0..MAX_POINTS).map(|n| [n as f64 / MAX_POINTS as f64, 0.5]).collect();
    assert!(work(&mark(MarkKind::Pen, &drawn), vec2(1280.0, 720.0), 1.0) * (MAX_MARKS as f64) < MAX_WORK);

    let mut h = open_chat();
    let error = h.app.run(COMMAND, json!({"marks": vec![longest; MAX_MARKS]})).unwrap_err();
    assert!(error.contains("too much to draw on one picture"), "{error}");
    assert_eq!(h.app.agent_chat.files(), 0);
}

/// In perspective the picture is the view as the window draws it, so a mark is on the same place of
/// the model in both. The stored camera's own angle is still 0 then.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_picture_in_perspective_is_the_view_that_is_drawn_on() {
    if !crate::gpu::test_picture_renderer() {
        return;
    }
    let mut h = open_chat();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.cam = solidcraft_engine::view::home_camera(&h.app.session).unwrap();
    h.app.cam.fov = 0.0;
    h.app.ui.perspective = true;
    h.frames(2);
    assert!(h.app.view_fov() > 0.0);
    let (width, height, taken) = picture(&h.app, &[]).unwrap();
    let seen_by = |cam| crate::control::view_rgba_from(&h.app, &cam, width, height).unwrap();
    let apart = |other: Vec<u8>| taken.iter().zip(&other).filter(|(a, b)| a.abs_diff(**b) > 8).count();
    assert_eq!(apart(seen_by(crate::viewport::drawn_camera(&h.app))), 0);
    let mut flat = crate::viewport::drawn_camera(&h.app);
    flat.fov = 0.0;
    assert!(apart(seen_by(flat)) > 1000, "a parallel view shows the box elsewhere");
}

/// The picture is as large as the view, but no larger than what is sent.
#[test]
fn the_picture_has_the_views_shape_and_a_size_that_can_be_sent() {
    let view = Rect::from_min_size(pos2(40.0, 30.0), vec2(1000.0, 500.0));
    assert_eq!(picture_size(view, 1.0), (1000, 500, 1.0));
    assert_eq!(picture_size(view, 2.0), (2000, 1000, 2.0));
    assert_eq!(picture_size(view, 4.0), (2048, 1024, 2.048));
}

/// The button by the message opens the tool; what the pointer draws stays where it was drawn, the
/// camera and the design stay as they are, and Undo takes back one change at a time.
#[test]
fn drags_draw_marks_while_the_view_and_the_design_stay() {
    let mut h = open_chat();
    h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 20, "width": 20, "height": 20}}));
    h.settle();
    let before = (h.app.session.doc.to_json(), h.app.session.undo.len(), format!("{:?}", h.app.cam));
    let [x, y] = h.widget("Draw on view").expect("the button is there");
    h.call("ui.click", json!({"x": x, "y": y}));
    h.frames(3);
    assert!(markup(&h).marks.is_empty() && !markup(&h).ready(), "the buttons wait for the picture");
    open_mut(&mut h.app).unwrap().frame = Frame::Live;
    h.frames(3);
    drag(&mut h, [0.3, 0.4], [0.5, 0.6]);
    let [pen] = &markup(&h).marks[..] else { panic!("one mark: {:?}", markup(&h).marks) };
    assert!(pen.kind == MarkKind::Pen && pen.points.len() > 5, "{pen:?}");
    let near = |a: [f64; 2], b: [f64; 2]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
    assert!(near(pen.points[0], [0.3, 0.4]) && near(*pen.points.last().unwrap(), [0.5, 0.6]), "{pen:?}");
    let shapes = TOOLS.iter().filter(|(kind, ..)| kind.is_some_and(|kind| !matches!(kind, MarkKind::Pen | MarkKind::Text)));
    for (n, (kind, key, ..)) in shapes.enumerate() {
        h.step(&json!({"click": {"handle": key}})).unwrap();
        h.frames(2);
        drag(&mut h, [0.4, 0.3], [0.6, 0.5]);
        let last = markup(&h).marks.last().unwrap();
        assert!(markup(&h).marks.len() == n + 2 && Some(last.kind) == *kind && last.points.len() == 2, "{last:?}");
    }
    // Undo reaches the marks drawn with another shape too, and stops at the design.
    for left in [4, 3] {
        h.call("ui.key", json!({"key": "Z", "cmd": true}));
        h.frames(2);
        assert_eq!(markup(&h).marks.len(), left);
    }
    h.call("ui.key", json!({"key": "Y", "cmd": true}));
    h.frames(2);
    assert_eq!(markup(&h).marks.len(), 4, "Redo draws it again");
    for _ in 0..6 {
        h.call("ui.key", json!({"key": "Z", "cmd": true}));
        h.frames(2);
    }
    assert!(markup(&h).marks.is_empty());
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len(), format!("{:?}", h.app.cam)), before);
    h.call("ui.key", json!({"key": "Escape"}));
    h.frames(3);
    assert!(!drawing(&h.app) && h.app.dialog.is_none() && h.app.agent_chat.files() == 0, "Esc leaves nothing behind");
}

/// With Shift a line keeps to an eighth of a turn and a box is a square.
#[test]
fn shift_keeps_lines_straight_and_boxes_square() {
    let from = pos2(10.0, 10.0);
    let level = squared(MarkKind::Line, from, pos2(110.0, 20.0));
    assert!((level.y - 10.0).abs() < 1e-3 && level.x > 109.0, "{level:?}");
    assert_eq!(squared(MarkKind::Rectangle, from, pos2(-30.0, 90.0)), pos2(-30.0, 50.0));
    // At the picture's side the line ends, and keeps its direction.
    let view = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0));
    let from = pos2(90.0, 10.0);
    let end = within(view, from, squared(MarkKind::Line, from, pos2(100.0, 30.0)));
    assert!((end - pos2(100.0, 20.0)).length() < 1e-3, "{end:?}");
    for to in [from, pos2(90.0, 60.0), pos2(20.0, 10.0)] {
        assert!((within(view, from, to) - to).length() < 1e-3, "{to:?} is inside");
    }
}

/// The box takes no more words than a mark does, so none are lost when they are drawn.
#[test]
fn the_words_box_stops_at_the_longest_text_a_mark_takes() {
    let mut h = open_chat();
    h.app.start(COMMAND);
    open_mut(&mut h.app).unwrap().frame = Frame::Live;
    h.frames(2);
    let long = MarkupMark { text: Some("\u{e9}".repeat(MAX_MARK_TEXT + 1)), ..mark(MarkKind::Text, &[[0.3, 0.3]]) };
    open_mut(&mut h.app).unwrap().typing = Some(long);
    h.frames(2);
    let typed = markup(&h).typing.as_ref().and_then(|mark| mark.text.as_ref()).map(|text| text.chars().count());
    assert_eq!(typed, Some(MAX_MARK_TEXT));
}

/// A switched-off Assistant and a view without the model start nothing; the Annotate tab's tool needs
/// no Assistant. Another tool's dialog and a sketch's Line stay open under the drawing.
#[test]
fn the_tool_starts_only_over_the_model_view_with_the_assistant_on() {
    let mut h = open_chat();
    h.app.start("solid.box");
    h.app.start(COMMAND);
    assert!(drawing(&h.app) && h.app.dialog.as_ref().is_some_and(|d| d.command() == Some("solid.box")));
    crate::dialogs::cancel(&mut h.app);
    assert!(!drawing(&h.app) && h.app.dialog.is_none(), "what closes the tool closes the drawing over it");
    h.app.start(COMMAND);
    assert!(drawing(&h.app));
    crate::dialogs::cancel(&mut h.app);
    // A sketch's Line has no dialog, and waits all the same.
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.start("sketch.line");
    assert!(h.app.tool.is_some() && h.app.dialog.is_none());
    for command in [COMMAND, crate::view_annotate::COMMAND] {
        h.app.start(command);
        assert!(drawing(&h.app) && h.app.tool.is_some(), "{command}");
        crate::view_annotate::close(&mut h.app);
        assert!(!drawing(&h.app) && h.app.tool.is_some(), "{command}");
    }
    h.app.tool = None;
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.home.open = true;
    for command in [COMMAND, crate::view_annotate::COMMAND] {
        h.app.start(command);
        assert!(!drawing(&h.app), "{command} on the start page");
    }
    h.app.home.open = false;
    h.call("ui.agent_chat", json!({"features": false}));
    h.app.start(COMMAND);
    assert!(!drawing(&h.app));
    h.app.start(crate::view_annotate::COMMAND);
    assert!(drawing(&h.app));
}

/// A view still turning stops when the drawing starts: the marks stay on what they were drawn on.
#[test]
fn a_moving_camera_stops_when_the_drawing_starts() {
    let mut h = open_chat();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.settle();
    h.app.start("view.top");
    assert!(h.app.cam_anim.is_some());
    h.app.start(COMMAND);
    assert!(drawing(&h.app) && h.app.cam_anim.is_none() && h.app.pending_fit.is_none());
    let camera = format!("{:?}", h.app.cam);
    h.frames(5);
    assert_eq!(format!("{:?}", h.app.cam), camera);
}

/// Undo and Redo in the title bar and the menus take back a mark, as the keys do, and never a step of
/// the design under it.
#[test]
fn the_undo_buttons_take_back_a_mark_and_not_a_design_step() {
    use crate::toolbar::FileAction;
    let mut h = open_chat();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let steps = h.app.session.undo.len();
    assert!(FileAction::Undo.enabled(&h.app));
    h.app.start(COMMAND);
    open_mut(&mut h.app).unwrap().frame = Frame::Live;
    assert!(!FileAction::Undo.enabled(&h.app) && !FileAction::Redo.enabled(&h.app), "no mark yet");
    open_mut(&mut h.app).unwrap().add(mark(MarkKind::Line, &[[0.1, 0.1], [0.5, 0.5]]));
    FileAction::Undo.run(&mut h.app);
    assert!(markup(&h).marks.is_empty() && FileAction::Redo.enabled(&h.app));
    FileAction::Redo.run(&mut h.app);
    assert_eq!((markup(&h).marks.len(), h.app.session.undo.len()), (1, steps));
    // The points of a spline that waits under the drawing stay too.
    crate::view_annotate::close(&mut h.app);
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.start("sketch.spline.fit_point");
    h.app.tool.as_mut().unwrap().pts = vec![Default::default(); 2];
    h.app.start(COMMAND);
    open_mut(&mut h.app).unwrap().frame = Frame::Live;
    open_mut(&mut h.app).unwrap().add(mark(MarkKind::Line, &[[0.1, 0.1], [0.5, 0.5]]));
    FileAction::Undo.run(&mut h.app);
    assert_eq!((markup(&h).marks.len(), h.app.tool.as_ref().map(|t| t.pts.len())), (0, Some(2)));
}

/// A program's call gives its marks: it opens nothing, and wrong ones are told as without a window.
#[test]
fn a_programs_call_opens_no_tool_and_checks_its_marks() {
    let mut h = open_chat();
    let error = h.app.run(COMMAND, json!({"marks": [{"kind": "arrow", "points": [[0, 0]]}]})).unwrap_err();
    assert!(error.contains("marks[0].points: give 2 points, not 1"), "{error}");
    let marks = json!({"marks": [{"kind": "arrow", "points": [[0.1, 0.1], [0.5, 0.5]]}, {"kind": "ellipse", "points": [[0.4, 0.4], [0.6, 0.6]]}]});
    let before = h.app.session.doc.to_json();
    // With a picture renderer the picture is on the message; a machine without one says just that.
    #[cfg(not(target_arch = "wasm32"))]
    crate::gpu::test_picture_renderer();
    match h.app.run(COMMAND, marks) {
        Ok(reply) => assert_eq!((&reply["marks"], h.app.agent_chat.files()), (&json!(2), 1)),
        Err(error) => {
            assert!(solidcraft_engine::capture::installed().is_none(), "{error}");
            assert!(error.contains("no renderer is installed"), "{error}");
            assert_eq!(h.app.agent_chat.files(), 0);
        }
    }
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.to_json(), before);
}
