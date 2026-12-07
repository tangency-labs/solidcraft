//! [`BodyCreators`] (#28135): resolving the material of many bodies (painting a model for
//! export, listing the looks bodies show, a component's appearance chain) indexes the timeline
//! once, rather than searching it again for each body and each seed the body was copied from.
//! The old search is kept here as the reference: the index must find what it found, the same
//! feature and the same slot, so every body resolves to the same seed and the same material.

use std::cell::Cell;

use super::*;

/// Work counted on this thread: body names the timeline search compared, body names put in an
/// index, and indexes built.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Counts {
    pub compared: usize,
    pub indexed: usize,
    pub indexes: usize,
}

thread_local! {
    static COUNTS: Cell<Counts> = const { Cell::new(Counts { compared: 0, indexed: 0, indexes: 0 }) };
}

pub(super) fn count(f: impl FnOnce(&mut Counts)) {
    COUNTS.with(|c| {
        let mut counts = c.get();
        f(&mut counts);
        c.set(counts);
    });
}

fn take() -> Counts {
    COUNTS.with(|c| c.replace(Counts::default()))
}

// ---------------------------------------------------------------------------------------------
// The old implementation, as it was before #28135, counting the body names it compares.
// ---------------------------------------------------------------------------------------------

fn old_copy_material_sources<'a>(doc: &'a Document, body: &str, compared: &mut usize) -> CopyMaterialSources<'a> {
    if body.is_empty() {
        return CopyMaterialSources::None;
    }
    let limit = doc.marker.unwrap_or(doc.features.len()).min(doc.features.len());
    for f in doc.features[..limit].iter().rev() {
        if f.suppressed {
            continue;
        }
        let Some(idx) = f.body_names.iter().position(|n| {
            *compared += 1;
            n == body
        }) else {
            continue;
        };
        let sources = match &f.kind {
            FeatureKind::Pattern { bodies, components, occurrences, join, .. }
                if !bodies.is_empty() && components.is_empty() && occurrences.is_empty() =>
            {
                if bodies.len() == 1 {
                    (bodies[0].0.as_str() != body).then_some(CopyMaterialSources::Single(bodies[0].0.as_str()))
                } else if *join {
                    (!bodies.iter().any(|b| b.0.as_str() == body)).then_some(CopyMaterialSources::Unanimous(bodies.as_slice()))
                } else if f.body_names.len().is_multiple_of(bodies.len()) {
                    let per = f.body_names.len() / bodies.len();
                    bodies.get(idx / per).map(|b| b.0.as_str()).filter(|s| *s != body).map(CopyMaterialSources::Single)
                } else {
                    None
                }
            }
            FeatureKind::Mirror { bodies, combine, .. } if !bodies.is_empty() => {
                if !*combine {
                    bodies.get(idx).map(|b| b.0.as_str()).filter(|s| *s != body).map(CopyMaterialSources::Single)
                } else if bodies.len() == 1 {
                    (bodies[0].0.as_str() != body).then_some(CopyMaterialSources::Single(bodies[0].0.as_str()))
                } else {
                    (!bodies.iter().any(|b| b.0.as_str() == body)).then_some(CopyMaterialSources::Unanimous(bodies.as_slice()))
                }
            }
            FeatureKind::Move { bodies, copy: true, .. } if !bodies.is_empty() => {
                bodies.get(idx).map(|b| b.0.as_str()).filter(|s| *s != body).map(CopyMaterialSources::Single)
            }
            _ => None,
        };
        return sources.unwrap_or(CopyMaterialSources::None);
    }
    CopyMaterialSources::None
}

fn old_resolved_body_material<'a>(doc: &'a Document, body: &str, compared: &mut usize) -> Option<&'a str> {
    if let Some(m) = doc.materials.get(body) {
        return Some(m.as_str());
    }
    let mut visited: Vec<&str> = Vec::new();
    let mut budget = doc.features.len().saturating_mul(8).max(64);
    old_resolved_inherited_material(doc, body, body, &mut visited, &mut budget, compared)
}

