//! The context menu and the browser build `Item`s out of English literals, and
//! `Locale::label()` can only translate a literal that exists as an English
//! message. A label the catalog has never seen comes straight back as English
//! and stays English in every locale, with nothing in the build to say so.
//! This reads every menu the app can open and fails on the ones it cannot
//! translate.

use crate::test_support::sample_app;
use std::collections::BTreeSet;

use crate::browser;
use crate::context_menu::{self, Target};
use crate::ui_kit::Item;
use crate::{Services, SolveApp};
use serde_json::json;
use solidcraft_engine::Session;

fn english_messages() -> serde_json::Map<String, serde_json::Value> {
    const EN: &str = include_str!(concat!(env!("OUT_DIR"), "/locales/en.json"));
    serde_json::from_str(EN).expect("en.json is valid JSON")
}

/// Every English text `label()` can be asked to translate.
fn english_texts() -> BTreeSet<String> {
    english_messages().values().filter_map(|v| v.as_str().map(str::to_string)).collect()
}

fn english_ids() -> BTreeSet<String> {
    english_messages().into_iter().map(|(id, _)| id).collect()
}

/// Separators carry no text; section headings are real text and are checked.
fn translatable(items: &[Item]) -> impl Iterator<Item = &str> {
    items.iter().map(|i| i.label.as_str()).filter(|l| !l.is_empty())
}

fn take(app: &SolveApp, out: &mut BTreeSet<String>) {
    let state = app.session.model.state();
    let bodies: Vec<String> = state.bodies.iter().map(|b| b.name.clone()).collect();
    let features: Vec<u64> = app.session.doc.features.iter().map(|f| f.id).collect();
    let components: Vec<u64> = app.session.doc.components.iter().map(|c| c.id).collect();
    let groups: Vec<_> = app.session.doc.browser_groups.iter().map(|g| g.id).collect();

    for target in [
        Target::Viewport,
        Target::Origin,
        Target::Units,
        Target::Toolbar,
        Target::HistoryControls,
        Target::Workspace,
        Target::NamedViews,
        Target::Parameters,
        Target::Parameter { name: "width".into() },
        Target::ViewGizmo,
        Target::InsertDesign,
        Target::VisualStyle,
        Target::ViewTool,
        Target::SelectionMode,
    ] {
        take_items(out, &context_menu::items(app, &target));
    }
    for name in &bodies {
        take_items(out, &context_menu::items(app, &Target::Body { name: name.clone() }));
    }
    for name in ["Named View1", "Front detail"] {
        take_items(out, &context_menu::items(app, &Target::NamedView { name: name.to_string() }));
    }
    for id in &features {
        take_items(out, &context_menu::items(app, &Target::Sketch { id: *id }));
        take_items(out, &context_menu::items(app, &Target::Plane { id: *id }));
        take_items(out, &context_menu::items(app, &Target::Timeline { feature: *id }));
    }
    for id in &components {
        take_items(out, &context_menu::items(app, &Target::Component { id: *id }));
        for folder in ["bodies", "sketches", "construction"] {
            take_items(out, &context_menu::items(app, &Target::Folder { component: *id, folder: folder.to_string(), scope: "c0".into() }));
            take_items(out, &browser::folder_items(app, *id, folder, "c0"));
        }
    }
    for id in &groups {
        take_items(out, &context_menu::items(app, &Target::Group { id: *id, scope: "c0".into() }));
        take_items(out, &browser::group_items(app, *id, "c0"));
    }
    for spec in solidcraft_engine_app::command_specs().iter() {
        let target = Target::ToolbarCommand { id: spec.id.to_string() };
        take_items(out, &context_menu::items(app, &target));
    }
}

fn take_items(out: &mut BTreeSet<String>, items: &[Item]) {
    for label in translatable(items) {
        out.insert(label.to_string());
    }
}

