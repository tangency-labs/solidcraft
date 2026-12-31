//! `cargo xtask lists [--fix]`: files that many pull requests add to are kept in a canonical,
//! sorted form, so two changes that each add an item meet only when their items are neighbours
//! (CONTRIBUTING.md, "Lists many changes add to"). Checked by `cargo xtask ci` and the Lists
//! workflow; `--fix` rewrites them.
//!
//! - The message catalogs (`assets/locales/*.json` and the shared `crates/ui-text/locales/*.json`):
//!   one message per line, sorted by id, no duplicate ids, as `serde_json` pretty-prints them.
//! - The same catalogs and `assets/locales/pending/*.json`: no typed stand-in (`...`, `+/-`,
//!   `mm2`, a hyphen as a minus) where a message shows a sign (`…`, `±`, `mm²`, `−`); checked only.
//! - `tests/KNOWN_FAILING_TESTS`: one test a line with its cause, sorted, each test once
//!   (checked only; `cargo xtask known-failing` reads it).
//! - `tests/QUARANTINED_TESTS`: flaky tests, `<test> <issue> <date added> [why]`, sorted, an issue
//!   on every line, none older than 14 days (checked only).
//! - `tests/kernel-cases/CASES`: every kernel rig case, sorted; it only shrinks, since new kernel
//!   cases go to solidcore's corpus (checked only).
//! - The `keys` in the engine's `hostile_params_never_panic` test: sorted, each parameter once
//!   (checked only, so comments stay with their entries).
//! - Growing Rust lists: no written array lengths on more than ten lines of entries.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

const LOCALES: &str = "assets/locales";

