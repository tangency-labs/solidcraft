//! Regression and scaling tests for `joint.rigid_group`: the batched implementation must produce
//! the exact same joints, ids, snaps, and occurrence placements (bit for bit) as repeated
//! `joint.as_built` calls while solving the joint graph once with placement-only analysis.

use std::time::Instant;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::joints::{Joint, Snap};
use solidcraft_doc::{Document, Expr, FeatureKind, IDENTITY, Mat, Operation, point_expr};

use super::super::solve_counts;
use super::run;
use crate::Session;

fn mm(v: f64) -> Expr {
    Expr::new(format!("{v} mm"))
}

fn block(corner: [f64; 3], size: [f64; 3]) -> FeatureKind {
    FeatureKind::Box {
        corner: point_expr(Vec3::new(corner[0], corner[1], corner[2])),
        length: mm(size[0]),
        width: mm(size[1]),
        height: mm(size[2]),
        operation: Operation::NewBody,
        centred: false,
        turn: None,
    }
}

/// Exact right-angle rotations plus translation (no trig calls in app crates).
fn turned(kind: usize, t: [f64; 3]) -> Mat {
    let mut m = match kind % 4 {
        0 => IDENTITY,
        // +90 deg about Z
        1 => [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
        // +90 deg about X
        2 => [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
        // +90 deg about Y
        _ => [[0.0, 0.0, -1.0, 0.0], [0.0, 1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
    };
    m[3][0] = t[0];
    m[3][1] = t[1];
    m[3][2] = t[2];
    m
}

/// `n` plates plus a grounded `Base` and a free `Mover` joined by a slider `Rail`.
fn slider_assembly(n: usize) -> (Session, Vec<u64>) {
    let mut doc = Document::new("rigid group assembly");
    let base = doc.add_component(Some("Base"), 0).unwrap();
    doc.add_feature_in(block([-300.0, 0.0, 0.0], [10.0, 10.0, 10.0]), Some("Base block"), base).unwrap();
    let mover = doc.add_component(Some("Mover"), 0).unwrap();
    doc.add_feature_in(block([-280.0, 0.0, 0.0], [10.0, 10.0, 10.0]), Some("Mover block"), mover).unwrap();
    for i in 0..n {
        let c = doc.add_component(Some(&format!("Part {i}")), 0).unwrap();
        let corner = [30.0 * (i % 20) as f64, 30.0 * (i / 20) as f64, 0.0];
        doc.add_feature_in(block(corner, [20.0, 12.0, 6.0]), Some(&format!("Plate {i}")), c).unwrap();
    }
    for o in &mut doc.occurrences {
        o.grounded = o.component == base;
    }
    let mut s = Session::new(doc);
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [-290.0, 5.0, 5.0]}, "b": {"face": [-280.0, 5.0, 5.0]}, "name": "Rail"}));
    let ids: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.component != mover).map(|o| o.id).collect();
    (s, ids)
}

fn mat_bits(m: &Mat) -> [[u64; 4]; 4] {
    std::array::from_fn(|i| std::array::from_fn(|j| m[i][j].to_bits()))
}

