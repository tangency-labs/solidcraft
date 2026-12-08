//! Stock certification ([`certify_stock`]) gives every member the record it gave when each
//! member's section was laid out on its own and the profile resolved for each (the reference
//! below, as it was), with the frame laid out once (per group) and the profile resolved once.

use super::*;
use serde_json::json;

/// [`certify_stock`] as it was: each member's section ([`member_section`]) laid out on its own,
/// the profile resolved for each member ([`round_record`]).
fn certify_stock_reference(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, emitted_from: usize, path_route: bool) {
    if !crate::frame_cope::stock_eligible(&f.kind) {
        return;
    }
    let FeatureKind::FrameMember { profile, .. } = &f.kind else { return };
    let produced: Vec<_> =
        st.bodies.iter().enumerate().skip(emitted_from).filter(|(_, b)| b.feature == f.id).map(|(i, b)| (i, b.name.clone())).collect();
    let names: Vec<_> = produced.iter().map(|(_, name)| name.as_str()).collect();
    let Ok(ids) = members_of_bodies(doc, st, f, &names) else { return };
    let path_records = if path_route {
        let Ok(records) = paths::cope_records(doc, vals, f, st) else { return };
        records
    } else {
        BTreeMap::new()
    };
    let records: Vec<_> = produced
        .iter()
        .zip(ids)
        .map(|((index, _), id)| {
            let record = id.and_then(|id| {
                if path_route {
                    return path_records.get(&id).cloned();
                }
                stock_record_reference(doc, vals, f, st, profile, &id)
            });
            (*index, record)
        })
        .collect();
    for (index, record) in records {
        if let (Some(body), Some(record)) = (st.bodies.get_mut(index), record) {
            body.certify_round_member(record);
        }
    }
}

/// The record the reference gave the straight member on line `id`.
fn stock_record_reference(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    profile: &MemberProfile,
    id: &str,
) -> Option<crate::frame_cope::RoundMember> {
    let (plane, length, _, _) = member_section(doc, vals, f, st, id).ok()?;
    let piece = solidcraft_feature_frames::frames_route::stock_line(plane.origin, plane.offset(length).origin).ok()?;
    round_record(vals, profile, Vec2::ZERO, 0.0, &[piece], Some((plane, length))).ok().flatten()
}

type Line = [[f64; 2]; 2];

/// A sketch on XY of `lines`, the k-th with id `l<k+1>`.
fn lines_sketch(lines: &[Line]) -> FeatureKind {
    let mut sk = Sketch::new();
    for (k, [a, b]) in lines.iter().enumerate() {
        let a = sk.add_point(Vec2::new(a[0], a[1]), None).unwrap();
        let b = sk.add_point(Vec2::new(b[0], b[1]), None).unwrap();
        sk.add_line_pts(a, b, Some(format!("l{}", k + 1).as_str())).unwrap();
    }
    FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: sk }
}

fn tube(diameter: &str) -> serde_json::Value {
    json!({"kind": "round_tube", "diameter": diameter, "wall": "3"})
}

/// A design of one Frame Member along `lines` in the library `profile`, with `extra` fields; the
/// member feature's id.
fn frame(lines: &[Line], profile: serde_json::Value, extra: serde_json::Value) -> (Document, u64) {
    frame_on(lines_sketch(lines), profile, extra)
}

/// [`frame`] on the path sketch `path`.
fn frame_on(path: FeatureKind, profile: serde_json::Value, extra: serde_json::Value) -> (Document, u64) {
    let mut doc = Document::new("stock records");
    let sketch = doc.add_feature(path, None).unwrap();
    let mut kind = json!({"type": "frame_member", "path_sketch": sketch, "profile": {"source": "library", "profile": profile}});
    for (k, v) in extra.as_object().into_iter().flatten() {
        kind[k] = v.clone();
    }
    let id = doc.add_feature(serde_json::from_value(kind).unwrap(), None).unwrap();
    (doc, id)
}

/// Two rails 500 apart and `rungs` rungs between them, each rung ending on both rails' lines.
fn ladder(rungs: u32) -> Vec<Line> {
    let length = 200.0 * f64::from(rungs + 1);
    let mut lines = vec![[[0.0, 0.0], [length, 0.0]], [[0.0, 500.0], [length, 500.0]]];
    lines.extend((1..=rungs).map(|k| [[200.0 * f64::from(k), 0.0], [200.0 * f64::from(k), 500.0]]));
    lines
}