fn old_resolved_inherited_material<'a>(
    doc: &'a Document,
    current: &str,
    root: &str,
    visited: &mut Vec<&'a str>,
    budget: &mut usize,
    compared: &mut usize,
) -> Option<&'a str> {
    if *budget == 0 || visited.len() >= doc.features.len() {
        return None;
    }
    *budget -= 1;
    match old_copy_material_sources(doc, current, compared) {
        CopyMaterialSources::None => None,
        CopyMaterialSources::Single(seed) => old_resolve_seed_material(doc, seed, root, visited, budget, compared),
        CopyMaterialSources::Unanimous(seeds) => {
            let mut unanimous: Option<&'a str> = None;
            for seed in seeds {
                let mat = old_resolve_seed_material(doc, seed.0.as_str(), root, visited, budget, compared)?;
                match unanimous {
                    None => unanimous = Some(mat),
                    Some(first) if !mat.eq_ignore_ascii_case(first) => return None,
                    Some(_) => {}
                }
            }
            unanimous
        }
    }
}

fn old_resolve_seed_material<'a>(
    doc: &'a Document,
    seed: &'a str,
    root: &str,
    visited: &mut Vec<&'a str>,
    budget: &mut usize,
    compared: &mut usize,
) -> Option<&'a str> {
    if seed == root || visited.contains(&seed) {
        return None;
    }
    if let Some(m) = doc.materials.get(seed) {
        return Some(m.as_str());
    }
    visited.push(seed);
    let result = old_resolved_inherited_material(doc, seed, root, visited, budget, compared);
    visited.pop();
    result
}

// ---------------------------------------------------------------------------------------------
// Designs.
// ---------------------------------------------------------------------------------------------

/// What a lookup returned, down to the slice it points into: the kind, the address and the
/// length. Two lookups agree only when they name the very same seed slot of the same feature.
fn key(sources: CopyMaterialSources<'_>) -> (u8, usize, usize) {
    match sources {
        CopyMaterialSources::None => (0, 0, 0),
        CopyMaterialSources::Single(seed) => (1, seed.as_ptr() as usize, seed.len()),
        CopyMaterialSources::Unanimous(seeds) => (2, seeds.as_ptr() as usize, seeds.len()),
    }
}

/// A resolved material, with where it is stored (the same entry of `materials`).
fn material_key(material: Option<&str>) -> Option<(usize, String)> {
    material.map(|m| (m.as_ptr() as usize, m.to_string()))
}

fn seeds(names: &[&str]) -> Vec<BodyName> {
    names.iter().map(|n| BodyName((*n).to_string())).collect()
}

fn pattern(bodies: Vec<BodyName>, join: bool, components: Vec<u64>) -> FeatureKind {
    FeatureKind::Pattern {
        body_name_template: None,
        body_name_start: None,
        features: Vec::new(),
        pattern: PatternKind::Rectangular {
            reference1: None,
            reference2: None,
            skip: Vec::new(),
            skip_members: Vec::new(),
            dir1: Dir(Vec3::X),
            count1: "2".into(),
            spacing1: "20 mm".into(),
            dir2: None,
            count2: None,
            spacing2: None,
            alignment: Default::default(),
            alignment2: Default::default(),
            reversed: false,
            reversed2: false,
            distance1: Default::default(),
            distance2: Default::default(),
            extent1: None,
            extent2: None,
            copy_at_end1: false,
            copy_at_end2: false,
            spacing_list1: Vec::new(),
            spacing_list2: Vec::new(),
        },
        bodies,
        placements: Vec::new(),
        components,
        occurrences: Vec::new(),
        join,
    }
}

fn mirror(bodies: Vec<BodyName>, combine: bool) -> FeatureKind {
    FeatureKind::Mirror { features: Vec::new(), plane: PlaneRef::Origin { name: "YZ".into() }, bodies, combine, placements: Vec::new() }
}

fn moved(bodies: Vec<BodyName>, copy: bool) -> FeatureKind {
    FeatureKind::Move {
        bodies,
        translate: ["0".into(), "0".into(), "0".into()],
        rotate_axis: None,
        rotate_about: None,
        origin: None,
        angle: None,
        copy,
        carry: Vec::new(),
        leave: Vec::new(),
        copy_frames: Vec::new(),
    }
}