fn vec3_bits(v: Vec3) -> [u64; 3] {
    [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
}

fn assert_snap_bit_equal(got: &Snap, want: &Snap, ctx: &str) {
    match (got, want) {
        (Snap::Frame { origin: o1, z: z1, x: x1 }, Snap::Frame { origin: o2, z: z2, x: x2 }) => {
            assert_eq!(vec3_bits(*o1), vec3_bits(*o2), "{ctx}: origin bits");
            assert_eq!(vec3_bits(*z1), vec3_bits(*z2), "{ctx}: z bits");
            assert_eq!(x1.map(vec3_bits), x2.map(vec3_bits), "{ctx}: x bits");
        }
        _ => assert_eq!(got, want, "{ctx}: snap"),
    }
}

fn assert_joint_bit_equal(got: &Joint, want: &Joint, idx: usize) {
    assert_eq!(got.id, want.id, "joint[{idx}].id");
    assert_eq!(got.name, want.name, "joint[{idx}].name");
    assert_eq!(got.kind, want.kind, "joint[{idx}].kind");
    assert_eq!(got.a.occurrence, want.a.occurrence, "joint[{idx}].a.occurrence");
    assert_eq!(got.a.inside, want.a.inside, "joint[{idx}].a.inside");
    assert_eq!(got.b.occurrence, want.b.occurrence, "joint[{idx}].b.occurrence");
    assert_eq!(got.b.inside, want.b.inside, "joint[{idx}].b.inside");
    assert_snap_bit_equal(&got.a.snap, &want.a.snap, &format!("joint[{idx}].a"));
    assert_snap_bit_equal(&got.b.snap, &want.b.snap, &format!("joint[{idx}].b"));
    assert_eq!(got.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), want.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
    assert_eq!(got.limits, want.limits, "joint[{idx}].limits");
    assert_eq!(got.flip, want.flip, "joint[{idx}].flip");
    assert_eq!(got.offset.to_bits(), want.offset.to_bits(), "joint[{idx}].offset");
    assert_eq!(got.angle.to_bits(), want.angle.to_bits(), "joint[{idx}].angle");
    assert_eq!(got.offset_xy.map(f64::to_bits), want.offset_xy.map(f64::to_bits), "joint[{idx}].offset_xy");
    assert_eq!(got.suppressed, want.suppressed, "joint[{idx}].suppressed");
    assert_eq!(got.exprs, want.exprs, "joint[{idx}].exprs");
    assert_eq!(got.captured, want.captured, "joint[{idx}].captured");
    assert_eq!(got.base_values, want.base_values, "joint[{idx}].base_values");
    assert_eq!(got.base_exprs, want.base_exprs, "joint[{idx}].base_exprs");
    assert_eq!(got.starts_at, want.starts_at, "joint[{idx}].starts_at");
    assert_eq!(got.constraint, want.constraint, "joint[{idx}].constraint");
    assert_eq!(got.dynamics, want.dynamics, "joint[{idx}].dynamics");
}

fn assert_sessions_bit_equal(got: &Session, want: &Session) {
    // The record of the group takes one id more than its joints.
    assert_eq!(got.doc.next_id, want.doc.next_id + 1, "next_id");
    assert_eq!(got.doc.assembly.joints.len(), want.doc.assembly.joints.len(), "joint count");
    for (i, (a, b)) in got.doc.assembly.joints.iter().zip(&want.doc.assembly.joints).enumerate() {
        assert_joint_bit_equal(a, b, i);
    }
    assert_eq!(got.doc.occurrences.len(), want.doc.occurrences.len(), "occurrence count");
    for (a, b) in got.doc.occurrences.iter().zip(&want.doc.occurrences) {
        assert_eq!(a.id, b.id);
        assert_eq!(mat_bits(&a.transform), mat_bits(&b.transform), "occurrence {} transform bits", a.id);
    }
    assert_eq!(got.joint_issues(), want.joint_issues(), "joint issues");
}

#[test]
fn rigid_group_matches_as_built_bit_for_bit() {
    let mut doc = Document::new("bit exact rigid group");
    let base = doc.add_component(Some("Base"), 0).unwrap();
    doc.add_feature_in(block([-300.0, 0.0, 0.0], [10.0, 10.0, 10.0]), Some("Base block"), base).unwrap();
    let mover = doc.add_component(Some("Mover"), 0).unwrap();
    doc.add_feature_in(block([-280.0, 0.0, 0.0], [10.0, 10.0, 10.0]), Some("Mover block"), mover).unwrap();
    let mut part_comps = Vec::new();
    for i in 0..10 {
        let c = doc.add_component(Some(&format!("Part{i}")), 0).unwrap();
        doc.add_feature_in(block([0.0, 0.0, 0.0], [12.0, 8.0, 4.0]), Some(&format!("Body{i}")), c).unwrap();
        part_comps.push(c);
    }
    let kit = doc.add_component(Some("Kit"), 0).unwrap();
    let sub_a = doc.add_component(Some("SubA"), kit).unwrap();
    let sub_b = doc.add_component(Some("SubB"), kit).unwrap();
    doc.add_feature_in(block([0.0, 0.0, 0.0], [6.0, 6.0, 6.0]), Some("SubA body"), sub_a).unwrap();
    doc.add_feature_in(block([0.0, 0.0, 0.0], [6.0, 6.0, 6.0]), Some("SubB body"), sub_b).unwrap();

    for (idx, o) in doc.occurrences.iter_mut().enumerate() {
        if o.component == base {
            o.grounded = true;
            o.transform = turned(0, [0.0, 0.0, 0.0]);
        } else if o.component != mover {
            o.transform = turned(idx, [10.3 * idx as f64, -4.7 * idx as f64, 2.25 * (idx % 3) as f64]);
        }
    }

    let mut s_group = Session::new(doc);
    run(
        &mut s_group,
        "joint.create",
        json!({"type": "slider", "a": {"face": [-290.0, 5.0, 5.0]}, "b": {"face": [-280.0, 5.0, 5.0]}, "name": "Rail"}),
    );
    let mut s_ref = s_group.scratch();

    let occ_of = |s: &Session, comp: u64| s.doc.occurrence_of(comp).unwrap().id;
    let base_occ = occ_of(&s_group, base);
    let kit_occ = occ_of(&s_group, kit);
    let sub_a_occ = occ_of(&s_group, sub_a);
    let sub_b_occ = occ_of(&s_group, sub_b);
    let mut expected_ids = vec![base_occ];
    let mut mixed_inputs: Vec<Value> = vec![json!(base_occ)];
    for (i, &c) in part_comps.iter().enumerate() {
        let oid = occ_of(&s_group, c);
        expected_ids.push(oid);
        match i % 3 {
            0 => mixed_inputs.push(json!(oid)),
            1 => mixed_inputs.push(json!(format!("Part{i}:1"))),
            _ => mixed_inputs.push(json!(format!("Part{i}"))),
        }
    }
    expected_ids.extend([kit_occ, sub_a_occ, sub_b_occ]);
    mixed_inputs.extend([json!("Kit"), json!("Kit:1/SubA:1"), json!(sub_b_occ)]);

    let r_group = run(&mut s_group, "joint.rigid_group", json!({"occurrences": mixed_inputs}));
    let first = expected_ids[0];
    let mut ref_made = Vec::new();
    for &other in expected_ids.iter().skip(1) {
        let r = run(&mut s_ref, "joint.as_built", json!({"type": "rigid", "a": first, "b": other, "name": format!("Rigid Group {first}:{other}")}));
        ref_made.push(r["joint"].as_u64().unwrap());
    }

    assert_eq!(r_group["joints"], json!(ref_made), "returned joint ids");
    assert_sessions_bit_equal(&s_group, &s_ref);
    let mut listed = run(&mut s_group, "joint.list", json!({}));
    assert_eq!(listed["joint_groups"], json!([{"id": r_group["group"], "name": "Rigid Group1", "joints": ref_made, "occurrences": expected_ids}]));
    listed.as_object_mut().unwrap().remove("joint_groups");
    assert_eq!(listed, run(&mut s_ref, "joint.list", json!({})));

    // Also check a rigid group anchored at root ("root" / 0).
    let mut root_group = Session::default();
    let p1 = super::part(&mut root_group, "R1", false);
    let p2 = super::part(&mut root_group, "R2", false);
    root_group.doc_mut().occurrences.iter_mut().find(|o| o.id == p1).unwrap().transform = turned(1, [15.5, -2.5, 3.0]);
    root_group.doc_mut().occurrences.iter_mut().find(|o| o.id == p2).unwrap().transform = turned(3, [-8.25, 11.0, 1.5]);
    root_group.refresh();
    let mut root_ref = root_group.scratch();
    let r_root = run(&mut root_group, "joint.rigid_group", json!({"occurrences": ["root", p1, p2]}));
    let mut root_ref_made = Vec::new();
    for other in [p1, p2] {
        let r = run(&mut root_ref, "joint.as_built", json!({"type": "rigid", "a": 0, "b": other, "name": format!("Rigid Group 0:{other}")}));
        root_ref_made.push(r["joint"].as_u64().unwrap());
    }
    assert_eq!(r_root["joints"], json!(root_ref_made));
    assert_sessions_bit_equal(&root_group, &root_ref);
}

#[test]
fn rigid_group_preserves_error_cases() {
    let mut s = Session::default();
    let a = super::part(&mut s, "A", true);
    let b = super::part(&mut s, "B", false);
    // Count bounds.
    assert!(s.execute("joint.rigid_group", &json!({"occurrences": [a]})).is_err());
    let too_many: Vec<u64> = (0..1001).map(|_| a).collect();
    assert!(s.execute("joint.rigid_group", &json!({"occurrences": too_many})).is_err());
    // Same occurrence twice as first and other.
    let err = s.execute("joint.rigid_group", &json!({"occurrences": [a, a]})).unwrap_err().to_string();
    assert!(err.contains("two different occurrences"), "{err}");
    // Unknown occurrence & bad element type.
    assert!(s.execute("joint.rigid_group", &json!({"occurrences": [a, "NoSuchPart"]})).is_err());
    assert!(s.execute("joint.rigid_group", &json!({"occurrences": [a, true]})).is_err());
    // Ambiguous component name.
    let _c1 = s.doc_mut().add_component(Some("Dup"), 0).unwrap();
    let _c2 = s.doc_mut().add_component(Some("Dup"), 0).unwrap();
    s.refresh();
    let err = s.execute("joint.rigid_group", &json!({"occurrences": [a, "Dup"]})).unwrap_err().to_string();
    assert!(err.contains("ambiguous component"), "{err}");
    // Failed calls must not leave partial joints behind.
    assert!(s.doc.assembly.joints.is_empty());
    // Valid call still succeeds afterwards.
    let ok = run(&mut s, "joint.rigid_group", json!({"occurrences": [a, b]}));
    assert_eq!(ok["joints"].as_array().map(Vec::len), Some(1));
}

/// Regression test for quadratic `joint.rigid_group`: tying 60 parts to the base must run one
/// placement-only solve (zero DOF solves, zero design copies in `apply_solution`), not one full
/// DOF solve per joint.
#[test]
fn rigid_group_solves_once_without_dof_analysis() {
    let (mut s, ids) = slider_assembly(60);
    solve_counts::take();
    solve_counts::take_copies();
    let r = run(&mut s, "joint.rigid_group", json!({"occurrences": ids}));
    assert_eq!(r["joints"].as_array().map(Vec::len), Some(60), "{r}");
    assert_eq!(solve_counts::take(), (1, 0), "joint.rigid_group should solve once with placement analysis");
    assert_eq!(solve_counts::take_copies(), 0, "as-built rigid group should not copy the design when solving");
    let drive = run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10, "quiet": true}));
    assert_eq!(drive["conflicts"], json!([]), "{drive}");
}