/// The design evaluated, no body certified yet.
fn evaluated(doc: &Document) -> ModelState {
    let mut model = crate::Model::new();
    model.evaluate(doc);
    let mut st = (*model.state()).clone();
    for b in &mut st.bodies {
        b.round_member = None;
    }
    st
}

/// What certification gave each body (its record printed, every number to the bit), and the frame
/// layouts and profile resolutions it took.
struct Certified {
    records: Vec<(String, Option<String>)>,
    layouts: usize,
    resolves: usize,
}

impl Certified {
    fn made(&self) -> usize {
        self.records.iter().filter(|(_, r)| r.is_some()).count()
    }
}

fn certify(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &ModelState, reference: bool) -> Certified {
    let mut st = st.clone();
    let path_route = paths::uses(&st, &f.kind).unwrap();
    SECTION_LAYOUTS.set(0);
    TUBE_RESOLVES.set(0);
    if reference {
        certify_stock_reference(doc, vals, f, &mut st, 0, path_route);
    } else {
        certify_stock(doc, vals, f, &mut st, 0, path_route);
    }
    let records = st.bodies.iter().map(|b| (b.name.to_string(), b.round_member.as_ref().map(|c| format!("{:?}", c.data)))).collect();
    Certified { records, layouts: SECTION_LAYOUTS.get(), resolves: TUBE_RESOLVES.get() }
}

/// The reference's certification and the batched one of `f` in `st`, which must agree body by body.
fn parity_with(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &ModelState) -> [Certified; 2] {
    let before = certify(doc, vals, f, st, true);
    let after = certify(doc, vals, f, st, false);
    assert_eq!(before.records, after.records, "feature {}", f.name);
    [before, after]
}

/// [`parity_with`] of feature `id` of `doc` as evaluated.
fn parity(doc: &Document, id: u64) -> [Certified; 2] {
    let st = evaluated(doc);
    parity_with(doc, &doc.evaluation_values(), doc.feature(id).unwrap(), &st)
}

#[test]
fn a_ladder_is_laid_out_once_for_all_its_members() {
    let lines = ladder(10);
    let (doc, id) = frame(&lines, tube("40"), json!({"body_name": "Rail"}));
    let [before, after] = parity(&doc, id);
    assert_eq!(after.made(), lines.len(), "{:?}", after.records);
    assert_eq!((before.layouts, before.resolves), (lines.len(), lines.len()));
    assert_eq!((after.layouts, after.resolves), (1, 1));
    assert!(before.layouts >= 10 * after.layouts && before.resolves >= 10 * after.resolves);
}

/// Members that cross, overlap along one line, share ends or run on from another's end are each
/// laid as on their own: no member's section depends on which others are asked with it.
#[test]
fn crossing_overlapping_and_touching_members_keep_their_own_sections() {
    let lines = [
        [[0.0, 0.0], [1000.0, 0.0]],
        [[500.0, -400.0], [500.0, 400.0]],
        [[600.0, 0.0], [1400.0, 0.0]],
        [[1000.0, 0.0], [1000.0, 600.0]],
        [[0.0, 0.0], [700.0, 700.0]],
        [[1000.0, 600.0], [0.0, 600.0]],
        [[250.0, 0.0], [250.0, 600.0]],
    ];
    let (doc, id) = frame(&lines, tube("48.3"), json!({"body_name": "Tube", "angle": "15"}));
    let [before, after] = parity(&doc, id);
    assert!(after.made() > 0, "{:?}", after.records);
    assert_eq!(after.layouts, 1);
    assert_eq!(before.layouts, lines.len());
}

/// A grouped frame lays each group out once for its own lines; a group's anchor, locate, angle
/// and mirror stay its own.
#[test]
fn a_grouped_frame_lays_each_group_out_once() {
    let lines = ladder(4);
    let groups = json!([
        {"lines": ["l1", "l2"], "angle": "30"},
        {"lines": ["l3", "l4"], "anchor": "bottom_left"},
        {"lines": ["l5", "l6"], "locate": [5.0, -5.0], "mirror": true, "body_name": "Rung"},
    ]);
    let (doc, id) = frame(&lines, tube("33.7"), json!({"groups": groups}));
    let [before, after] = parity(&doc, id);
    assert_eq!(after.made(), lines.len(), "{:?}", after.records);
    assert_eq!((before.layouts, before.resolves), (6, 6));
    assert_eq!((after.layouts, after.resolves), (3, 1));
}