pub fn run(root: &Path, fix: bool) -> Result<(), String> {
    let mut files = Vec::new();
    for dir in [root.join(LOCALES), root.join(crate::pending::SHARED_LOCALES)] {
        let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        files.extend(entries.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")));
    }
    files.sort();
    // Each catalog is parsed and written out again on a core of its own.
    let read = crate::parallel::map(&files, |path| {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (canonical, messages) = canonical_with_messages(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok::<_, String>((text, canonical, messages))
    })?;
    let mut stale = Vec::new();
    let mut catalogs: Vec<(&PathBuf, Vec<(String, String)>)> = Vec::with_capacity(files.len());
    for (path, read) in files.iter().zip(read) {
        let (text, canonical, messages) = read?;
        if canonical != text.replace("\r\n", "\n") {
            if fix {
                std::fs::write(path, &canonical).map_err(|e| format!("{}: {e}", path.display()))?;
                println!("lists: sorted {}", path.display());
            } else {
                stale.push(path.strip_prefix(root).unwrap_or(path).display().to_string());
            }
        }
        catalogs.push((path, messages));
    }
    if !stale.is_empty() {
        return Err(format!(
            "not sorted one message per line (or an id appears twice): {}\nrun `cargo xtask lists --fix` and commit the result",
            stale.join(", ")
        ));
    }
    check_signs(root, &catalogs)?;
    check_arrays(root)?;
    let hostile_params = "crates/engine/src/tests.rs";
    let source = std::fs::read_to_string(root.join(hostile_params)).map_err(|e| format!("{hostile_params}: {e}"))?;
    check_hostile_param_keys(&source).map_err(|e| {
        format!(
            "{hostile_params}: hostile_params_never_panic: {e}\nsort the `keys` entries lexicographically, remove duplicates, and keep each comment with its entry"
        )
    })?;
    crate::pending::check_locales(root)?;
    crate::pending::check_attribution(root)?;
    crate::known_failing::check_list(root)?;
    crate::kernel_cases::check_cases_list(root)?;
    println!(
        "lists: growing arrays and the signs in messages checked; message catalogs, hostile parameter keys, the known-failing and quarantined tests and the kernel rig cases sorted (no new rig case); pending locale and attribution files fold cleanly"
    );
    Ok(())
}

fn check_hostile_param_keys(source: &str) -> Result<(), String> {
    let parsed_fn = source.find("fn hostile_params_never_panic").and_then(|start| {
        let tail = &source[start..];
        let open = tail.find('{')?;
        let bytes = tail.as_bytes();
        let mut depth = 0usize;
        let mut i = open;
        while i < bytes.len() {
            match bytes[i] {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return syn::parse_str::<syn::ItemFn>(&tail[..=i]).ok();
                    }
                }
                b'"' => {
                    i += 1;
                    while i < bytes.len() && bytes[i] != b'"' {
                        if bytes[i] == b'\\' {
                            i += 1;
                        }
                        i += 1;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        None
    });
    let function = if let Some(f) = parsed_fn {
        f
    } else {
        let ast = syn::parse_file(source).map_err(|e| e.to_string())?;
        ast.items
            .into_iter()
            .find_map(|item| match item {
                syn::Item::Fn(function) if function.sig.ident == "hostile_params_never_panic" => Some(function),
                _ => None,
            })
            .ok_or("missing hostile_params_never_panic test")?
    };
    let init = function
        .block
        .stmts
        .iter()
        .find_map(|stmt| match stmt {
            syn::Stmt::Local(local) if matches!(&local.pat, syn::Pat::Ident(pat) if pat.ident == "keys") => local.init.as_ref(),
            _ => None,
        })
        .ok_or("missing `let keys = [...]` list")?;
    let syn::Expr::Array(array) = init.expr.as_ref() else {
        return Err("`keys` must be an array of string literals".into());
    };
    let mut previous: Option<String> = None;
    for entry in &array.elems {
        let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(key), .. }) = entry else {
            return Err("`keys` must contain only string literals".into());
        };
        let key = key.value();
        if let Some(previous) = &previous
            && previous >= &key
        {
            return Err(format!("`keys` must be sorted and unique: {key:?} follows {previous:?}"));
        }
        previous = Some(key);
    }
    Ok(())
}

/// A catalog as it should be written: its messages sorted by id, one per line. A repeated id
/// keeps its last message, the one the app reads.
pub fn canonical(text: &str) -> Result<String, String> {
    canonical_with_messages(text).map(|(c, _)| c)
}

fn canonical_with_messages(text: &str) -> Result<(String, Vec<(String, String)>), String> {
    let map: Map<String, Value> = match serde_json::from_str(text).map_err(|e| e.to_string())? {
        Value::Object(map) => map,
        _ => return Err("a catalog must be a JSON object".into()),
    };
    let mut messages = Vec::with_capacity(map.len());
    for (id, v) in &map {
        let Some(s) = v.as_str() else {
            return Err(format!("message `{id}` is not a string"));
        };
        messages.push((id.clone(), s.to_owned()));
    }
    let formatted = serde_json::to_string_pretty(&Value::Object(map)).map_err(|e| e.to_string())? + "\n";
    Ok((formatted, messages))
}

/// Messages that keep a stand-in, as (locale, id), each with its reason. The list only shrinks: an
/// entry whose message has no stand-in left fails the check.
const KEPT_STAND_INS: &[(&str, &str)] = &[
    ("en", "cmd.ui.appBarCustomize"), // The label in crates/engine/src/cmd/edit.rs finds its translations by this text: change both together.
    ("en", "ui.trace_region_item"),   // The same for the label in crates/ui-egui/src/browser.rs.
];

/// The typed stand-ins in a message, each with the sign to write. Text in backticks is code and
/// passes, and so does a hyphen that joins: a thread (`1/4-20`), a standard (`ISO 7380-1`), a
/// range (`0-255`), a word and its number (`ל-256`).
fn stand_ins(text: &str) -> Vec<(&'static str, &'static str)> {
    // Lossless fast-path: every stand-in contains '-', "...", or one of mm2/mm3/cm2/cm3.
    if !text.contains('-')
        && !text.contains("...")
        && !text.contains("mm2")
        && !text.contains("mm3")
        && !text.contains("cm2")
        && !text.contains("cm3")
    {
        return Vec::new();
    }
    // Every second piece is code; the backtick kept in its place still parts what stood around it.
    let shown: Vec<char> = text.split('`').step_by(2).collect::<Vec<_>>().join("`").chars().collect();
    let digit = |c: Option<&char>| c.is_some_and(char::is_ascii_digit);
    let mut found = Vec::new();
    for i in 0..shown.len() {
        let (before, rest) = shown.split_at(i);
        let mut note = |typed, sign| {
            if !found.contains(&(typed, sign)) {
                found.push((typed, sign));
            }
        };
        if rest.starts_with(&['.', '.', '.']) {
            note("...", "…");
        }
        if rest.starts_with(&['+', '/', '-']) {
            note("+/-", "±");
        }
        // A unit of its own (`5 mm2`, `g/cm3`), not the end or the start of a longer name.
        if !before.last().is_some_and(|c| c.is_alphabetic()) && !rest.get(3).is_some_and(|c| c.is_alphanumeric()) {
            match rest {
                ['m', 'm', '2', ..] => note("mm2", "mm²"),
                ['m', 'm', '3', ..] => note("mm3", "mm³"),
                ['c', 'm', '2', ..] => note("cm2", "cm²"),
                ['c', 'm', '3', ..] => note("cm3", "cm³"),
                _ => {}
            }
        }
        if rest.first() == Some(&'-') && digit(rest.get(1)) {
            match before {
                [.., mantissa, 'e' | 'E'] if mantissa.is_ascii_digit() => note("a hyphen in an exponent", "10⁻⁶"),
                // A sign follows nothing, a space, an opening bracket, a comma, an operator or a
                // text direction mark.
                [] => note("a hyphen as a minus", "−"),
                [.., c] if c.is_whitespace() || "([（,;+*/=<>≤≥±×·~–\u{200e}\u{200f}".contains(*c) => note("a hyphen as a minus", "−"),
                _ => {}
            }
        }
    }
    found
}

/// Fails on a message with a typed stand-in, in the sorted catalogs `files` and the pending ones.
fn check_signs(root: &Path, files: &[(&PathBuf, Vec<(String, String)>)]) -> Result<(), String> {
    type Messages = BTreeMap<String, String>;
    let dir = root.join(crate::pending::LOCALES_PENDING);
    let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut pending: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    pending.sort();
    enum Source<'a> {
        Catalog(&'a PathBuf, &'a [(String, String)]),
        Pending(&'a PathBuf),
    }
    let sources: Vec<Source<'_>> = files.iter().map(|(p, m)| Source::Catalog(p, m.as_slice())).chain(pending.iter().map(Source::Pending)).collect();
    let found = crate::parallel::map(&sources, |src| {
        let mut found = Vec::new();
        match src {
            Source::Catalog(path, messages) => {
                let name = path.strip_prefix(root).unwrap_or(path).display().to_string();
                let locale = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                for (id, message) in *messages {
                    for (typed, sign) in stand_ins(message) {
                        found.push((locale.clone(), id.clone(), format!("{name}: `{id}` ({locale}) has {typed}, write {sign}")));
                    }
                }
            }
            Source::Pending(path) => {
                let name = path.strip_prefix(root).unwrap_or(path).display().to_string();
                let text = std::fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
                let catalogs: BTreeMap<String, Messages> = serde_json::from_str(&text).map_err(|e| format!("{name}: {e}"))?;
                for (locale, messages) in catalogs {
                    for (id, message) in messages {
                        for (typed, sign) in stand_ins(&message) {
                            found.push((locale.clone(), id.clone(), format!("{name}: `{id}` ({locale}) has {typed}, write {sign}")));
                        }
                    }
                }
            }
        }
        Ok::<_, String>(found)
    })?;
    let mut problems = Vec::new();
    let mut kept = Vec::new();
    for found in found {
        for (locale, id, problem) in found? {
            match KEPT_STAND_INS.iter().find(|(l, i)| *l == locale && *i == id) {
                Some(entry) => kept.push(entry),
                None => problems.push(problem),
            }
        }
    }
    for entry @ (locale, id) in KEPT_STAND_INS {
        if !kept.contains(&entry) {
            problems.push(format!("`{id}` ({locale}) has no typed stand-in any more: remove it from KEPT_STAND_INS in xtask/src/lists.rs"));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("messages show the sign itself, not what is typed for it (code goes in backticks):\n{}", problems.join("\n")))
    }
}

/// Fixed tables whose dimensions describe a standard or an algorithm, rather than a library.
const FIXED_ARRAYS: &[(&str, &str)] = &[
    ("crates/color/src/identification.rs", "PALETTE"),         // Fixed 24-step hue-wheel algorithm.
    ("crates/doc/src/eval.rs", "ISO_COARSE"),                  // ISO metric coarse diameter/pitch pairs.
    ("crates/doc/src/format.rs", "JSON_STEPS"),                // Frozen historical migrations; additions use format/pending.
    ("crates/doc/src/hole_clearance.rs", "TABLE"),             // ISO 273 metric bolt clearance-hole dimensions.
    ("crates/engine/src/cmd/parts.rs", "BEARINGS"),            // Standard deep-groove ball bearing dimensions.
    ("crates/engine/src/cmd/parts.rs", "HEX_BOLT"),            // ISO 4017 hex bolt dimensions.
    ("crates/engine/src/cmd/parts.rs", "HEX_NUT"),             // ISO 4032 hex nut dimensions.
    ("crates/engine/src/cmd/parts.rs", "METRIC"),              // Standard metric screw diameters and pitches.
    ("crates/engine/src/cmd/parts.rs", "SHCS"),                // ISO 4762 socket-head cap screw dimensions.
    ("crates/engine/src/cmd/parts.rs", "WASHER"),              // ISO 7089 plain washer dimensions.
    ("crates/io/src/e57.rs", "CRC_TABLE"),                     // CRC-32C lookup table: one entry per byte value.
    ("crates/ui-egui/src/dialogs_assembly.rs", "TYPES"),       // Joint types; TYPE_LABELS must stay the same length.
    ("crates/ui-egui/src/dialogs_assembly.rs", "TYPE_LABELS"), // Labels for TYPES, index for index.
    ("crates/ui-egui/src/space_mouse_calibration.rs", "STEP_PROMPTS"), // Labels for the twelve fixed calibration motions.
    ("crates/ui-egui/src/space_mouse_calibration.rs", "TRACKBALL_PROMPTS"), // Trackball labels indexed by the same twelve motions.
    ("crates/viewport/src/app_icon.rs", "FACES"),              // Fixed five-face application mark geometry.
];

fn test_only(attrs: &[syn::Attribute]) -> bool {
    fn requires_test(meta: &syn::Meta) -> bool {
        match meta {
            syn::Meta::Path(path) => path.is_ident("test"),
            syn::Meta::List(list) => {
                let Ok(items) = list.parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated) else {
                    return false;
                };
                if list.path.is_ident("all") {
                    items.iter().any(requires_test)
                } else {
                    list.path.is_ident("any") && !items.is_empty() && items.iter().all(requires_test)
                }
            }
            _ => false,
        }
    }
    attrs.iter().any(|a| a.path().is_ident("test") || (a.path().is_ident("cfg") && a.parse_args::<syn::Meta>().is_ok_and(|m| requires_test(&m))))
}

#[derive(Default)]
struct ArrayGuard {
    found: Vec<String>,
}

impl ArrayGuard {
    fn array(&mut self, name: &syn::Ident, ty: &syn::Type, expr: &syn::Expr) {
        use syn::spanned::Spanned;
        fn initializer(expr: &syn::Expr) -> Option<&syn::ExprArray> {
            match expr {
                syn::Expr::Array(array) => Some(array),
                syn::Expr::Paren(paren) => initializer(&paren.expr),
                syn::Expr::Group(group) => initializer(&group.expr),
                syn::Expr::Block(block) => match block.block.stmts.last()? {
                    syn::Stmt::Expr(expr, None) => initializer(expr),
                    _ => None,
                },
                _ => None,
            }
        }
        if !matches!(ty, syn::Type::Array(_)) {
            return;
        }
        let count = if let Some(array) = initializer(expr) {
            let mut lines = std::collections::BTreeSet::new();
            for entry in &array.elems {
                lines.extend(entry.span().start().line..=entry.span().end().line);
            }
            lines.len()
        } else {
            // Macro and computed initializers still carry a written array length.
            expr.span().end().line.saturating_sub(expr.span().start().line + 1)
        };
        if count > 10 {
            self.found.push(name.to_string());
        }
    }
}

impl<'ast> syn::visit::Visit<'ast> for ArrayGuard {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        let attrs = match item {
            syn::Item::Mod(i) => &i.attrs,
            syn::Item::Fn(i) => &i.attrs,
            syn::Item::Const(i) => &i.attrs,
            syn::Item::Static(i) => &i.attrs,
            syn::Item::Impl(i) => &i.attrs,
            syn::Item::Trait(i) => &i.attrs,
            _ => return syn::visit::visit_item(self, item),
        };
        if !test_only(attrs) {
            syn::visit::visit_item(self, item);
        }
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.array(&item.ident, &item.ty, &item.expr);
        syn::visit::visit_item_const(self, item);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        self.array(&item.ident, &item.ty, &item.expr);
        syn::visit::visit_item_static(self, item);
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        let attrs = match item {
            syn::ImplItem::Const(i) => &i.attrs,
            syn::ImplItem::Fn(i) => &i.attrs,
            _ => return syn::visit::visit_impl_item(self, item),
        };
        if !test_only(attrs) {
            syn::visit::visit_impl_item(self, item);
        }
    }

    fn visit_impl_item_const(&mut self, item: &'ast syn::ImplItemConst) {
        self.array(&item.ident, &item.ty, &item.expr);
        syn::visit::visit_impl_item_const(self, item);
    }
    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        let attrs = match item {
            syn::TraitItem::Const(i) => &i.attrs,
            syn::TraitItem::Fn(i) => &i.attrs,
            _ => return syn::visit::visit_trait_item(self, item),
        };
        if !test_only(attrs) {
            syn::visit::visit_trait_item(self, item);
        }
    }

    fn visit_trait_item_const(&mut self, item: &'ast syn::TraitItemConst) {
        if let Some((_, expr)) = &item.default {
            self.array(&item.ident, &item.ty, expr);
        }
        syn::visit::visit_trait_item_const(self, item);
    }
}

