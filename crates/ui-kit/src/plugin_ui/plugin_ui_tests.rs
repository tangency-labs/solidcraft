use serde_json::{Value, json};

use super::*;
use crate::test_support::{context, frame, frame_output, pointer, text_shapes};

const ENTRIES: &[&str] = &["post", "set-peck", "set-depth", "set-notes"];

fn declared(name: &str) -> bool {
    ENTRIES.contains(&name)
}

/// A UI version 2 panel, in the old hand-written vocabulary.
fn v2_panel() -> Value {
    json!({"control": "column", "id": "drill", "children": [
        {"control": "label", "id": "title", "text": "Peck drilling", "role": "heading"},
        {"control": "checkbox", "id": "peck", "label": "Peck", "value": {"bind": "/peck"}, "on_change": "set-peck"},
        {"control": "slider", "id": "depth", "label": "Peck depth", "min": 0.5, "max": 10, "step": 0.5,
         "value": {"bind": "/depth"}, "on_change": "set-depth"},
        {"control": "line", "id": "actions", "children": [
            {"control": "button", "id": "post", "label": "Post", "tone": "primary", "on_press": "post"}
        ]}
    ]})
}

/// The same panel as kit calls, plus what #35913 asked for (a paragraph, a heading, a picture)
/// and a control nobody wrote a plugin mapping for (`text_area`).
fn kit_panel() -> Value {
    json!({"control": "column", "id": "drill", "children": [
        {"control": "text", "id": "title", "text": "Peck drilling", "style": {"heading": "title"}},
        {"control": "text", "id": "lesson", "style": {"note": "lesson"},
         "text": "Peck drilling backs the drill out every few millimetres to clear chips. Use it for holes deeper than three diameters."},
        {"control": "image", "id": "figure", "source": "pictures/peck.png", "alt": "A drill pecking"},
        {"control": "checkbox", "id": "peck", "label": "Peck", "value": {"bind": "/peck"}, "on_change": "set-peck"},
        {"control": "row", "id": "depth-row", "text": "Peck depth", "children": [
            {"control": "slider", "id": "depth", "value": {"bind": "/depth"}, "range": {"start": 0.5, "end": 10.0},
             "options": {"step": 0.5}, "on_change": "set-depth", "enabled": {"bind": "/peck"}}
        ]},
        {"control": "text_area", "id": "notes", "label": "Notes", "value": "", "rows": 3, "limit": 400, "on_change": "set-notes"},
        {"control": "line", "id": "actions", "children": [
            {"control": "button", "id": "post", "label": "Post", "options": "primary", "on_press": "post"}
        ]}
    ]})
}

fn data(path: &str) -> Option<Value> {
    match path {
        "/peck" => Some(json!(false)),
        "/depth" => Some(json!(2.0)),
        _ => None,
    }
}

fn host<'a>(prefix: &'a str, data: &'a dyn Fn(&str) -> Option<Value>) -> Host<'a> {
    Host { prefix, data, pictures: None }
}

/// The schema and control list come from the `#[plugin]` signatures.
/// `SOLIDCRAFT_WRITE_PLUGIN_UI=1` (what `cargo xtask plugin-ui` sets) rewrites them.
#[test]
fn generated_plugin_ui_files_are_current() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin-ui");
    let mut list = String::from(
        "# Plugin UI controls\n\nGenerated from the kit's `#[plugin]` functions by `cargo xtask plugin-ui`. Each control is the kit function of its name; its args are the function's parameters. This is `ui_version` 3, which plugins can't use yet.\n\n",
    );
    for export in KIT {
        let args: Vec<String> = export
            .params
            .iter()
            .filter_map(|param| match param.kind {
                Kind::Prop if (param.optional)() => Some(format!("`{}`?", param.name)),
                Kind::Prop => Some(format!("`{}`", param.name)),
                Kind::Value => Some(format!("`{}` (value, `on_change`)", param.name)),
                Kind::Children => Some("`children`".into()),
                Kind::Id => None,
            })
            .collect();
        list.push_str(&format!("- **`{}`**({}): {}\n", export.name, args.join(", "), export.doc));
    }
    let files = [("solidcraft-ui.schema.json", serde_json::to_string_pretty(&schema()).unwrap() + "\n"), ("controls.md", list)];
    let write = std::env::var_os("SOLIDCRAFT_WRITE_PLUGIN_UI").is_some();
    let mut stale = Vec::new();
    for (name, contents) in files {
        let path = dir.join(name);
        if write {
            std::fs::write(&path, &contents).unwrap();
        } else if std::fs::read_to_string(&path).ok().as_deref() != Some(contents.as_str()) {
            stale.push(name);
        }
    }
    assert!(stale.is_empty(), "stale plugin UI files {stale:?}: run `cargo xtask plugin-ui`");
}