/// A feature to clone: features here are put in the timeline as they are, not added through
/// `add_feature`, so they can name any bodies.
fn template() -> Feature {
    let mut doc = Document::new("template");
    doc.add_feature(mirror(Vec::new(), false), None).unwrap();
    doc.features[0].clone()
}

fn feature(template: &Feature, id: u64, kind: FeatureKind, names: &[&str]) -> Feature {
    let mut f = template.clone();
    f.id = id;
    f.kind = kind;
    f.suppressed = false;
    f.body_names = names.iter().map(|n| (*n).to_string()).collect();
    f
}

fn design(features: Vec<Feature>) -> Document {
    let mut doc = Document::new("lineage");
    doc.features = features;
    doc
}

/// A small xorshift generator: the designs are the same on every run.
struct Rng(u64);

impl Rng {
    fn step(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number in `0..n` (`n` > 0).
    fn below(&mut self, n: usize) -> usize {
        (self.step() % n as u64) as usize
    }
}

const POOL: [&str; 10] = ["B0", "B1", "B2", "B3", "B4", "B5", "B6", "B7", "B8", "B9"];

/// A name from a small pool, so features share, repeat and copy onto their own seeds; now and
/// then the empty name.
fn pick(rng: &mut Rng) -> &'static str {
    if rng.below(20) == 0 { "" } else { POOL[rng.below(POOL.len())] }
}

fn random_design(rng: &mut Rng, template: &Feature) -> Document {
    let count = rng.below(26);
    let mut features = Vec::new();
    for id in 1..=count as u64 {
        let bodies: Vec<&str> = (0..rng.below(4)).map(|_| pick(rng)).collect();
        let kind = match rng.below(3) {
            0 => {
                let components = if rng.below(6) == 0 { vec![7] } else { Vec::new() };
                pattern(seeds(&bodies), rng.below(2) == 0, components)
            }
            1 => mirror(seeds(&bodies), rng.below(2) == 0),
            _ => moved(seeds(&bodies), rng.below(4) != 0),
        };
        let names: Vec<&str> = (0..rng.below(7)).map(|_| pick(rng)).collect();
        let mut f = feature(template, id, kind, &names);
        f.suppressed = rng.below(5) == 0;
        features.push(f);
    }
    let mut doc = design(features);
    if rng.below(4) == 0 {
        doc.marker = Some(rng.below(count + 3));
    }
    for name in POOL {
        if rng.below(3) == 0 {
            let material = ["Steel", "STEEL", "Brass", DEFAULT_MATERIAL, "Unobtainium"][rng.below(5)];
            doc.materials.insert(name.to_string(), material.to_string());
        }
    }
    doc
}

/// Every lookup the old search answers, the search and the index answer the same way, down to
/// the seed slot and the stored material; one index serves all the lookups of a design.
fn assert_parity(doc: &Document, what: &str) {
    let indexed = BodyCreators::indexed(doc);
    for body in POOL.iter().copied().chain(["", "Missing", "b0", "B0 "]) {
        let mut compared = 0;
        let old = key(old_copy_material_sources(doc, body, &mut compared));
        assert_eq!(key(BodyCreators::search(doc).copy_material_sources(body)), old, "{what}: search, `{body}`");
        assert_eq!(key(indexed.copy_material_sources(body)), old, "{what}: index, `{body}`");

        let old_seed = match old_copy_material_sources(doc, body, &mut compared) {
            CopyMaterialSources::Single(seed) => Some(seed),
            CopyMaterialSources::None | CopyMaterialSources::Unanimous(_) => None,
        };
        assert_eq!(doc.copy_seed_body(body).map(str::as_ptr), old_seed.map(str::as_ptr), "{what}: seed of `{body}`");
        assert_eq!(doc.has_copy_material_lineage(body), old.0 != 0, "{what}: lineage of `{body}`");

        let old_material = material_key(old_resolved_body_material(doc, body, &mut compared));
        assert_eq!(material_key(doc.resolved_body_material(body)), old_material, "{what}: material of `{body}`");
        assert_eq!(material_key(doc.resolved_body_material_with(body, &indexed)), old_material, "{what}: indexed material of `{body}`");
    }
}