/// Conservative lossless pre-filter for [`ArrayGuard`]: true only if `source` contains a whole-word
/// `const` or `static` declaration whose type annotation starts with `[` (e.g. `const X: [T; N]`)
/// and whose initializer spans at least 10 newlines before its terminating `;` (a violation requires
/// `> 10` lines of entries, so an initializer with `< 10` newlines can never violate).
fn may_have_array_const_or_static(source: &str) -> bool {
    let b = source.as_bytes();
    let is_id = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    for kw in ["const", "static"] {
        let kw_len = kw.len();
        let mut search = 0;
        while let Some(rel) = source[search..].find(kw) {
            let i = search + rel;
            search = i + kw_len;
            if (i > 0 && is_id(b[i - 1])) || b.get(i + kw_len).is_some_and(|&c| is_id(c)) {
                continue;
            }
            let mut j = i + kw_len;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            // Optional `mut` after `static`.
            if kw_len == 6 && b[j..].starts_with(b"mut") && b.get(j + 3).is_none_or(|&c| !is_id(c)) {
                j += 3;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
            }
            // Item name identifier (rules out `const fn`, `const {`, `const unsafe`, etc.).
            let name_start = j;
            while j < b.len() && is_id(b[j]) {
                j += 1;
            }
            if j == name_start || matches!(&b[name_start..j], b"fn" | b"unsafe" | b"extern" | b"impl" | b"trait") {
                continue;
            }
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if b.get(j) == Some(&b':') {
                j += 1;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if b.get(j) == Some(&b'[') {
                    // Skip past the balanced `[T; N]` type annotation to `=`, then count newlines
                    // until the top-level `;` terminating the initializer (counting inside strings/
                    // comments too is strictly conservative — it can only overcount newlines).
                    let mut depth = 0usize;
                    let mut k = j;
                    while k < b.len() {
                        match b[k] {
                            b'[' | b'(' | b'{' => depth += 1,
                            b']' | b')' | b'}' => {
                                depth = depth.saturating_sub(1);
                                if depth == 0 {
                                    k += 1;
                                    break;
                                }
                            }
                            _ => {}
                        }
                        k += 1;
                    }
                    while k < b.len() && b[k] != b'=' && b[k] != b';' {
                        k += 1;
                    }
                    if b.get(k) == Some(&b'=') {
                        k += 1;
                        let mut newlines = 0usize;
                        let mut init_depth = 0usize;
                        while k < b.len() {
                            match b[k] {
                                b'\n' => {
                                    newlines += 1;
                                    if newlines >= 10 {
                                        return true;
                                    }
                                }
                                b'[' | b'(' | b'{' => init_depth += 1,
                                b']' | b')' | b'}' => init_depth = init_depth.saturating_sub(1),
                                b';' if init_depth == 0 => break,
                                _ => {}
                            }
                            k += 1;
                        }
                    }
                }
            }
        }
    }
    false
}