/// The group's joints as (id, part it is joined to, part it holds), in the design's order.
fn held(s: &Session) -> Vec<(u64, u64, u64)> {
    let a = &s.doc.assembly;
    a.joint_groups.iter().flat_map(|g| a.joints_of_group(g)).map(|j| (j.id, j.a.part(), j.b.part())).collect()
}

/// #9979: a rigid group is one entry. `joint.edit_rigid_group` sets its parts, keeps the joints of
/// those that stay, moves nothing, and is one undo step.
#[test]
fn a_rigid_group_is_edited_as_one() {
    let (mut s, ids) = slider_assembly(4);
    let r = run(&mut s, "joint.rigid_group", json!({"occurrences": ids[..3]}));
    let (group, made) = (r["group"].clone(), held(&s));
    assert_eq!(r["joints"], json!([made[0].0, made[1].0]));
    let listed = run(&mut s, "joint.list", json!({}));
    assert_eq!(listed["joint_groups"], json!([{"id": group, "name": "Rigid Group1", "joints": r["joints"], "occurrences": ids[..3]}]));

    // One part out, two in: the joint that stays is the same one, and every part stays where it is.
    let placed = |s: &Session| s.doc.occurrences.iter().map(|o| mat_bits(&o.transform)).collect::<Vec<_>>();
    let (before, places) = (s.doc.to_json(), placed(&s));
    let wanted = [ids[4], ids[0], ids[2], ids[3], ids[3]];
    let r = run(&mut s, "joint.edit_rigid_group", json!({"group": group, "occurrences": wanted}));
    let now = held(&s);
    assert_eq!(now[0], made[1], "the joint of the part that stays");
    assert_eq!(now.iter().map(|(_, a, b)| (*a, *b)).collect::<Vec<_>>(), [(ids[0], ids[2]), (ids[0], ids[4]), (ids[0], ids[3])]);
    assert_eq!((r["conflicts"].clone(), r["joints"].as_array().map(Vec::len)), (json!([]), Some(3)), "{r}");
    assert_eq!(s.doc.assembly.joints.len(), 4, "with the slider, and nothing left of the part taken out");
    assert_eq!(placed(&s), places);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before, "one undo step");

    // The part the others are joined to goes out: the first part listed takes its place.
    run(&mut s, "joint.edit_rigid_group", json!({"group": "Rigid Group1", "occurrences": [ids[1], ids[2]]}));
    assert_eq!(held(&s).iter().map(|(_, a, b)| (*a, *b)).collect::<Vec<_>>(), [(ids[1], ids[2])]);
    assert_eq!(placed(&s), places);
}

