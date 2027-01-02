//! [`OccurrenceBatch`] against [`Document::add_occurrence`] called one by one, the way it was
//! called for each placement of an import: both must give the same ids, names, errors and design.

use super::{MAX_OCCURRENCES, OccurrenceBatch, VISITED};
use crate::*;

/// A small seeded generator, so a failure replays.
struct Rng(u64);

impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

fn shifted(x: f64) -> Mat {
    let mut m = IDENTITY;
    m[3][0] = x;
    m
}

fn occurrence(id: u64, component: u64, parent: u64, name: &str) -> Occurrence {
    Occurrence {
        id,
        component,
        parent,
        name: name.into(),
        transform: IDENTITY,
        base_transform: None,
        grounded: false,
        expressed_moves: Vec::new(),
        bom_type: None,
    }
}

const NAMES: [&str; 4] = ["A", "B", "Bolt", "A:1"];
const RENAMES: [&str; 8] = ["A:1", "A:2", "A:3", "B:1", "Bolt:2", "Bolt:1", "R1", "A:03"];

/// A design with names that are already taken the way an older design leaves them, and two
/// components with one id (the first one counts).
fn seeded_doc() -> Document {
    let mut doc = Document::new("batch");
    let add = |doc: &mut Document, name: &str, parent: u64| doc.add_component(Some(name), parent).unwrap_or_else(|e| panic!("{e}"));
    let a = add(&mut doc, "A", 0);
    let b = add(&mut doc, "B", 0);
    let bolt = add(&mut doc, "Bolt", a);
    add(&mut doc, "A", b);
    let twin = Component { id: a, name: "Twin".into(), ..Default::default() };
    doc.components.push(twin);
    let next = doc.next_id;
    let taken = [(a, 0, "A:2"), (b, a, "A:1"), (b, 0, "B:2"), (bolt, 0, "Bolt:1"), (bolt, b, "Bolt:3")];
    for (k, (component, parent, name)) in taken.into_iter().enumerate() {
        doc.occurrences.push(occurrence(next + k as u64, component, parent, name));
    }
    doc.next_id = next + 5;
    doc
}

fn last_name(doc: &Document) -> String {
    doc.occurrences.last().map(|o| o.name.clone()).unwrap_or_default()
}

/// Run `steps` random operations on a design, once with a batch and once calling `add_occurrence`
/// and nothing else, and compare every answer and the designs.
fn parity(seed: u64, steps: usize) {
    let mut rng = Rng(seed);
    let mut batched = seeded_doc();
    let mut plain = batched.clone();
    let mut batch = OccurrenceBatch::new(&batched);
    for step in 0..steps {
        let comps: Vec<u64> = batched.components.iter().map(|c| c.id).collect();
        let pick = |rng: &mut Rng| comps.get(rng.next(comps.len() + 1)).copied().unwrap_or(0);
        let shown = format!("seed {seed} step {step}");
        if rng.next(10) < 2 {
            let (name, parent) = (NAMES[rng.next(NAMES.len())], pick(&mut rng));
            let (a, b) = (batched.add_component(Some(name), parent), plain.add_component(Some(name), parent));
            assert_eq!(format!("{a:?}"), format!("{b:?}"), "{shown}");
        } else {
            let component = if rng.next(20) == 0 { 99_999 } else { pick(&mut rng) };
            let parent = pick(&mut rng);
            let transform = if rng.next(15) == 0 { [[2.0; 4]; 4] } else { shifted(step as f64) };
            let a = batch.add(&mut batched, component, parent, transform);
            let b = plain.add_occurrence(component, parent, transform);
            assert_eq!(format!("{a:?}"), format!("{b:?}"), "{shown}");
        }
        batch.sync(&batched);
        // A name the file gives, as the import does after each placement.
        if rng.next(2) == 0 && !batched.occurrences.is_empty() && batched.occurrences.len() == plain.occurrences.len() {
            let name = RENAMES[rng.next(RENAMES.len())];
            batch.rename(&last_name(&batched), name);
            for doc in [&mut batched, &mut plain] {
                if let Some(o) = doc.occurrences.last_mut() {
                    o.name = name.into();
                }
            }
        }
        assert_eq!(batched.occurrences, plain.occurrences, "{shown}");
        assert_eq!(batched.next_id, plain.next_id, "{shown}");
    }
    assert_eq!(batched.to_json(), plain.to_json(), "seed {seed}");
}

#[test]
fn batch_matches_add_occurrence_on_random_designs() {
    for seed in 1..=40u64 {
        parity(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15), 150);
    }
}