fn array_violations(source: &str) -> Result<Vec<String>, String> {
    if !may_have_array_const_or_static(source) {
        return Ok(Vec::new());
    }
    let stripped = crate::mesh_decisions::strip_cfg_test_mods(source);
    if !may_have_array_const_or_static(&stripped) {
        return Ok(Vec::new());
    }
    use syn::visit::Visit;
    let ast = crate::mesh_decisions::parse_stripped_or_full(&stripped, source).map_err(|e| e.to_string())?;
    if test_only(&ast.attrs) {
        return Ok(Vec::new());
    }
    let mut guard = ArrayGuard::default();
    guard.visit_file(&ast);
    Ok(guard.found)
}

fn check_arrays(root: &Path) -> Result<(), String> {
    fn scan(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
        for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() {
                if !matches!(name.as_ref(), "target" | ".git" | "tests" | "benches") {
                    scan(&path, files)?;
                }
            } else if kind.is_file() && path.extension().is_some_and(|e| e == "rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
                files.push(path);
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    for dir in ["apps", "assets", "crates", "tools", "xtask"] {
        scan(&root.join(dir), &mut files)?;
    }
    // Parsing is the cost, so the files are read and parsed on every core.
    let found = crate::parallel::map(&files, |path| {
        let relative = path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/");
        let source = std::fs::read_to_string(path).map_err(|e| format!("{relative}: {e}"))?;
        let names = array_violations(&source).map_err(|e| format!("{relative}: {e}"))?;
        Ok::<_, String>((relative, names))
    })?;
    let mut failures = Vec::new();
    for found in found {
        let (relative, names) = found?;
        for name in names {
            if !FIXED_ARRAYS.contains(&(relative.as_str(), name.as_str())) {
                failures.push(format!("{relative}: {name}"));
            }
        }
    }
    failures.sort();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!("use slices without written lengths for growing lists (fixed tables need a reason in FIXED_ARRAYS):\n{}", failures.join("\n")))
    }
}