/// A label the catalog has never seen can never translate, and the item's own
/// text is the only witness. Every menu label the app can draw must therefore
/// exist as an English message. The sample design's names are data, not text,
/// and are left alone.
#[test]
fn every_menu_label_is_in_the_english_catalog() {
    let mut app = sample_app();
    let mut seen = BTreeSet::new();
    take(&app, &mut seen);

    // The labels that depend on state, so their other branch is seen too.
    let names: Vec<String> = app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    app.set_origin_shown(false);
    take(&app, &mut seen);
    for name in &names {
        app.session.visibility.locked_bodies.push(name.clone());
        app.session.visibility.hidden_bodies.push(name.clone());
    }
    take(&app, &mut seen);
    app.session.visibility.locked_bodies.clear();
    app.session.visibility.hidden_bodies.clear();
    take(&app, &mut seen);

    // Linked components offer source-file actions absent from the sample design.
    let linked = app.session.execute("component.create", &json!({"name": "Linked part"})).expect("linked component");
    let component = linked["component"].as_u64().expect("component id");
    app.session
        .doc_mut()
        .links
        .insert(component, solidcraft_engine::doc::DesignLink { path: "part.solidcraft".into(), feature: 0, ..Default::default() });
    take(&app, &mut seen);
    assert!(seen.contains("Open Linked Design"));

    // A menu that stops yielding labels would empty `seen` and turn the
    // whole test into a tautology, so the sweep has to stay broad.
    assert!(seen.len() > 40, "the sweep only reached {} label(s)", seen.len());

    let texts = english_texts();
    let mut missing: Vec<&str> = seen
        .iter()
        // Unit symbols are the same word in every language: `mm` is `mm` in
        // Chinese and in German, so they are not prose to translate.
        .filter(|l| !texts.contains(l.as_str()) && !crate::prefs::UNITS.contains(&l.as_str()))
        .map(String::as_str)
        .collect();
    missing.sort_unstable();
    assert!(missing.is_empty(), "{} menu label(s) have no English catalog entry, so they stay English in every locale: {:?}", missing.len(), missing);
}

/// The menu labels written in one source file: what `act`, `cmd` and the `Item` constructors take
/// as their label, and what is assigned to an item's `label`.
#[derive(Default)]
struct WrittenLabels(BTreeSet<String>);

impl WrittenLabels {
    /// The texts `expr` can be: a literal, either branch of an `if`, or any arm of a `match`.
    fn take(&mut self, expr: &syn::Expr) {
        let tail = |block: &syn::Block| match block.stmts.last() {
            Some(syn::Stmt::Expr(e, None)) => Some(e.clone()),
            _ => None,
        };
        match expr {
            syn::Expr::Lit(e) => {
                if let syn::Lit::Str(text) = &e.lit {
                    self.0.insert(text.value());
                }
            }
            syn::Expr::If(e) => {
                tail(&e.then_branch).iter().for_each(|e| self.take(e));
                e.else_branch.iter().for_each(|(_, e)| self.take(e));
            }
            syn::Expr::Match(e) => e.arms.iter().for_each(|arm| self.take(&arm.body)),
            syn::Expr::Block(e) => tail(&e.block).iter().for_each(|e| self.take(e)),
            syn::Expr::Paren(e) => self.take(&e.expr),
            syn::Expr::MethodCall(e) if e.method == "into" || e.method == "to_string" => self.take(&e.receiver),
            _ => {}
        }
    }
}

impl<'ast> syn::visit::Visit<'ast> for WrittenLabels {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        let attrs = match item {
            syn::Item::Mod(i) => i.attrs.as_slice(),
            syn::Item::Fn(i) => i.attrs.as_slice(),
            _ => &[],
        };
        if !crate::font_literals_tests::test_only(attrs) {
            syn::visit::visit_item(self, item);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(p) = call.func.as_ref() {
            let names: Vec<String> = p.path.segments.iter().rev().take(2).map(|s| s.ident.to_string()).collect();
            let at = match (names.first().map(String::as_str), names.get(1).map(String::as_str)) {
                (Some("cmd"), None | Some("context_menu")) => Some(2),
                // `act(id, label, icon)`: other modules have an `act` of their own, with other arguments.
                (Some("act"), None | Some("context_menu")) if call.args.len() == 3 => Some(1),
                (Some("action" | "submenu" | "lazy_submenu"), Some("Item")) => Some(1),
                (Some("heading"), Some("Item")) => Some(0),
                _ => None,
            };
            if let Some(label) = at.and_then(|at| call.args.iter().nth(at)) {
                self.take(label);
            }
        }
        syn::visit::visit_expr_call(self, call);
    }

