//! The gallery draws every page without panicking, in every built-in theme's base, headless; its
//! pages name only components the kit has; the Theme panel's export is a theme file the kit reads.

use super::*;

fn context() -> egui::Context {
    install_tables();
    let ctx = egui::Context::default();
    solidcraft_look::fonts::install(&ctx);
    ctx
}

/// One frame of the gallery at 1280×720, with `events`.
fn frame(ctx: &egui::Context, gallery: &mut Gallery, events: Vec<egui::Event>) -> egui::FullOutput {
    let input =
        egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0))), events, focused: true, ..Default::default() };
    let mut output = ctx.run_ui(input, |ui| gallery.show(ui));
    // No renderer takes the frame's texture deltas: epaint requires them handled before a drop.
    output.textures_delta.clear();
    output
}

#[test]
fn described_ui_page_presents_the_gallery_snapshot() {
    let snapshot: solidcraft_ui_intent::Described = serde_json::from_str(include_str!("pages/described.json")).unwrap();
    solidcraft_ui_intent::validate(&snapshot.root).unwrap();
    let ctx = context();
    let mut gallery = Gallery::new(&ctx);
    gallery.page = PAGES.iter().position(|page| page.id == "described-ui").unwrap();
    assert_eq!(solidcraft_ui_text::tr_by_id(PAGES[gallery.page].title), "Described UI");
    frame(&ctx, &mut gallery, vec![]);
    let mut visible = std::collections::BTreeSet::new();
    for i in 0..45 {
        let mut events = vec![egui::Event::PointerMoved(pos2(1200.0, 400.0))];
        if i > 0 {
            events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -100.0),
                modifiers: Default::default(),
                source: egui::MouseWheelSource::Unknown,
                phase: egui::TouchPhase::Move,
            });
        }
        for shape in frame(&ctx, &mut gallery, events).shapes {
            if let egui::Shape::Text(text) = shape.shape
                && shape.clip_rect.intersects(text.visual_bounding_rect())
            {
                visible.insert(text.galley.text().trim().to_owned());
            }
        }
    }
    for label in [
        "The preview is ready.",
        "Replay highlight",
        "TABS AND STEPS",
        "More",
        "Options",
        "Tool gallery",
        "Cancel",
        "Al 7075",
        "Loading properties…",
        "LAST 20 INTENTS",
    ] {
        assert!(visible.contains(label), "{label} was not visible while scrolling the example: {visible:?}");
    }
}

#[test]
fn touch_gallery_has_live_selected_and_disabled_controls_with_complete_targets() {
    let ctx = context();
    ctx.enable_accesskit();
    let page = PAGES.iter().find(|page| page.id == "touch-controls").unwrap();
    let mut demo = Demo { checked: false, ..Default::default() };
    let mut draw = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 720.0))),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| (page.demo)(ui, &mut demo),
        );
        output.textures_delta.clear();
        output
    };
    let output = draw(vec![]);
    let preview = ctx.read_response(egui::Id::unique("gallery_touch_preview")).unwrap().rect;
    let disabled = ctx.read_response(egui::Id::unique("gallery_touch_disabled")).unwrap().rect;
    assert!(preview.height() >= 48.0 && disabled.height() >= 48.0);
    assert!(ctx.content_rect().contains_rect(preview) && ctx.content_rect().contains_rect(disabled));
    assert!(
        output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| { node.label() == Some("Extrude") && node.is_disabled() && node.description() == Some("Select a profile first.") })
    );
    let pointer = |pos, pressed| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
        ]
    };
    draw(pointer(preview.center(), true));
    draw(pointer(preview.center(), false));
    let output = draw(vec![]);
    assert!(
        output
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| { node.label() == Some("Preview") && node.toggled() == Some(egui::accesskit::Toggled::True) })
    );
    draw(pointer(disabled.center(), true));
    draw(pointer(disabled.center(), false));
    assert!(demo.checked);
    assert_eq!(demo.last, "Preview");
}

#[test]
fn every_page_draws_in_light_and_dark_with_the_theme_panel_open() {
    let ctx = context();
    let mut gallery = Gallery::new(&ctx);
    for dark in [false, true] {
        gallery.theme.choose_tone(dark);
        gallery.theme_open = dark;
        for (i, page) in PAGES.iter().enumerate() {
            gallery.page = i;
            // Twice: the first pass measures, the second lays out with what it measured.
            for _ in 0..2 {
                let output = frame(&ctx, &mut gallery, vec![egui::Event::PointerMoved(egui::pos2(640.0, 300.0))]);
                assert!(!output.shapes.is_empty(), "{}: drew nothing", page.id);
            }
        }
    }
}

