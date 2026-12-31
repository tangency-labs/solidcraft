//! Kit callers use shared controls; removed legacy implementations must stay removed.
use std::path::Path;
use syn::visit::{self, Visit};

fn test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("test") || (a.path().is_ident("cfg") && a.parse_args::<syn::Path>().is_ok_and(|p| p.is_ident("test"))))
}

/// No caller may bypass the kit for a matching control.
const ALLOWED: &[(&str, usize, &str)] = &[];

#[derive(Default)]
struct Guard {
    found: Vec<String>,
    aliases: Vec<String>,
    /// A kit component's source, where `crate::` is the kit.
    kit: bool,
}

impl<'ast> Visit<'ast> for Guard {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        let attrs = match item {
            syn::Item::Mod(i) => &i.attrs,
            syn::Item::Fn(i) => &i.attrs,
            _ => return visit::visit_item(self, item),
        };
        if !attrs
            .iter()
            .any(|a| a.path().is_ident("test") || (a.path().is_ident("cfg") && a.parse_args::<syn::Path>().is_ok_and(|p| p.is_ident("test"))))
        {
            visit::visit_item(self, item);
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if matches!(
            call.method.to_string().as_str(),
            "checkbox"
                | "button"
                | "small_button"
                | "selectable_label"
                | "selectable_value"
                | "radio_value"
                | "toggle_value"
                | "text_edit_singleline"
                | "text_edit_multiline"
        ) {
            self.found.push(format!(".{}", call.method));
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = call.func.as_ref() {
            let names: Vec<_> = path.path.segments.iter().map(|s| s.ident.to_string()).collect();
            // Loading an editor's cursor/focus state does not create a raw widget.
            let state_access = names.last().is_some_and(|n| matches!(n.as_str(), "load_state" | "store_state"));
            let kit_options = names.iter().any(|n| n == "ui_kit") || (self.kit && names.first().is_some_and(|n| n == "crate"));
            if !state_access
                && !kit_options
                && names.iter().any(|n| {
                    matches!(n.as_str(), "ComboBox" | "Button" | "Slider" | "Checkbox" | "RadioButton" | "TextEdit" | "DragValue" | "ProgressBar")
                        || self.aliases.contains(n)
                })
            {
                self.found.push(names.join("::"));
            }
        }
        visit::visit_expr_call(self, call);
    }
}

fn violations(source: &str) -> Vec<String> {
    violations_in(source, false)
}

/// [`violations`] in a source; `kit` for a kit component, whose `crate::` paths are the kit's.
fn violations_in(source: &str, kit: bool) -> Vec<String> {
    fn aliases(tree: &syn::UseTree, out: &mut Vec<String>) {
        match tree {
            syn::UseTree::Path(p) => aliases(&p.tree, out),
            syn::UseTree::Group(g) => {
                for tree in &g.items {
                    aliases(tree, out);
                }
            }
            syn::UseTree::Rename(r)
                if matches!(
                    r.ident.to_string().as_str(),
                    "ComboBox" | "Button" | "Slider" | "Checkbox" | "RadioButton" | "TextEdit" | "DragValue" | "ProgressBar"
                ) =>
            {
                out.push(r.rename.to_string())
            }
            _ => {}
        }
    }
    let ast = syn::parse_file(source).unwrap();
    let mut guard = Guard { kit, ..Guard::default() };
    for item in &ast.items {
        if let syn::Item::Use(u) = item {
            aliases(&u.tree, &mut guard.aliases);
        }
    }
    guard.visit_file(&ast);
    guard.found
}

#[test]
fn all_ui_and_apps_use_ui_kit_controls() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut failures = Vec::new();
    fn scan(dir: &Path, prefix: &str, failures: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            let relative = format!("{prefix}{name}");
            if path.is_dir() {
                if name != "ui_kit" {
                    scan(&path, &format!("{relative}/"), failures);
                }
                continue;
            }
            check(&path, &relative, failures);
        }
    }
    fn check(path: &Path, relative: &str, failures: &mut Vec<String>) {
        if path.extension().is_none_or(|e| e != "rs") || relative.ends_with("_tests.rs") {
            return;
        }
        let source = std::fs::read_to_string(path).unwrap();
        // Scan every feature module, including ones that have not imported the kit yet.
        let found = violations_in(&source, path.starts_with(crate::test_support::kit_src()));
        let allowed = ALLOWED.iter().find(|(file, _, _)| *file == relative).map_or(0, |(_, count, _)| *count);
        if found.len() > allowed {
            failures.push(format!("{relative}: {} raw widgets, at most {allowed} allowed: {found:?}", found.len()));
        }
    }
    scan(&root, "", &mut failures);
    // The kit's components are held to the same rule; the kit itself draws the controls.
    for (path, name) in crate::test_support::kit_files() {
        if !crate::test_support::in_kit(&path) {
            check(&path, &name, &mut failures);
        }
    }
    scan(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps"), "apps/", &mut failures);
    failures.sort();
    assert!(failures.is_empty(), "Use crate::ui_kit controls:\n{}", failures.join("\n"));
}

#[test]
fn guard_detects_multiline_and_aliased_widget_calls_but_skips_tests() {
    assert_eq!(
        violations(
            r#"
        use egui::ComboBox as Combo;
        fn show(ui: &mut Ui) {
            ui.checkbox(
                value, "Label"
            );
            ui.button("Go");
            ui.selectable_label(false, "Item");
            ui.add(egui::Slider::new(value, range));
            ui.add(egui::Button::new("Go"));
            egui::ComboBox::from_id_salt("id");
            Combo::from_id_salt("alias");
        }
        #[cfg(test)] mod tests { fn sample() { ui.button("ignored"); } }
        fn after() { ui.small_button("Remove"); }
    "#
        )
        .len(),
        8
    );
}

// Declaration checks catch reintroduced implementations even before a caller reaches them.
fn legacy_declarations(source: &str, removed: &[&str]) -> Vec<String> {
    struct Declarations<'a> {
        removed: &'a [&'a str],
        found: Vec<String>,
    }
    impl<'ast> Visit<'ast> for Declarations<'_> {
        fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
            let name = item.sig.ident.to_string();
            if self.removed.contains(&name.as_str()) {
                self.found.push(name);
            }
            visit::visit_item_fn(self, item);
        }
        fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
            let name = item.sig.ident.to_string();
            if self.removed.contains(&name.as_str()) {
                self.found.push(name);
            }
            visit::visit_impl_item_fn(self, item);
        }
    }
    let mut guard = Declarations { removed, found: Vec::new() };
    guard.visit_file(&syn::parse_file(source).unwrap());
    guard.found
}

#[test]
fn removed_legacy_helpers_stay_removed() {
    let files: &[(&str, &[&str])] = &[
        ("ui_kit/container.rs", &["report"]),
        ("icons.rs", &["paint"]),
        ("preview.rs", &["draw_active"]),
        ("sketch_tools.rs", &["click_glyph"]),
        ("edit_clipboard.rs", &["can_copy"]),
        ("tool_modifiers.rs", &["ctrl_name", "alt_name", "matches_exact"]),
        ("fonts.rs", &["install_cjk_font"]),
        ("frame.rs", &["docked", "docked_on", "heading", "add_outlined", "content_width", "remember_width", "right_aligned"]),
        ("dialogs.rs", &["form_row", "publish_row", "is_wide"]),
        ("dialogs_appearance.rs", &["swatch", "swatch_rows"]),
        (
            "ui_kit/actions.rs",
            &["secondary_button", "small_button", "enabled_button", "footer_impl", "footer_with_status", "footer_selected", "icon_button"],
        ),
        ("ui_kit/choice.rs", &["segments", "segmented_states", "segmented_compact"]),
        ("ui_kit/fields.rs", &["selection_field_state", "value_pair_named", "formatted_slider", "timeline_slider"]),
        ("ui_kit/layout.rs", &["hint", "note", "text_block", "inline_text", "contains"]),
        ("ui_kit/table.rs", &["cell_text"]),
    ];
    for (file, removed) in files {
        let source = std::fs::read_to_string(crate::test_support::guard_file(file)).unwrap();
        assert!(legacy_declarations(&source, removed).is_empty(), "{file}: removed helper reintroduced");
    }
    assert!(ALLOWED.is_empty(), "raw-control allowance table must stay empty");
}

#[test]
fn guard_detects_editor_constructors_aliases_and_legacy_declarations() {
    assert_eq!(
        violations(
            r#"
        use egui::TextEdit as Edit;
        fn draw(ui: &mut Ui) {
            ui.add(Edit::singleline(value));
            ui.add(egui::TextEdit::multiline(value));
            ui.add(egui::DragValue::new(value));
            ui.add(egui::ProgressBar::new(0.5));
            ui.text_edit_singleline(value);
            egui::TextEdit::load_state(ctx, id);
        }
    "#
        )
        .len(),
        5
    );
    assert_eq!(legacy_declarations("fn docked_on() {}", &["docked_on"]), ["docked_on"]);
    assert_eq!(legacy_declarations("impl Host { fn report() {} }", &["report"]), ["report"]);
}

/// Broader than the dense-panel guard: sliders and numeric fields have no caller exceptions,
/// including app entry points and files which do not already import the kit.
#[derive(Default)]
struct SliderGuard {
    aliases: Vec<String>,
    slider_aliases: Vec<String>,
    found: Vec<String>,
    constructors: usize,
    slider_constructors: usize,
    paints: bool,
    track: bool,
    thumb: bool,
}

