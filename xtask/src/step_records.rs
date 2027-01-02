//! `cargo xtask step-records`: [`LIST`] says what SolidCraft does with each record type of STEP
//! AP242 when it reads a file, and this check keeps it true. It reads the non-test Rust of the STEP
//! reader ([`READER`]) and takes each record name written there as a string (`"ADVANCED_FACE"`) as
//! read, except where the code only leaves the record out ([`MENTIONS`]). It fails when
//!
//! - a record type is missing from the list or listed twice ([`RECORDS`] says how many there are,
//!   the list at the base which one is gone);
//! - a line says `used` and the reader does not name the record;
//! - the reader names a record and its line says something else;
//! - more lines say `silent` than at the base: `git merge-base HEAD REF` with `--base REF`, else the
//!   one [`find_base`] picks. On main itself that only warns. Without git history it is not judged.
//!   A line that was wrong before does not count where the list's head says so ([`corrected`]);
//! - such an entry has no reason, or its record is not `silent`.
//!
//! A name matched in part (`name.ends_with("REPRESENTATION")`) names no record.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};
use syn::visit::{self, Visit};

use crate::kernel_coupling::{Mode, find_base};
use crate::mesh_decisions::{module_files, relative, test_only, type_name};

pub const LIST: &str = "xtask/step-records.txt";

/// The record types of Editions 1 to 4 of the AP242 schema.
const RECORDS: usize = 2417;

/// The reader: the root file of each module tree.
const READER: &[&str] = &["crates/kernel-solidcore/src/step_in/mod.rs", "solidcore/crates/solidcore-step/src/lib.rs"];
/// The writer's modules in it, whose names are not read.
const WRITER: &[&str] = &["solidcore/crates/solidcore-step/src/write.rs", "solidcore/crates/solidcore-step/src/write/"];