#[test]
fn a_component_can_not_be_put_inside_itself() {
    let mut doc = Document::new("cycle");
    let a = doc.add_component(Some("A"), 0).unwrap_or_default();
    let b = doc.add_component(Some("B"), a).unwrap_or_default();
    let c = doc.add_component(Some("C"), 0).unwrap_or_default();
    // C inside B, then A inside C closes the loop A > B > C > A.
    let mut plain = doc.clone();
    let mut batch = OccurrenceBatch::new(&doc);
    for (component, parent) in [(c, b), (a, c), (a, a), (b, b), (c, 0), (0, a), (77, 0)] {
        let x = batch.add(&mut doc, component, parent, IDENTITY);
        let y = plain.add_occurrence(component, parent, IDENTITY);
        assert_eq!(format!("{x:?}"), format!("{y:?}"), "{component} in {parent}");
    }
    assert_eq!(doc.occurrences, plain.occurrences);
}

#[test]
fn the_occurrence_cap_stops_both_at_the_same_one() {
    let mut doc = Document::new("cap");
    let a = doc.add_component(Some("A"), 0).unwrap_or_default();
    let next = doc.next_id;
    for k in 0..(MAX_OCCURRENCES - 3) {
        doc.occurrences.push(occurrence(next + k as u64, a, 0, &format!("F:{k}")));
    }
    doc.next_id = next + MAX_OCCURRENCES as u64;
    let mut plain = doc.clone();
    let mut batch = OccurrenceBatch::new(&doc);
    for _ in 0..4 {
        let x = batch.add(&mut doc, a, 0, IDENTITY);
        let y = plain.add_occurrence(a, 0, IDENTITY);
        assert_eq!(format!("{x:?}"), format!("{y:?}"));
    }
    assert_eq!(doc.occurrences.len(), MAX_OCCURRENCES);
    assert_eq!(doc.occurrences, plain.occurrences);
}

#[test]
fn a_placement_exactly_at_the_limit_and_beyond_it_is_judged_alike() {
    let mut doc = Document::new("limits");
    let a = doc.add_component(Some("A"), 0).unwrap_or_default();
    let mut plain = doc.clone();
    let mut batch = OccurrenceBatch::new(&doc);
    for x in [1e9, -1e9, 1e9 + 1.0, f64::NAN, f64::INFINITY, 1e300, 0.0] {
        let p = batch.add(&mut doc, a, 0, shifted(x));
        let q = plain.add_occurrence(a, 0, shifted(x));
        assert_eq!(format!("{p:?}"), format!("{q:?}"), "{x}");
    }
    assert_eq!(doc.occurrences, plain.occurrences);
}

/// The import's loop over a file's placements: the first placement of each of its components makes
/// the component (and its occurrence), the others are further occurrences, each placed in a
/// component the file made or in `top`, and the file may name the occurrence just placed. With a
/// batch or calling `add_occurrence`: what each placement answered.
fn import(doc: &mut Document, top: u64, batched: bool) -> Vec<String> {
    let slots = ["Sub", "Bolt", "Washer", "Empty"];
    // (component, the component placed in, the name the file gives). The sub-assembly is placed
    // twice in `top`, its bolt three times inside it, a washer twice in the bolt; `Empty` holds
    // nothing. The second bolt takes `Bolt:4` (`Bolt:1`, `Bolt:2` and `Bolt:3` are taken) and the
    // file renames it, so the third one takes `Bolt:4` again.
    let places = [
        (0, None, Some("left")),
        (1, Some(0), None),
        (1, Some(0), Some("front")),
        (1, Some(0), None),
        (2, Some(1), None),
        (2, Some(1), Some("Bolt:1")),
        (0, None, Some("right")),
        (3, None, None),
        (2, Some(1), None),
    ];
    let mut comps: Vec<u64> = Vec::new();
    let mut batch = batched.then(|| OccurrenceBatch::new(doc));
    let mut answers = Vec::new();
    for (k, (slot, parent, wanted)) in places.into_iter().enumerate() {
        let parent = parent.and_then(|p| comps.get(p).copied()).unwrap_or(top);
        let transform = shifted(k as f64 + 0.5);
        let occ = if let Some(&comp) = comps.get(slot) {
            match &mut batch {
                Some(batch) => batch.add(doc, comp, parent, transform),
                None => doc.add_occurrence(comp, parent, transform),
            }
        } else {
            let comp = doc.add_component(Some(slots[slot]), parent).unwrap_or_else(|e| panic!("{e}"));
            comps.push(comp);
            let o = doc.occurrences.iter_mut().find(|o| o.component == comp).unwrap_or_else(|| panic!("{comp}"));
            o.transform = transform;
            Ok(o.id)
        };
        if let Some(batch) = &mut batch {
            batch.sync(doc);
        }
        answers.push(format!("{occ:?}"));
        if let (Ok(occ), Some(wanted)) = (&occ, wanted)
            && let Some(o) = doc.occurrences.iter_mut().rev().find(|o| o.id == *occ)
        {
            if let Some(batch) = &mut batch {
                batch.rename(&o.name, wanted);
            }
            o.name = wanted.into();
        }
    }
    answers
}