/// #9979: a new part takes the state its group is in, the group renames and suppresses as one, and
/// deleting its joints takes it apart with one solve.
#[test]
fn a_rigid_group_is_suppressed_renamed_and_deleted_as_one() {
    let (mut s, ids) = slider_assembly(4);
    let group = run(&mut s, "joint.rigid_group", json!({"occurrences": ids[..3]}))["group"].clone();
    let slider = s.doc.assembly.joints[0].id;
    let first: Vec<u64> = held(&s).iter().map(|h| h.0).collect();
    let feature = s.doc.features[0].id;
    run(&mut s, "timeline.group", json!({"name": "Fixed", "features": [feature], "joints": first}));
    run(&mut s, "browser.visibility", json!({"joints": first, "visible": false}));
    let r = run(&mut s, "joint.edit_rigid_group", json!({"group": group, "name": "  Frame ", "suppressed": true}));
    assert_eq!(r["name"], json!("Frame"));
    let suppressed = |s: &Session| s.doc.assembly.joints.iter().map(|j| j.suppressed).collect::<Vec<_>>();
    assert_eq!(suppressed(&s), [false, true, true]);
    run(&mut s, "joint.edit_rigid_group", json!({"group": "Frame", "occurrences": ids[..4]}));
    assert_eq!(suppressed(&s), [false, true, true, true], "a new part's joint is suppressed with the others");
    let all: Vec<u64> = held(&s).iter().map(|h| h.0).collect();
    assert!(all.iter().all(|j| !s.joint_visible(*j)), "and hidden with them");
    assert_eq!(s.doc.timeline_groups[0].joints.iter().copied().collect::<Vec<u64>>(), all, "and in their folder");
    run(&mut s, "joint.edit_rigid_group", json!({"group": "Frame", "suppressed": false}));

    // Asking for what it is makes no undo step.
    let steps = s.revision;
    run(&mut s, "joint.edit_rigid_group", json!({"group": "Frame", "name": "Frame", "suppressed": false, "occurrences": ids[..4]}));
    assert_eq!(s.revision, steps);

    // Saved and opened again, it is still one group.
    let opened: Document = Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(opened.assembly.joint_groups, s.doc.assembly.joint_groups);

    // A second group takes the next free name, and one joint deleted alone leaves the others.
    let other = run(&mut s, "joint.rigid_group", json!({"occurrences": [ids[4], ids[1]]}))["joints"][0].clone();
    assert_eq!(s.doc.assembly.joint_groups[1].name, "Rigid Group1");
    run(&mut s, "joint.delete", json!({"joint": other}));
    assert_eq!(s.doc.assembly.joint_groups.len(), 1, "a group goes with its last joint");
    run(&mut s, "joint.delete", json!({"joint": all[0]}));
    assert_eq!(held(&s).len(), 2);
    solve_counts::take();
    run(&mut s, "selection.delete", json!({"joints": all[1..]}));
    assert_eq!(s.doc.assembly.joints.iter().map(|j| j.id).collect::<Vec<_>>(), [slider]);
    assert!(s.doc.assembly.joint_groups.is_empty());
}