impl<'ast> Visit<'ast> for SliderGuard {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if item.attrs.iter().any(|a| a.path().is_ident("test")) {
            return;
        }
        let mut function = Self { aliases: self.aliases.clone(), slider_aliases: self.slider_aliases.clone(), ..Self::default() };
        function.visit_block(&item.block);
        let name = item.sig.ident.to_string();
        if function.paints && (name.contains("slider") || (function.track && function.thumb)) {
            function.found.push(format!("{name}: slider track/thumb painting outside the kit"));
        }
        self.found.extend(function.found);
        self.constructors += function.constructors;
        self.slider_constructors += function.slider_constructors;
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if !item.attrs.iter().any(|a| a.path().is_ident("cfg") && a.parse_args::<syn::Path>().is_ok_and(|p| p.is_ident("test"))) {
            visit::visit_item_mod(self, item);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = call.func.as_ref() {
            let names: Vec<_> = path.path.segments.iter().map(|s| s.ident.to_string()).collect();
            if !names.iter().any(|n| n == "ui_kit") && names.iter().any(|n| matches!(n.as_str(), "Slider" | "DragValue") || self.aliases.contains(n))
            {
                self.constructors += 1;
                if names.iter().any(|n| n == "Slider" || self.slider_aliases.contains(n)) {
                    self.slider_constructors += 1;
                }
                self.found.push(names.join("::"));
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let method = call.method.to_string();
        if matches!(method.as_str(), "rect" | "rect_filled" | "circle" | "circle_filled" | "line_segment" | "add" | "extend") {
            self.paints = true;
            // Only painting arguments identify a track/thumb. A panel's resize_rail call,
            // camera track_hold call or publish_handle call is not slider painting.
            #[derive(Default)]
            struct PaintNames {
                track: bool,
                thumb: bool,
            }
            impl<'ast> Visit<'ast> for PaintNames {
                fn visit_ident(&mut self, ident: &'ast syn::Ident) {
                    let name = ident.to_string().to_ascii_lowercase();
                    let words: Vec<_> = name.split('_').collect();
                    self.track |= words.iter().any(|w| matches!(*w, "track" | "rail"));
                    self.thumb |= words.iter().any(|w| matches!(*w, "thumb" | "knob" | "handle"));
                }
            }
            let mut names = PaintNames::default();
            for arg in &call.args {
                names.visit_expr(arg);
            }
            self.track |= names.track;
            self.thumb |= names.thumb || matches!(method.as_str(), "circle" | "circle_filled");
        }
        visit::visit_expr_method_call(self, call);
    }
}

fn slider_guard(source: &str) -> SliderGuard {
    let ast = syn::parse_file(source).unwrap();
    #[derive(Default)]
    struct Imports {
        widgets: Vec<String>,
        sliders: Vec<String>,
    }
    impl<'ast> Visit<'ast> for Imports {
        fn visit_item(&mut self, item: &'ast syn::Item) {
            let attrs = match item {
                syn::Item::Mod(i) => &i.attrs,
                syn::Item::Fn(i) => &i.attrs,
                _ => return visit::visit_item(self, item),
            };
            if !test_only(attrs) {
                visit::visit_item(self, item);
            }
        }
        fn visit_use_tree(&mut self, tree: &'ast syn::UseTree) {
            if let syn::UseTree::Rename(rename) = tree
                && matches!(rename.ident.to_string().as_str(), "Slider" | "DragValue")
            {
                self.widgets.push(rename.rename.to_string());
                if rename.ident == "Slider" {
                    self.sliders.push(rename.rename.to_string());
                }
            }
            visit::visit_use_tree(self, tree);
        }
    }
    let mut imports = Imports::default();
    imports.visit_file(&ast);
    let mut guard = SliderGuard { aliases: imports.widgets, slider_aliases: imports.sliders, ..SliderGuard::default() };
    guard.visit_file(&ast);
    guard
}

#[test]
fn all_ui_and_apps_use_the_one_kit_slider_and_numeric_fields() {
    fn scan(dir: &Path, failures: &mut Vec<String>, constructors: &mut usize) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                scan(&path, failures, constructors);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let source = std::fs::read_to_string(&path).unwrap();
                let guard = slider_guard(&source);
                if crate::test_support::in_kit(&path) {
                    // One native slider constructor inside the kit, too: another kit helper must
                    // not quietly introduce a different appearance. Numeric field constructors
                    // are legitimate here and are counted separately below.
                    *constructors += guard.slider_constructors;
                } else if !guard.found.is_empty() {
                    failures.push(format!("{}: {:?}", path.display(), guard.found));
                }
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let kit = crate::test_support::kit_src();
    let mut failures = Vec::new();
    let mut constructors = 0;
    scan(&root.join("src"), &mut failures, &mut constructors);
    scan(&kit, &mut failures, &mut constructors);
    scan(&root.join("../../apps"), &mut failures, &mut constructors);
    failures.sort();
    assert!(failures.is_empty(), "Sliders only via ui_kit::slider; numeric fields via the kit:\n{}", failures.join("\n"));
    assert_eq!(constructors, 1, "The kit must define exactly one native slider");
}

#[test]
fn slider_guard_rejects_raw_aliases_and_second_painters_without_rejecting_callers() {
    let guard = slider_guard(
        r#"
        fn caller(ui: &mut Ui) {
            crate::ui_kit::slider(ui, value, range, Default::default());
        }
        fn raw(ui: &mut Ui) {
            use egui::{Slider as Scrubber, DragValue as Number};
            ui.add(Scrubber::new(value, range));
            ui.add(Number::new(value));
            ui.add(egui::Slider::new(value, range));
        }
        fn other_slider(ui: &mut Ui) { ui.painter().add(shape); }
        fn scrub(ui: &mut Ui) {
            ui.painter().rect_filled(track, radius, color);
            ui.painter().circle_filled(at, radius, color);
        }
        fn after_tests(ui: &mut Ui) { ui.add(egui::DragValue::new(value)); }
        #[cfg(test)] mod tests { fn ignored() { ui.add(egui::Slider::new(value, range)); } }
        "#,
    );
    assert_eq!(guard.found.len(), 6, "{:?}", guard.found);
    assert_eq!(guard.constructors, 4);
}

/// Checkbox/radio policy applies to every UI/app file, even one without a kit import.
#[derive(Default)]
struct CheckGuard {
    aliases: Vec<String>,
    found: Vec<String>,
    paints: bool,
    mark: bool,
    bottom: bool,
    right_top: bool,
}

impl<'ast> Visit<'ast> for CheckGuard {
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if !item.attrs.iter().any(|a| a.path().is_ident("cfg") && a.parse_args::<syn::Path>().is_ok_and(|p| p.is_ident("test"))) {
            visit::visit_item_mod(self, item);
        }
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if item.attrs.iter().any(|a| a.path().is_ident("test")) {
            return;
        }
        let mut function = Self { aliases: self.aliases.clone(), ..Default::default() };
        function.visit_block(&item.block);
        let name = item.sig.ident.to_string().to_lowercase();
        if function.paints
            && (function.mark
                || (function.bottom && function.right_top)
                || ["checkbox", "checkmark", "check_mark", "check_glyph", "paint_tick"].iter().any(|s| name.contains(s)))
        {
            function.found.push(format!("{name}: check glyph painting outside ui_kit"));
        }
        self.found.extend(function.found);
    }

    fn visit_ident(&mut self, ident: &'ast syn::Ident) {
        let name = ident.to_string().to_lowercase();
        self.mark |= ["checkmark", "check_mark", "check_glyph", "tick_path", "tick_points"].iter().any(|s| name.contains(s));
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let method = call.method.to_string();
        if matches!(method.as_str(), "checkbox" | "radio" | "radio_value" | "selectable_label" | "selectable_value" | "toggle_value") {
            self.found.push(format!(".{method}"));
        }
        self.paints |= matches!(method.as_str(), "line_segment" | "add" | "extend" | "text" | "galley");
        self.bottom |= method == "center_bottom";
        self.right_top |= method == "right_top";
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = call.func.as_ref() {
            let names: Vec<_> = path.path.segments.iter().map(|s| s.ident.to_string()).collect();
            if names.iter().any(|n| matches!(n.as_str(), "Checkbox" | "RadioButton") || self.aliases.contains(n)) {
                self.found.push(names.join("::"));
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_type_path(&mut self, path: &'ast syn::TypePath) {
        // A type alias must not hide a native constructor from the call-path check.
        if path.path.segments.iter().any(|s| matches!(s.ident.to_string().as_str(), "Checkbox" | "RadioButton")) {
            self.found.push("native check/radio type outside ui_kit".into());
        }
        visit::visit_type_path(self, path);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        // syn leaves vec! arguments opaque; the former duplicate painters put their
        // three landmarks inside that macro rather than ordinary call arguments.
        let tokens = mac.tokens.to_string();
        self.bottom |= tokens.contains("center_bottom");
        self.right_top |= tokens.contains("right_top");
        visit::visit_macro(self, mac);
    }

    fn visit_lit_str(&mut self, literal: &'ast syn::LitStr) {
        if literal.value().chars().any(|c| matches!(c, '✓' | '✔' | '☑' | '✅' | '🗸' | '🗹')) {
            self.found.push("font check glyph outside ui_kit".into());
        }
    }
}

fn check_guard(source: &str) -> Vec<String> {
    #[derive(Default)]
    struct Imports(Vec<String>);
    impl<'ast> Visit<'ast> for Imports {
        fn visit_item(&mut self, item: &'ast syn::Item) {
            let attrs = match item {
                syn::Item::Mod(i) => &i.attrs,
                syn::Item::Fn(i) => &i.attrs,
                _ => return visit::visit_item(self, item),
            };
            if !test_only(attrs) {
                visit::visit_item(self, item);
            }
        }
        fn visit_use_tree(&mut self, tree: &'ast syn::UseTree) {
            if let syn::UseTree::Rename(rename) = tree
                && matches!(rename.ident.to_string().as_str(), "Checkbox" | "RadioButton")
            {
                self.0.push(rename.rename.to_string());
            }
            visit::visit_use_tree(self, tree);
        }
    }
    let ast = syn::parse_file(source).unwrap();
    let mut imports = Imports::default();
    imports.visit_file(&ast);
    let mut guard = CheckGuard { aliases: imports.0, ..Default::default() };
    guard.visit_file(&ast);
    guard.found
}

#[test]
fn all_ui_and_apps_use_kit_checkboxes_and_the_single_check_glyph() {
    fn scan(dir: &Path, kit: &Path, failures: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.starts_with(kit) && crate::test_support::in_kit(&path) {
                continue;
            }
            if path.is_dir() {
                scan(&path, kit, failures);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let found = check_guard(&std::fs::read_to_string(&path).unwrap());
                if !found.is_empty() {
                    failures.push(format!("{}: {found:?}", path.display()));
                }
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let kit = crate::test_support::kit_src();
    let mut failures = Vec::new();
    scan(&root.join("src"), &kit, &mut failures);
    scan(&kit, &kit, &mut failures);
    scan(&root.join("../../apps"), &kit, &mut failures);
    failures.sort();
    assert!(failures.is_empty(), "Checkboxes only via ui_kit::checkbox; no caller allowances:\n{}", failures.join("\n"));
}

#[test]
fn check_guard_rejects_raw_controls_aliases_unicode_and_duplicate_tick_painters() {
    let found = check_guard(
        r#"
        fn raw(ui: &mut Ui) {
            use egui::{Checkbox as Check, RadioButton as Radio};
            ui.checkbox(value, "Name");
            ui.radio(true, "Name");
            ui.radio_value(value, 1, "Name");
            ui.selectable_label(on, "Name");
            ui.selectable_value(value, 1, "Name");
            ui.toggle_value(value, "Name");
            ui.add(Check::new(value, "Name"));
            ui.add(Radio::new(true, "Name"));
            ui.add(egui::Checkbox::new(value, "Name"));
            ui.label("\u{2713}");
        }
        fn paint_checkmark(ui: &mut Ui) { ui.painter().line_segment(points, stroke); }
        fn anonymous(ui: &mut Ui) {
            ui.painter().add(Shape::line(vec![r.left_center(), r.center_bottom(), r.right_top()], stroke));
        }
        fn named(ui: &mut Ui) { ui.painter().add(tick_path); }
        fn caller(ui: &mut Ui) { crate::ui_kit::checkbox(ui, "Name", value); }
        #[cfg(test)] mod tests { fn sample(ui: &mut Ui) { ui.checkbox(value, "✓"); } }
        fn after_tests(ui: &mut Ui) { ui.radio(true, "Name"); }
    "#,
    );
    assert_eq!(found.len(), 14, "{found:?}");
}

#[test]
fn check_guard_rejects_native_type_aliases() {
    assert_eq!(check_guard("type Check<'a> = egui::Checkbox<'a>; fn draw() { Check::new(value, name); }").len(), 1);
    assert_eq!(check_guard("type Radio = egui::RadioButton<'static>; fn draw() { Radio::new(true, name); }").len(), 1);
}

/// No parallel disclosure painter, font glyph, native header or raw disclosure icon.
/// Dropdowns and submenu navigation have separate semantics and remain kit/native controls.
#[derive(Default)]
struct DisclosureGuard {
    found: Vec<String>,
    aliases: Vec<String>,
    paints: bool,
    triangle: bool,
    state: bool,
    definitions: usize,
}

impl<'ast> Visit<'ast> for DisclosureGuard {
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if !item.attrs.iter().any(|a| a.path().is_ident("cfg") && a.parse_args::<syn::Path>().is_ok_and(|p| p.is_ident("test"))) {
            visit::visit_item_mod(self, item);
        }
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if item.attrs.iter().any(|a| a.path().is_ident("test")) {
            return;
        }
        let mut function = Self { aliases: self.aliases.clone(), ..Default::default() };
        function.visit_block(&item.block);
        let name = item.sig.ident.to_string();
        if name == "disclosure" {
            self.definitions += 1;
        }
        if function.paints && (name.contains("disclosure") || name.contains("chevron") || (function.triangle && function.state)) {
            function.found.push(format!("{name}: disclosure painting outside ui_kit"));
        }
        self.found.extend(function.found);
    }

    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        // State values, not unrelated geometry names such as Shape::closed_line.
        self.state |= path.path.is_ident("open") || path.path.is_ident("closed") || path.path.is_ident("collapsed") || path.path.is_ident("expanded");
        visit::visit_expr_path(self, path);
    }

    fn visit_expr_if(&mut self, expr: &'ast syn::ExprIf) {
        fn glyph(block: &syn::Block) -> bool {
            matches!(block.stmts.last(), Some(syn::Stmt::Expr(syn::Expr::Lit(lit), None))
                if matches!(&lit.lit, syn::Lit::Str(text) if matches!(text.value().as_str(), "«" | "»" | ">" | "<" | "v" | "^")))
        }
        #[derive(Default)]
        struct State(bool);
        impl<'ast> Visit<'ast> for State {
            fn visit_ident(&mut self, ident: &'ast syn::Ident) {
                self.0 |=
                    ident.to_string().split('_').any(|part| matches!(part, "open" | "closed" | "collapsed" | "expanded" | "folded" | "minimized"));
            }
        }
        let mut state = State::default();
        state.visit_expr(&expr.cond);
        if state.0
            && (glyph(&expr.then_branch)
                || expr.else_branch.as_ref().is_some_and(|(_, other)| matches!(other.as_ref(), syn::Expr::Block(block) if glyph(&block.block))))
        {
            self.found.push("conditional font disclosure glyph outside ui_kit".into());
        }
        visit::visit_expr_if(self, expr);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let name = call.method.to_string();
        if matches!(name.as_str(), "collapsing" | "show_header" | "show_toggle_button")
            || (name == "collapsible"
                && !matches!(call.args.first(), Some(syn::Expr::Lit(lit)) if matches!(lit.lit, syn::Lit::Bool(ref b) if !b.value)))
        {
            self.found.push(format!(".{name}: native disclosure"));
        }
        self.paints |= matches!(name.as_str(), "line_segment" | "add" | "extend" | "text" | "galley" | "image");
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = call.func.as_ref() {
            let names: Vec<_> = path.path.segments.iter().map(|s| s.ident.to_string()).collect();
            if names.iter().any(|n| n == "CollapsingHeader" || self.aliases.contains(n)) {
                self.found.push("native disclosure header".into());
            }
            if names.last().is_some_and(|n| n == "paint_default_icon") {
                self.found.push("native disclosure painter outside ui_kit".into());
            }
            self.triangle |= names.iter().any(|n| n == "convex_polygon");
            if names.last().is_some_and(|n| n.starts_with("paint") || n.starts_with("icon_button")) {
                #[derive(Default)]
                struct Icon(bool);
                impl<'ast> Visit<'ast> for Icon {
                    fn visit_lit_str(&mut self, lit: &'ast syn::LitStr) {
                        self.0 |= matches!(lit.value().as_str(), "chevron" | "chevron_right" | "disclosure_open" | "disclosure_closed");
                    }
                }
                let mut icon = Icon::default();
                for arg in &call.args {
                    icon.visit_expr(arg);
                }
                if icon.0 {
                    self.found.push("raw disclosure icon outside ui_kit".into());
                }
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_lit_str(&mut self, lit: &'ast syn::LitStr) {
        // Single glyphs, or a glyph-only pair used as state alternatives. Text such as
        // "▶ Play" is a playback label, not a font-based disclosure.
        if !lit.value().is_empty()
            && lit.value().chars().all(|c| matches!(c, '▾' | '▸' | '▶' | '▼' | '◀' | '▲' | '⌄' | '⌃' | '❯' | '❮' | '›' | '‹' | '∨' | '∧'))
        {
            self.found.push("font disclosure glyph outside ui_kit".into());
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        // vec!/format! arguments are otherwise opaque to syn's expression visitor.
        if let Ok(args) = mac.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated) {
            for arg in args {
                self.visit_expr(&arg);
            }
        }
    }
}

fn disclosure_guard(source: &str) -> DisclosureGuard {
    #[derive(Default)]
    struct Imports(Vec<String>);
    impl<'ast> Visit<'ast> for Imports {
        fn visit_item(&mut self, item: &'ast syn::Item) {
            let attrs = match item {
                syn::Item::Mod(i) => &i.attrs,
                syn::Item::Fn(i) => &i.attrs,
                _ => return visit::visit_item(self, item),
            };
            if !test_only(attrs) {
                visit::visit_item(self, item);
            }
        }
        fn visit_use_tree(&mut self, tree: &'ast syn::UseTree) {
            if let syn::UseTree::Rename(rename) = tree
                && rename.ident == "CollapsingHeader"
            {
                self.0.push(rename.rename.to_string());
            }
            visit::visit_use_tree(self, tree);
        }
    }
    let ast = syn::parse_file(source).unwrap();
    let mut imports = Imports::default();
    imports.visit_file(&ast);
    let mut guard = DisclosureGuard { aliases: imports.0, ..Default::default() };
    guard.visit_file(&ast);
    guard
}

#[test]
fn all_disclosures_use_the_one_kit_chevron_without_allowances() {
    fn scan(dir: &Path, kit: &Path, failures: &mut Vec<String>, definitions: &mut usize) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                scan(&path, kit, failures, definitions);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let guard = disclosure_guard(&std::fs::read_to_string(&path).unwrap());
                *definitions += guard.definitions;
                if !(path.starts_with(kit) && crate::test_support::in_kit(&path)) && !guard.found.is_empty() {
                    failures.push(format!("{}: {:?}", path.display(), guard.found));
                }
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let kit = crate::test_support::kit_src();
    let mut failures = Vec::new();
    let mut definitions = 0;
    scan(&root.join("src"), &kit, &mut failures, &mut definitions);
    scan(&kit, &kit, &mut failures, &mut definitions);
    scan(&root.join("../../apps"), &kit, &mut failures, &mut definitions);
    scan(&root.join("../look/src"), &kit, &mut failures, &mut definitions);
    assert!(failures.is_empty(), "Disclosures only through ui_kit::disclosure:\n{}", failures.join("\n"));
    assert_eq!(definitions, 1, "Exactly one disclosure painter, including inside ui_kit");
}

#[test]
fn disclosure_guard_rejects_duplicate_icons_native_headers_font_glyphs_and_painting() {
    let found = disclosure_guard(
        r#"
        use egui::CollapsingHeader as Fold;
        fn raw(ui: &mut Ui) {
            Fold::new("Title");
            ui.collapsing("Title", |_| {});
            paint_ink(p, r, if open { "chevron" } else { "chevron_right" }, ink);
            paint_icon(p, r, "disclosure_open", 1.0);
            ui.label(if open { "\u{25bc}" } else { "\u{25b6}" });
        }
        fn paint_disclosure(ui: &mut Ui) { ui.painter().line_segment(points, stroke); }
        fn raw_triangle(ui: &mut Ui, open: bool) {
            let arrow = if open { down } else { right };
            ui.painter().add(Shape::convex_polygon(arrow, ink, Stroke::NONE));
        }
        #[cfg(test)] mod tests { fn ignored(ui: &mut Ui) { ui.collapsing("Title", |_| {}); } }
        fn after(ui: &mut Ui) { ui.collapsing("Title", |_| {}); }
        fn caller(ui: &mut Ui) { crate::ui_kit::disclosure(ui.painter(), center, open, ink); }
        fn dropdown(ui: &mut Ui) { crate::ui_kit::dropdown_indicator(ui.painter(), r, ink); }
    "#,
    )
    .found;
    assert_eq!(found.len(), 9, "{found:?}");
}

#[test]
fn disclosure_guard_distinguishes_overflow_and_playback_from_conditional_folds() {
    assert!(disclosure_guard(r#"fn show(ui: &mut Ui) { ui.menu_button("»", |_| {}); ui.label("▶ Play"); }"#).found.is_empty());
    assert_eq!(disclosure_guard(r#"fn show(ui: &mut Ui) { ui.label(if collapsed { "«" } else { "»" }); }"#).found.len(), 1);
    assert_eq!(disclosure_guard("fn show(ui: &mut Ui) { egui::collapsing_header::paint_default_icon(ui, open, response); }").found.len(), 1);
}

/// System windows and confirms may compose content, but never define another card frame.
fn window_frame_violations(source: &str) -> Vec<String> {
    parsed_frame_violations(&syn::parse_file(source).unwrap())
}

fn parsed_frame_violations(ast: &syn::File) -> Vec<String> {
    #[derive(Default)]
    struct Frames {
        found: Vec<String>,
        aliases: Vec<String>,
    }
    impl<'ast> Visit<'ast> for Frames {
        fn visit_item(&mut self, item: &'ast syn::Item) {
            let attrs = match item {
                syn::Item::Mod(i) => &i.attrs,
                syn::Item::Fn(i) => &i.attrs,
                _ => return visit::visit_item(self, item),
            };
            if !attrs
                .iter()
                .any(|a| a.path().is_ident("test") || (a.path().is_ident("cfg") && a.parse_args::<syn::Path>().is_ok_and(|p| p.is_ident("test"))))
            {
                visit::visit_item(self, item);
            }
        }
        fn visit_use_tree(&mut self, tree: &'ast syn::UseTree) {
            if let syn::UseTree::Rename(rename) = tree
                && matches!(rename.ident.to_string().as_str(), "Frame" | "Window" | "Modal")
            {
                self.aliases.push(rename.rename.to_string());
            }
            visit::visit_use_tree(self, tree);
        }
        fn visit_expr_path(&mut self, expr: &'ast syn::ExprPath) {
            let names: Vec<_> = expr.path.segments.iter().map(|s| s.ident.to_string()).collect();
            if !names.iter().any(|s| s == "ui_kit")
                && names.iter().enumerate().any(|(index, s)| {
                    matches!(s.as_str(), "shell_card" | "dock_frame")
                        || (index + 1 < names.len() && (matches!(s.as_str(), "Frame" | "Window" | "Modal") || self.aliases.contains(s)))
                })
            {
                self.found.push(names.join("::"));
            }
            visit::visit_expr_path(self, expr);
        }
    }
    let mut frames = Frames::default();
    // Collect aliases first, including imports below a caller.
    for item in &ast.items {
        if let syn::Item::Use(u) = item {
            frames.visit_use_tree(&u.tree);
        }
    }
    frames.visit_file(ast);
    frames.found
}

#[test]
fn system_windows_and_prompts_only_use_kit_frames_without_allowances() {
    fn scan(dir: &Path, failures: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name().is_none_or(|n| n != "ui_kit") {
                    scan(&path, failures);
                }
            } else if path.extension().is_some_and(|n| n == "rs") {
                let source = std::fs::read_to_string(&path).unwrap();
                if source.contains("ui_kit::Window::") || source.contains("ui_kit::Confirm::") {
                    let found = window_frame_violations(&source);
                    if !found.is_empty() {
                        failures.push(format!("{}: {found:?}", path.display()));
                    }
                }
                if path.file_name().is_none_or(|n| n != "ui_kit_guard_tests.rs") {
                    assert!(!source.contains("ui_kit::Prompt"), "{}: use Window or Confirm", path.display());
                }
            }
        }
    }
    let mut failures = Vec::new();
    scan(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut failures);
    assert!(failures.is_empty(), "No caller-defined window frames:\n{}", failures.join("\n"));
    assert!(ALLOWED.is_empty());
}

#[test]
fn window_guard_rejects_frames_aliases_and_native_windows_but_accepts_kit_composition() {
    let found = window_frame_violations(
        r#"
        use egui::{Frame as Card, Window as Popup, Modal as Alert};
        fn raw(ui: &mut Ui) {
            let _stage = super::Stage::Frame;
            Card::NONE.show(ui, |_| {});
            egui::Frame::group(ui.style());
            Popup::new("Title"); Alert::new(id);
            crate::frame::shell_card(fill); crate::frame::dock_frame(ctx, side);
        }
        fn kit() { crate::ui_kit::Window::new(id, icon, title); crate::ui_kit::Confirm::new(id, icon, title); }
        #[cfg(test)] mod tests { fn ignored() { egui::Frame::NONE; } }
    "#,
    );
    assert_eq!(found.len(), 6, "{found:?}");
}

#[test]
fn context_and_history_menus_only_use_kit_surfaces_without_allowances() {
    for file in ["context_menu.rs", "timeline.rs", "timeline_left.rs", "toolbar.rs"] {
        let source = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(file)).unwrap();
        let mut ast = syn::parse_file(&source).unwrap();
        ast.items.retain(|item| match item {
            syn::Item::Use(_) => true,
            syn::Item::Fn(function) => {
                let name = function.sig.ident.to_string();
                file == "context_menu.rs" || name.contains("menu") || name == "dropdown_row" || name == "section_frame"
            }
            _ => false,
        });
        let found = parsed_frame_violations(&ast);
        assert!(found.is_empty(), "{file}: caller-defined menu frame: {found:?}");
        #[derive(Default)]
        struct NativeMenus(Vec<String>);
        impl<'ast> Visit<'ast> for NativeMenus {
            fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
                if !item.attrs.iter().any(|a| a.path().is_ident("cfg") && a.parse_args::<syn::Path>().is_ok_and(|p| p.is_ident("test"))) {
                    visit::visit_item_mod(self, item);
                }
            }
            fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
                if matches!(call.method.to_string().as_str(), "context_menu" | "menu_button") {
                    self.0.push(call.method.to_string());
                }
                visit::visit_expr_method_call(self, call);
            }
            fn visit_expr_path(&mut self, expr: &'ast syn::ExprPath) {
                if expr.path.segments.iter().any(|s| s.ident == "Frame")
                    && expr.path.segments.last().is_some_and(|s| s.ident == "popup" || s.ident == "menu")
                {
                    self.0.push("raw popup frame".into());
                }
                visit::visit_expr_path(self, expr);
            }
        }
        let mut guard = NativeMenus::default();
        guard.visit_file(&syn::parse_file(&source).unwrap());
        assert!(guard.0.is_empty(), "{file}: native menu bypasses: {:?}", guard.0);
    }
    assert!(ALLOWED.is_empty());
}

/// SolidCraft's dialogs, Preferences and menus draw the kit's checkbox exactly as the kit does.
mod checkbox_in_use {
    use crate::ui_kit::{self, checkbox, test_checkbox_shapes as checkbox_shapes, test_raster as raster, test_textures_update as textures_update};
    use egui::{Rect, Shape, Ui, vec2};
    use serde_json::json;
    use solidcraft_theme::Tokens;
    use std::collections::HashMap;

    fn surface(
        ui: &mut Ui,
        name: &str,
        app: &mut crate::SolveApp,
        editor: &mut crate::dialogs_motion::Mo,
        appearance: &mut crate::dialogs_appearance::Ap,
        inputs: &mut [crate::selection::SelInput],
    ) {
        ui.set_width(if name == "appearance" { 340.0 } else { 760.0 });
        match name {
            "config" => ui_kit::scope(ui, |ui| {
                let id = ui.make_persistent_id("rule_editor");
                ui.ctx().data_mut(|d| d.insert_persisted(id, true));
                crate::dialogs_motion::window_rows(app, ui, editor);
            }),
            "appearance" => ui_kit::scope(ui, |ui| {
                crate::dialogs::tool_body::desktop_fields(ui, |host| crate::dialogs_appearance::rows(app, host, appearance, inputs));
            }),
            "preferences" => crate::prefs::show(app, ui.ctx()),
            "menu" => {
                crate::ui_kit::menu::menu_frame(ui, |ui| crate::toolbar::selection_filter(app, ui));
            }
            _ => panic!("unknown surface {name}"),
        }
    }

    #[test]
    fn actual_config_appearance_preferences_and_menu_boxes_and_ticks_match_at_1x_2x() {
        let previous = solidcraft_theme::is_dark();
        let evidence = std::env::var_os("SOLIDCRAFT_CHECKBOX_EVIDENCE").map(std::path::PathBuf::from);
        for dark in [false, true] {
            solidcraft_theme::set_dark(dark);
            for ppp in [1.0, 2.0] {
                let reference_ctx = crate::fonts::test_context();
                reference_ctx.set_pixels_per_point(ppp);
                let mut references = Vec::new();
                for on in [false, true] {
                    for disabled in [false, true] {
                        let mut value = on;
                        let mut output = reference_ctx.run_ui(Default::default(), |ui| {
                            ui.add_enabled_ui(!disabled, |ui| {
                                checkbox(ui, "Reference", &mut value);
                            });
                        });
                        let (square, shapes) = checkbox_shapes(&output).remove(0);
                        references.push((square, shapes.clone(), raster(&reference_ctx, shapes, ppp, square, &HashMap::new())));
                        output.textures_delta.clear();
                    }
                }
                for name in ["config", "appearance", "preferences", "menu"] {
                    let ctx = crate::fonts::test_context();
                    ctx.enable_accesskit();
                    ctx.set_pixels_per_point(ppp);
                    ctx.set_visuals(if dark { egui::Visuals::dark() } else { egui::Visuals::light() });
                    let mut app = crate::SolveApp::new(Default::default(), Default::default());
                    app.home.open = false;
                    app.ui.dark = dark;
                    app.run("parameters.add", json!({"name":"width", "expression":"10 mm"})).unwrap();
                    app.run("config.configure", json!({"params":["width"]})).unwrap();
                    app.run("config.rule", json!({"rule":{"id":"width_rule","name":"Width rule", "enabled":true, "condition":{"type":"always"},"effect":{"type":"drive_parameter", "parameter":"width","expression":"12 mm"}}})).unwrap();
                    let mut editor =
                        crate::dialogs_motion::Mo::Configurations { new_row: String::new(), error: None, rule_editor: Default::default() };
                    let Some((crate::dialogs::Kind::Appearance(mut appearance), mut inputs)) =
                        crate::dialogs_appearance::start(&app, "appearance.assign")
                    else {
                        panic!("appearance fixture");
                    };
                    appearance.pbr = Some(Default::default());
                    appearance.local.overwrite = true;
                    app.ui.pick_mode = solidcraft_engine::PickMode::Bodies;
                    if name == "preferences" {
                        // Find the redesigned Layout checkbox by its current visible label.
                        crate::prefs::open_at(&mut app, crate::prefs::PAGE_LAYOUT);
                        app.prefs_window.shell.filter = app.tr_by_id("prefs.layout_page.active_commands").to_string();
                    }
                    let mut textures = HashMap::new();
                    let mut final_output = None;
                    for _ in 0..3 {
                        crate::scenario::clear_handles();
                        let mut output = ctx.run_ui(
                            egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 1300.0))), ..Default::default() },
                            |ui| surface(ui, name, &mut app, &mut editor, &mut appearance, &mut inputs),
                        );
                        textures_update(&mut textures, &output.textures_delta);
                        output.textures_delta.clear();
                        final_output = Some(output);
                    }
                    let output = final_output.unwrap();
                    let boxes = checkbox_shapes(&output);
                    if name == "menu" {
                        // Shared menu choices use a check glyph in their row, rather than a
                        // form checkbox square. Their actual checked state remains accessible.
                        assert!(boxes.is_empty(), "menu choices do not paint form checkbox controls");
                        let label = app.tr_label("Select bodies (a face picks its body)");
                        let node = output
                            .platform_output
                            .accesskit_update
                            .as_ref()
                            .unwrap()
                            .nodes
                            .iter()
                            .find(|(_, node)| node.label() == Some(label) && node.role() == egui::accesskit::Role::CheckBox)
                            .map(|(_, node)| node)
                            .expect("the actual shared Select bodies menu choice");
                        assert_eq!(node.toggled(), Some(egui::accesskit::Toggled::True));
                        continue;
                    }
                    assert!(boxes.len() >= if matches!(name, "config" | "appearance") { 2 } else { 1 }, "{name}: missing actual checkbox controls");
                    let mut ticks = 0;
                    for (square, shapes) in boxes {
                        let checked = shapes.len() > 1;
                        ticks += usize::from(checked);
                        let Shape::Rect(box_shape) = &shapes[0].shape else {
                            panic!("checkbox box");
                        };
                        let opaque_fill = if checked { Tokens::get().form_primary } else { Tokens::get().control_fill };
                        let disabled = box_shape.fill.a() < opaque_fill.a();
                        let (reference_square, reference_shapes, reference_pixels) = &references[usize::from(checked) * 2 + usize::from(disabled)];
                        // Compare the actual path, independent of a form/menu's placement.
                        if checked {
                            let (Shape::Path(actual), Shape::Path(reference)) = (&shapes[1].shape, &reference_shapes[1].shape) else {
                                panic!("tick path");
                            };
                            let normalized = |points: &[egui::Pos2], min| points.iter().map(|p| *p - min).collect::<Vec<_>>();
                            assert_eq!(
                                normalized(&actual.points, square.min),
                                normalized(&reference.points, reference_square.min),
                                "{name}: tick geometry"
                            );
                            assert_eq!(actual.stroke, reference.stroke, "{name}: tick stroke");
                        }
                        let pixels = raster(&ctx, shapes, ppp, square, &HashMap::new());
                        let max_difference = pixels.as_raw().iter().zip(reference_pixels.as_raw()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                        assert!(max_difference <= 1, "{name}: box/check pixel difference {max_difference}, dark={dark}, ppp={ppp}");
                    }
                    assert!(ticks > 0, "{name}: must exercise checked rows");
                    if let Some(dir) = &evidence {
                        std::fs::create_dir_all(dir).unwrap();
                        let mut image = raster(&ctx, output.shapes, ppp, Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 1300.0)), &textures);
                        let background = Tokens::get().dialog_body.to_array();
                        for pixel in image.pixels_mut() {
                            let remaining = 1.0 - f32::from(pixel.0[3]) / 255.0;
                            for (dest, back) in pixel.0.iter_mut().zip(background) {
                                *dest = (f32::from(*dest) + f32::from(back) * remaining).round() as u8;
                            }
                        }
                        image.save(dir.join(format!("{name}-{}-{ppp}x.png", if dark { "dark" } else { "light" }))).unwrap();
                    }
                }
            }
        }
        solidcraft_theme::set_dark(previous);
    }
}

/// The kit's disclosures draw SolidCraft's chevron artwork (the host's icon set) at token size.
mod disclosure_artwork {
    use crate::{icon_svg, scenario, ui_kit::*};
    use egui::{ColorImage, Pos2, Rect, vec2};
    use solidcraft_theme::Tokens;