#[test]
fn an_import_of_nested_repeated_and_empty_components_places_alike() {
    let mut doc = Document::new("import");
    // A part of the design already named `Bolt`, with a `Bolt:3` among its occurrences.
    let bolt = doc.add_component(Some("Bolt"), 0).unwrap_or_else(|e| panic!("{e}"));
    let next = doc.next_id;
    doc.occurrences.push(occurrence(next, bolt, 0, "Bolt:3"));
    doc.next_id = next + 1;
    let top = doc.add_component(Some("Import"), 0).unwrap_or_else(|e| panic!("{e}"));
    let mut plain = doc.clone();
    assert_eq!(import(&mut doc, top, true), import(&mut plain, top, false));
    assert_eq!(doc.to_json(), plain.to_json());
    let names: Vec<&str> = doc.occurrences.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["Bolt:1", "Bolt:3", "Import:1", "left", "Bolt:2", "front", "Bolt:4", "Washer:1", "Bolt:1", "right", "Empty:1", "Washer:3"]);
}

/// A design of `comps` components in the root and a Pattern placing each `count` times along X.
fn component_pattern(comps: usize, count: usize) -> Document {
    let mut doc = Document::new("pattern");
    let ids: Vec<u64> = (0..comps).map(|k| doc.add_component(Some(&format!("C{k}")), 0).unwrap_or_else(|e| panic!("{e}"))).collect();
    let kind = FeatureKind::Pattern {
        faces: Vec::new(),
        faces_body: None,
        body_name_template: None,
        body_name_start: None,
        features: Vec::new(),
        pattern: PatternKind::Rectangular {
            dir1: Dir(cad_values::Vec3::X),
            count1: count.to_string().as_str().into(),
            spacing1: "10".into(),
            dir2: None,
            count2: None,
            spacing2: None,
            reference1: None,
            reference2: None,
            skip: Vec::new(),
            skip_members: Vec::new(),
            alignment: solidcraft_sketch::PatternAlignment::Right,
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
        bodies: Vec::new(),
        placements: Vec::new(),
        components: ids,
        occurrences: Vec::new(),
        seeds: Vec::new(),
        join: false,
        blend_copies_together: false,
    };
    doc.add_feature(kind, Some("Copies")).unwrap_or_else(|e| panic!("{e}"));
    doc
}

/// A pattern of eleven components, each placed 10,000 times, asks for more placements than a
/// design holds (110,000 against [`MAX_OCCURRENCES`]): it is refused before any is placed, not
/// after placing a hundred thousand, each a look through the whole design.
#[test]
fn a_pattern_of_components_past_the_most_placements_is_refused_before_placing() {
    let (mut doc, st) = (component_pattern(11, 10_000), ModelState::default());
    VISITED.with(|v| v.set(0));
    let r = crate::reconcile_component_patterns(&mut doc, &st);
    assert!(matches!(&r, Err(DocError::Invalid(why)) if why == "too many occurrences"), "{r:?}");
    assert_eq!(VISITED.with(std::cell::Cell::get), 0, "no placement was made");
    assert_eq!(doc.occurrences.len(), 11);
    // A pattern within the most is placed.
    let mut doc = component_pattern(2, 3);
    assert!(crate::reconcile_component_patterns(&mut doc, &st).is_ok());
    assert_eq!(doc.occurrences.len(), 2 * 3);
}

/// A pattern whose spacing no longer works out is named with its reason and keeps its copies, and
/// so does the pattern that copies it. A pattern that needs neither is placed.
#[test]
fn a_failed_pattern_of_components_keeps_its_copies_and_the_others_are_placed() {
    let place = |doc: &mut Document| crate::reconcile_component_patterns(doc, &ModelState::default()).unwrap_or_else(|e| panic!("{e}"));
    let mut doc = component_pattern(1, 3);
    let first = doc.features[0].id;
    let copier = |doc: &Document, from: Vec<FeatureId>, of: Vec<u64>| {
        let mut kind = doc.features[0].kind.clone();
        if let FeatureKind::Pattern { features, components, occurrences, .. } = &mut kind {
            (*features, *components, *occurrences) = (from, of, Vec::new());
        }
        kind
    };
    let again = copier(&doc, vec![FeatureId(first)], Vec::new());
    doc.add_feature(again, Some("Again")).unwrap_or_else(|e| panic!("{e}"));
    assert!(place(&mut doc).is_empty());
    // The component and its two copies, and two copies of each of those three.
    assert_eq!(doc.occurrences.len(), 3 + 3 * 2);

    let before = doc.occurrences.clone();
    if let FeatureKind::Pattern { pattern: PatternKind::Rectangular { spacing1, .. }, .. } = &mut doc.features[0].kind {
        *spacing1 = "no_such_parameter".into();
    }
    let other = doc.add_component(Some("Other"), 0).unwrap_or_else(|e| panic!("{e}"));
    let mut sound = copier(&doc, Vec::new(), vec![other]);
    if let FeatureKind::Pattern { pattern: PatternKind::Rectangular { spacing1, .. }, .. } = &mut sound {
        *spacing1 = "10".into();
    }
    doc.add_feature(sound, Some("Sound")).unwrap_or_else(|e| panic!("{e}"));
    let failed = place(&mut doc);
    assert_eq!(failed.iter().map(|(id, _)| id.0).collect::<Vec<_>>(), [first], "{failed:?}");
    assert_eq!(doc.occurrences[..before.len()], before[..], "the copies of both stay");
    assert_eq!(doc.occurrences.iter().filter(|o| o.component == other).count(), 3);
}

/// #41887: a pattern never copies a copy. Once the placement it copied is gone, its copies stay
/// where they stand however often they are placed: also those of a second pattern of the component
/// and of a pattern of the pattern, while the pattern is suppressed, when the component has or gets
/// another placement, and in a design saved with only the copies left, which nothing marks.
#[test]
fn copies_stay_where_they_stand_once_their_original_is_gone() {
    let place = |doc: &mut Document| crate::reconcile_component_patterns(doc, &ModelState::default()).unwrap_or_else(|e| panic!("{e}"));
    let stands = |doc: &Document| doc.occurrences.iter().map(|o| (o.id, o.transform)).collect::<Vec<_>>();
    // (removed as a command removes it, another placement made before the pattern)
    for (marked, another) in [(true, false), (false, false), (true, true)] {
        let mut doc = component_pattern(1, 3);
        let (original, component) = (doc.occurrences[0].id, doc.occurrences[0].component);
        if another {
            doc.add_occurrence(component, 0, shifted(500.0)).unwrap_or_else(|e| panic!("{e}"));
        }
        let row = doc.features[0].id;
        let copier = |doc: &Document, from: Vec<FeatureId>, of: Vec<u64>| {
            let mut kind = doc.features[0].kind.clone();
            if let FeatureKind::Pattern { features, components, occurrences, pattern: PatternKind::Rectangular { dir1, .. }, .. } = &mut kind {
                (*features, *components, *occurrences, *dir1) = (from, of, Vec::new(), Dir(cad_values::Vec3::Y));
            }
            kind
        };
        let second = copier(&doc, Vec::new(), vec![component]);
        doc.add_feature(second, Some("Second")).unwrap_or_else(|e| panic!("{e}"));
        let again = copier(&doc, vec![FeatureId(row)], Vec::new());
        doc.add_feature(again, Some("Again")).unwrap_or_else(|e| panic!("{e}"));
        assert!(place(&mut doc).is_empty());
        // The original, two copies along X, two along Y, and two of each of the three along X.
        let made = 1 + 2 + 2 + 3 * 2 + usize::from(another);
        assert_eq!(doc.occurrences.len(), made);

        let mut before = stands(&doc);
        before.retain(|(id, _)| *id != original);
        if marked {
            doc.remove_occurrences(&std::collections::BTreeSet::from([original]));
        } else {
            doc.occurrences.retain(|o| o.id != original);
        }
        for suppressed in [false, true, false] {
            if let Some(f) = doc.feature_mut(row) {
                f.suppressed = suppressed;
            }
            for _ in 0..2 {
                assert!(place(&mut doc).is_empty());
                assert_eq!(stands(&doc), before, "marked {marked}, another {another}, suppressed {suppressed}");
            }
        }
        let mut opened = Document::from_json(&doc.to_json()).unwrap_or_else(|e| panic!("{e}"));
        assert!(place(&mut opened).is_empty());
        assert_eq!(stands(&opened), before, "saved and opened, marked {marked}, another {another}");
        // They follow no placement, and a placement made later is not taken for the original.
        assert!(doc.pattern_occurrence_seeds().is_empty());
        let later = doc.add_occurrence(component, 0, shifted(900.0)).unwrap_or_else(|e| panic!("{e}"));
        before.push((later, shifted(900.0)));
        place(&mut doc);
        assert_eq!(stands(&doc), before, "another placement made later");
        // Another count or spacing moves none of them.
        for f in &mut doc.features {
            if let FeatureKind::Pattern { pattern: PatternKind::Rectangular { count1, spacing1, .. }, .. } = &mut f.kind {
                (*count1, *spacing1) = ("5".into(), "7".into());
            }
        }
        place(&mut doc);
        assert_eq!(stands(&doc), before, "another count and spacing");
    }
}

/// #46573: two components patterned four times and a pattern of that pattern three times, on rows with
/// fewer: each row places its own number of copies, and the first row has every copy back, the same one at the
/// same place. The lineage of the placed copies leaves out those at rest. Also once the original
/// of one component is gone, whose copies then stand where they stood.
#[test]
fn rows_with_fewer_copies_bring_each_copy_back_at_its_place() {
    let place =
        |doc: &mut Document| assert!(crate::reconcile_component_patterns(doc, &ModelState::default()).unwrap_or_else(|e| panic!("{e}")).is_empty());
    let stands = |doc: &Document| doc.active_occurrences().map(|o| (o.id, o.component, o.transform)).collect::<Vec<_>>();
    let mut doc = component_pattern(2, 4);
    let parts = [doc.occurrences[0].clone(), doc.occurrences[1].clone()];
    let counted = |doc: &mut Document, at: usize, by: &str| {
        if let FeatureKind::Pattern { pattern: PatternKind::Rectangular { count1, .. }, .. } = &mut doc.features[at].kind {
            *count1 = by.into();
        }
    };
    let mut again = doc.features[0].kind.clone();
    if let FeatureKind::Pattern { features, components, pattern: PatternKind::Rectangular { dir1, .. }, .. } = &mut again {
        (*features, *components, *dir1) = (vec![FeatureId(doc.features[0].id)], Vec::new(), Dir(cad_values::Vec3::Y));
    }
    doc.add_feature(again, Some("Again")).unwrap_or_else(|e| panic!("{e}"));
    for (at, name, value) in [(0, "along", "4"), (1, "across", "3")] {
        doc.set_param(name, value, Some(""), None).unwrap_or_else(|e| panic!("{e}"));
        counted(&mut doc, at, name);
    }
    doc.configs.columns = vec![crate::config::Column::Param("along".into()), crate::config::Column::Param("across".into())];
    for (name, cells) in [("All", ["4", "3"]), ("Few", ["2", "3"]), ("Fewer", ["3", "2"]), ("One", ["1", "1"])] {
        doc.add_configuration_row(name.into(), cells.map(String::from).to_vec()).unwrap_or_else(|e| panic!("{e}"));
    }
    place(&mut doc);
    let all = stands(&doc);
    assert_eq!(all.len(), 2 * 4 * 3);
    for (row, n, m) in [("Few", 2, 3), ("Fewer", 3, 2), ("One", 1, 1), ("Few", 2, 3)] {
        doc.apply_configuration(row).unwrap_or_else(|e| panic!("{e}"));
        place(&mut doc);
        assert_eq!(stands(&doc).len(), 2 * n * m, "{row}");
        assert_eq!(doc.occurrences.len(), all.len(), "{row}: none is removed or made");
        let lineage = doc.pattern_occurrence_seeds();
        assert_eq!(lineage.len(), 2 * n * m - 2, "{row}: {lineage:?}");
        let of = |id: u64| doc.occurrences.iter().find(|o| o.id == id).map(|o| o.component);
        assert!(lineage.iter().all(|(copy, seed)| of(*copy) == of(*seed) && parts.iter().any(|p| p.id == *seed)), "{row}: {lineage:?}");
        let settled = doc.clone();
        place(&mut doc);
        assert_eq!(doc, settled, "{row}: placing again changes nothing");
        doc = Document::from_json(&doc.to_json()).unwrap_or_else(|e| panic!("{e}"));
    }
    doc.apply_configuration("All").unwrap_or_else(|e| panic!("{e}"));
    place(&mut doc);
    assert_eq!(stands(&doc), all);
    assert!(doc.configs.resting_copies.is_empty() && doc.configs.patterns_to_place.is_empty());

    // The original of the first component goes while copies rest.
    let mut doc = component_pattern(2, 3);
    doc.set_param("along", "3", Some(""), None).unwrap_or_else(|e| panic!("{e}"));
    counted(&mut doc, 0, "along");
    doc.configs.columns = vec![crate::config::Column::Param("along".into())];
    for (name, cell) in [("All", "3"), ("Few", "2")] {
        doc.add_configuration_row(name.into(), vec![cell.into()]).unwrap_or_else(|e| panic!("{e}"));
    }
    place(&mut doc);
    let original = doc.occurrences[0].id;
    let all: Vec<_> = stands(&doc).into_iter().filter(|(id, ..)| *id != original).collect();
    doc.apply_configuration("Few").unwrap_or_else(|e| panic!("{e}"));
    place(&mut doc);
    doc.remove_occurrences(&std::collections::BTreeSet::from([original]));
    place(&mut doc);
    assert_eq!(stands(&doc).len(), 3, "a copy of each and the other original");
    doc.apply_configuration("All").unwrap_or_else(|e| panic!("{e}"));
    place(&mut doc);
    assert_eq!(stands(&doc), all);
}

/// A pattern can copy a copy that another pattern placed, named in its `seeds` (an edit of the
/// feature can put it there): it follows that copy when the other pattern's spacing changes, also in the
/// design saved and opened, as before #41887.
#[test]
fn a_pattern_follows_the_copy_another_pattern_placed() {
    row_and_column_from_its_copy();
}

/// #41887: a pattern that names its own copy, or a copy made from one of its own, copies nothing: its
/// copies stay.
#[test]
fn a_pattern_told_to_copy_its_own_copy_leaves_its_copies_where_they_are() {
    let (doc, row, first_copy, over) = row_and_column_from_its_copy();
    for seed in [first_copy, over] {
        let mut turned = doc.clone();
        if let Some(FeatureKind::Pattern { seeds, .. }) = turned.feature_mut(row).map(|f| &mut f.kind) {
            *seeds = vec![seed];
        }
        let before = turned.occurrences.clone();
        for _ in 0..3 {
            crate::reconcile_component_patterns(&mut turned, &ModelState::default()).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(turned.occurrences, before, "seed {seed}");
        }
    }
}

/// A row of three along X and a pattern along Y of the row's first copy, checked to follow it as the
/// row's spacing changes: the design, the row, its first copy and the copy above that one.
fn row_and_column_from_its_copy() -> (Document, u64, u64, u64) {
    let place = |doc: &mut Document| crate::reconcile_component_patterns(doc, &ModelState::default()).unwrap_or_else(|e| panic!("{e}"));
    let at = |doc: &Document, id: u64| doc.occurrences.iter().find(|o| o.id == id).map(|o| [o.transform[3][0], o.transform[3][1]]);
    let made = |doc: &Document, id: u64| match doc.feature(id).map(|f| &f.kind) {
        Some(FeatureKind::Pattern { occurrences, .. }) => occurrences.clone(),
        _ => Vec::new(),
    };
    let mut doc = component_pattern(1, 3);
    let row = doc.features[0].id;
    let mut kind = doc.features[0].kind.clone();
    if let FeatureKind::Pattern { pattern: PatternKind::Rectangular { dir1, count1, .. }, .. } = &mut kind {
        (*dir1, *count1) = (Dir(cad_values::Vec3::Y), "2".into());
    }
    let column = doc.add_feature(kind, Some("Column")).unwrap_or_else(|e| panic!("{e}"));
    place(&mut doc);
    let (first_copy, over) = (made(&doc, row)[0], made(&doc, column)[0]);
    assert_eq!(at(&doc, over), Some([0.0, 10.0]));
    if let Some(FeatureKind::Pattern { seeds, .. }) = doc.feature_mut(column).map(|f| &mut f.kind) {
        *seeds = vec![first_copy];
    }
    for (spacing, x) in [("10", 10.0), ("25", 25.0)] {
        if let Some(FeatureKind::Pattern { pattern: PatternKind::Rectangular { spacing1, .. }, .. }) = doc.feature_mut(row).map(|f| &mut f.kind) {
            *spacing1 = spacing.into();
        }
        for _ in 0..2 {
            assert!(place(&mut doc).is_empty());
            assert_eq!((at(&doc, first_copy), at(&doc, over)), (Some([x, 0.0]), Some([x, 10.0])));
        }
        assert_eq!(doc.pattern_occurrence_seeds().get(&over), Some(&first_copy));
        doc = Document::from_json(&doc.to_json()).unwrap_or_else(|e| panic!("{e}"));
    }
    (doc, row, first_copy, over)
}

/// #41887: a pattern of two components that lost the original of one keeps placing the other while
/// the number of copies stays.
#[test]
fn a_pattern_that_lost_one_original_keeps_placing_its_other_component() {
    let place = |doc: &mut Document| crate::reconcile_component_patterns(doc, &ModelState::default()).unwrap_or_else(|e| panic!("{e}"));
    let mut doc = component_pattern(2, 3);
    place(&mut doc);
    let (gone, moved) = (doc.occurrences[0].id, doc.occurrences[1].id);
    let lost = doc.occurrences[0].component;
    doc.remove_occurrences(&std::collections::BTreeSet::from([gone]));
    if let Some(o) = doc.occurrences.iter_mut().find(|o| o.id == moved) {
        o.transform = shifted(100.0);
    }
    let along = |doc: &Document, of_lost: bool| {
        doc.occurrences.iter().filter(|o| (o.component == lost) == of_lost).map(|o| o.transform[3][0]).collect::<Vec<_>>()
    };
    for _ in 0..3 {
        assert!(place(&mut doc).is_empty());
        assert_eq!((along(&doc, true), along(&doc, false)), (vec![10.0, 20.0], vec![100.0, 110.0, 120.0]));
    }
}

/// The first placing of a pattern of nine components, each 10,000 times, looks through the design
/// once, not once for each of its 89,991 new copies (60 s on the code before, on an M-series Mac).
/// The copies get the ids, names and places that placing them one by one gave.
#[test]
fn the_first_placing_of_a_large_pattern_of_components_looks_through_the_design_once() {
    let (mut doc, st) = (component_pattern(9, 10_000), ModelState::default());
    let first_id = doc.next_id;
    VISITED.with(|v| v.set(0));
    crate::reconcile_component_patterns(&mut doc, &st).unwrap_or_else(|e| panic!("{e}"));
    let visited = VISITED.with(std::cell::Cell::get);
    assert_eq!(doc.occurrences.len(), 90_000);
    for (k, o) in doc.occurrences.iter().skip(9).enumerate() {
        let (component, n) = (k / 9_999, k % 9_999 + 2);
        assert_eq!(o.id, first_id + k as u64);
        assert_eq!(o.name, format!("C{component}:{n}"));
        assert!((o.transform[3][0] - 10.0 * (n - 1) as f64).abs() < 1e-9, "{}: {:?}", o.name, o.transform[3]);
    }
    // Each new copy was a look through every occurrence placed before it: about four billion.
    assert!(visited < 1_000_000, "{visited} occurrences looked at");
}

/// An occurrence of a suppressed pattern of components places nothing: A placed in B by one keeps
/// B out of A only while the pattern is active.
#[test]
fn an_inactive_pattern_placement_does_not_count() {
    for suppressed in [false, true] {
        let mut doc = Document::new("pattern");
        let a = doc.add_component(Some("A"), 0).unwrap_or_else(|e| panic!("{e}"));
        let b = doc.add_component(Some("B"), 0).unwrap_or_else(|e| panic!("{e}"));
        let copy = doc.next_id;
        doc.occurrences.push(occurrence(copy, a, b, "A:2"));
        doc.next_id = copy + 1;
        let kind = FeatureKind::Pattern {
            faces: Vec::new(),
            faces_body: None,
            body_name_template: None,
            body_name_start: None,
            features: Vec::new(),
            pattern: PatternKind::Rectangular {
                dir1: Dir(cad_values::Vec3::X),
                count1: "2".into(),
                spacing1: "10".into(),
                dir2: None,
                count2: None,
                spacing2: None,
                reference1: None,
                reference2: None,
                skip: Vec::new(),
                skip_members: Vec::new(),
                alignment: solidcraft_sketch::PatternAlignment::Right,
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
            bodies: Vec::new(),
            placements: Vec::new(),
            components: vec![a],
            occurrences: vec![copy],
            seeds: Vec::new(),
            join: false,
            blend_copies_together: false,
        };
        let pattern = doc.add_feature(kind, Some("Copies")).unwrap_or_else(|e| panic!("{e}"));
        if let Some(f) = doc.feature_mut(pattern) {
            f.suppressed = suppressed;
        }
        let mut plain = doc.clone();
        let mut batch = OccurrenceBatch::new(&doc);
        let x = batch.add(&mut doc, b, a, IDENTITY);
        let y = plain.add_occurrence(b, a, IDENTITY);
        assert_eq!(format!("{x:?}"), format!("{y:?}"), "suppressed {suppressed}");
        assert_eq!(x.is_ok(), suppressed, "{x:?}");
        assert_eq!(doc.occurrences, plain.occurrences);
    }
}

/// A design of `components` components in the root, and the whole-design look-ups the placing of
/// `placements` more occurrences makes, with and without a batch: (before, after).
fn visits(components: usize, placements: usize, measure_before: bool) -> (usize, usize) {
    let mut doc = Document::new("bench");
    let ids: Vec<u64> = (0..components).map(|k| doc.add_component(Some(&format!("P{}", k % 7)), 0).unwrap_or_default()).collect();
    let mut plain = doc.clone();
    let before = if measure_before {
        VISITED.with(|v| v.set(0));
        for k in 0..placements {
            plain.add_occurrence(ids[k % components], 0, shifted(k as f64)).unwrap_or_else(|e| panic!("{e}"));
        }
        VISITED.with(|v| v.get())
    } else {
        // `add_occurrence` goes through every occurrence once for each placement.
        (0..placements).map(|k| doc.occurrences.len() + k).sum()
    };
    VISITED.with(|v| v.set(0));
    let mut batch = OccurrenceBatch::new(&doc);
    for k in 0..placements {
        batch.add(&mut doc, ids[k % components], 0, shifted(k as f64)).unwrap_or_else(|e| panic!("{e}"));
    }
    let after = VISITED.with(|v| v.get());
    if measure_before {
        assert_eq!(doc.occurrences, plain.occurrences);
    }
    (before, after)
}

#[test]
fn placing_many_looks_through_the_design_once() {
    let (before, after) = visits(40, 1500, true);
    assert!(before > 50 * after, "{before} against {after}");
}

/// `cargo test -p solidcraft-doc --lib occurrence_batch -- --ignored --nocapture`. The old path is
/// run up to 20 000 placements; its count for more is the sum it makes (one pass over the design
/// for each placement).
#[test]
#[ignore = "bench: prints the counts"]
fn bench_occurrences_visited() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for p in [5_000, 20_000, 50_000] {
        let (before, after) = visits(100, p, p <= 20_000);
        println!("| {p} placements, 100 components | {before} | {after} | x{} |", before / after.max(1));
    }
}

/// A design of `comps` components in the root, each with a Pattern placing it `count` times along
/// X whose copies are already placed (at the origin, to be moved), as a design saved with them is.
fn placed_pattern(comps: usize, count: usize) -> Document {
    let mut doc = Document::new("pattern");
    let ids: Vec<u64> = (0..comps).map(|k| doc.add_component(Some(&format!("C{k}")), 0).unwrap_or_else(|e| panic!("{e}"))).collect();
    let mut made = Vec::new();
    let mut next = doc.next_id.max(1);
    for (k, c) in ids.iter().enumerate() {
        for n in 2..=count {
            doc.occurrences.push(occurrence(next, *c, 0, &format!("C{k}:{n}")));
            made.push(next);
            next += 1;
        }
    }
    doc.next_id = next;
    let pattern = PatternKind::Rectangular {
        dir1: Dir(cad_values::Vec3::X),
        count1: count.to_string().as_str().into(),
        spacing1: "10".into(),
        dir2: None,
        count2: None,
        spacing2: None,
        reference1: None,
        reference2: None,
        skip: Vec::new(),
        skip_members: Vec::new(),
        alignment: solidcraft_sketch::PatternAlignment::Right,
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
    };
    let kind = FeatureKind::Pattern {
        faces: Vec::new(),
        faces_body: None,
        body_name_template: None,
        body_name_start: None,
        features: Vec::new(),
        pattern,
        bodies: Vec::new(),
        placements: Vec::new(),
        components: ids,
        occurrences: made,
        seeds: Vec::new(),
        join: false,
        blend_copies_together: false,
    };
    doc.add_feature(kind, Some("Copies")).unwrap_or_else(|e| panic!("{e}"));
    doc
}

/// Ten patterns of components, 10,000 placements each, already placed: every refresh places them
/// again, and finds each placement kept from before by its id instead of searching the 100,000
/// placements for it (13.8 s a refresh on the code before, on an M-series Mac). The placements
/// keep their ids and names and go where the pattern puts them.
#[test]
fn placements_a_component_pattern_keeps_are_found_by_id_on_every_refresh() {
    let mut doc = placed_pattern(10, 10_000);
    let before: Vec<(u64, String)> = doc.occurrences.iter().map(|o| (o.id, o.name.clone())).collect();
    let started = std::time::Instant::now();
    for _ in 0..2 {
        crate::reconcile_component_patterns(&mut doc, &ModelState::default()).unwrap_or_else(|e| panic!("{e}"));
    }
    let took = started.elapsed();
    let after: Vec<(u64, String)> = doc.occurrences.iter().map(|o| (o.id, o.name.clone())).collect();
    assert_eq!(after, before, "the same placements");
    for (k, o) in doc.occurrences.iter().filter(|o| o.component == doc.occurrences[0].component).enumerate() {
        assert!((o.transform[3][0] - 10.0 * k as f64).abs() < 1e-9, "{}: {:?}", o.name, o.transform[3]);
    }
    let made = match doc.features.iter().map(|f| &f.kind).find(|k| matches!(k, FeatureKind::Pattern { .. })) {
        Some(FeatureKind::Pattern { occurrences, .. }) => occurrences.len(),
        _ => 0,
    };
    assert_eq!(made, 10 * 9_999);
    // Seconds before; a small part of one now. The bound leaves room for a slow machine.
    assert!(took < std::time::Duration::from_secs(10), "{took:?}");
}
