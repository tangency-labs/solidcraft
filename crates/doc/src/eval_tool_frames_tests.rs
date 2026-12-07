//! `ToolFrames::install` places every body of the state once: each body's component from one
//! look at the timeline, and each component's first occurrence from an index. It once asked
//! `body_world` of every body, which searched the features and then the occurrences, so a feature
//! with tools cost the bodies times the length of the design.

use super::cost_tests::counted;
use super::*;
use crate::{Mat, rigid};

/// The frames `ToolFrames::install` made before: [`body_world`] of every body.
fn reference_frames(doc: &Document, f: &Feature, st: &ModelState) -> Vec<(String, Mat)> {
    let mut frames = Vec::new();
    if !(doc.occurrences.is_empty() && doc.body_offsets.is_empty())
        && let Some(component) = tools_component(doc, f)
    {
        let frame = doc.component_transform(component);
        frames.extend(st.bodies.iter().filter_map(|b| {
            let world = body_world(doc, b);
            (world != frame).then(|| crate::mat_inverse(&world).map(|inv| (b.name.clone(), crate::mat_mul(&inv, &frame)))).flatten()
        }));
    }
    frames
}

fn installed_frames(doc: &Document, f: &Feature, st: &ModelState) -> Vec<(String, Mat)> {
    let _frames = ToolFrames::install(doc, f, st);
    TOOL_FRAMES.with(|t| t.borrow().clone())
}

fn bits(frames: &[(String, Mat)]) -> Vec<(String, Vec<u64>)> {
    frames.iter().map(|(n, m)| (n.clone(), m.iter().flatten().map(|v| v.to_bits()).collect())).collect()
}

/// A design of `parts` components (each fourth nested in the one before, each seventh with a
/// second, different occurrence), `per_part` bodies in each, and a cut drawn in the first component.
fn design(parts: usize, per_part: usize) -> (Document, ModelState, u64) {
    let mut doc = Document::new("tool frames");
    let solid = kernel::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
    let mut st = ModelState::default();
    let mut comps = Vec::new();
    for i in 0..parts {
        let parent = if i % 4 == 3 { comps[i - 1] } else { 0 };
        let comp = doc.add_component(Some(&format!("Part {i}")), parent).unwrap();
        comps.push(comp);
        let t = rigid(Vec3::new(3.0 * i as f64, 0.5 * i as f64, 1.0), Vec3::ZERO, Vec3::Z, 0.01 * i as f64);
        doc.occurrences.iter_mut().find(|o| o.component == comp).unwrap().transform = t;
        if i % 7 == 6 {
            doc.add_occurrence(comp, 0, rigid(Vec3::new(-9.0, 2.0, 0.0), Vec3::ZERO, Vec3::X, 0.3)).unwrap();
        }
        let kind = FeatureKind::Box {
            corner: ["0".into(), "0".into(), "0".into()],
            length: "1".into(),
            width: "1".into(),
            height: "1".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(kind, Some(&format!("Box {i}"))).unwrap();
        doc.feature_mut(id).unwrap().component = comp;
        for k in 0..per_part {
            let name = format!("B{i}_{k}");
            let mut body = ModelBody::new(name.clone(), solid.clone(), id);
            match (i + k) % 5 {
                // Moved to another component, offset in its frame.
                1 => {
                    doc.body_components.insert(name.clone(), comps[i / 2]);
                    doc.body_offsets.insert(name, rigid(Vec3::new(0.0, 0.0, 2.0), Vec3::ZERO, Vec3::Y, 0.2));
                }
                // Transferred: its own component, no offset even when one is recorded.
                2 => {
                    body.transferred = true;
                    body.component = comps[i / 3];
                    doc.body_offsets.insert(name, rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Y, 0.2));
                }
                // Owned by a component that does not exist.
                3 if k == 0 => {
                    doc.body_components.insert(name, 987_654);
                }
                _ => {}
            }
            st.bodies.push(body);
        }
    }
    // A body of a feature that is gone, and one of the root.
    st.bodies.push(ModelBody::new("Orphan".into(), solid.clone(), 424_242));
    let root = ModelBody::new("Root".into(), solid, 0);
    st.bodies.push(root);
    // The same id twice: the first feature is the one found.
    let mut twin = doc.features[0].clone();
    twin.component = *comps.last().unwrap();
    doc.features.push(twin);
    let tool = doc.features[0].id;
    let f = doc.feature_mut(tool).unwrap();
    f.kind = match f.kind.clone() {
        FeatureKind::Box { corner, length, width, height, centred, turn, .. } => {
            FeatureKind::Box { corner, length, width, height, operation: Operation::Cut, centred, turn }
        }
        other => other,
    };
    (doc, st, tool)
}