    fn assert_glyph(
        ctx: &egui::Context,
        mut output: egui::FullOutput,
        textures: &std::collections::HashMap<egui::TextureId, ColorImage>,
        at: Pos2,
        open: bool,
    ) {
        let t = Tokens::get();
        let size = t.form_section_icon_size;
        let px = size.round() as u32;
        // Compare the pixels actually uploaded by the widget against the specified SVG id,
        // not a helper's return value or its state. Also check the mesh uses those pixels
        // at the control's position without the former vertical flip.
        let id = if open { "chevron" } else { "chevron_right" };
        let master = icon_svg::resolve(id).master;
        let image = icon_svg::render(
            icon_svg::doc_for(master, px).unwrap(),
            icon_svg::Look { dark: true, accent: None, vision: solidcraft_theme::vision(), palette: None },
            px,
        )
        .unwrap();
        let mut expected = ColorImage::from_rgba_premultiplied([px as usize, px as usize], image.data());
        for pixel in expected.pixels_mut() {
            *pixel = t.form_dim.gamma_multiply(f32::from(pixel.a()) / 255.0);
        }
        let texture = textures
            .iter()
            .find_map(|(id, image)| (image == &expected).then_some(*id))
            .expect("widget must upload the specified disclosure SVG pixels at token size and ink");
        let meshes = ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
        let bounds = Rect::from_center_size(at, vec2(size + 2.0, size + 2.0));
        assert!(
            meshes.iter().any(|clipped| {
                let egui::epaint::Primitive::Mesh(mesh) = &clipped.primitive else { return false };
                mesh.texture_id == texture
                    && bounds.contains_rect(mesh.calc_bounds())
                    && mesh.vertices.iter().all(|v| (v.pos.y < at.y) == (v.uv.y < 0.5))
            }),
            "specified glyph must actually be drawn, without flipping, at {at:?}"
        );
        output.textures_delta.clear();
    }