#[test]
fn reports_gallery_has_four_crash_cards_one_expanded_and_translated_actions() {
    let ctx = context();
    ctx.enable_accesskit();
    let mut gallery = Gallery::new(&ctx);
    gallery.page = PAGES.iter().position(|page| page.id == "reports").unwrap();
    let titles = [
        "Fillet stopped unexpectedly",
        "SolidCraft closed unexpectedly",
        "Sketch offset failed, your design was restored",
        "Extrude stopped unexpectedly",
    ];
    for dark in [false, true] {
        gallery.theme.choose_tone(dark);
        for _ in 0..3 {
            let output = frame(&ctx, &mut gallery, Vec::new());
            let nodes = &output.platform_output.accesskit_update.as_ref().unwrap().nodes;
            let cards: Vec<_> = nodes.iter().filter(|(_, node)| node.label().is_some_and(|label| titles.contains(&label))).collect();
            assert_eq!(cards.len(), 4);
            assert_eq!(cards.iter().filter(|(_, node)| node.is_expanded() == Some(true)).count(), 1);
            assert_eq!(nodes.iter().filter(|(_, node)| node.role() == egui::accesskit::Role::Button && node.label() == Some("Report")).count(), 4);
            assert!(!nodes.iter().any(|(_, node)| node.label().is_some_and(|label| label.starts_with("ui.crash_card."))));
        }
    }
}

#[test]
fn every_built_in_theme_draws_a_page() {
    let ctx = context();
    let mut gallery = Gallery::new(&ctx);
    assert!(gallery.theme.themes.len() > 2, "the look's built-in themes are listed besides Light and Dark");
    gallery.theme_open = true;
    for i in 0..gallery.theme.themes.len() {
        gallery.theme.choose(i);
        frame(&ctx, &mut gallery, Vec::new());
    }
}

#[test]
fn pages_are_unique_and_grouped() {
    let mut ids = std::collections::BTreeSet::new();
    for page in PAGES {
        assert!(ids.insert(page.id), "{} twice", page.id);
        assert!(!page.what.is_empty() && !page.usage.trim().is_empty(), "{} needs what it is for and how to use it", page.id);
        assert!(!page.dos.is_empty() && !page.donts.is_empty(), "{} needs do's and don'ts", page.id);
    }
    for group in Group::ALL {
        assert!(PAGES.iter().any(|p| p.group == group), "{} has no page", group.title());
    }
}

/// A page shows only what the kit has: every item it names is a public item in the kit's sources
/// (`module::name` in that module's file).
#[test]
fn pages_name_only_public_kit_items() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/ui-kit/src");
    let mut sources = Vec::new();
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") && !path.to_string_lossy().ends_with("_tests.rs") {
                sources.push((path.file_stem().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    let declares = |source: &str, name: &str| {
        ["fn", "struct", "enum", "const", "trait", "type", "static"].iter().any(|kind| {
            source
                .match_indices(&format!("pub {kind} {name}"))
                .any(|(at, m)| source[at + m.len()..].chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '_')))
        })
    };
    for page in PAGES {
        for item in page.items {
            let found = match item.split_once("::") {
                Some((module, name)) => sources.iter().any(|(file, source)| file == module && declares(source, name)),
                None => sources.iter().any(|(_, source)| declares(source, item)),
            };
            assert!(found, "{}: `{item}` is not a public item of solidcraft-ui-kit", page.id);
        }
    }
}

#[test]
fn an_edited_accent_reaches_the_examples_and_exports_as_a_theme_file() {
    let ctx = context();
    let mut gallery = Gallery::new(&ctx);
    let accent = egui::Color32::from_rgb(0xe0, 0x40, 0x90);
    gallery.theme.tokens.accent = accent;
    assert!(gallery.theme.edited());
    frame(&ctx, &mut gallery, Vec::new());
    solidcraft_theme::set_dark(gallery.theme.dark);
    {
        // As the gallery's frame does around every example.
        let _tokens = solidcraft_theme::scoped_tokens(gallery.theme.tokens);
        assert_eq!(Tokens::get().accent, accent, "the examples draw with the edited tokens");
    }
    assert_ne!(Tokens::get().accent, accent, "the override ends with the frame");
    let file = solidcraft_ui_kit::theme_files::parse(&gallery.theme.export()).expect("the export is a theme file");
    assert_eq!(solidcraft_ui_kit::theme_files::resolve(&file).accent, accent);
    gallery.theme.tokens = gallery.theme.shipped();
    assert!(!gallery.theme.edited(), "Reset gives back the theme as it ships");
}

#[test]
fn an_edited_colour_carries_the_tokens_that_share_it() {
    let ctx = context();
    let gallery = Gallery::new(&ctx);
    let shipped = gallery.theme.shipped();
    assert_eq!(shipped.form_primary, shipped.accent, "the dark theme's primary buttons are its accent");
    let accent = egui::Color32::from_rgb(0xe0, 0x40, 0x90);
    let mut edited = shipped;
    edited.accent = accent;
    edited.control_height += 4.0;
    let edited = gallery.theme.recolour(edited, shipped.accent, accent);
    assert_eq!((edited.accent, edited.form_primary), (accent, accent));
    assert_eq!(edited.control_height, shipped.control_height + 4.0, "sizes edited before stay");
    assert_eq!(edited.text, shipped.text, "other colours stay");
}