#[test]
fn index_finds_what_the_search_found_on_random_designs() {
    let template = template();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for case in 0..600 {
        let doc = random_design(&mut rng, &template);
        assert_parity(&doc, &format!("case {case}"));
    }
}

/// A name twice in one feature resolves by its first slot: here the first seed, where the
/// second slot would give the second.
#[test]
fn a_name_twice_in_a_feature_keeps_its_first_slot() {
    let template = template();
    let doc = design(vec![feature(&template, 1, pattern(seeds(&["A", "B"]), false, Vec::new()), &["C", "C"])]);
    assert_eq!(doc.copy_seed_body("C"), Some("A"));
    assert_eq!(BodyCreators::indexed(&doc).find("C").map(|(_, slot)| slot), Some(0));
    assert_parity(&doc, "twice");
}

/// The last active feature naming a body decides, even when it copies nothing: an earlier copy
/// of the body is not looked at. A suppressed feature, or one after the marker, is skipped.
#[test]
fn the_last_active_feature_naming_a_body_decides() {
    let template = template();
    let copy = feature(&template, 1, moved(seeds(&["Seed"]), true), &["Body"]);
    let plain = feature(&template, 2, moved(seeds(&["Other"]), false), &["Body"]);
    let mut doc = design(vec![copy, plain]);
    doc.materials.insert("Seed".into(), "Steel".into());
    assert_eq!(doc.copy_seed_body("Body"), None, "the later move copies nothing");
    assert_eq!(doc.resolved_body_material_with("Body", &BodyCreators::indexed(&doc)), None);
    assert_parity(&doc, "later plain move");

    doc.features[1].suppressed = true;
    assert_eq!(doc.resolved_body_material_with("Body", &BodyCreators::indexed(&doc)), Some("Steel"));
    assert_parity(&doc, "suppressed");

    doc.features[1].suppressed = false;
    doc.marker = Some(1);
    assert_eq!(doc.resolved_body_material_with("Body", &BodyCreators::indexed(&doc)), Some("Steel"));
    assert_parity(&doc, "marker");

    for marker in [0, 2, 3, usize::MAX] {
        doc.marker = Some(marker);
        assert_parity(&doc, &format!("marker {marker}"));
    }
}

/// The empty name has no lineage, even where a feature lists it; a body copied onto itself, a
/// cycle of copies and seeds that disagree resolve to nothing, as before.
#[test]
fn empty_names_cycles_and_disagreeing_seeds_resolve_as_before() {
    let template = template();
    let mut doc = design(vec![
        feature(&template, 1, moved(seeds(&[""]), true), &[""]),
        feature(&template, 2, mirror(seeds(&["A"]), false), &["A"]),
        feature(&template, 3, moved(seeds(&["Q"]), true), &["P"]),
        feature(&template, 4, moved(seeds(&["P"]), true), &["Q"]),
        feature(&template, 5, pattern(seeds(&["X", "Y"]), true, Vec::new()), &["XY"]),
    ]);
    doc.materials.insert("X".into(), "Steel".into());
    doc.materials.insert("Y".into(), "Brass".into());
    for body in ["", "A", "P", "Q", "XY"] {
        assert_eq!(doc.resolved_body_material_with(body, &BodyCreators::indexed(&doc)), None, "{body}");
    }
    assert_parity(&doc, "edge cases");

    doc.materials.insert("Y".into(), "steel".into());
    assert_eq!(doc.resolved_body_material_with("XY", &BodyCreators::indexed(&doc)), Some("Steel"));
    assert_parity(&doc, "agreeing seeds");
}

/// A long chain of copies, each from the one before, resolves through every link as before.
#[test]
fn a_long_chain_of_copies_resolves_as_before() {
    let (doc, bodies) = chain(150);
    assert_eq!(doc.resolved_body_material("C150"), Some("Brass"));
    let indexed = BodyCreators::indexed(&doc);
    for body in &bodies {
        let mut compared = 0;
        let old = material_key(old_resolved_body_material(&doc, body, &mut compared));
        assert_eq!(material_key(doc.resolved_body_material_with(body, &indexed)), old, "{body}");
    }
}