    #[test]
    fn section_card_and_floating_window_folds_render_down_when_open_right_when_closed() {
        let previous = solidcraft_theme::is_dark();
        for dark in [false, true] {
            solidcraft_theme::set_dark(dark);
            for open in [false, true] {
                for surface in ["section", "card", "window"] {
                    let ctx = crate::fonts::test_context();
                    ctx.set_visuals(if dark { egui::Visuals::dark() } else { egui::Visuals::light() });
                    let viewport = Rect::from_min_size(Pos2::ZERO, vec2(700.0, 500.0));
                    let mut textures = std::collections::HashMap::new();
                    // Windows need measuring passes before their first visible frame.
                    for pass in 0..3 {
                        let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(viewport), ..Default::default() }, |ui| {
                            ui.set_width(Tokens::get().form_card_width);
                            if surface == "section" {
                                section(ui, "section", "Advanced", open, |_| {});
                            } else if surface == "card" {
                                collapsible_header(ui, "fillet", "Fillet", &mut !open, || {});
                            } else {
                                Panel::new(
                                    "Fillet",
                                    egui::Id::unique("window"),
                                    egui::pos2(20.0, 20.0),
                                    viewport,
                                    crate::frame::Side::Left,
                                    egui::Frame::NONE,
                                )
                                .window(&ctx)
                                .show(ui.ctx(), |ui| collapsible_header(ui, "fillet", "Fillet", &mut !open, || {}));
                            }
                        });
                        for (id, deltas) in &output.textures_delta.set {
                            for delta in deltas {
                                let egui::ImageData::Color(image) = &delta.image;
                                if delta.pos.is_none() {
                                    textures.insert(*id, image.as_ref().clone());
                                }
                            }
                        }
                        output.textures_delta.clear();
                        if pass != 2 {
                            continue;
                        }
                        let at = if surface == "section" {
                            let rect = scenario::rect_of("dialog:section:Advanced").unwrap();
                            egui::pos2(rect.left() + Tokens::get().form_section_icon_size / 2.0, rect.center().y)
                        } else {
                            scenario::handle_at("dialog:collapse").unwrap()
                        };
                        assert_glyph(&ctx, output, &textures, at, open);
                    }
                }
            }
        }
        solidcraft_theme::set_dark(previous);
    }

    #[test]
    fn strip_fold_and_restore_share_the_chevron_texture_with_opposite_orientation() {
        for expanded in [true, false] {
            let ctx = crate::fonts::test_context();
            let mut rect = Rect::NOTHING;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                rect = strip_toggle(ui, expanded, "Shots").rect;
            });
            let icon =
                Rect::from_min_size(rect.min, vec2(Tokens::get().control_height, Tokens::get().control_height)).shrink(Tokens::get().form_icon_inset);
            let size = icon.width().round() as u32;
            let expected = icon_svg::render(
                icon_svg::doc_for(icon_svg::resolve("chevron").master, size).unwrap(),
                icon_svg::Look { dark: true, accent: None, vision: solidcraft_theme::vision(), palette: None },
                size,
            )
            .unwrap();
            let mut expected = ColorImage::from_rgba_premultiplied([size as usize, size as usize], expected.data());
            for pixel in expected.pixels_mut() {
                *pixel = Tokens::get().form_dim.gamma_multiply(f32::from(pixel.a()) / 255.0);
            }
            let mut textures = std::collections::HashMap::new();
            crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
            let texture = textures.iter().find_map(|(id, image)| (image == &expected).then_some(*id)).expect("shared chevron artwork");
            let primitives = ctx.tessellate(output.shapes.clone(), output.pixels_per_point);
            assert!(
                primitives.iter().any(|primitive| {
                    let egui::epaint::Primitive::Mesh(mesh) = &primitive.primitive else { return false };
                    mesh.texture_id == texture
                        && mesh.vertices.iter().all(|vertex| ((vertex.pos.y < icon.center().y) == (vertex.uv.y < 0.5)) == expanded)
                }),
                "hide points down and restore points up"
            );
            output.textures_delta.clear();
        }
    }

    #[test]
    fn panel_disclosure_blends_only_ink_and_reduced_motion_finishes_immediately() {
        for scale in [1.0, 2.0] {
            let ctx = crate::fonts::test_context();
            ctx.set_pixels_per_point(scale);
            ctx.enable_accesskit();
            ctx.global_style_mut(|style| style.animation_time = 0.14);
            let id = egui::Id::unique("disclosure-transition");
            let bounds = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(28.0, 28.0));
            let frame = |time, collapsed, reduced| {
                let output = crate::test_support::frame(&ctx, egui::RawInput { time: Some(time), ..Default::default() }, |ui| {
                    let response = crate::ui_kit::panel_host_disclosure(ui, id, bounds, "Toggle panel", true, collapsed, reduced);
                    assert_eq!(response.rect, bounds);
                });
                let node = &output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .find(|(node_id, _)| *node_id == id.accesskit_id())
                    .unwrap()
                    .1;
                assert_eq!(node.is_expanded(), Some(!collapsed), "semantics commit before the paint transition");
                assert!(output.shapes.iter().all(|shape| shape.clip_rect.contains_rect(bounds)), "paint keeps the inherited clip");
                output.shapes.iter().filter(|shape| matches!(shape.shape, egui::Shape::Mesh(_))).count()
            };
            assert_eq!(frame(0.0, true, false), 1);
            frame(1.0 / 60.0, false, false);
            assert_eq!(frame(2.0 / 60.0, false, false), 2, "only the existing down/up glyphs crossfade");
            for tick in 3..14 {
                frame(f64::from(tick) / 60.0, false, false);
            }
            assert_eq!(frame(14.0 / 60.0, false, false), 1);
            assert_eq!(frame(15.0 / 60.0, true, false), 2, "collapse also transitions without delaying expanded state");
            for tick in 16..28 {
                frame(f64::from(tick) / 60.0, true, false);
            }
            assert_eq!(frame(28.0 / 60.0, true, false), 1);
            assert_eq!(frame(29.0 / 60.0, false, true), 1, "reduced motion paints the committed endpoint immediately");
            ctx.global_style_mut(|style| style.animation_time = 0.0);
            assert_eq!(frame(30.0 / 60.0, true, false), 1, "disabled animation also paints the endpoint");
        }
    }
}