    /// The rows in a `vec![…]` are tokens to the parser, so they are read as the list they are.
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if mac.path.is_ident("vec")
            && let Ok(rows) = mac.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated)
        {
            rows.iter().for_each(|row| syn::visit::Visit::visit_expr(self, row));
        }
    }

    fn visit_expr_assign(&mut self, assign: &'ast syn::ExprAssign) {
        if let syn::Expr::Field(field) = assign.left.as_ref()
            && matches!(&field.member, syn::Member::Named(name) if name == "label")
        {
            self.take(&assign.right);
        }
        syn::visit::visit_expr_assign(self, assign);
    }
}

fn written_labels(dir: &std::path::Path, out: &mut std::collections::BTreeMap<String, BTreeSet<String>>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            written_labels(&path, out);
        } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") && name != "tests.rs" {
            let file = syn::parse_file(&std::fs::read_to_string(&path).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
            let mut labels = WrittenLabels::default();
            syn::visit::Visit::visit_file(&mut labels, &file);
            out.entry(name).or_default().extend(labels.0);
        }
    }
}

/// The sweep above sees the rows of the states it opens. A row for a lost projection, a sketch
/// pattern or a shared child shows in others, so this one reads the labels in the code.
#[test]
fn every_menu_label_in_the_code_is_in_the_english_catalog() {
    let mut labels = std::collections::BTreeMap::new();
    written_labels(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut labels);
    let seen: usize = labels.values().map(BTreeSet::len).sum();
    assert!(seen > 200, "only {seen} label(s) were read");
    assert!(labels["context_menu.rs"].contains("Edit Sketch Pattern"), "a pushed row is read");
    assert!(labels["context_menu.rs"].contains("Edit Link"), "a row in a list is read");
    assert!(labels["context_menu.rs"].contains("Break Link (whole projection)"), "a branch is read");
    assert!(labels["timeline_left.rs"].contains("Unsuppress Feature"), "an assigned label is read");

    // A label may also be a message's id, which `label()` takes first.
    let mut texts = english_texts();
    texts.extend(english_ids());
    let missing: Vec<String> = labels
        .iter()
        .flat_map(|(file, labels)| labels.iter().map(move |label| (file, label)))
        .filter(|(_, label)| label.chars().any(char::is_alphabetic) && !texts.contains(*label))
        .map(|(file, label)| format!("{file}: {label:?}"))
        .collect();
    assert!(missing.is_empty(), "menu label(s) with no English catalog entry, so they stay English in every locale:\n{}", missing.join("\n"));
}

/// The rows the catalog had no entry for, in German.
#[test]
fn rows_for_links_patterns_and_shared_children_are_translated() {
    crate::i18n::install();
    let de = solidcraft_ui_text::Locale::for_language("de");
    for (label, shown) in [
        ("Edit Link", "Verknüpfung bearbeiten"),
        ("Repair Link…", "Verknüpfung reparieren…"),
        ("Edit Sketch Pattern", "Skizzenmuster bearbeiten"),
        ("Hide Projection", "Projektion ausblenden"),
        ("Break Link (whole projection)", "Verknüpfung trennen (ganze Projektion)"),
        ("Arc Length Dimension", "Bogenlängenmaß"),
        ("Unsuppress Feature", "Unterdrückung des Merkmals aufheben"),
        ("Unpin from Shortcuts", "Von Verknüpfungen lösen"),
    ] {
        assert_eq!(de.label(label), shown);
    }
}

/// The control channel and scripts call `run()` outside a render language scope, so the
/// "command done" echo must follow the saved preference rather than the thread-local scope
/// (otherwise its template falls back to English: "撤销 done" instead of "撤销 完成").
#[test]
fn command_done_echo_follows_the_language_preference_without_a_render_scope() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.preferences.language = "zh".into();
    app.run("solid.box", json!({ "length": 5, "width": 5, "height": 5 })).expect("box");
    let echo = app.session.log.last().expect("the echo is logged");
    let zh = solidcraft_ui_text::Locale::for_language("zh");
    let expected = tr!(zh, "ui.command_done", command = zh.label(crate::command_label("solid.box")));
    assert_eq!(echo, &expected);
    assert!(echo.contains("完成"), "{echo}");
    assert!(!echo.ends_with("done"), "{echo}");
}