/// Places in the reader that name records without bringing them in: `<file>:<item>` (the whole file
/// without an item), the records (all of the place's when empty), and why. A name anywhere else is read.
const MENTIONS: &[(&str, &[&str], &str)] = &[
    ("crates/kernel-solidcore/src/step_in/free_curves.rs", &[], "counts the curves the import leaves out, for its message"),
    (
        "crates/kernel-solidcore/src/step_in/mod.rs:Reader::find_colour",
        &[
            "curve_style",
            "curve_style_rendering",
            "point_style",
            "surface_style_boundary",
            "surface_style_control_grid",
            "surface_style_parameter_line",
            "surface_style_segmentation_curve",
            "surface_style_silhouette",
            "symbol_style",
            "text_style",
        ],
        "styles of something other than the surface, passed over",
    ),
    (
        "crates/kernel-solidcore/src/step_in/mod.rs:Reader::find_supplemental",
        &["constructive_geometry_representation"],
        "a body only it lists is left out, for the message; its planes, axes and points are lost without one",
    ),
    ("crates/kernel-solidcore/src/step_in/mod.rs:step_validate", &[], "checks the files SolidCraft writes"),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:Aspects::new",
        &["shape_aspect_deriving_relationship"],
        "finds what a centre is derived from; what sits on a centre is listed as not brought in",
    ),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:Aspects::follow",
        &["all_around_shape_aspect", "between_shape_aspect", "centre_of_symmetry"],
        "what sits on a centre, all around or between two ends is listed as not brought in",
    ),
    ("crates/kernel-solidcore/src/step_in/pmi.rs:Aspects::one_item", &["all_around_shape_aspect"], "words the message about an all around condition"),
    ("crates/kernel-solidcore/src/step_in/pmi.rs:read_ids", &["datum_target"], "reads the target number for the message"),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:is_datum_target",
        &["datum_target", "placed_datum_target_feature"],
        "datum targets are listed as not brought in",
    ),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:is_group",
        &["all_around_shape_aspect", "between_shape_aspect"],
        "tells a feature made of other features, for its members and for the message",
    ),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:is_dimension",
        &["angular_location", "angular_size", "directed_dimensional_location"],
        "finds dimensions to report, including kinds the reader cannot measure",
    ),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:dimension",
        &[
            "angular_location",
            "angular_size",
            "composite_group_shape_aspect",
            "dimensional_characteristic_representation",
            "dimensional_location",
            "dimensional_location_with_path",
            "dimensional_size",
            "dimensional_size_with_path",
            "directed_dimensional_location",
            "limits_and_fits",
            "plus_minus_tolerance",
            "tolerance_value",
        ],
        "dimensions are reported, but a size with a datum feature can still supply the datum",
    ),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:is_callout",
        &[
            "angular_dimension",
            "curve_dimension",
            "datum_feature_callout",
            "datum_target_callout",
            "diameter_dimension",
            "dimension_callout",
            "dimension_curve_directed_callout",
            "draughting_callout",
            "draughting_elements",
            "geometrical_tolerance_callout",
            "leader_directed_callout",
            "leader_directed_dimension",
            "linear_dimension",
            "ordinate_dimension",
            "projection_directed_callout",
            "radius_dimension",
            "structured_dimension_callout",
            "surface_condition_callout",
        ],
        "counts callouts that are only drawn",
    ),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:is_occurrence",
        &[],
        "finds drawn annotations, to count them at import and to show their text on request",
    ),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:notes_and_drawings",
        &[
            "draughting_model_item_association",
            "draughting_model_item_association_with_external_image_placement",
            "draughting_model_item_association_with_placeholder",
            "item_identified_representation_usage",
        ],
        "counts drawings and follows their links to avoid counting the same annotation twice",
    ),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:is_tolerance",
        &["modified_geometric_tolerance", "unequally_disposed_geometric_tolerance"],
        "finds unsupported tolerances for the import message",
    ),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:tolerance",
        &[
            "geometric_tolerance_with_defined_area_unit",
            "geometric_tolerance_with_defined_unit",
            "geometric_tolerance_with_maximum_tolerance",
            "unequally_disposed_geometric_tolerance",
        ],
        "reports a tolerance whose extra requirements cannot be kept",
    ),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:about_tolerances",
        &[
            "directed_tolerance_zone",
            "geometric_tolerance_relationship",
            "oriented_tolerance_zone",
            "tolerance_zone_definition",
            "tolerance_zone_with_datum",
        ],
        "identifies linked tolerances and special zones the import must report",
    ),
    (
        "crates/kernel-solidcore/src/step_in/pmi.rs:zone_definition",
        &[
            "non_uniform_zone_definition",
            "projected_zone_definition",
            "projected_zone_definition_with_offset",
            "runout_zone_definition",
            "tolerance_zone_definition",
        ],
        "names the reason a tolerance zone cannot be brought in",
    ),
    ("crates/kernel-solidcore/src/step_in/pmi/review.rs", &[], "shows the text of drawn annotations on request, and brings nothing into the design"),
    ("crates/kernel-solidcore/src/step_in/tasks.rs", &[], "lists work instructions, and what they refer to, in the import's reply only"),
    ("solidcore/crates/solidcore-step/src/read.rs:Reader::read_curve", &["offset_curve_3d"], "read, then refused as an edge's curve"),
    ("solidcore/crates/solidcore-step/src/topology.rs:map_edge", &["offset_curve_3d"], "the message that refuses it"),
];

/// What the reader does with a record type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    Used,
    Kept,
    Named,
    Helper,
    Silent,
}

impl State {
    const ALL: [(State, &str); 5] =
        [(State::Used, "used"), (State::Kept, "kept"), (State::Named, "named"), (State::Helper, "helper"), (State::Silent, "silent")];

    fn parse(word: &str) -> Option<State> {
        State::ALL.iter().find(|(_, w)| *w == word).map(|(s, _)| *s)
    }

    fn word(self) -> &'static str {
        State::ALL.iter().find(|(s, _)| *s == self).map_or("", |(_, w)| *w)
    }
}

/// A record name written as a string in the reader's code.
#[derive(Clone, Debug)]
struct Name {
    record: String,
    file: String,
    line: usize,
    /// The enclosing impl type, function and constant: `Reader::read_curve`.
    item: String,
}