/// String literals in a file's non-test code that are one of the host's `names`, whole or as a
/// dotted/colon-separated part of a longer literal (`menu:view.render_dock`).
struct HostNames<'n> {
    names: &'n std::collections::BTreeSet<String>,
    found: Vec<String>,
}

impl<'ast> Visit<'ast> for HostNames<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        let attrs = match item {
            syn::Item::Mod(i) => &i.attrs,
            syn::Item::Fn(i) => &i.attrs,
            syn::Item::Impl(i) => &i.attrs,
            syn::Item::Const(i) => &i.attrs,
            syn::Item::Static(i) => &i.attrs,
            _ => return visit::visit_item(self, item),
        };
        if !test_only(attrs) {
            visit::visit_item(self, item);
        }
    }

    /// Macro bodies (`format!`, a table macro's rows) are tokens, not expressions: read their
    /// string literals too.
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        fn literals(tokens: proc_macro2::TokenStream, out: &mut Vec<syn::LitStr>) {
            for token in tokens {
                match token {
                    proc_macro2::TokenTree::Group(group) => literals(group.stream(), out),
                    proc_macro2::TokenTree::Literal(literal) => {
                        if let Ok(literal) = syn::parse2::<syn::LitStr>(proc_macro2::TokenTree::Literal(literal).into()) {
                            out.push(literal);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut found = Vec::new();
        literals(mac.tokens.clone(), &mut found);
        for literal in &found {
            self.visit_lit_str(literal);
        }
    }

    fn visit_lit_str(&mut self, literal: &'ast syn::LitStr) {
        let value = literal.value();
        let parts = value.split(|c: char| c.is_whitespace() || matches!(c, ':' | '/' | ',' | '(' | ')' | '"'));
        if let Some(name) = std::iter::once(value.as_str()).chain(parts).find(|part| self.names.contains(*part)) {
            self.found.push(name.to_owned());
        }
    }
}

fn host_names_in(source: &str, names: &std::collections::BTreeSet<String>) -> Vec<String> {
    let mut guard = HostNames { names, found: Vec::new() };
    guard.visit_file(&syn::parse_file(source).unwrap());
    guard.found
}

/// SolidCraft's tab names and every command id in the engine's registry: what a shared crate
/// (the theme) and the kit and its components must take from the host as data.
fn host_names() -> std::collections::BTreeSet<String> {
    let mut names: std::collections::BTreeSet<String> = crate::workspace::TAB_ACCENTS.names().map(str::to_owned).collect();
    names.extend(solidcraft_engine_app::command_specs().into_iter().map(|spec| spec.id.to_owned()));
    names
}

/// Host names still in a component, until they move to the host as data. Only shrinks: the
/// test fails on a listed name the file no longer holds.
const PENDING_HOST_NAMES: &[(&str, &[&str])] = &[];

#[test]
fn shared_code_holds_no_host_tab_names_or_command_ids() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let names = host_names();
    let mut failures = Vec::new();
    fn scan(path: &Path, relative: &str, names: &std::collections::BTreeSet<String>, failures: &mut Vec<String>) {
        if path.is_dir() {
            for entry in std::fs::read_dir(path).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                scan(&path, &format!("{relative}/{name}"), names, failures);
            }
            return;
        }
        // Test files (the kit's gallery among them) may use any sample data.
        if path.extension().is_none_or(|e| e != "rs") || relative.ends_with("_tests.rs") {
            return;
        }
        let mut found = host_names_in(&std::fs::read_to_string(path).unwrap(), names);
        let pending = PENDING_HOST_NAMES.iter().find(|(file, _)| *file == relative).map_or(&[][..], |(_, names)| *names);
        found.retain(|name| !pending.contains(&name.as_str()));
        if !found.is_empty() {
            failures.push(format!("{relative}: {found:?}"));
        }
    }
    scan(&manifest.join("../theme/src"), "crates/theme/src", &names, &mut failures);
    scan(&crate::test_support::kit_src(), "crates/ui-kit/src", &names, &mut failures);
    for (file, pending) in PENDING_HOST_NAMES {
        let held = host_names_in(&std::fs::read_to_string(manifest.join("..").join(file)).unwrap(), &names);
        for name in *pending {
            if !held.iter().any(|found| found == name) {
                failures.push(format!("{file}: {name} is gone; drop it from PENDING_HOST_NAMES"));
            }
        }
    }
    failures.sort();
    assert!(failures.is_empty(), "shared code names the host's tabs or commands; take them from the host as data:\n{}", failures.join("\n"));
}

#[test]
fn host_name_guard_finds_tab_names_and_command_ids_but_skips_tests() {
    let names = host_names();
    assert!(names.contains("SKETCH") && names.contains("solid.extrude"));
    let source = r#"
        fn tab() -> &'static str { "SKETCH" }
        fn item() -> String { format!("{}", "menu:solid.extrude") }
        fn neutral() -> &'static str { "sample.action_a" }
        #[cfg(test)]
        mod tests { fn sample() -> &'static str { "MODEL" } }
        #[test]
        fn sample() { let _ = "solid.fillet"; }
    "#;
    assert_eq!(host_names_in(source, &names), ["SKETCH", "solid.extrude"]);
}

/// Message-id prefixes of the kit's own vocabulary: the generic words its widgets say
/// themselves (OK, Undo, the History controls), the colour picker's, the search field's and the
/// navigation bar customiser's. Every other id in the host's catalogs names the host's screens.
const KIT_MESSAGE_PREFIXES: &[&str] = &["color.", "navbar.custom.", "search.", "ui."];

/// The message ids (`area.thing`) of SolidCraft's English catalog outside the kit's vocabulary:
/// labels the kit must take from the host as data. The shared catalogue's ids
/// (`crates/ui-text/locales/en.json`, the words of the kit's Preferences pages) are the kit's own:
/// every host gets them with the kit.
fn host_message_ids() -> std::collections::BTreeSet<String> {
    let shared: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(solidcraft_ui_text::SHARED_ENGLISH).expect("the shared English catalogue is a JSON object");
    all_message_ids()
        .into_iter()
        .filter(|key| !KIT_MESSAGE_PREFIXES.iter().any(|prefix| key.starts_with(prefix)) && !shared.contains_key(key))
        .collect()
}

#[test]
fn kit_code_names_no_host_message_ids() {
    let names = host_message_ids();
    let mut failures = Vec::new();
    fn scan(path: &Path, relative: &str, names: &std::collections::BTreeSet<String>, failures: &mut Vec<String>) {
        if path.is_dir() {
            for entry in std::fs::read_dir(path).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                scan(&path, &format!("{relative}/{name}"), names, failures);
            }
            return;
        }
        if path.extension().is_none_or(|e| e != "rs") || relative.ends_with("_tests.rs") {
            return;
        }
        let found = host_names_in(&std::fs::read_to_string(path).unwrap(), names);
        if !found.is_empty() {
            failures.push(format!("{relative}: {found:?}"));
        }
    }
    // The kit, and of its components the panel runtime, theme files, their options and the navigation bar.
    for (path, name) in crate::test_support::kit_files() {
        if crate::test_support::in_kit(&path)
            || name.starts_with("panel_runtime/")
            || ["navigation_bar.rs", "theme_files.rs", "theme_options.rs"].contains(&name.as_str())
        {
            scan(&path, &name, &names, &mut failures);
        }
    }
    failures.sort();
    assert!(failures.is_empty(), "kit code names the host's messages; take the text from the host as data:\n{}", failures.join("\n"));
}

#[test]
fn message_id_guard_finds_host_ids_but_skips_kit_vocabulary_and_tests() {
    let names = host_message_ids();
    assert!(names.contains("prefs.blur_off") && !names.contains("ui.undo") && !names.contains("Invert"));
    let source = r#"
        fn host() -> &'static str { solidcraft_ui_text::tr_by_id("prefs.blur_off") }
        fn kit() -> &'static str { solidcraft_ui_text::tr_by_id("ui.undo") }
        fn handle() -> String { format!("prefs:blur_cost:{}", "ai.prefs.pointer_preview_hidden") }
        #[cfg(test)]
        mod tests { fn sample() -> &'static str { "sketch_text.bold" } }
    "#;
    assert_eq!(host_names_in(source, &names), ["prefs.blur_off", "ai.prefs.pointer_preview_hidden"]);
}

/// English-label keys of SolidCraft's English catalog (`Bends`, `Collapse`): older tables read
/// them through the label adapter. Everything else in the catalog is a message id.
fn english_label_keys() -> std::collections::BTreeSet<String> {
    let english = crate::i18n::LOCALES.first().expect("the English catalog");
    let ids = all_message_ids();
    english.messages().keys().filter(|key| !ids.contains(*key)).map(|key| key.to_string()).collect()
}

/// Every dotted message id (`area.thing`) of SolidCraft's English catalog, the kit's included.
fn all_message_ids() -> std::collections::BTreeSet<String> {
    let english = crate::i18n::LOCALES.first().expect("the English catalog");
    english
        .messages()
        .keys()
        .filter(|key| {
            key.contains('.')
                && key.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
        })
        .map(|key| key.to_string())
        .collect()
}

/// A list of string literals (`[..]`) in non-test code that holds message ids and also an
/// English-label key: a bare label among ids, read with `tr` as if it were one.
struct MixedIdLists<'n> {
    ids: &'n std::collections::BTreeSet<String>,
    labels: &'n std::collections::BTreeSet<String>,
    found: Vec<String>,
}

impl<'ast> Visit<'ast> for MixedIdLists<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        let attrs = match item {
            syn::Item::Mod(i) => &i.attrs,
            syn::Item::Fn(i) => &i.attrs,
            syn::Item::Impl(i) => &i.attrs,
            syn::Item::Const(i) => &i.attrs,
            syn::Item::Static(i) => &i.attrs,
            _ => return visit::visit_item(self, item),
        };
        if !test_only(attrs) {
            visit::visit_item(self, item);
        }
    }

    fn visit_expr_array(&mut self, array: &'ast syn::ExprArray) {
        let literals: Vec<String> = array
            .elems
            .iter()
            .filter_map(|e| match e {
                syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(s.value()),
                _ => None,
            })
            .collect();
        if literals.iter().any(|l| self.ids.contains(l)) {
            self.found.extend(literals.into_iter().filter(|l| self.labels.contains(l)));
        }
        visit::visit_expr_array(self, array);
    }
}