#[cfg(test)]
mod tests {
    use super::{array_violations, canonical, check_hostile_param_keys, stand_ins};

    #[test]
    fn hostile_params_never_panic_keys_are_sorted_and_unique() {
        let source = |entries: &str| {
            format!(
                "fn unrelated() {{ let keys = [\"z\", \"a\"]; }}\n\
             #[test] fn hostile_params_never_panic() {{ let other = [\"z\", \"a\"]; let keys = [{entries}]; }}"
            )
        };
        assert!(check_hostile_param_keys(&source("// first key\n\"a\", /* second key */ \"b\", ")).is_ok());
        assert!(check_hostile_param_keys(&source("\"b\", \"a\"")).unwrap_err().contains("sorted and unique"));
        assert!(check_hostile_param_keys(&source("\"a\", \"a\"")).unwrap_err().contains("sorted and unique"));
        assert!(check_hostile_param_keys(&source("42")).is_err());
        assert!(check_hostile_param_keys("fn unrelated() { let keys = [\"a\"]; }").is_err());
        assert!(check_hostile_param_keys("fn hostile_params_never_panic() {}").is_err());
        assert!(check_hostile_param_keys("fn hostile_params_never_panic() { let keys = make_keys(); }").is_err());
    }

    #[test]
    fn growing_arrays_reject_lengths_and_allow_slices_short_tables_and_test_fixtures() {
        let entries = "    0,\n".repeat(11);
        let array = format!("const GROWING: [u8; 11] = [\n{entries}];");
        assert_eq!(array_violations(&array).unwrap(), ["GROWING"]);
        assert_eq!(array_violations(&array.replace("const", "static")).unwrap(), ["GROWING"]);
        assert_eq!(array_violations(&format!("const GENERATED: [u8; 11] = entries![\n{entries}];")).unwrap(), ["GENERATED"]);
        assert_eq!(array_violations(&format!("impl Catalog {{ {array} }}")).unwrap(), ["GROWING"]);
        assert!(array_violations(&array.replace("[u8; 11] = [", "&[u8] = &[ ")).unwrap().is_empty());
        assert!(array_violations(&format!("#[cfg(test)] mod tests {{ {array} }}")).unwrap().is_empty());
        assert!(array_violations(&format!("#![cfg(test)]\n{array}")).unwrap().is_empty());
        assert!(array_violations(&format!("#[cfg(all(test, unix))] mod tests {{ {array} }}")).unwrap().is_empty());
        assert_eq!(array_violations(&format!("#[cfg(not(test))] mod production {{ {array} }}")).unwrap(), ["GROWING"]);
        assert_eq!(array_violations(&format!("trait Catalog {{ {array} }}")).unwrap(), ["GROWING"]);
        assert!(array_violations(&format!("#[test] fn fixture() {{ {array} }}")).unwrap().is_empty());
        assert!(array_violations("const SHORT: [u8; 100] = [0; 100];").unwrap().is_empty());
        assert!(array_violations(&format!("const TEN: [u8; 10] = [\n{}];", "0,\n".repeat(10))).unwrap().is_empty());
        assert!(array_violations(&format!("const TEXT: &str = {array:?};")).unwrap().is_empty());
    }