pub fn run(root: &Path, args: &[&str]) -> Result<(), String> {
    let base_ref = match args[..] {
        [] => None,
        ["--base", r] => Some(r),
        _ => return Err(format!("step-records: unknown arguments {args:?}; usage: cargo xtask step-records [--base REF]")),
    };
    let text = std::fs::read_to_string(root.join(LIST)).map_err(|e| format!("{LIST}: {e}"))?;
    let on_main = std::env::var("GITHUB_REF").is_ok_and(|r| r == "refs/heads/main");
    let base = find_base(root, on_main, base_ref)?;
    let before = match &base {
        Some(base) => list_at(root, &base.rev)?,
        None => None,
    };
    let (list, mut errors) = parse(&text);
    errors.extend(miscounted(&list, before.as_ref(), RECORDS));
    let (corrected, malformed) = corrected(&text, &list);
    errors.extend(malformed);
    let names = reader_names(root)?;
    errors.extend(judge(&list, &names, MENTIONS));
    if let (Some(base), Some(before)) = (&base, &before)
        && let Some(e) = newly_silent(&list, before, &corrected)
    {
        match base.mode {
            Mode::Gate => errors.push(e),
            Mode::Warn => println!("step-records: warning (main, not a failure): {e}"),
        }
    }
    if !errors.is_empty() {
        return Err(format!("{LIST}:\n  - {}", errors.join("\n  - ")));
    }
    let counts: Vec<String> = State::ALL.iter().map(|(s, w)| format!("{} {w}", list.values().filter(|x| *x == s).count())).collect();
    println!("step-records: {} record types of AP242: {}", list.len(), counts.join(", "));
    if before.is_none() {
        println!("step-records: no earlier list to compare with, so `silent` lines are not judged");
    }
    Ok(())
}