#[test]
fn described_replace_clears_the_collapsed_sketch_selection() {
    use solidcraft_ui_intent::{Act, Described, Intent, NodeKind, Phase, SelectMode};
    let mut d: Described = serde_json::from_str(include_str!("pages/described.json")).unwrap();
    let mut hidden = std::collections::BTreeMap::new();
    fn tree(node: &mut solidcraft_ui_intent::Node) -> Option<&mut solidcraft_ui_intent::Node> {
        if matches!(&node.kind, NodeKind::Collection(c) if c.shape == solidcraft_ui_intent::CollectionShape::Tree) {
            return Some(node);
        }
        let NodeKind::Group { children, .. } = &mut node.kind else { return None };
        children.iter_mut().find_map(tree)
    }
    let tree_node = tree(&mut d.root).unwrap();
    let NodeKind::Collection(c) = &tree_node.kind else { unreachable!() };
    let body = c.window.rows[0].id.clone();
    let sketch = c.window.rows[1].id.clone();
    for (target, act) in [
        (&sketch, Act::Select { ids: vec![sketch.clone()], mode: SelectMode::Replace }),
        (&body, Act::Expand(false)),
        (&body, Act::Select { ids: vec![body.clone()], mode: SelectMode::Replace }),
        (&body, Act::Expand(true)),
    ] {
        pages::described::apply(tree_node, &Intent { node: target.clone(), act, instance: d.instance.clone(), phase: Phase::Commit }, &mut hidden);
    }
    let NodeKind::Collection(c) = &tree_node.kind else { unreachable!() };
    assert!(c.window.rows[0].selected && !c.window.rows[1].selected);
}

#[test]
fn described_parts_selection_preserves_the_collapsed_tree_selection() {
    use solidcraft_ui_intent::{Act, Collection, Described, Intent, Node, NodeKind, Phase, SelectMode};

    fn collection<'a>(node: &'a Node, id: &str) -> Option<&'a Collection> {
        if node.id.as_str() == id
            && let NodeKind::Collection(c) = &node.kind
        {
            return Some(c);
        }
        let NodeKind::Group { children, .. } = &node.kind else { return None };
        children.iter().find_map(|child| collection(child, id))
    }

    let mut d: Described = serde_json::from_str(include_str!("pages/described.json")).unwrap();
    let mut hidden = std::collections::BTreeMap::new();
    let tree = collection(&d.root, "demo/features").unwrap();
    let body = tree.window.rows[0].id.clone();
    let sketch = tree.window.rows[1].id.clone();
    let parts = collection(&d.root, "demo/parts").unwrap();
    let first_part = parts.window.rows[0].id.clone();
    let second_part = parts.window.rows[1].id.clone();
    for (target, act) in [
        (&first_part, Act::Select { ids: vec![first_part.clone()], mode: SelectMode::Replace }),
        (&sketch, Act::Select { ids: vec![sketch.clone()], mode: SelectMode::Replace }),
        (&body, Act::Expand(false)),
    ] {
        pages::described::apply(&mut d.root, &Intent { node: target.clone(), act, instance: d.instance.clone(), phase: Phase::Commit }, &mut hidden);
    }
    assert_eq!(collection(&d.root, "demo/features").unwrap().window.rows.len(), 1);
    assert_eq!(hidden.len(), 1);
    let hidden_rows = hidden.values().next().unwrap();
    assert_eq!(hidden_rows.len(), 1);
    assert!(hidden_rows[0].selected, "collapsing the tree preserves its selected sketch");

    for (target, act) in [(&second_part, Act::Select { ids: vec![second_part.clone()], mode: SelectMode::Replace }), (&body, Act::Expand(true))] {
        // The live gallery dispatches through the root, which contains both collections.
        pages::described::apply(&mut d.root, &Intent { node: target.clone(), act, instance: d.instance.clone(), phase: Phase::Commit }, &mut hidden);
    }
    let parts = collection(&d.root, "demo/parts").unwrap();
    assert!(!parts.window.rows[0].selected && parts.window.rows[1].selected, "Replace still replaces the parts-list selection");
    let tree = collection(&d.root, "demo/features").unwrap();
    assert_eq!(tree.window.rows.len(), 2);
    assert!(!tree.window.rows[0].selected, "selecting a part does not select the tree's body");
    assert!(tree.window.rows[1].selected, "selecting a part must not clear the collapsed tree's selected sketch");
    assert!(hidden.is_empty(), "expanding restores the sketch to its collection");
}