    #[test]
    fn catalogs_are_sorted_one_per_line_and_a_repeated_id_keeps_its_last_message() {
        let text = "{\n  \"b\": \"B\",\n  \"a\": \"A\",\n  \"b\": \"B2\"\n}";
        assert_eq!(canonical(text).unwrap(), "{\n  \"a\": \"A\",\n  \"b\": \"B2\"\n}\n");
        assert!(canonical("[]").is_err());
        assert!(canonical("{\"a\": 1}").is_err());
    }

    #[test]
    fn messages_with_a_typed_stand_in_for_a_sign_are_found() {
        for (text, typed, sign) in [
            ("Import...", "...", "…"),
            ("Reading the file... {percent}%", "...", "…"),
            ("Các trục có dấu (+/-)", "+/-", "±"),
            ("Area: {area} mm2", "mm2", "mm²"),
            ("{volume}mm3.", "mm3", "mm³"),
            ("under 1000 g/cm3。", "cm3", "cm³"),
            ("-5 mm", "a hyphen as a minus", "−"),
            ("from -256 to 256", "a hyphen as a minus", "−"),
            ("(-12.5, 0)", "a hyphen as a minus", "−"),
            ("(0,-12.5)", "a hyphen as a minus", "−"),
            ("בין \u{200e}-90°\u{200e} ל-90°", "a hyphen as a minus", "−"),
            ("the sine is ≤ 1e-6", "a hyphen in an exponent", "10⁻⁶"),
        ] {
            assert_eq!(stand_ins(text), [(typed, sign)], "{text}");
        }
        assert_eq!(stand_ins("-5 to -1 mm2..."), [("a hyphen as a minus", "−"), ("mm2", "mm²"), ("...", "…")], "each once");
    }

    #[test]
    fn signs_threads_standards_ranges_names_and_code_pass() {
        for text in [
            "Import…",
            "from −256 to 256, ±0.1 mm, 5 mm², 7.85 g/cm³, ≤ 10⁻⁶",
            "M5, M5x0.5, 1/4-20 UNC",
            "Button head cap screw (ISO 7380-1), Pipe G (ISO 228-1), ASME Y14.5-2018",
            "color values in 0-255 gamma space",
            "a 3-2-1 datum",
            "מספר שלם בין −256 ל-256",
            "{design}-{body}",
            "{low} - {high} mm, Kreis - 3 Punkte",
            "Ctrl + - zooms out",
            "the plane between Welt-X und -Y",
            "part.mm2x, comm2",
            "Write `tag:...`, `-5 mm` or `1e-6`; `M5`-20",
        ] {
            assert!(stand_ins(text).is_empty(), "{text}: {:?}", stand_ins(text));
        }
    }
}