/// The list at commit `rev`, `None` where it has none. One that is there and can't be read, as in a clone
/// without old files, is an error: without it nothing would be compared.
fn list_at(root: &Path, rev: &str) -> Result<Option<BTreeMap<String, State>>, String> {
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(root).args(args).output();
        let out = out.map_err(|e| format!("step-records: git {}: {e}", args.join(" ")))?;
        if !out.status.success() {
            return Err(format!("step-records: git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    if git(&["ls-tree", "--name-only", "--full-tree", rev, "--", LIST])?.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(parse(&git(&["show", &format!("{rev}:{LIST}")])?).0))
}

/// The list's records with their states, and what is wrong with its lines.
fn parse(text: &str) -> (BTreeMap<String, State>, Vec<String>) {
    let mut list = BTreeMap::new();
    let mut errors = Vec::new();
    let mut last = "";
    for (n, line) in text.lines().enumerate().filter(|(_, l)| !l.is_empty() && !l.starts_with('#')) {
        let at = n + 1;
        let mut words = line.splitn(4, ' ');
        let (Some(record), Some(state), Some(editions), Some(_area)) = (words.next(), words.next(), words.next(), words.next()) else {
            errors.push(format!("line {at}: `{line}` is not `<record type> <state> <first edition>-<last edition> <area>`"));
            continue;
        };
        if !editions.split_once('-').is_some_and(|(a, b)| matches!((a.parse::<u8>(), b.parse::<u8>()), (Ok(a), Ok(b)) if 1 <= a && a <= b && b <= 4))
        {
            errors.push(format!("line {at}: `{record}`: `{editions}` is not `<first edition>-<last edition>`, from 1 to 4"));
        }
        let Some(state) = State::parse(state) else {
            errors.push(format!("line {at}: `{record}`: `{state}` is not a state (used, kept, named, helper, silent)"));
            continue;
        };
        if list.insert(record.to_owned(), state).is_some() {
            errors.push(format!("line {at}: `{record}` is listed twice"));
        } else if record < last {
            errors.push(format!("line {at}: `{record}` is out of order: it sorts before `{last}`"));
        }
        last = record;
    }
    (list, errors)
}

/// The records whose line said `named` or `helper` by mistake and says `silent` now, by the head's
/// `# corrected: <record type>: <why>`, and what is wrong with those entries. The reader loses no more
/// than before, so they are not newly silent.
fn corrected<'a>(text: &'a str, list: &BTreeMap<String, State>) -> (BTreeSet<&'a str>, Vec<String>) {
    let (mut records, mut errors) = (BTreeSet::new(), Vec::new());
    for (n, line) in text.lines().enumerate() {
        let Some(entry) = line.strip_prefix("# corrected:") else { continue };
        match entry.split_once(':').map(|(record, why)| (record.trim(), why.trim())) {
            Some((record, why)) if !why.is_empty() && list.get(record) == Some(&State::Silent) => {
                records.insert(record);
            }
            _ => errors.push(format!("line {}: `{line}` is not `# corrected: <record type>: <why>` for a record that is `silent`", n + 1)),
        }
    }
    (records, errors)
}

/// The record types the list lacks or has too many: by name against the list at the base, else how many.
fn miscounted(list: &BTreeMap<String, State>, before: Option<&BTreeMap<String, State>>, records: usize) -> Vec<String> {
    let not_in = |a: &BTreeMap<String, State>, b: &BTreeMap<String, State>| a.keys().filter(|r| !b.contains_key(*r)).cloned().collect::<Vec<_>>();
    let mut errors: Vec<String> = before.map(|b| not_in(b, list)).unwrap_or_default().iter().map(|r| format!("`{r}` has no line any more")).collect();
    if list.len() > records {
        errors.extend(before.map(|b| not_in(list, b)).unwrap_or_default().iter().map(|r| format!("`{r}` is new, and AP242 has no such record type")));
    }
    if errors.is_empty() && list.len() != records {
        errors.push(format!("{} record types are listed; Editions 1 to 4 have {records}", list.len()));
    }
    errors
}

/// Where the list and the reader's code disagree.
fn judge(list: &BTreeMap<String, State>, names: &[Name], mentions: &[(&str, &[&str], &str)]) -> Vec<String> {
    let mut errors = Vec::new();
    let mut found = BTreeSet::new();
    let mut read: BTreeMap<&str, &Name> = BTreeMap::new();
    for name in names.iter().filter(|n| list.contains_key(&n.record)) {
        let mut mentioned = false;
        for (k, (place, records, _)) in mentions.iter().enumerate() {
            if is_at(name, place) && (records.is_empty() || records.contains(&name.record.as_str())) {
                mentioned = true;
                found.insert((k, name.record.as_str()));
            }
        }
        if !mentioned {
            read.entry(&name.record).or_insert(name);
        }
    }
    for (record, state) in list {
        match (read.get(record.as_str()), state) {
            (Some(_), State::Used) => {}
            (Some(n), _) => errors.push(format!(
                "`{record}` is `{}`, but the reader names it ({}:{}): say `used`, or add the place to MENTIONS in \
                 xtask/src/step_records.rs if it only leaves the record out",
                state.word(),
                n.file,
                n.line
            )),
            (None, State::Used) => errors.push(format!("`{record}` is `used`, but the reader doesn't name it: say what happens to it now")),
            (None, _) => {}
        }
    }
    for (k, (place, records, _)) in mentions.iter().enumerate() {
        let stale: Vec<&str> = records.iter().copied().filter(|r| !found.contains(&(k, *r))).collect();
        if !stale.is_empty() || !found.iter().any(|(at, _)| *at == k) {
            errors.push(format!(
                "{place} doesn't name {} any more: update MENTIONS in xtask/src/step_records.rs",
                if stale.is_empty() { "a record".to_owned() } else { stale.join(", ") }
            ));
        }
    }
    errors
}

/// Whether `name` is in `place`, a file or a `<file>:<item>`.
fn is_at(name: &Name, place: &str) -> bool {
    match place.split_once(':') {
        None => name.file == place,
        Some((file, item)) => name.file == file && name.item.strip_prefix(item).is_some_and(|rest| rest.is_empty() || rest.starts_with("::")),
    }
}

/// Says which records became `silent` when more are than `before`, those of `corrected` aside.
fn newly_silent(list: &BTreeMap<String, State>, before: &BTreeMap<String, State>, corrected: &BTreeSet<&str>) -> Option<String> {
    let was_wrong = |r: &str| matches!(before.get(r), Some(State::Named | State::Helper)) && corrected.contains(r);
    let silent: Vec<&str> = list.iter().filter(|(r, s)| **s == State::Silent && !was_wrong(r)).map(|(r, _)| r.as_str()).collect();
    let (now, then) = (silent.len(), before.values().filter(|s| **s == State::Silent).count());
    if now <= then {
        return None;
    }
    let new: Vec<String> = silent.iter().filter(|r| before.get(**r) != Some(&State::Silent)).map(|r| format!("`{r}`")).collect();
    Some(format!(
        "{now} record types are `silent`, {then} before, and the number may only fall. New: {}. If the line was wrong before, say so \
         in the list's head: `# corrected: <record type>: <why>`",
        new.join(", ")
    ))
}

/// Every record name in the reader's non-test code.
fn reader_names(root: &Path) -> Result<Vec<Name>, String> {
    let mut files: Vec<PathBuf> = Vec::new();
    for tree in READER {
        module_files(&root.join(tree), true, &mut files)?;
    }
    let mut names = Vec::new();
    for path in files {
        let file = relative(root, &path);
        if WRITER.iter().any(|w| file == *w || (w.ends_with('/') && file.starts_with(w))) {
            continue;
        }
        let source = std::fs::read_to_string(&path).map_err(|e| format!("{file}: {e}"))?;
        names.extend(names_in(&file, &source)?);
    }
    Ok(names)
}

fn names_in(file: &str, source: &str) -> Result<Vec<Name>, String> {
    let ast = syn::parse_file(source).map_err(|e| format!("{file}: cannot parse Rust source: {e}"))?;
    let mut finder = Finder { file, scope: Vec::new(), names: Vec::new() };
    finder.visit_file(&ast);
    Ok(finder.names)
}

/// The string methods that match a part of a name.
const PARTS: [&str; 3] = ["starts_with", "ends_with", "contains"];

struct Finder<'a> {
    file: &'a str,
    /// The enclosing inline modules, impl type, functions and constants, outermost first.
    scope: Vec<String>,
    names: Vec<Name>,
}

impl Finder<'_> {
    fn literal(&mut self, s: &syn::LitStr) {
        let value = s.value();
        if value.starts_with(|c: char| c.is_ascii_uppercase()) && value.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
            self.names.push(Name {
                record: value.to_ascii_lowercase(),
                file: self.file.to_owned(),
                line: s.span().start().line,
                item: self.scope.join("::"),
            });
        }
    }

    fn scoped(&mut self, name: String, f: impl FnOnce(&mut Self)) {
        self.scope.push(name);
        f(self);
        self.scope.pop();
    }

    /// Macro arguments are tokens, not expressions: `matches!(e.name(), "PLANE" | "SPHERICAL_SURFACE")`.
    fn tokens(&mut self, tokens: TokenStream) {
        let mut part = false;
        for t in tokens {
            match t {
                TokenTree::Group(g) if part && is_string(&g.stream()) => {}
                TokenTree::Group(g) => self.tokens(g.stream()),
                TokenTree::Literal(l) => {
                    if let syn::Lit::Str(s) = syn::Lit::new(l) {
                        self.literal(&s);
                    }
                }
                TokenTree::Ident(i) => {
                    part = PARTS.contains(&i.to_string().as_str());
                    continue;
                }
                TokenTree::Punct(_) => {}
            }
            part = false;
        }
    }
}