/// A member trimmed to another keeps its trimmed start and length.
#[test]
fn a_trimmed_member_keeps_its_trimmed_section() {
    let lines = [[[0.0, 0.0], [1000.0, 0.0]], [[500.0, -300.0], [500.0, -50.0]], [[800.0, -300.0], [800.0, -100.0]]];
    let (mut doc, id) = frame(&lines, tube("40"), json!({"body_name": "Rail"}));
    let name = doc.feature(id).unwrap().name.clone();
    let trim = json!({"type": "frame_trim", "members": [{"feature": name, "line": "l2"}, {"feature": name, "line": "l3"}],
        "to": [{"type": "member", "member": {"feature": name, "line": "l1"}}]});
    doc.add_feature(serde_json::from_value(trim).unwrap(), None).unwrap();
    let st = evaluated(&doc);
    assert!(st.frame_members.iter().any(|m| m.feature == id && m.ends.iter().any(Option::is_some)), "the trim left no record");
    let [before, after] = parity_with(&doc, &doc.evaluation_values(), doc.feature(id).unwrap(), &st);
    assert!(after.made() > 0, "{:?}", after.records);
    assert!(after.layouts < before.layouts, "{} {}", before.layouts, after.layouts);
}

/// Any other profile has no record: nothing is laid out for it.
#[test]
fn a_profile_that_is_no_round_tube_lays_nothing_out() {
    let lines = ladder(5);
    let rect = json!({"kind": "rect_tube", "width": "40", "height": "40", "wall": "3"});
    let (doc, id) = frame(&lines, rect, json!({"body_name": "Rail"}));
    let [before, after] = parity(&doc, id);
    assert_eq!(after.made(), 0);
    assert_eq!(before.layouts, lines.len());
    assert_eq!((after.layouts, after.resolves), (0, 1));
}

/// A diameter that is not a number, infinite, huge, negative or nothing gives the reference's
/// answer: none where the profile cannot be resolved (and then nothing is laid out), else each
/// member's own.
#[test]
fn unresolvable_and_extreme_tube_sizes_match() {
    let (doc, id) = frame(&ladder(2), tube("40"), json!({"body_name": "Rail"}));
    let st = evaluated(&doc);
    let mut f = doc.feature(id).unwrap().clone();
    if let FeatureKind::FrameMember { profile, .. } = &mut f.kind {
        *profile = serde_json::from_value(json!({"source": "library", "profile": tube("D")})).unwrap();
    }
    for d in [40.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -40.0, 0.0, 1e-300, 40.0 + 1e-12] {
        let mut vals = doc.evaluation_values();
        vals.insert("D".into(), Value::length(d));
        let [before, after] = parity_with(&doc, &vals, &f, &st);
        assert!(after.layouts <= 1 && after.resolves <= 1, "{d}");
        if !d.is_finite() {
            assert_eq!((after.made(), after.layouts), (0, 0), "{d}");
        }
        if d == 40.0 {
            assert_eq!(after.made(), 4, "{:?}", after.records);
            assert_eq!(before.layouts, 4);
        }
    }
}

/// Each id gets the reference's answer for it alone: a body with no member, an unknown line,
/// a line asked twice and a line out of order included.
#[test]
fn stock_records_answer_each_id_on_its_own() {
    let (doc, id) = frame(&ladder(3), tube("40"), json!({"body_name": "Rail"}));
    let st = evaluated(&doc);
    let vals = doc.evaluation_values();
    let f = doc.feature(id).unwrap();
    let FeatureKind::FrameMember { profile, .. } = &f.kind else { panic!("not a frame member") };
    let ids: Vec<Option<String>> = [Some("l3"), None, Some("l1"), Some("l3"), Some("l9"), Some(""), Some("l2>l1"), Some("l5"), None]
        .into_iter()
        .map(|id| id.map(str::to_string))
        .collect();
    let want: Vec<_> = ids.iter().map(|id| id.as_deref().and_then(|id| stock_record_reference(&doc, &vals, f, &st, profile, id))).collect();
    SECTION_LAYOUTS.set(0);
    let got = stock_records(&doc, &vals, f, &st, profile, &ids);
    assert_eq!(SECTION_LAYOUTS.get(), 1);
    assert_eq!(format!("{got:?}"), format!("{want:?}"));
    assert!(got.iter().filter(|r| r.is_some()).count() >= 4, "{got:?}");
    // Nothing asked: nothing laid out or resolved.
    SECTION_LAYOUTS.set(0);
    TUBE_RESOLVES.set(0);
    assert_eq!(stock_records(&doc, &vals, f, &st, profile, &[None, None]).len(), 2);
    assert!(stock_records(&doc, &vals, f, &st, profile, &[]).is_empty());
    assert_eq!((SECTION_LAYOUTS.get(), TUBE_RESOLVES.get()), (0, 0));
}