fn mixed_id_lists_in(source: &str, ids: &std::collections::BTreeSet<String>, labels: &std::collections::BTreeSet<String>) -> Vec<String> {
    let mut guard = MixedIdLists { ids, labels, found: Vec::new() };
    guard.visit_file(&syn::parse_file(source).unwrap());
    guard.found
}

fn source_files(dir: &Path, prefix: &str, out: &mut Vec<(std::path::PathBuf, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = format!("{prefix}{}", path.file_name().unwrap().to_str().unwrap());
        if path.is_dir() { source_files(&path, &format!("{name}/"), out) } else { out.push((path, name)) }
    }
}

#[test]
fn message_id_lists_hold_only_message_ids() {
    let (ids, labels) = (all_message_ids(), english_label_keys());
    let mut failures = Vec::new();
    // The kit and its components, and the host's own screens.
    let mut files = crate::test_support::kit_files();
    source_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), "", &mut files);
    for (path, name) in files {
        if name.ends_with("_tests.rs") || path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let found = mixed_id_lists_in(&std::fs::read_to_string(&path).unwrap(), &ids, &labels);
        if !found.is_empty() {
            failures.push(format!("{name}: {found:?}"));
        }
    }
    failures.sort();
    assert!(failures.is_empty(), "a list of message ids holds a bare English label; give it a message id:\n{}", failures.join("\n"));
}

#[test]
fn message_id_list_guard_finds_a_bare_label_among_ids_but_skips_tests() {
    let (ids, labels) = (all_message_ids(), english_label_keys());
    assert!(labels.contains("Bends") && ids.contains("ui.axes") && !labels.contains("ui.axes"));
    let source = r#"
        pub const SAMPLE: [&str; 3] = ["ui.axes", "Bends", "ui.draft"];
        const LABELS: [&str; 2] = ["Bends", "Collapse"];
        #[cfg(test)]
        mod tests { const SAMPLE: [&str; 2] = ["ui.axes", "Bends"]; }
    "#;
    assert_eq!(mixed_id_lists_in(source, &ids, &labels), ["Bends"]);
}

// syn treats macro bodies as opaque. Most definitions build their children with vec!.
fn vec_fields(mac: &syn::Macro) -> Option<syn::punctuated::Punctuated<syn::Expr, syn::Token![,]>> {
    mac.path.is_ident("vec").then(|| mac.parse_body_with(syn::punctuated::Punctuated::parse_terminated).ok()).flatten()
}

/// A controller may update its draft after the host returns. Neither a controller
/// nor a field declaration may construct desktop widgets.
#[derive(Default)]
struct ToolDefinitionGuard {
    controller: bool,
    violations: Vec<String>,
}