#[test]
fn a_tree_outside_the_kit_is_refused_by_name() {
    assert_eq!(check(&kit_panel(), &declared), Ok(()));
    assert_eq!(checked(&v2_panel(), 2, "plugin-panel:drill:main", &declared).map(drop), Ok(()));
    let refused = |tree: Value| check(&tree, &declared).unwrap_err();
    assert_eq!(refused(json!({"control": "webview", "id": "a"})), Refusal::UnknownControl { control: "webview".into() });
    assert_eq!(
        refused(json!({"control": "button", "id": "a", "label": "Go", "options": "normal", "color": "red"})),
        Refusal::UnknownProp { control: "button".into(), prop: "color".into() }
    );
    assert_eq!(
        refused(json!({"control": "button", "id": "a", "options": "normal"})),
        Refusal::MissingProp { control: "button".into(), prop: "label".into() }
    );
    assert_eq!(
        refused(json!({"control": "button", "id": "a", "label": "Go", "options": "normal", "on_press": "format_disk"})),
        Refusal::UnknownEntry { id: "a".into(), entry: "on_press=format_disk".into() }
    );
    assert_eq!(
        refused(json!({"control": "button", "id": "a", "label": "Go", "options": "normal", "children": []})),
        Refusal::NoChildren { control: "button".into() }
    );
    assert_eq!(refused(json!({"control": "line", "id": "a", "children": [{"control": "line", "id": "a"}]})), Refusal::DuplicateId { id: "a".into() });
    // No depth, node or text limit: past the old 16 levels, 512 nodes and 4096 characters.
    let mut deep = json!({"control": "text", "id": "leaf", "text": "x", "style": {"note": "x"}});
    for level in 0..40 {
        deep = json!({"control": "column", "id": format!("c{level}"), "children": [deep]});
    }
    assert_eq!(check(&deep, &|_| true), Ok(()));
    let many: Vec<Value> =
        (0..2000).map(|index| json!({"control": "text", "id": format!("l{index}"), "text": "x".repeat(5000), "style": {"note": "x"}})).collect();
    assert_eq!(check(&json!({"control": "column", "id": "all", "children": many}), &|_| true), Ok(()));
}