#[test]
fn editing_a_rigid_group_refuses_what_it_cannot_do() {
    let (mut s, ids) = slider_assembly(2);
    run(&mut s, "joint.rigid_group", json!({"occurrences": ids}));
    let before = s.doc.to_json();
    for p in [
        json!({}),
        json!({"group": 99_999_999}),
        json!({"group": "Rail"}),
        json!({"group": "Rigid Group1", "occurrences": [ids[0]]}),
        json!({"group": "Rigid Group1", "occurrences": [ids[0], ids[0]]}),
        json!({"group": "Rigid Group1", "occurrences": [ids[0], "NoSuchPart"]}),
        json!({"group": "Rigid Group1", "occurrences": vec![ids[0]; 1001]}),
        json!({"group": "Rigid Group1", "name": "n".repeat(129)}),
        json!({"group": "Rigid Group1", "suppressed": "yes"}),
    ] {
        assert!(s.execute("joint.edit_rigid_group", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
}

/// Measures `joint.rigid_group` wall time and solve counts for 50, 200, and 600 parts.
/// Override sizes with `RIGID_GROUP_SIZES=50,200,600`.
#[test]
#[ignore = "perf benchmark: run with --exact --ignored --nocapture --test-threads=1"]
fn rigid_group_scaling_bench() {
    let sizes: Vec<usize> = std::env::var("RIGID_GROUP_SIZES")
        .ok()
        .map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect::<Vec<usize>>())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec![50, 200, 600]);
    for n in sizes {
        let (base, ids) = slider_assembly(n);
        let params = json!({"occurrences": ids});
        let mut times_ms = Vec::new();
        let mut last_counts = (0usize, 0usize);
        let mut last_copies = 0usize;
        let mut last_joints = 0usize;
        for _ in 0..5 {
            let mut trial = base.scratch();
            solve_counts::take();
            solve_counts::take_copies();
            let t = Instant::now();
            let r = run(&mut trial, "joint.rigid_group", params.clone());
            let took = t.elapsed().as_secs_f64() * 1000.0;
            last_counts = solve_counts::take();
            last_copies = solve_counts::take_copies();
            last_joints = r["joints"].as_array().map_or(0, Vec::len);
            times_ms.push(took);
        }
        times_ms.sort_by(|a, b| a.total_cmp(b));
        let min = times_ms[0];
        let median = times_ms[times_ms.len() / 2];
        let max = times_ms[times_ms.len() - 1];
        println!(
            "RIGID_GROUP_PERF n={n} median_ms={median:.2} min_ms={min:.2} max_ms={max:.2} solves={} dof_solves={} copies={} joints={last_joints}",
            last_counts.0, last_counts.1, last_copies
        );
    }
}