// ---------------------------------------------------------------------------------------------
// Counts.
// ---------------------------------------------------------------------------------------------

/// A seed with a material and a pattern of `copies` copies of it, which have none of their own.
fn patterned(copies: usize) -> (Document, Vec<String>) {
    let template = template();
    let names: Vec<String> = (2..copies + 2).map(|i| format!("Seed ({i})")).collect();
    let copy_names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut doc = design(vec![
        feature(&template, 1, moved(Vec::new(), false), &["Seed"]),
        feature(&template, 2, pattern(seeds(&["Seed"]), false, Vec::new()), &copy_names),
    ]);
    doc.materials.insert("Seed".into(), "Steel".into());
    let mut bodies = vec!["Seed".to_string()];
    bodies.extend(names);
    (doc, bodies)
}

/// `C0` with a material, then `links` moves each copying the body before: `C1` from `C0`, and so on.
fn chain(links: usize) -> (Document, Vec<String>) {
    let template = template();
    let bodies: Vec<String> = (0..=links).map(|i| format!("C{i}")).collect();
    let mut features = vec![feature(&template, 1, moved(Vec::new(), false), &["C0"])];
    for (i, link) in bodies.windows(2).enumerate() {
        features.push(feature(&template, i as u64 + 2, moved(seeds(&[link[0].as_str()]), true), &[link[1].as_str()]));
    }
    let mut doc = design(features);
    doc.materials.insert("C0".into(), "Brass".into());
    (doc, bodies)
}

fn state_of(bodies: &[String]) -> crate::ModelState {
    let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
    let mut state = crate::ModelState::default();
    for name in bodies {
        state.bodies.push(crate::ModelBody::new(name.clone(), solid.clone(), 1));
    }
    state
}

/// Paints `bodies` as an export does; checks each colour against the old material resolution
/// and returns the names the old search compared, and the work the painting did.
fn paint(doc: &Document, bodies: &[String]) -> (usize, Counts) {
    let state = state_of(bodies);
    take();
    let painted = doc.painted(&state);
    let after = take();
    let mut before = 0;
    for (b, p) in state.bodies.iter().zip(&painted.bodies) {
        let old = old_resolved_body_material(doc, &b.name, &mut before).and_then(|m| doc.material_look(m)).map(|l| l.rgb());
        assert_eq!(p.body.color(), old.or_else(|| b.body.color()), "{}", b.name);
    }
    (before, after)
}

/// Painting a pattern's copies once compared each copy's name with every name before it in the
/// pattern; it now indexes the timeline once, on the first body that needs it.
#[test]
fn painting_indexes_the_timeline_once() {
    let (doc, bodies) = patterned(200);
    let (before, after) = paint(&doc, &bodies);
    assert_eq!(before, 200 * 201 / 2);
    assert_eq!(after, Counts { compared: 0, indexed: 201, indexes: 1 });
    assert!(before >= 50 * after.indexed, "{before} vs {after:?}");

    // A body with a material of its own needs no lineage: nothing is indexed.
    let (_, after) = paint(&doc, &bodies[..1]);
    assert_eq!(after, Counts::default());

    // One body's lookup still searches the timeline and stops where it finds the body.
    take();
    assert_eq!(doc.copy_seed_body("Seed (4)"), Some("Seed"));
    assert_eq!(take(), Counts { compared: 3, indexed: 0, indexes: 0 });
}

#[test]
#[ignore = "bench: prints the names compared before and after"]
fn bench_copy_lineage_counts() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    let scenarios = [("pattern of 400 copies", patterned(400)), ("chain of 100 move copies", chain(100))];
    for (name, (doc, bodies)) in scenarios {
        let (before, after) = paint(&doc, &bodies);
        let after = after.compared + after.indexed;
        println!("| {name}, painted | {before} | {after} | {:.0}x |", before as f64 / after.max(1) as f64);
    }
}