/// A panel as deep as the JSON reader takes is drawn to its innermost node, by every control that
/// holds others and in both UI versions; one level more is refused as the text is read. The thread
/// has the window thread's stack (8 MiB, set by the apps' build scripts).
#[test]
fn a_panel_nested_as_deep_as_json_is_read_is_drawn_whole() {
    let nested = |head: &str, levels: usize| {
        let open: String = (0..levels).map(|level| format!(r#"{{{head}, "id": "n{level}", "children": ["#)).collect();
        format!(r#"{open}{{"control": "button", "id": "leaf", "label": "Go"}}{}"#, "]}".repeat(levels))
    };
    let draws = move || {
        for (version, head) in [
            (2, r#""control": "column""#),
            (2, r#""control": "line""#),
            (VERSION, r#""control": "column""#),
            (VERSION, r#""control": "line""#),
            (VERSION, r#""control": "row", "text": "Row""#),
            (VERSION, r#""control": "section", "title": "Section", "default_open": true"#),
        ] {
            let read = |levels| serde_json::from_str::<Value>(&nested(head, levels));
            let deepest = (1..1000).take_while(|levels| read(*levels).is_ok()).last().unwrap();
            assert!(deepest > 16, "{head}: past the old limit, {deepest}");
            assert!(read(deepest + 1).unwrap_err().to_string().contains("recursion limit"), "{head}");
            let mut tree = read(deepest).unwrap();
            if version == VERSION {
                let mut leaf = &mut tree;
                while leaf.get("children").is_some() {
                    leaf = &mut leaf["children"][0];
                }
                leaf["options"] = json!("normal");
            }
            let (ctx, prefix) = (context(), format!("plugin-panel:deep{version}:{}", head.len()));
            for _ in 0..2 {
                let mut drawn = None;
                frame(&ctx, Vec::new(), |ui| drawn = Some(draw(ui, &tree, version, &host(&prefix, &data), &declared)));
                assert_eq!(drawn, Some(Ok(Vec::new())), "{head}");
            }
            assert!(solidcraft_ui_registry::rect_of(&format!("{prefix}:leaf")).is_some(), "{head}: the innermost node is drawn");
        }
    };
    std::thread::Builder::new().stack_size(8 << 20).spawn(draws).unwrap().join().unwrap();
}

#[test]
fn a_bad_value_is_refused_by_the_kit_type_itself() {
    let ctx = context();
    let tree = json!({"control": "button", "id": "a", "label": "Go", "options": "danger"});
    let mut result = None;
    frame(&ctx, Vec::new(), |ui| result = Some(draw(ui, &tree, VERSION, &host("plugin-panel:x:y", &data), &declared)));
    let Some(Err(Refusal::BadValue { control, prop, why })) = result else { panic!("{result:?}") };
    assert_eq!((control.as_str(), prop.as_str()), ("button", "options"));
    assert!(why.contains("unknown variant `danger`"), "{why}");
}

fn presses_and_changes(tree: &Value, version: u32) -> Vec<Fired> {
    let ctx = context();
    let host = host("plugin-panel:drill:main", &data);
    let mut fired = Vec::new();
    let mut step = |events: Vec<egui::Event>| {
        frame(&ctx, events, |ui| fired.extend(draw(ui, tree, version, &host, &declared).unwrap()));
    };
    step(Vec::new());
    for id in ["title", "peck", "depth", "post"] {
        assert!(solidcraft_ui_registry::rect_of(&format!("plugin-panel:drill:main:{id}")).is_some(), "{id} publishes its handle");
    }
    let post = solidcraft_ui_registry::rect_of("plugin-panel:drill:main:post").unwrap().center();
    step(pointer(post, true));
    step(pointer(post, false));
    step(Vec::new());
    let peck = solidcraft_ui_registry::rect_of("plugin-panel:drill:main:peck").unwrap().left_center() + egui::vec2(6.0, 0.0);
    step(pointer(peck, true));
    step(pointer(peck, false));
    step(Vec::new());
    fired
}

#[test]
fn a_version_2_tree_draws_with_the_kit_and_sends_the_same_events() {
    let expected = vec![
        Fired { id: "post".into(), kind: EventKind::Press, entry: "post".into(), value: None },
        Fired { id: "peck".into(), kind: EventKind::Change, entry: "set-peck".into(), value: Some(json!(true)) },
    ];
    assert_eq!(presses_and_changes(&v2_panel(), 2), expected);
    assert_eq!(presses_and_changes(&kit_panel(), VERSION), expected);
}

#[test]
fn a_refused_tree_draws_nothing_and_sends_nothing() {
    let ctx = context();
    let tree = json!({"control": "column", "id": "a", "children": [{"control": "iframe", "id": "b"}]});
    let mut result = None;
    frame(&ctx, Vec::new(), |ui| result = Some(draw(ui, &tree, VERSION, &host("plugin-panel:x:y", &data), &declared)));
    assert_eq!(result, Some(Err(Refusal::UnknownControl { control: "iframe".into() })));
    assert!(solidcraft_ui_registry::rect_of("plugin-panel:x:y:a").is_none());
}

#[test]
fn toolbar_flags_resolve_with_disabled_missing_data() {
    let data = |path: &str| match path {
        "/yes" => Some(json!(true)),
        "/no" => Some(json!(false)),
        "/text" => Some(json!("true")),
        _ => None,
    };
    for (value, expected) in [
        (json!({"bind": "/yes"}), true),
        (json!({"bind": "/no"}), false),
        (json!({"bind": "/missing"}), false),
        (json!({"bind": "/text"}), false),
        (json!({"bind": "bad"}), false),
        (json!(false), false),
        (json!(true), true),
    ] {
        assert_eq!(super::resolve_flag(Some(&value), &data, true, false), expected, "{value}");
    }
    assert!(super::resolve_flag(None, &data, true, false));
}

/// The `ui_version` 2 plugin manifest in `plugin-ui/v2-plugin.json`: every version 2 control and
/// prop (`column`, `line`, `label` in each role, `checkbox`, `slider`, `button` with `tone` and
/// `enabled`), literal and bound.
fn v2_manifest_tree() -> Value {
    let manifest: Value = serde_json::from_str(include_str!("../../plugin-ui/v2-plugin.json")).unwrap();
    assert_eq!(manifest["runtime"]["ui"]["ui_version"], json!(2));
    manifest["runtime"]["ui"]["panels"][0]["layout"]["nodes"][0]["widget"]["controls"]["root"].clone()
}

const V2_ENTRIES: &[&str] = &["set-peck", "set-coolant", "set-depth", "set-feed", "preview", "post"];

fn v2_data(path: &str) -> Option<Value> {
    match path {
        "/count" => Some(json!(3)),
        "/peck" => Some(json!(false)),
        "/depth" => Some(json!(2.0)),
        "/ready" => Some(json!(false)),
        "/coolant-label" => Some(json!("Coolant")),
        // `/status` and `/feed-label` are not set yet: their text shows nothing.
        _ => None,
    }
}

/// Every version 2 control draws as the kit call it always drew: same handles, same layout, same
/// text, and the same events with the same values. Missing data and a value outside a slider's
/// range draw without refusing and send nothing the user didn't do.
#[test]
fn a_version_2_manifest_with_every_control_draws_and_sends_what_it_did_before() {
    let tree = v2_manifest_tree();
    let ctx = context();
    let host = host("plugin-panel:drill:main", &v2_data);
    let entry = |name: &str| V2_ENTRIES.contains(&name);
    let fired: std::cell::RefCell<Vec<Vec<Fired>>> = std::cell::RefCell::default();
    let mut step = |events: Vec<egui::Event>| {
        let mut this = Vec::new();
        let output = frame_output(&ctx, events, |ui| {
            ui.set_width(400.0);
            this = draw(ui, &tree, 2, &host, &entry).unwrap();
        });
        fired.borrow_mut().push(this);
        text_shapes(&output).map(|shape| shape.galley.text().to_owned()).collect::<Vec<_>>()
    };
    let texts = step(Vec::new());
    for shown in ["Peck drilling", "3", "Peck", "Coolant", "Peck depth", "Retracts fully after each peck.", "Preview", "Post"] {
        assert!(texts.iter().any(|text| text == shown), "{shown:?} is drawn: {texts:?}");
    }
    let rect =
        |id: &str| solidcraft_ui_registry::rect_of(&format!("plugin-panel:drill:main:{id}")).unwrap_or_else(|| panic!("{id} publishes its handle"));
    for id in ["title", "count", "status", "peck", "coolant", "depth", "feed", "hint", "preview", "post"] {
        rect(id);
    }
    // A version 2 label's text handle is scoped to its panel, as it was.
    assert!(solidcraft_ui_registry::rect_of("dialog:report:plugin-panel:drill:main:title").is_some());
    // `column` stacks, `line` puts its children side by side.
    let order = ["title", "count", "peck", "depth", "feed", "hint", "post"].map(|id| rect(id).center().y);
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "column order {order:?}");
    assert_eq!(rect("peck").center().y, rect("coolant").center().y);
    assert!(rect("coolant").left() > rect("peck").right());
    assert_eq!(rect("preview").center().y, rect("post").center().y);

    // Nothing touched yet: no event, even with `feed` (3) outside its 0..1 range.
    for _ in 0..3 {
        step(Vec::new());
    }
    assert!(fired.borrow().iter().all(Vec::is_empty), "{fired:?}");

    let click = |step: &mut dyn FnMut(Vec<egui::Event>) -> Vec<String>, at: egui::Pos2| {
        step(pointer(at, true));
        step(pointer(at, false));
        step(Vec::new());
    };
    // `preview` is bound to `/ready` = false: greyed out, it sends nothing.
    click(&mut step, rect("preview").center());
    click(&mut step, rect("post").center());
    click(&mut step, rect("peck").left_center() + egui::vec2(6.0, 0.0));
    // `coolant` has no value: it starts off, and a click turns it on.
    click(&mut step, rect("coolant").left_center() + egui::vec2(6.0, 0.0));
    let before_drag = fired.borrow().len();
    // Drag the depth slider from its thumb to near its right end: one change, when let go.
    let track = rect("depth");
    let (y, from) = (track.center().y, track.left() + track.width() * (1.5 / 9.5));
    step(vec![egui::Event::PointerMoved(egui::pos2(from, y))]);
    step(vec![egui::Event::PointerButton {
        pos: egui::pos2(from, y),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Default::default(),
    }]);
    let to = track.right() - 4.0;
    let mut x = from;
    while x < to {
        x = (x + 10.0).min(to);
        step(vec![egui::Event::PointerMoved(egui::pos2(x, y))]);
    }
    let dragging = fired.borrow().len();
    step(vec![egui::Event::PointerButton {
        pos: egui::pos2(to, y),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    }]);
    step(Vec::new());
    for _ in 0..3 {
        step(Vec::new());
    }

    let fired = fired.into_inner();
    let flat: Vec<Fired> = fired.iter().flatten().cloned().collect();
    let depth: Vec<&Fired> = flat.iter().filter(|fired| fired.id == "depth").collect();
    assert!(fired[before_drag + 2..dragging].iter().flatten().all(|fired| fired.id != "depth"), "no change while dragging: {fired:?}");
    assert_eq!(depth.len(), 1, "one change per drag: {depth:?}");
    let value = depth[0].value.as_ref().and_then(Value::as_f64).unwrap();
    assert!(value > 9.0 && value <= 10.0 && (value * 2.0).fract() == 0.0, "on the 0.5 grid near the end: {value}");
    assert_eq!(depth[0].entry, "set-depth");
    assert_eq!(depth[0].kind, EventKind::Change);
    assert_eq!(
        flat.into_iter().filter(|fired| fired.id != "depth").collect::<Vec<_>>(),
        vec![
            Fired { id: "post".into(), kind: EventKind::Press, entry: "post".into(), value: None },
            Fired { id: "peck".into(), kind: EventKind::Change, entry: "set-peck".into(), value: Some(json!(true)) },
            Fired { id: "coolant".into(), kind: EventKind::Change, entry: "set-coolant".into(), value: Some(json!(true)) },
        ]
    );
}

/// The keyboard sends what the pointer does, at once and while the control keeps the focus: Space
/// on a version 2 checkbox, on and off again before the plugin answers, and an arrow key on its
/// slider. Moving the focus over a slider whose value is outside its range sends nothing.
#[test]
fn a_version_2_checkbox_and_slider_send_each_key_at_once() {
    let tree = v2_manifest_tree();
    let ctx = context();
    let host = host("plugin-panel:drill:main", &v2_data);
    let entry = |name: &str| V2_ENTRIES.contains(&name);
    let step = |events: Vec<egui::Event>| {
        let mut fired = Vec::new();
        frame(&ctx, events, |ui| {
            ui.set_width(400.0);
            fired = draw(ui, &tree, 2, &host, &entry).unwrap();
        });
        fired
    };
    let key = |key: egui::Key| {
        vec![true, false]
            .into_iter()
            .map(move |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() })
            .collect::<Vec<_>>()
    };
    let change = |id: &str, value: Value| Fired { id: id.into(), kind: EventKind::Change, entry: format!("set-{id}"), value: Some(value) };
    let focus = || ctx.memory(|memory| memory.focused()).expect("a control has the focus");
    step(Vec::new());
    step(key(egui::Key::Tab));
    let peck = focus();
    assert_eq!(step(key(egui::Key::Space)), [change("peck", json!(true))]);
    assert_eq!(focus(), peck, "the checkbox keeps the focus");
    assert_eq!(step(key(egui::Key::Space)), [change("peck", json!(false))]);
    assert!(step(Vec::new()).is_empty());

    // Past the other checkbox to the depth slider (2.0 on a 0.5 grid).
    step(key(egui::Key::Tab));
    step(key(egui::Key::Tab));
    // The slider takes the arrow keys from the frame after it gets the focus.
    assert!(step(Vec::new()).is_empty());
    let depth = focus();
    let fired = step(key(egui::Key::ArrowRight));
    assert_eq!(fired, [change("depth", json!(2.5))]);
    assert_eq!(focus(), depth, "the slider keeps the focus");
    assert!(step(Vec::new()).is_empty());

    // On past the last control: `feed` (3, range 0 to 1) is only passed over.
    for _ in 0..4 {
        assert!(step(key(egui::Key::Tab)).is_empty());
        assert!(step(Vec::new()).is_empty());
    }
}

/// Typed text goes out once, when the field is left, not at each key.
#[test]
fn typed_text_is_sent_when_the_field_is_left() {
    let tree = json!({"control": "column", "id": "root", "children": [
        {"control": "text_area", "id": "note", "label": "Note", "value": "", "rows": 2, "limit": 100, "on_change": "set-peck"},
        {"control": "checkbox", "id": "next", "label": "Next", "value": false},
    ]});
    let ctx = context();
    let host = host("plugin-panel:drill:note", &data);
    let step = |events: Vec<egui::Event>| {
        let mut fired = Vec::new();
        frame(&ctx, events, |ui| fired = draw(ui, &tree, VERSION, &host, &|_| true).unwrap());
        fired
    };
    step(Vec::new());
    let note = solidcraft_ui_registry::rect_of("plugin-panel:drill:note:note").unwrap().center();
    step(pointer(note, true));
    step(pointer(note, false));
    for typed in ["a", "b"] {
        assert!(step(vec![egui::Event::Text(typed.into())]).is_empty(), "still typing");
    }
    let next = solidcraft_ui_registry::rect_of("plugin-panel:drill:note:next").unwrap().right_center() + egui::vec2(200.0, 100.0);
    let mut fired = step(pointer(next, true));
    fired.extend(step(pointer(next, false)));
    fired.extend(step(Vec::new()));
    assert_eq!(fired, [Fired { id: "note".into(), kind: EventKind::Change, entry: "set-peck".into(), value: Some(json!("ab")) }]);
}

/// A picture is the host's: drawn once it has one, the `alt` text until then.
#[test]
fn a_picture_is_drawn_when_the_host_has_it() {
    let ctx = context();
    let tree = json!({"control": "image", "id": "figure", "source": "a.png", "alt": "A drill"});
    let ready = ctx.load_texture("a", egui::ColorImage::filled([8, 4], egui::Color32::WHITE), Default::default());
    for (path, shows_alt) in [("a.png", false), ("other.png", true)] {
        let ready = ready.clone();
        let pictures: Pictures = std::sync::Arc::new(move |_: &egui::Context, asked: &str| (asked == path).then(|| ready.clone()));
        let host = Host { prefix: "plugin-panel:x:y", data: &data, pictures: Some(pictures) };
        let output = frame_output(&ctx, Vec::new(), |ui| assert!(draw(ui, &tree, VERSION, &host, &declared).unwrap().is_empty()));
        assert_eq!(text_shapes(&output).any(|shape| shape.galley.text() == "A drill"), shows_alt, "{path}");
    }
}

/// What version 2 refused is still refused, by the same name, after the rewrite.
/// What version 2 says of `node`, in its own words; empty when it takes it.
fn version_2_says(node: &Value) -> String {
    let entry = |name: &str| V2_ENTRIES.contains(&name);
    let alone = checked(node, 2, "plugin-panel:x:y", &entry).map(drop);
    // The panel says and draws the same, and a refused one draws no handle at all.
    let ctx = context();
    let mut result = None;
    solidcraft_ui_registry::clear_handles();
    frame(&ctx, Vec::new(), |ui| result = Some(draw(ui, node, 2, &host("plugin-panel:x:y", &data), &entry).map(drop)));
    assert_eq!(result, Some(alone.clone()), "{node}");
    assert!(alone.is_ok() || solidcraft_ui_registry::rects("plugin-panel:x:y:").is_empty(), "{node}");
    alone.map_or_else(|refusal| refusal.to_string(), |()| String::new())
}

/// The kit's text styles by the names a version 3 node gives them.
fn text_styles() -> Vec<String> {
    let schema = to_json(&schemars::schema_for!(crate::Text<'static>));
    let mut names = Vec::new();
    for style in schema["oneOf"].as_array().unwrap() {
        names.extend(style["enum"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
        names.extend(style["properties"].as_object().into_iter().flatten().map(|(name, _)| name.clone()));
    }
    names
}

/// Version 2 takes what it took and refuses what it refused, in the same words: nothing the kit has
/// gained since is open to it.
#[test]
fn a_version_2_tree_outside_its_vocabulary_is_still_refused() {
    let took: [(Value, &[&str]); 6] = [
        (json!({"control": "column", "id": "a"}), &[]),
        (json!({"control": "line", "id": "a"}), &[]),
        (json!({"control": "label", "id": "a", "text": "x"}), &["text", "role"]),
        (json!({"control": "button", "id": "a", "label": "x"}), &["label", "tone", "enabled", "on_press"]),
        (json!({"control": "checkbox", "id": "a", "label": "x"}), &["label", "value", "on_change"]),
        (json!({"control": "slider", "id": "a", "label": "x"}), &["label", "value", "min", "max", "step", "on_change"]),
    ];
    assert_eq!(version_2_says(&v2_manifest_tree()), "");

    // Every control of the kit that is not one of the six, and names nobody has.
    let old: Vec<&str> = took.iter().filter_map(|(node, _)| node["control"].as_str()).collect();
    let newer: Vec<&str> = KIT.iter().map(|export| export.name).filter(|name| !old.contains(name)).chain(["webview", "dialog"]).collect();
    assert!(newer.contains(&"text") && newer.contains(&"image"), "{newer:?}");
    for control in newer {
        let tree = json!({"control": "column", "id": "c", "children": [{"control": control, "id": "a"}]});
        assert_eq!(version_2_says(&tree), format!("ui.unknown-control: `{control}`"));
    }

    // Every prop the kit or another version 2 control has, on each control that did not take it.
    let of_kit = KIT.iter().flat_map(|export| export.params).filter(|param| !matches!(param.kind, Kind::Id | Kind::Children)).map(|param| param.name);
    let of_old = took.iter().flat_map(|(_, props)| props.iter().copied());
    let props: std::collections::BTreeSet<&str> = of_kit.chain(of_old).chain(["on_hover", "color"]).collect();
    assert!(props.contains("style") && props.contains("options") && props.contains("range"), "{props:?}");
    for (node, own) in &took {
        assert_eq!(version_2_says(node), "", "{node}");
        let name = node["control"].as_str().unwrap();
        for prop in props.iter().filter(|prop| !own.contains(prop)) {
            for value in [json!("go"), json!({"error": "x"}), Value::Null] {
                let mut with = node.clone();
                with[*prop] = value;
                assert_eq!(version_2_says(&with), format!("ui.unknown-prop: `{name}` has no `{prop}`"), "{with}");
            }
        }
    }

    // Every text style of the kit is a role version 2 didn't have, but for its three.
    let styles = text_styles();
    assert!(styles.iter().any(|style| style == "error") && styles.iter().any(|style| style == "success_report"), "{styles:?}");
    for role in styles.iter().map(String::as_str).chain(["zzz", "", "Heading"]) {
        let said = version_2_says(&json!({"control": "label", "id": "a", "text": "x", "role": role}));
        let known = ["note", "hint", "heading"].contains(&role);
        assert_eq!(said, if known { String::new() } else { format!("ui.unknown-value: `label.role` can't be `{role}`") });
    }

    // The rest, with main's messages.
    let label = |key: &str, value: Value| json!({"control": "label", "id": "a", "text": "x", key: value});
    let button = |key: &str, value: Value| json!({"control": "button", "id": "a", "label": "x", key: value});
    let checkbox = |key: &str, value: Value| json!({"control": "checkbox", "id": "a", "label": "x", key: value});
    let slider = |key: &str, value: Value| json!({"control": "slider", "id": "a", "label": "x", key: value});
    let bound = || json!({"bind": "/depth"});
    let rows = [
        (json!("x"), "ui.not-a-node: each node is an object with a control and an id"),
        (json!({"control": "label", "text": "x"}), "ui.not-a-node: each node is an object with a control and an id"),
        (json!({"control": "label", "id": "a"}), "ui.missing-prop: `a` needs `text`"),
        (json!({"control": "button", "id": "a"}), "ui.missing-prop: `a` needs `label`"),
        (json!({"control": "checkbox", "id": "a"}), "ui.missing-prop: `a` needs `label`"),
        (json!({"control": "slider", "id": "a"}), "ui.missing-prop: `a` needs `label`"),
        (label("text", json!(3)), "ui.bad-value: `a.text` must be text"),
        (label("text", Value::Null), "ui.bad-value: `a.text` must be text"),
        (label("role", Value::Null), "ui.bad-value: `a.role` must be one of its choices"),
        (label("role", bound()), "ui.bad-value: `a.role` must be one of its choices"),
        (label("children", json!([])), "ui.no-children: `label` holds no other controls"),
        (button("tone", json!("danger")), "ui.unknown-value: `button.tone` can't be `danger`"),
        (button("tone", bound()), "ui.bad-value: `a.tone` must be one of its choices"),
        (button("enabled", json!("yes")), "ui.bad-value: `a.enabled` must be true or false"),
        (button("on_press", json!("format-disk")), "ui.unknown-entry: `a` names `on_press=format-disk`, which the plugin doesn't declare"),
        (checkbox("value", json!("yes")), "ui.bad-value: `a.value` must be true or false"),
        (checkbox("value", Value::Null), "ui.bad-value: `a.value` must be true or false"),
        (slider("value", json!("2")), "ui.bad-value: `a.value` must be a number"),
        (slider("value", Value::Null), "ui.bad-value: `a.value` must be a number"),
        (slider("min", Value::Null), "ui.bad-value: `a.min` must be a number"),
        (slider("max", json!("10")), "ui.bad-value: `a.max` must be a number"),
        (slider("step", bound()), "ui.bad-value: `a.step` must be a number"),
        (json!({"control": "line", "id": "a", "children": 3}), "ui.bad-value: `a.children` must be a list of nodes"),
        (json!({"control": "line", "id": "a", "children": [{"control": "line", "id": "a"}]}), "ui.duplicate-id: `a`"),
    ];
    for (node, said) in rows {
        assert_eq!(version_2_says(&node), said, "{node}");
    }
    assert_eq!(version_2_says(&label("text", json!({"bind": format!("/{}", "x".repeat(5000))}))), "", "a path of any length");

    // A slider's row never takes a plugin's id: `depth` and `depth-row` are both the plugin's.
    let both = json!({"control": "column", "id": "c", "children": [
        {"control": "slider", "id": "depth", "label": "Depth"},
        {"control": "label", "id": "depth-row", "text": "x"}
    ]});
    assert_eq!(version_2_says(&both), "");
}

/// `leaf` under as many columns as leave it on level `level` (the root is level 1).
fn on_level(leaf: Value, level: usize) -> Value {
    (1..level).fold(leaf, |child, at| json!({"control": "column", "id": format!("c{at}"), "children": [child]}))
}

/// A column of `count` leaves made by `leaf`: `count` + 1 nodes.
fn column_of(count: usize, leaf: impl Fn(usize) -> Value) -> Value {
    json!({"control": "column", "id": "all", "children": (0..count).map(leaf).collect::<Vec<_>>()})
}

/// Draw `tree` once: the refusal, or how many of its handles were published.
fn drawn(tree: &Value, version: u32) -> Result<usize, Refusal> {
    let host = host("plugin-panel:size:main", &data);
    let ctx = context();
    let mut result = Ok(Vec::new());
    solidcraft_ui_registry::clear_handles();
    frame(&ctx, Vec::new(), |ui| result = draw(ui, tree, version, &host, &declared));
    result.map(|_| solidcraft_ui_registry::rects("plugin-panel:size:main:").len())
}

/// A panel has any number of nodes, levels and characters, in both versions: past the old 512 nodes,
/// 16 levels and 4096 characters.
#[test]
fn a_panel_of_any_size_draws() {
    let label = |index: usize| json!({"control": "label", "id": format!("n{index}"), "text": "x"});
    let slider = |index: usize| json!({"control": "slider", "id": format!("n{index}"), "label": "x", "value": 0.5});
    let button = |index: usize| json!({"control": "button", "id": format!("n{index}"), "label": "x", "options": "normal"});
    for count in [511, 512, 1500] {
        assert_eq!(drawn(&column_of(count, label), 2), Ok(count), "{count} labels");
        assert_eq!(drawn(&column_of(count, slider), 2), Ok(count), "{count} sliders");
        assert_eq!(drawn(&column_of(count, button), VERSION), Ok(count), "{count} kit buttons");
    }
    for level in [16, 17, 40] {
        assert_eq!(drawn(&on_level(label(0), level), 2), Ok(1), "a label on level {level}");
        assert_eq!(drawn(&on_level(slider(0), level), 2), Ok(1), "a slider on level {level}");
        assert_eq!(drawn(&on_level(button(0), level), VERSION), Ok(1), "a kit button on level {level}");
    }
    let long = json!({"control": "label", "id": "a", "text": "x".repeat(20_000)});
    assert_eq!(drawn(&long, 2), Ok(1));
}

/// A screen reader steps a slider that doesn't have the keyboard: the change is sent, as version 2
/// sent it.
#[test]
fn a_screen_readers_step_is_sent_without_the_keyboard_focus() {
    let tree = json!({"control": "slider", "id": "depth", "label": "Depth", "min": 0, "max": 10, "step": 0.5, "value": {"bind": "/depth"}, "on_change": "set-depth"});
    let (ctx, host) = (context(), host("plugin-panel:drill:main", &data));
    ctx.enable_accesskit();
    let step = |events: Vec<egui::Event>| {
        let mut fired = Vec::new();
        let output = frame_output(&ctx, events, |ui| fired = draw(ui, &tree, 2, &host, &declared).unwrap());
        (fired, output)
    };
    let (_, output) = step(Vec::new());
    let update = output.platform_output.accesskit_update.expect("a tree for screen readers");
    let (target_node, _) = update.nodes.iter().find(|(_, node)| node.role() == egui::accesskit::Role::Slider).expect("the slider in it");
    let request = egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Increment,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: *target_node,
        data: None,
    };
    let (fired, _) = step(vec![egui::Event::AccessKitActionRequest(request)]);
    assert!(ctx.memory(|memory| memory.focused()).is_none());
    assert_eq!(fired.len(), 1, "{fired:?}");
    assert_eq!((fired[0].id.as_str(), fired[0].entry.as_str()), ("depth", "set-depth"));
}