/// A frame laid along a path keeps its path record, with no layout of straight sections. The
/// path is a line, a bend arc and a line, tangent where they meet, as continuous stock needs.
#[test]
fn a_path_frame_keeps_its_path_records() {
    let mut sk = Sketch::new();
    let start = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let bend = sk.add_point(Vec2::new(500.0, 0.0), None).unwrap();
    sk.add_line_pts(start, bend, Some("l1")).unwrap();
    sk.add_arc(Vec2::new(500.0, 200.0), Vec2::new(500.0, 0.0), Vec2::new(700.0, 200.0), [None, Some(bend), None], Some("a1")).unwrap();
    let arc_end = sk.points.len() - 1;
    let end = sk.add_point(Vec2::new(700.0, 600.0), None).unwrap();
    sk.add_line_pts(arc_end, end, Some("l2")).unwrap();
    let path = FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: sk };
    let (doc, id) = frame_on(path, tube("40"), json!({"body_name": "Rail", "lines": ["l1", "a1", "l2"], "continuous": true}));
    let [before, after] = parity(&doc, id);
    assert_eq!(after.made(), 1, "{:?}", after.records);
    assert_eq!((before.layouts, after.layouts), (0, 0));
}

/// Random frames on a coarse grid, so that lines share ends, cross, overlap and repeat.
#[test]
fn random_frames_match_member_by_member() {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let mut made = 0;
    for case in 0..6 {
        let count = 2 + next(6);
        let mut lines = Vec::new();
        while (lines.len() as u64) < count {
            let a = [100.0 * next(9) as f64, 100.0 * next(9) as f64];
            let b = [100.0 * next(9) as f64, 100.0 * next(9) as f64];
            if a != b {
                lines.push([a, b]);
            }
        }
        let diameter = ["20", "33.7", "48.3"][next(3) as usize];
        let angle = ["0", "15", "90"][next(3) as usize];
        let up = ["Z", "Y", "-X"][next(3) as usize];
        let (doc, id) = frame(&lines, tube(diameter), json!({"body_name": "Tube", "angle": angle, "up": up}));
        let [before, after] = parity(&doc, id);
        assert!(after.layouts <= 1 && after.layouts <= before.layouts, "case {case}");
        made += after.made();
    }
    assert!(made > 0, "no random frame was certified");
}

/// Frame layouts and profile resolutions of stock certification, before and after.
#[test]
#[ignore = "bench: prints the counts table"]
fn stock_certification_counts_bench() {
    let rect = json!({"kind": "rect_tube", "width": "40", "height": "40", "wall": "3"});
    let groups = json!([
        {"lines": (1..=8).map(|k| format!("l{k}")).collect::<Vec<_>>(), "angle": "30"},
        {"lines": (9..=16).map(|k| format!("l{k}")).collect::<Vec<_>>(), "anchor": "bottom_left"},
        {"lines": (17..=24).map(|k| format!("l{k}")).collect::<Vec<_>>()},
    ]);
    let scenarios = [
        ("ladder, 24 round tubes", tube("40"), json!({"body_name": "Rail"})),
        ("ladder, 24 round tubes in 3 groups", tube("40"), json!({"groups": groups})),
        ("ladder, 24 rect tubes", rect, json!({"body_name": "Rail"})),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    let speedup = |b: usize, a: usize| if a == 0 { "none left".to_string() } else { format!("{:.1}x", b as f64 / a as f64) };
    for (name, profile, extra) in scenarios {
        let (doc, id) = frame(&ladder(22), profile, extra);
        let [before, after] = parity(&doc, id);
        println!("| {name}: frame layouts | {} | {} | {} |", before.layouts, after.layouts, speedup(before.layouts, after.layouts));
        println!("| {name}: profile resolutions | {} | {} | {} |", before.resolves, after.resolves, speedup(before.resolves, after.resolves));
    }
}