/// Whether `tokens` is one string literal.
fn is_string(tokens: &TokenStream) -> bool {
    syn::parse2::<syn::LitStr>(tokens.clone()).is_ok()
}

impl<'ast> Visit<'ast> for Finder<'_> {
    fn visit_item_mod(&mut self, i: &'ast syn::ItemMod) {
        if !test_only(&i.attrs) {
            self.scoped(i.ident.to_string(), |s| visit::visit_item_mod(s, i));
        }
    }
    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        if !test_only(&i.attrs) {
            self.scoped(type_name(&i.self_ty), |s| visit::visit_item_impl(s, i));
        }
    }
    fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
        if !test_only(&i.attrs) {
            self.scoped(i.sig.ident.to_string(), |s| visit::visit_item_fn(s, i));
        }
    }
    fn visit_impl_item_fn(&mut self, i: &'ast syn::ImplItemFn) {
        if !test_only(&i.attrs) {
            self.scoped(i.sig.ident.to_string(), |s| visit::visit_impl_item_fn(s, i));
        }
    }
    fn visit_item_const(&mut self, i: &'ast syn::ItemConst) {
        if !test_only(&i.attrs) {
            self.scoped(i.ident.to_string(), |s| visit::visit_item_const(s, i));
        }
    }
    fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
        let part = PARTS.contains(&m.method.to_string().as_str());
        if part && matches!(m.args.first(), Some(syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(_), .. }))) {
            self.visit_expr(&m.receiver);
        } else {
            visit::visit_expr_method_call(self, m);
        }
    }
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        self.tokens(m.tokens.clone());
    }
    fn visit_lit_str(&mut self, s: &'ast syn::LitStr) {
        self.literal(s);
    }
    /// Doc comments and `#[path = ".."]` name nothing.
    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINES: &str = "# a comment\nadvanced_face used 1-4 exact shape\nblock silent 1-4 constructed solids\ndirection helper 1-4 curves and surfaces\nplane used 1-4 curves and surfaces\n";
    const CODE: &str = r#"
        impl Reader {
            /// Reads a "BLOCK".
            fn read(&self, e: &Entity) -> bool {
                match e.name() { "ADVANCED_FACE" => true, _ => matches!(e.name(), "PLANE" | "PLANE_SURF") }
            }
        }
        #[cfg(test)]
        mod tests { const T: &str = "BLOCK"; }
    "#;

    fn list(text: &str) -> BTreeMap<String, State> {
        let (list, errors) = parse(text);
        assert_eq!(errors, Vec::<String>::new());
        list
    }

    fn judged(lines: &str, code: &str, mentions: &[(&str, &[&str], &str)]) -> Vec<String> {
        judge(&list(lines), &names_in("reader.rs", code).unwrap(), mentions)
    }

    #[test]
    fn a_list_that_matches_the_reader_passes() {
        assert_eq!(judged(LINES, CODE, &[]), Vec::<String>::new());
        assert_eq!(miscounted(&list(LINES), None, 4), Vec::<String>::new());
    }

    #[test]
    fn a_missing_line_fails_and_is_named() {
        let short = list(&LINES.replace("block silent 1-4 constructed solids\n", ""));
        assert_eq!(miscounted(&short, Some(&list(LINES)), 4), ["`block` has no line any more"]);
        // Without an earlier list only the number tells.
        assert_eq!(miscounted(&short, None, 4), ["3 record types are listed; Editions 1 to 4 have 4"]);
        let long = list(&format!("{LINES}plane_of_mine silent 1-4 curves and surfaces\n"));
        assert_eq!(miscounted(&long, Some(&list(LINES)), 4), ["`plane_of_mine` is new, and AP242 has no such record type"]);
    }

    #[test]
    fn a_line_twice_out_of_order_or_malformed_fails_and_is_named() {
        let errors = |text: &str| parse(text).1.join("; ");
        assert_eq!(errors("plane used 1-4 x\nplane used 1-4 x"), "line 2: `plane` is listed twice");
        assert_eq!(errors("plane used 1-4 x\nblock used 1-4 x"), "line 2: `block` is out of order: it sorts before `plane`");
        assert!(errors("plane read 1-4 x").contains("`plane`: `read` is not a state"));
        assert!(errors("plane used 4-1 x").contains("`plane`: `4-1` is not"));
        assert!(errors("plane used 1-5 x").contains("`plane`: `1-5` is not `<first edition>-<last edition>`, from 1 to 4"));
        assert!(errors("plane used 1-4").contains("`plane used 1-4` is not"));
    }

    #[test]
    fn a_used_record_the_reader_does_not_name_fails() {
        let e = judged(LINES, &CODE.replace("\"PLANE\" | ", ""), &[]);
        assert_eq!(e, ["`plane` is `used`, but the reader doesn't name it: say what happens to it now"]);
    }

    #[test]
    fn a_record_the_reader_names_with_another_state_fails() {
        for state in ["kept", "named", "helper", "silent"] {
            let e = judged(&LINES.replace("plane used", &format!("plane {state}")), CODE, &[]);
            assert_eq!(e.len(), 1, "{e:?}");
            assert!(e[0].starts_with(&format!("`plane` is `{state}`, but the reader names it (reader.rs:5)")), "{e:?}");
        }
    }

    #[test]
    fn part_of_a_name_names_no_record() {
        let code = r#"fn f(n: &str) -> bool { n.ends_with("BLOCK") || matches!(n, x if x.starts_with("BLOCK") || x.contains("BLOCK")) }"#;
        assert!(names_in("reader.rs", code).unwrap().is_empty());
        // A list's `contains` still reads the list.
        assert_eq!(names_in("reader.rs", r#"fn f(n: &str) -> bool { ["BLOCK"].contains(&n) }"#).unwrap().len(), 1);
    }

    #[test]
    fn a_mention_is_not_read_and_must_stay_true() {
        let code = format!("{CODE}\nfn checks(n: &str) -> bool {{ const ROOTS: &[&str] = &[\"BLOCK\"]; ROOTS.contains(&n) }}");
        assert_eq!(judged(LINES, &code, &[("reader.rs:checks", &[], "why")]), Vec::<String>::new());
        assert_eq!(judged(LINES, &code, &[("reader.rs:checks", &["block"], "why")]), Vec::<String>::new());
        // Only that place: `check` is another function, and a mention elsewhere is read.
        assert!(judged(LINES, &code, &[("reader.rs:check", &[], "why")]).iter().any(|e| e.starts_with("`block` is `silent`")));
        let e = judged(LINES, CODE, &[("reader.rs:checks", &["block"], "why")]);
        assert_eq!(e, ["reader.rs:checks doesn't name block any more: update MENTIONS in xtask/src/step_records.rs"]);
    }

    #[test]
    fn more_silent_records_fail_and_are_named() {
        let (before, more) = (list(LINES), list(&LINES.replace("direction helper", "direction silent")));
        assert_eq!(newly_silent(&before, &before, &BTreeSet::new()), None);
        assert_eq!(newly_silent(&before, &more, &BTreeSet::new()), None, "fewer may land");
        let e = newly_silent(&more, &before, &BTreeSet::new()).unwrap();
        assert!(e.starts_with("2 record types are `silent`, 1 before, and the number may only fall. New: `direction`."), "{e}");
    }

    /// A line that was wrong can be put right, by name and with a reason: another record is still
    /// counted, and so is one that was read before.
    #[test]
    fn a_corrected_line_does_not_count_as_newly_silent() {
        let before = list(LINES);
        let judged = |change: [&str; 2], entry: &str| {
            let text = format!("{entry}\n{}", LINES.replace(change[0], change[1]));
            let now = list(&text);
            let (records, errors) = corrected(&text, &now);
            (newly_silent(&now, &before, &records), errors.len())
        };
        let direction = ["direction helper", "direction silent"];
        assert_eq!(judged(direction, "# corrected: direction: nothing uses it"), (None, 0));
        let (e, errors) = judged(direction, "# corrected: block: was silent already");
        assert!(e.unwrap().contains("New: `direction`.") && errors == 0);
        let (e, _) = judged(["plane used", "plane silent"], "# corrected: plane: no longer read");
        assert!(e.unwrap().contains("New: `plane`."));
        // No reason, no such record, and one that is not silent.
        for entry in ["# corrected: direction:", "# corrected: direction", "# corrected: directions: why", "# corrected: plane: why"] {
            let (e, errors) = judged(direction, entry);
            assert!(e.is_some() && errors == 1, "{entry}");
        }
    }

    /// A commit from before the list has none, which is no error. A list git names and can't read is
    /// one, as in a clone without the old files, and so is a commit git doesn't have.
    #[test]
    fn an_earlier_list_git_cannot_read_is_an_error() {
        let dir = std::env::temp_dir().join(format!("sc-step-records-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("xtask")).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "before the list"]);
        std::fs::write(dir.join(LIST), LINES).unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "the list"]);
        assert_eq!(list_at(&dir, "HEAD~1"), Ok(None));
        assert_eq!(list_at(&dir, "HEAD"), Ok(Some(list(LINES))));
        let e = list_at(&dir, "no-such-commit").unwrap_err();
        assert!(e.contains("ls-tree") && e.contains("no-such-commit"), "{e}");
        let blob = git(&["rev-parse", &format!("HEAD:{LIST}")]);
        std::fs::remove_file(dir.join(".git/objects").join(&blob[..2]).join(&blob[2..])).unwrap();
        let e = list_at(&dir, "HEAD").unwrap_err();
        assert!(e.contains("git show"), "{e}");
        assert_eq!(list_at(&dir, "HEAD~1"), Ok(None));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Run the same check as the command, including the comparison of silent records with the base.
    #[test]
    fn this_tree_passes() {
        run(&crate::root(), &[]).unwrap();
    }
}