#[test]
fn tool_frames_match_the_per_body_lookup_bit_for_bit() {
    for (parts, per_part) in [(1, 1), (3, 2), (9, 3), (30, 5)] {
        let (doc, st, tool) = design(parts, per_part);
        // The cut in each component in turn, and the twin of the first feature's id.
        for f in doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Box { .. })) {
            let mut f = f.clone();
            f.kind = FeatureKind::Box {
                corner: ["0".into(), "0".into(), "0".into()],
                length: "1".into(),
                width: "1".into(),
                height: "1".into(),
                operation: Operation::Cut,
                centred: false,
                turn: None,
            };
            assert_eq!(bits(&installed_frames(&doc, &f, &st)), bits(&reference_frames(&doc, &f, &st)), "{parts} x {per_part}, feature {}", f.id);
        }
        let f = doc.feature(tool).unwrap();
        let frames = installed_frames(&doc, f, &st);
        assert!(!frames.is_empty() || parts == 1, "{parts} x {per_part}");
        assert_eq!(bits(&frames), bits(&reference_frames(&doc, f, &st)));
    }
}

#[test]
fn tool_frames_of_a_design_without_placements_or_with_a_feature_without_tools_are_empty() {
    let (mut doc, st, tool) = design(4, 2);
    let mut plain = doc.feature(tool).unwrap().clone();
    plain.kind = FeatureKind::Box {
        corner: ["0".into(), "0".into(), "0".into()],
        length: "1".into(),
        width: "1".into(),
        height: "1".into(),
        operation: Operation::NewBody,
        centred: false,
        turn: None,
    };
    assert!(installed_frames(&doc, &plain, &st).is_empty());
    let f = doc.feature(tool).unwrap().clone();
    doc.occurrences.clear();
    doc.body_offsets.clear();
    assert!(installed_frames(&doc, &f, &st).is_empty());
    assert_eq!(bits(&reference_frames(&doc, &f, &st)), bits(&[]));
}

#[test]
fn non_finite_placements_give_the_same_frames() {
    let (mut doc, st, tool) = design(8, 3);
    for (i, bad) in [f64::NAN, f64::INFINITY, 1e300].into_iter().enumerate() {
        doc.occurrences[i * 2 + 1].transform[3][0] = bad;
    }
    let f = doc.feature(tool).unwrap();
    assert_eq!(bits(&installed_frames(&doc, f, &st)), bits(&reference_frames(&doc, f, &st)));
}

/// The searches made through the timeline to install the frames of one cut: none, however many
/// bodies the state holds (it was one for each body).
#[test]
fn tool_frames_do_not_search_the_timeline_per_body() {
    let mut searches = Vec::new();
    for parts in [5, 20, 80] {
        let (doc, st, tool) = design(parts, 5);
        let f = doc.feature(tool).unwrap().clone();
        let now = counted(|| {
            installed_frames(&doc, &f, &st);
        })
        .feature_searches;
        let before = counted(|| {
            reference_frames(&doc, &f, &st);
        })
        .feature_searches;
        assert!(before >= parts * 5 / 2, "{parts}: {before}");
        searches.push(now);
    }
    assert_eq!(searches, [0, 0, 0]);
}

/// 200 components of 5 bodies, 2,000 cuts: `cargo test -p solidcraft-doc --lib tool_frames_bench -- --ignored --nocapture`.
#[test]
#[ignore]
fn tool_frames_bench() {
    let (doc, st, tool) = design(200, 5);
    let f = doc.feature(tool).unwrap().clone();
    let cuts = 2_000;
    let began = std::time::Instant::now();
    let now = counted(|| {
        for _ in 0..cuts {
            installed_frames(&doc, &f, &st);
        }
    });
    let after = began.elapsed();
    // The old lookup, for a tenth of the cuts: its counts are scaled up.
    let sample = cuts / 10;
    let began = std::time::Instant::now();
    let before = counted(|| {
        for _ in 0..sample {
            reference_frames(&doc, &f, &st);
        }
    });
    let slow = began.elapsed() * 10;
    println!("| Scenario | Before | After | Speedup |");
    println!("| --- | --- | --- | --- |");
    println!(
        "| Feature searches, {} bodies x {cuts} cuts | {} | {} | {} |",
        st.bodies.len(),
        before.feature_searches * 10,
        now.feature_searches,
        match (before.feature_searches * 10).checked_div(now.feature_searches) {
            Some(ratio) => format!("{ratio}x"),
            None => "searches removed".to_string(),
        }
    );
    let (scanned, indexed) = (occurrence_scans_per_install(&doc, &st) * cuts, doc.occurrences.len() * cuts);
    println!("| Occurrences visited, same input | {scanned} | {indexed} | {}x |", scanned / indexed.max(1));
    println!("| Wall time (indicative) | {slow:?} | {after:?} | {:.0}x |", slow.as_secs_f64() / after.as_secs_f64().max(1e-9));
}

/// Occurrences visited by the old per-body lookup of one install: the position of each ancestor's
/// first occurrence in the list, summed over every body. The index visits each occurrence once.
fn occurrence_scans_per_install(doc: &Document, st: &ModelState) -> usize {
    let mut total = 0;
    for b in &st.bodies {
        let mut c = doc.model_body_component(b);
        for _ in 0..1000 {
            if c == 0 {
                break;
            }
            let Some(i) = doc.occurrences.iter().position(|o| o.component == c) else { break };
            total += i + 1;
            c = doc.occurrences[i].parent;
        }
    }
    total
}