impl<'ast> Visit<'ast> for ToolDefinitionGuard {
    fn visit_ident(&mut self, ident: &'ast syn::Ident) {
        if named("egui ui_kit solidcraft_ui_kit kit Painter painter Ui", ident) || (!self.controller && named("render SolveApp", ident)) {
            self.violations.push(ident.to_string());
        }
    }
    fn visit_path(&mut self, path: &'ast syn::Path) {
        if self.controller
            && let Some(last) = path.segments.last()
        {
            let parent = path.segments.iter().rev().nth(1).map(|s| &s.ident);
            // Shared number parsing is independent of the desktop control that uses it.
            if last.ident == "parse_number" && parent.is_some_and(|p| p == "ui_kit") {
                return;
            }
            if last.ident == "render" && parent.is_some_and(|p| p == "tool_form") || named("desktop_fields DesktopToolBody", &last.ident) {
                self.violations.push(path.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>().join("::"));
            }
        }
        visit::visit_path(self, path);
    }
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        for expr in vec_fields(mac).into_iter().flatten() {
            self.visit_expr(&expr);
        }
    }
    fn visit_expr(&mut self, expr: &'ast syn::Expr) {
        use syn::{BinOp::*, Expr};
        let mutation = match expr {
            Expr::Assign(_) => true,
            Expr::Binary(x) => matches!(
                x.op,
                AddAssign(_)
                    | SubAssign(_)
                    | MulAssign(_)
                    | DivAssign(_)
                    | RemAssign(_)
                    | BitXorAssign(_)
                    | BitAndAssign(_)
                    | BitOrAssign(_)
                    | ShlAssign(_)
                    | ShrAssign(_)
            ),
            Expr::MethodCall(m) => matches!(*m.receiver, Expr::Field(_)) && named("clear insert remove swap truncate take", &m.method),
            _ => false,
        };
        if !self.controller && mutation {
            self.violations.push("a declaration changes a draft value".into());
        }
        visit::visit_expr(self, expr);
    }
}

fn definition_violations(source: &str) -> Vec<String> {
    let mut guard = ToolDefinitionGuard::default();
    guard.visit_file(&syn::parse_file(source).unwrap());
    guard.violations
}

#[test]
fn tool_panel_definitions_only_describe_fields() {
    assert_eq!(definition_violations(include_str!("tool_definitions.rs")), Vec::<String>::new());
    assert!(!definition_violations("fn draw(ui: &mut egui::Ui) { ui_kit::row(ui, label, |_| ()); }").is_empty());
    for source in [
        "fn fields(d: &mut Dialog) { d.width = d.height; }",
        "fn fields(d: &mut Dialog) { d.width += d.height; }",
        "fn fields(d: &mut Dialog) { vec![{ d.width = 3; Field::value(id, label, value) }]; }",
        "fn fields(d: &mut Dialog) { d.draft.take(); }",
    ] {
        assert!(!definition_violations(source).is_empty());
    }
}

/// Type bounds identify producers even when they live beside a viewport overlay or a manager window.
struct PortableProducers<'a> {
    dense: bool,
    guard: &'a mut ToolDefinitionGuard,
}

impl PortableProducers<'_> {
    fn check(&mut self, sig: &syn::Signature, body: &syn::Block) {
        #[derive(Default)]
        struct HasHost(bool);
        impl<'ast> Visit<'ast> for HasHost {
            fn visit_trait_bound(&mut self, bound: &'ast syn::TraitBound) {
                self.0 |= bound.path.segments.last().is_some_and(|s| s.ident == "ToolBody");
            }
        }
        let mut host = HasHost::default();
        host.visit_signature(sig);
        if host.0 || self.dense && sig.ident != "rows" {
            self.guard.visit_signature(sig);
            self.guard.visit_block(body);
        }
    }
}

impl<'ast> Visit<'ast> for PortableProducers<'_> {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if !test_only(&module.attrs) {
            visit::visit_item_mod(self, module);
        }
    }
    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        if !test_only(&function.attrs) {
            self.check(&function.sig, &function.block);
        }
    }
    fn visit_impl_item_fn(&mut self, function: &'ast syn::ImplItemFn) {
        if !test_only(&function.attrs) {
            self.check(&function.sig, &function.block);
        }
    }
}

#[test]
fn complete_tool_bodies_are_independent_of_desktop_widgets() {
    let mut files = Vec::new();
    source_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), "", &mut files);
    for (path, relative) in files {
        if !relative.ends_with(".rs") || relative.ends_with("_tests.rs") || relative == "dialogs/tool_body/desktop.rs" {
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap();
        if !source.contains("ToolBody") {
            continue;
        }
        let module = syn::parse_file(&source).unwrap();
        let mut guard = ToolDefinitionGuard { controller: true, ..Default::default() };
        if relative == "dialogs/tool_body.rs" {
            guard.visit_file(&module);
        } else {
            PortableProducers { dense: relative == "dialogs_dense.rs", guard: &mut guard }.visit_file(&module);
        }
        assert!(guard.violations.is_empty(), "{relative}: desktop widgets in a portable tool body: {:?}", guard.violations);
    }

    let mut guard = ToolDefinitionGuard { controller: true, ..Default::default() };
    let mut scan = PortableProducers { dense: false, guard: &mut guard };
    scan.visit_file(&syn::parse_quote! {
        fn good(host: &mut impl ToolBody) { tool_body::render(host, fields); }
        fn viewport(ui: &mut Ui) { ui.painter(); }
        fn bad<H: ToolBody>(host: &mut H) { crate::tool_form::render(ui, fields); ctx.painter(); }
    });
    assert_eq!(guard.violations, ["crate::tool_form::render", "painter"]);
}

/// Only the manager windows and native resource preparation can receive the desktop context
/// before the command routes to its complete description.
#[test]
fn desktop_tool_panels_route_to_the_complete_description() {
    #[derive(Default)]
    struct Calls {
        paths: Vec<String>,
        desktop: Vec<String>,
    }
    impl<'ast> Visit<'ast> for Calls {
        fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
            if let syn::Expr::Path(p) = &*call.func {
                let name = p.path.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>().join("::");
                if call.args.iter().any(|arg| matches!(arg, syn::Expr::Path(p) if p.path.is_ident("ui") || p.path.is_ident("ctx"))) {
                    self.desktop.push(name.clone());
                }
                self.paths.push(name);
            }
            visit::visit_expr_call(self, call);
        }
        fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
            if matches!(call.receiver.as_ref(), syn::Expr::Path(p) if p.path.is_ident("ui") || p.path.is_ident("ctx")) {
                self.desktop.push(call.method.to_string());
            }
            visit::visit_expr_method_call(self, call);
        }
    }
    let calls = |source: &str, function: &str| {
        let module = syn::parse_file(source).unwrap();
        let mut calls = Calls::default();
        let f = module
            .items
            .iter()
            .find_map(|i| match i {
                syn::Item::Fn(f) if f.sig.ident == function => Some(f),
                _ => None,
            })
            .unwrap();
        calls.visit_block(&f.block);
        calls
    };
    assert!(calls(include_str!("dialogs.rs"), "show").paths.iter().any(|p| p == "dense::rows"));
    let plugin = include_str!("plugin_menu.rs");
    assert!(calls(plugin, "show_dialog").paths.iter().any(|p| p == "ToolHost::window"), "plugin commands use the shared tool header and actions");
    assert!(calls(plugin, "body").paths.iter().any(|p| p == "render"), "plugin status and option rows use the shared renderer");
    assert!(
        calls(plugin, "selection_row").paths.iter().any(|p| p.ends_with("::input_rows_range")),
        "plugin geometry roles use the native pick renderer"
    );
    let schema = calls(include_str!("plugin_menu/form_fields.rs"), "field_row");
    assert!(schema.paths.iter().any(|p| p == "describe_field"), "desktop plugin fields must run the same schema declaration as other hosts");
    let bridge = calls(include_str!("dialogs_dense.rs"), "rows");
    assert!(bridge.paths.iter().any(|p| p == "super::tool_body::describe"));
    for call in bridge.desktop {
        assert!(
            matches!(
                call.as_str(),
                "crate::dialogs_parts::prepare_preview"
                    | "crate::dialogs_save_mesh::prepare_images"
                    // The Flange window's Profile Sketch choice, kept in egui's persisted memory.
                    | "crate::dialogs_sheet::remember_profile_sketch"
                    | "crate::dialogs_motion::window_rows"
                    | "crate::material_editor::rows"
                    | "error_rows"
                    | "super::tool_body::DesktopToolBody::new"
                    | "crate::tool_form::groups::stack"
                    | "body"
            ),
            "native tool bypass: {call}"
        );
    }
}

/// File > Package uses the same production dispatch on a host with no desktop context.
#[test]
fn package_tool_description_drives_export_options_without_desktop_widgets() {
    use crate::dialogs::tool_body::{Picks, ToolBody, describe};
    use solidcraft_ui_intent::form::{Element, Field};

    struct ExportBody;
    impl ToolBody for ExportBody {
        fn picks(&mut self, picks: Picks<'_>) {
            assert!(picks.inputs().is_empty());
        }
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                match (field.id, field.element) {
                    ("keep_history", Element::Toggle(_, enabled)) => *enabled = false,
                    ("package_body:Cube", Element::Choice { selected, .. }) => *selected = 1,
                    _ => {}
                }
            }
        }
    }
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.run("solid.box", serde_json::json!({"length":10,"width":10,"height":10,"body_name":"Cube"})).unwrap();
    crate::toolbar::run_file_row(&mut app, "package");
    let mut dialog = app.dialog.take().unwrap();
    describe(&mut app, &mut dialog, &mut ExportBody);
    let crate::dialogs::Kind::Package(form) = &dialog.kind else { panic!("expected Package") };
    assert_eq!(
        crate::dialogs_package::params(form, "assembly.sc"),
        serde_json::json!({"path":"assembly.sc","keep_history":false,"as_mesh":["Cube"]})
    );
}

const WINDOW_BODIES: &str = "render_workspace render_ui/ drawing_workspace forms_prototype/ params_dialog params_named
    design_properties browser_canvas browser/point_clouds parts_gallery";

/// Each production tool source has a ceiling on direct field/layout construction. A new
/// tool module starts at zero. Counts are per function so moving a row to a helper cannot
/// hide it behind a reduction in a different panel. Viewport painters are independent.
fn tool_body_source(path: &str) -> bool {
    let stem = path.strip_suffix(".rs").unwrap_or(path);
    !stem.ends_with("_tests")
        && (stem == "dialogs"
            || stem.starts_with("dialogs_")
            || stem.starts_with("dialogs/")
            || stem.starts_with("tool_definitions/")
            || stem.ends_with("_tool_panel")
            || TOOL_HELPERS.split_ascii_whitespace().any(|prefix| stem.starts_with(prefix)))
}

const TOOL_HELPERS: &str = "plugin_menu weld_panel/ boundary_curves command_sketch hole_presets personal_sheet_rules sheet_rule_library op_auto
    pattern_components primitive_placement sketch_modify_ui sketch_text sketch_attachment_ui material_editor material_card_review rule_editor weld_panel_sections";
const KIT_FIELDS: &str = "form_row row expr_row expr_row_positive text_row value_text_row hint_row hint_row_positive checkbox_grid choice_row count_row step_row
    checked_row checked_expr_row dropdown checkbox segmented segmented_icons slider number_field action_row value_row range_track text_field value_text_field focused_value_text_field hint_field
    icon_action icon_label_action section section_heading text button bin_button dropdown_menu dropdown_previews list_picker caption status_line
    checked_field tree_row form_checkbox compact_dropdown_menu cell_editor value_cell_editor copy_cell sized_row options";
const UI_LAYOUT: &str =
    "label heading spinner horizontal horizontal_wrapped vertical image allocate_ui add allocate_exact_size add_sized columns with_layout";
fn named(words: &str, name: &syn::Ident) -> bool {
    words.split_ascii_whitespace().any(|word| name == word)
}

struct DirectControls<'a> {
    local_functions: &'a std::collections::BTreeSet<String>,
    aliases: &'a std::collections::BTreeSet<String>,
    count: usize,
    ui_names: std::collections::BTreeSet<String>,
}

impl<'a> DirectControls<'a> {
    fn in_function(
        signature: &syn::Signature,
        block: &syn::Block,
        local_functions: &'a std::collections::BTreeSet<String>,
        aliases: &'a std::collections::BTreeSet<String>,
    ) -> usize {
        let mut ui_names = std::collections::BTreeSet::from(["ui".to_owned()]);
        for argument in &signature.inputs {
            if let syn::FnArg::Typed(arg) = argument
                && let syn::Type::Reference(ty) = arg.ty.as_ref()
                && let syn::Type::Path(ty) = ty.elem.as_ref()
                && ty.path.segments.last().is_some_and(|s| s.ident == "Ui")
                && let syn::Pat::Ident(name) = arg.pat.as_ref()
            {
                ui_names.insert(name.ident.to_string());
            }
        }
        let mut scan = Self { count: 0, ui_names, local_functions, aliases };
        scan.visit_block(block);
        scan.count
    }

    fn is_ui(&self, expr: &syn::Expr) -> bool {
        matches!(expr,syn::Expr::Path(p) if p.path.get_ident().is_some_and(|id|self.ui_names.contains(&id.to_string())))
    }
}

impl<'ast> Visit<'ast> for DirectControls<'_> {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(p) = call.func.as_ref()
            // A local function is audited at its definition. A helper named "caption"
            // can legitimately return a semantic field.
            && !p.path.get_ident().is_some_and(|s| self.local_functions.contains(&s.to_string()))
            && let Some(s) = p.path.segments.last()
            && (p.path.segments.iter().any(|part| named("ui_kit solidcraft_ui_kit kit", &part.ident) || self.aliases.contains(&part.ident.to_string()))
                || named(KIT_FIELDS, &s.ident))
            && call.args.first().is_some_and(|a| self.is_ui(a))
        {
            self.count += 1;
        }
        visit::visit_expr_call(self, call);
    }
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let from_painter = matches!(call.receiver.as_ref(), syn::Expr::MethodCall(p) if p.method == "painter" && self.is_ui(&p.receiver));
        if (from_painter && call.method == "image") || self.is_ui(&call.receiver) && named(UI_LAYOUT, &call.method) {
            self.count += 1;
        }
        visit::visit_expr_method_call(self, call);
    }
}

/// Check individual rendered arguments, so an unrelated card in the same loop cannot
/// hide a sibling editor. Controller tests separately exercise the contents of built cards.
#[derive(Default)]
struct ReferenceEditors {
    violations: usize,
    in_references: bool,
    at_output: bool,
}

impl ReferenceEditors {
    fn collection(expr: &syn::Expr) -> bool {
        match expr {
            syn::Expr::Field(f) => {
                matches!(&f.member, syn::Member::Named(n) if named("items overrides tracks joints moves", n)) || Self::collection(&f.base)
            }
            syn::Expr::Path(p) => p.path.get_ident().is_some_and(|n| named("picks selected_edges selected_faces corner_pairs overrides tracks", n)),
            syn::Expr::Reference(e) => Self::collection(&e.expr),
            syn::Expr::MethodCall(m) => Self::collection(&m.receiver),
            _ => false,
        }
    }
}

impl<'ast> Visit<'ast> for ReferenceEditors {
    fn visit_expr(&mut self, expr: &'ast syn::Expr) {
        use syn::Expr;
        let saved = (self.in_references, self.at_output);
        match expr {
            Expr::Macro(m) if self.at_output => {
                for value in vec_fields(&m.mac).into_iter().flatten() {
                    self.visit_expr(&value);
                }
            }
            Expr::ForLoop(f) => self.in_references |= Self::collection(&f.expr),
            Expr::MethodCall(m) if self.in_references && m.method == "show" => self.at_output = true,
            Expr::MethodCall(m) if named("map filter_map for_each", &m.method) && Self::collection(&m.receiver) => {
                self.in_references = true;
                for arg in &m.args {
                    if let Expr::Closure(c) = arg {
                        if let Expr::Block(b) = c.body.as_ref() {
                            for stmt in &b.block.stmts {
                                self.at_output = matches!(stmt, syn::Stmt::Expr(_, None));
                                self.visit_stmt(stmt);
                            }
                        } else {
                            self.at_output = true;
                            self.visit_expr(&c.body);
                        }
                    }
                }
                (self.in_references, self.at_output) = saved;
                return;
            }
            Expr::Call(c)
                if self.in_references
                    && let Expr::Path(p) = c.func.as_ref()
                    && let Some(method) = p.path.segments.last() =>
            {
                self.at_output |= method.ident == "render";
                if self.at_output && p.path.segments.iter().rev().nth(1).is_some_and(|s| s.ident == "Field") {
                    if named("reference reference_card", &method.ident) {
                        return;
                    }
                    self.violations += usize::from(named("expr positive step text choice segments binary numeric control toggle", &method.ident));
                }
            }
            _ => {}
        }
        visit::visit_expr(self, expr);
        (self.in_references, self.at_output) = saved;
    }
}

#[test]
fn editable_selection_references_require_cards() {
    let source: syn::Expr = syn::parse_quote!(for pick in &input.items {
        render(ui, vec![Field::reference_card(id, title, icon, true, children), Field::expr("height", "Height", &mut pick.height, "")]);
    });
    let naked = syn::parse_quote!(overrides.iter_mut().map(|o| Field::choice("type", "Type", &mut o.kind, kinds)));
    let read_only = syn::parse_quote!(picks.iter().map(|p| Field::value(&p.key, "Body", &p.name)));
    let card = syn::parse_quote!(picks.iter_mut().map(|p| Field::reference(id, title, children)));
    let host = syn::parse_quote!(for pick in &input.items {
        host.show([Field::toggle("flip", "Flip", &mut pick.flip)]);
    });
    let cases = [(source, 1), (host, 1), (naked, 1), (read_only, 0), (card, 0)];
    for (expr, expected) in cases {
        let mut check = ReferenceEditors::default();
        check.visit_expr(&expr);
        assert_eq!(check.violations, expected);
    }
}

#[derive(Default)]
struct Boundary {
    tool_api: bool,
    kit_aliases: std::collections::BTreeSet<String>,
    feature_header: bool,
}
impl<'a> Visit<'a> for Boundary {
    fn visit_use_rename(&mut self, r: &'a syn::UseRename) {
        if named("ui_kit solidcraft_ui_kit kit", &r.ident) || named(KIT_FIELDS, &r.ident) {
            self.kit_aliases.insert(r.rename.to_string());
        }
    }
    fn visit_ident(&mut self, id: &'a syn::Ident) {
        self.tool_api |= named("tool_form tool_definitions", id);
    }
    fn visit_expr_struct(&mut self, e: &'a syn::ExprStruct) {
        self.feature_header |= e.path.segments.last().is_some_and(|s| s.ident == "FeatureOptions");
        visit::visit_expr_struct(self, e);
    }
}

fn direct_tool_controls(root: &Path) -> std::collections::BTreeMap<String, usize> {
    let mut found = std::collections::BTreeMap::new();
    let mut files = Vec::new();
    source_files(root, "", &mut files);
    for (path, relative) in files {
        if !relative.ends_with(".rs") || relative.ends_with("_tests.rs") || relative.starts_with("tool_form/") {
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap();
        let window = WINDOW_BODIES.split_ascii_whitespace().any(|prefix| relative.starts_with(prefix));
        let tool = !window && (tool_body_source(&relative) || source.contains("ToolHost") || source.contains("FeatureOptions"));
        if !tool && !(window && (source.contains("tool_form") || source.contains("tool_definitions"))) {
            continue;
        }
        let ast = syn::parse_file(&source).unwrap();
        let mut boundary = Boundary::default();
        boundary.visit_file(&ast);
        if window && boundary.tool_api {
            found.insert(format!("{relative}::window_imports_tool_form"), 1);
        }
        if tool && boundary.feature_header {
            found.insert(format!("{relative}::standalone_feature_header"), 1);
        }
        if !tool {
            continue;
        }
        let local_functions = ast
            .items
            .iter()
            .filter_map(|item| match item {
                syn::Item::Fn(function) if !test_only(&function.attrs) => Some(function.sig.ident.to_string()),
                _ => None,
            })
            .collect();
        for item in ast.items {
            let mut record = |name: String, signature: &syn::Signature, block: &syn::Block| {
                let mut references = ReferenceEditors::default();
                references.visit_block(block);
                if references.violations > 0 {
                    found.insert(format!("{relative}::{name} (selection editors outside reference cards)"), references.violations);
                }
                let count = DirectControls::in_function(signature, block, &local_functions, &boundary.kit_aliases);
                if count > 0 {
                    found.insert(format!("{relative}::{name}"), count);
                }
            };
            match item {
                syn::Item::Fn(f) if !test_only(&f.attrs) => record(f.sig.ident.to_string(), &f.sig, &f.block),
                syn::Item::Impl(i) if !test_only(&i.attrs) => {
                    if let syn::Type::Path(ty) = &*i.self_ty
                        && let Some(owner) = ty.path.segments.last()
                    {
                        for method in i.items {
                            if let syn::ImplItem::Fn(f) = method
                                && !test_only(&f.attrs)
                            {
                                record(format!("{}::{}", owner.ident, f.sig.ident), &f.sig, &f.block);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    found
}

#[test]
fn new_tool_panel_bodies_use_the_shared_renderer() {
    let ceiling: std::collections::BTreeMap<_, _> = include_str!("test_data/tool-panel-layouts.txt")
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| line.split_once(' ').expect("a tool source and its allowance"))
        .map(|(key, n)| (key, n.parse::<usize>().unwrap()))
        .collect();
    let mut violations = Vec::new();
    for (name, count) in direct_tool_controls(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src")) {
        let allowed = ceiling.get(name.as_str()).copied().unwrap_or_default();
        if count > allowed {
            violations.push(format!("{name}: {count} direct layout calls (limit {allowed})"));
        }
    }
    assert!(
        violations.is_empty(),
        "define tool fields in solidcraft_ui_intent::form and present them with tool_form::render:\n{}",
        violations.join("\n")
    );
}

#[test]
fn direct_layout_guard_recognizes_the_ui_parameter_and_kit_controls() {
    let bad: syn::ItemFn = syn::parse_quote!(
        fn fields(panel: &mut egui::Ui) {
            use crate::ui_kit::row as custom_layout;
            custom_layout(panel, label, content);
            panel.label("Width");
            kit::button(panel, "Go", style);
            panel.image(texture);
            panel.painter().image(texture, bounds, uv, tint);
        }
    );
    let good: syn::ItemFn = syn::parse_quote!(
        fn fields(panel: &mut egui::Ui) {
            render(panel, [Field::toggle("flip", "Flip", value)]);
        }
    );
    let mut imports = Boundary::default();
    imports.visit_item_fn(&bad);
    assert_eq!(DirectControls::in_function(&bad.sig, &bad.block, &Default::default(), &imports.kit_aliases), 5);
    assert_eq!(DirectControls::in_function(&good.sig, &good.block, &Default::default(), &Default::default()), 0);
}
