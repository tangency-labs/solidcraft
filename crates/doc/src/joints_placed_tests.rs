use std::cell::Cell;

use super::*;
use crate::rigid;

fn occurrence(id: u64, component: u64, parent: u64, x: f64) -> Occurrence {
    let mut transform = IDENTITY;
    transform[3][0] = x;
    Occurrence {
        id,
        component,
        parent,
        name: format!("c{component}:{id}"),
        transform,
        base_transform: None,
        grounded: false,
        bom_type: None,
        expressed_moves: Vec::new(),
    }
}

fn pose(occurrence: u64, inner: u64, x: f64) -> PlacedPose {
    let mut transform = IDENTITY;
    transform[3][0] = x;
    PlacedPose { occurrence, through: Vec::new(), inner, transform }
}

/// Component 1 placed twice in the design (10 and 11), holding component 2 once (20).
fn two_of_one() -> Document {
    Document { occurrences: vec![occurrence(10, 1, 0, 100.0), occurrence(11, 1, 0, 200.0), occurrence(20, 2, 1, 5.0)], ..Document::default() }
}

#[test]
fn the_inner_occurrences_a_flexible_occurrences_joints_move() {
    // From what stays with the occurrence (`None`), through any number of joints.
    assert_eq!(moving(&[[None, Some(1)], [Some(1), Some(2)]]), BTreeSet::from([1, 2]));
    assert_eq!(moving(&[[Some(2), Some(1)], [Some(1), None]]), BTreeSet::from([1, 2]));
    // Nothing stays: the first joint's first side does, and what is joined to it moves.
    assert_eq!(moving(&[[Some(1), Some(2)], [Some(2), Some(3)]]), BTreeSet::from([2, 3]));
    // Occurrences joined only to each other, beside some that are held, stay where they are.
    assert_eq!(moving(&[[None, Some(1)], [Some(5), Some(6)]]), BTreeSet::from([1]));
    assert!(moving::<u64>(&[[None, None]]).is_empty());
    assert!(moving(&[[Some(4), Some(4)]]).is_empty());
    assert!(moving::<u64>(&[]).is_empty());
    // A long chain given from its far end is one walk, not one pass for each of its joints.
    let chain: Vec<[Option<u64>; 2]> = (0..5000u64).rev().map(|k| [Some(k + 1), (k > 0).then_some(k)]).collect();
    assert_eq!(moving(&chain).len(), 5000);
}

#[test]
fn a_pose_is_for_one_occurrence_and_evaluation_does_not_see_it() {
    let mut doc = two_of_one();
    doc.assembly.poses = vec![pose(11, 20, 7.0)];
    let shown = |doc: &Document, path: &[u64]| doc.path_placement(path).map(|(_, m)| m[3][0]);
    assert_eq!((shown(&doc, &[10, 20]), shown(&doc, &[11, 20])), (Some(105.0), Some(207.0)));
    let inner = |placements: Vec<(u64, Vec<u64>, Mat)>| {
        let mut at: Vec<(Vec<u64>, f64)> =
            placements.into_iter().filter(|(_, path, _)| path.len() == 2).map(|(_, path, m)| (path, m[3][0])).collect();
        at.sort_by(|a, b| a.0.cmp(&b.0));
        at
    };
    assert_eq!(inner(doc.placements()), [(vec![10, 20], 105.0), (vec![11, 20], 207.0)]);
    assert_eq!(inner(doc.placements_as_designed()), [(vec![10, 20], 105.0), (vec![11, 20], 205.0)]);
    assert_eq!(doc.posed_worlds().into_iter().map(|copy| (copy.occurrence, copy.inner, copy.world[3][0])).collect::<Vec<_>>(), [(11, 20, 207.0)]);
    // The first occurrence's copy is what the inner occurrence's own id stands for.
    doc.assembly.poses = vec![pose(10, 20, 9.0)];
    assert_eq!(crate::joints::occurrence_world(&doc, 20)[3][0], 109.0);
    assert_eq!(shown(&doc, &[11, 20]), Some(205.0));
}

#[test]
fn a_pose_a_hair_from_the_design_is_still_posed_for_picks() {
    let mut doc = two_of_one();
    doc.occurrences.iter_mut().find(|o| o.id == 20).unwrap().transform = IDENTITY;
    doc.assembly.poses = vec![PlacedPose { occurrence: 11, through: Vec::new(), inner: 20, transform: rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, 2e-7) }];
    // The viewport shows this pose, so a frame read from the design would not match the face
    // under the pointer: it is posed, although the joint writer would treat the step as rounding.
    assert!(doc.path_is_posed(&[11, 20]));
    assert!(!doc.path_is_posed(&[10, 20]), "the other copy stands as designed");
}

#[test]
fn poses_are_kept_in_order_one_for_each_pair() {
    let mut doc = two_of_one();
    doc.assembly.poses = vec![pose(11, 20, 1.0), pose(10, 20, 2.0), pose(11, 20, 3.0)];
    doc.assembly.order_poses();
    assert_eq!(doc.assembly.poses, [pose(10, 20, 2.0), pose(11, 20, 1.0)]);
    // The solver's placement of a copy becomes its pose, in the frame of its occurrence.
    let mut world = IDENTITY;
    world[3][0] = 250.0;
    let copy = |occurrence: u64, inner: u64, world: Mat| PlacedCopy { occurrence, through: Vec::new(), inner, world };
    assert!(Document::apply_placed(&mut doc, &[copy(11, 20, world)]));
    assert_eq!(doc.assembly.poses, [pose(10, 20, 2.0), pose(11, 20, 50.0)]);
    assert!(!Document::apply_placed(&mut doc, &[copy(11, 20, world)]), "the same again changes nothing");
    // One that is no placement of an occurrence is not kept.
    world[3][0] = f64::NAN;
    assert!(!Document::apply_placed(&mut doc, &[copy(11, 20, world)]));
    assert!(!Document::apply_placed(&mut doc, &[copy(11, 99, IDENTITY), copy(99, 20, IDENTITY)]), "occurrences the design has not got");
}

#[test]
fn a_side_on_an_inner_occurrence_names_it_through_its_subassembly() {
    let mut doc = two_of_one();
    let tree = LinkTree { occurrences: std::collections::BTreeMap::from([(1, 20)]), ..LinkTree::default() };
    doc.links.insert(
        1,
        crate::DesignLink {
            path: "unit.sc".into(),
            feature: 0,
            configuration: None,
            configuration_identity: None,
            parameters: Default::default(),
            inherited: Vec::new(),
            source_names: Vec::new(),
            inherited_metadata: Default::default(),
            file_sha256: None,
            step_names: None,
            canvases: None,
            importer: None,
            tree: Some(tree),
        },
    );
    let frame = Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) };
    let through = doc.through_subassembly(&JointOrigin::new(20, frame.clone()));
    assert_eq!((through.occurrence, through.inside.clone()), (10, vec![20]), "the first occurrence's");
    // One on the subassembly's occurrence, or outside any, stays as it is.
    assert_eq!(doc.through_subassembly(&JointOrigin::new(11, frame.clone())), JointOrigin::new(11, frame.clone()));
    assert_eq!(doc.through_subassembly(&through), through);
}

/// Component 1 is a linked subassembly placed twice (10 and 11, both grounded). Inside it: a
/// base (20), which its design holds still, an arm (21), and component 4 twice (30 and 31) with
/// a pin (40) in it. Each occurrence is flexible, with the design's slider between base and arm
/// for itself (100 at 3, 101 at 8); occurrence 10 also has one between the base and the pin of
/// the first place of component 4 (102).
fn two_flexible() -> Document {
    let frame = || Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) };
    let side = |top: u64, inside: &[u64]| JointOrigin { occurrence: top, inside: inside.to_vec(), snap: frame() };
    let slider = |id: u64, a: JointOrigin, b: JointOrigin, value: f64| Joint {
        id,
        name: format!("J{id}"),
        kind: super::super::JointKind::Slider,
        a,
        b,
        values: vec![value],
        limits: vec![None],
        flip: true,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
        dynamics: Vec::new(),
        reverse: false,
    };
    let mut doc = Document {
        occurrences: vec![
            Occurrence { grounded: true, ..occurrence(10, 1, 0, 100.0) },
            Occurrence { grounded: true, ..occurrence(11, 1, 0, 200.0) },
            occurrence(20, 2, 1, 5.0),
            occurrence(21, 3, 1, 5.0),
            occurrence(30, 4, 1, 0.0),
            occurrence(31, 4, 1, 50.0),
            occurrence(40, 5, 4, 1.0),
        ],
        ..Document::default()
    };
    let tree = LinkTree {
        occurrences: BTreeMap::from([(1, 20), (2, 21), (3, 30), (4, 31), (5, 40)]),
        fixed: BTreeSet::from([20]),
        flexible: BTreeMap::from([(10, BTreeMap::from([(7, 100), (8, 102)])), (11, BTreeMap::from([(7, 101)]))]),
        ..LinkTree::default()
    };
    doc.links.insert(
        1,
        crate::DesignLink {
            path: "unit.sc".into(),
            feature: 0,
            configuration: None,
            configuration_identity: None,
            parameters: Default::default(),
            inherited: Vec::new(),
            source_names: Vec::new(),
            inherited_metadata: Default::default(),
            file_sha256: None,
            step_names: None,
            canvases: None,
            importer: None,
            tree: Some(tree),
        },
    );
    doc.assembly.joints = vec![
        slider(100, side(10, &[20]), side(10, &[21]), 3.0),
        slider(101, side(11, &[20]), side(11, &[21]), 8.0),
        slider(102, side(10, &[20]), side(10, &[30, 40]), 2.0),
    ];
    doc
}

/// Two flexible occurrences of one subassembly (`two_flexible`) are solved each on its own copy
/// of what its joints move: a side on a moved part is on a copy with an id of its own, a side on
/// the part the design holds still stays on the occurrence. The solution names no copy's id,
/// becomes poses of the design, and a second solve moves nothing.
#[test]
fn each_flexible_occurrence_has_its_own_copy_in_the_solve_and_the_design_is_not_copied() {
    let doc = two_flexible();
    let st = ModelState::default();
    let expanded = expand(&doc, &st).expect("flexible occurrences");
    // A side on what the joints move is on a copy, one for each occurrence, with an id above
    // the design's own (40); a side on the base, which the design holds still, stays on the
    // occurrence. Only the joints and motion links are the solver's own.
    let sides: Vec<(u64, usize, u64, usize)> =
        expanded.assembly.joints.iter().map(|j| (j.a.occurrence, j.a.inside.len(), j.b.occurrence, j.b.inside.len())).collect();
    assert_eq!(sides, [(10, 1, 41, 0), (11, 1, 43, 0), (10, 1, 42, 0)]);
    assert!(expanded.assembly.poses.is_empty() && expanded.assembly.studies.is_empty());
    let sol = super::super::solve(&doc, &st);
    assert!(sol.errors.is_empty() && sol.conflicts.is_empty(), "{:?} {:?}", sol.errors, sol.conflicts);
    let round = |v: f64| (v * 1e6).round() / 1e6;
    let placed: Vec<(u64, u64, f64, f64)> =
        sol.placed.iter().map(|copy| (copy.occurrence, copy.inner, round(copy.world[3][0]), round(copy.world[3][2].abs()))).collect();
    assert_eq!(placed, [(10, 21, 105.0, 3.0), (10, 40, 105.0, 2.0), (11, 21, 205.0, 8.0)]);
    assert!(sol.world.keys().all(|id| *id <= 40) && sol.fixed.iter().all(|id| *id <= 40), "no id of a copy is left: {:?}", sol.world.keys());
    // An inner occurrence has the degrees of freedom of what carries it, in the first
    // occurrence: the base those of the grounded occurrence, the arm its copy's one.
    assert_eq!((sol.dof.get(&20), sol.dof.get(&21), sol.dof.get(&40)), (Some(&0), Some(&1), Some(&1)));
    let mut doc = doc;
    assert!(doc.apply_joint_solution(&sol));
    let poses: Vec<(u64, u64, f64, f64)> =
        doc.assembly.poses.iter().map(|p| (p.occurrence, p.inner, round(p.transform[3][0]), round(p.transform[3][2].abs()))).collect();
    assert_eq!(poses, [(10, 21, 5.0, 3.0), (10, 40, 5.0, 2.0), (11, 21, 5.0, 8.0)]);
    assert!(!doc.apply_joint_solution(&super::super::solve(&doc, &st)), "solved again, nothing moves");
}

#[test]
fn a_joint_side_is_on_a_copy_on_what_carries_it_or_on_a_second_place() {
    let doc = two_flexible();
    let frame = || Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) };
    let side = |top: u64, inside: &[u64]| JointOrigin { occurrence: top, inside: inside.to_vec(), snap: frame() };
    let sides = [side(11, &[21]), side(11, &[20]), side(10, &[30, 40]), side(10, &[31, 40]), side(21, &[]), side(10, &[]), side(11, &[30, 40])];
    assert_eq!(
        doc.sides_inside(&sides.iter().collect::<Vec<_>>()),
        [
            Inside::Moved { top: 11, inner: 21, copy: 43 },
            Inside::With { top: 11 },
            Inside::Moved { top: 10, inner: 40, copy: 42 },
            // The pin in the second place of component 4: the joints move the first place's.
            Inside::Elsewhere { top: 10 },
            // Named alone, an inner occurrence is the first occurrence's.
            Inside::Moved { top: 10, inner: 21, copy: 41 },
            Inside::Outside,
            // Occurrence 11 has no joint to the pin: it moves with 11 as one.
            Inside::With { top: 11 },
        ]
    );
    // A joint to a second place is left out of the solve and reported, not solved a step late.
    let mut doc = doc;
    let mut stray = doc.assembly.joints.first().cloned().expect("a joint");
    (stray.id, stray.name, stray.a, stray.b) = (103, "Stray".into(), side(11, &[]), side(10, &[31, 40]));
    doc.assembly.joints.push(stray);
    let sol = super::super::solve(&doc, &ModelState::default());
    assert_eq!(sol.errors.iter().map(|(id, _, why)| (*id, why.contains("second place"))).collect::<Vec<_>>(), [(103, true)]);
    assert_eq!(sol.placed.len(), 3, "the other joints are solved as before");
}

/// `stand_in` by the path an occurrence inside `two_flexible`'s subassembly is picked along: what
/// a joint moves stands on its own copy, the same occurrence in a place the joint does not reach
/// stands for itself, and what no joint moves is carried by the subassembly's occurrence, as the
/// arm is in a design with rigid occurrences only.
#[test]
fn what_the_solver_moves_for_an_occurrence_inside_a_subassembly() {
    let doc = two_flexible();
    let expanded = expand(&doc, &ModelState::default());
    let stood = |occurrence: u64, path: &[u64]| {
        let (id, carry) = stand_in(&doc, expanded.as_ref(), occurrence, path);
        (id, carry[3][0])
    };
    // The arm: each occurrence's own copy; without a path, the first occurrence's.
    assert_eq!((stood(21, &[10, 21]), stood(21, &[11, 21]), stood(21, &[])), ((41, 0.0), (43, 0.0), (41, 0.0)));
    // The base moves with its occurrence, which carries it from where it is inside (x 5).
    assert_eq!((stood(20, &[11, 20]), stood(20, &[])), ((11, 5.0), (10, 5.0)));
    // The pin: its copy in the first place of component 4; nothing in the second place, and
    // occurrence 11, which has no joint to it, carries it as one (x 0 + 1).
    assert_eq!((stood(40, &[10, 30, 40]), stood(40, &[10, 31, 40]), stood(40, &[11, 30, 40])), ((42, 0.0), (40, 0.0), (11, 1.0)));
    // An occurrence of the subassembly stands for itself.
    assert_eq!(stood(10, &[10]), (10, 0.0));
    // A design with rigid occurrences only is solved as it is: nothing is made for the solve.
    let mut rigid = two_flexible();
    rigid.assembly.joints.clear();
    for link in rigid.links.values_mut() {
        link.tree.as_mut().expect("a tree").flexible.clear();
    }
    assert!(expand(&rigid, &ModelState::default()).is_none());
    assert_eq!(stand_in(&rigid, None, 21, &[11, 21]).0, 11);
}

#[test]
fn a_pose_kept_from_the_linked_design_shows_where_no_pose_of_this_design_says_otherwise() {
    // A pose the linked design has for a flexible subassembly inside it is kept for the
    // occurrence that stands for that subassembly (30, of component 4), and shows wherever
    // that occurrence does; a pose of the occurrence at the top is for what its own joints move.
    let mut doc = two_flexible();
    doc.assembly.poses = vec![pose(10, 21, 6.0), pose(30, 40, 9.0)];
    doc.assembly.order_poses();
    let shown = |path: &[u64]| doc.path_placement(path).map(|(_, m)| m[3][0]);
    assert_eq!((shown(&[10, 21]), shown(&[11, 21])), (Some(106.0), Some(205.0)));
    assert_eq!((shown(&[10, 30, 40]), shown(&[11, 30, 40]), shown(&[10, 31, 40])), (Some(109.0), Some(209.0), Some(151.0)));
}

/// Component 1 is a unit, a linked subassembly placed twice (10 flexible and grounded, 11 rigid).
/// Inside it are two occurrences of a hinge (20 and 21, component 2), each with an arm (31,
/// component 3) one along x. The hinges are flexible in the unit's own design, which holds both
/// still, so the link keeps them as `nested`, and the flexible unit has each hinge's slider for
/// itself: joint 100 between hinge 20 and its arm at 3, joint 101 between hinge 21 and its arm
/// at 8. The linked design was saved with the first hinge's arm at 4 (the pose for 20).
fn two_hinges_in_a_unit() -> Document {
    let frame = || Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) };
    let side = |inside: &[u64]| JointOrigin { occurrence: 10, inside: inside.to_vec(), snap: frame() };
    let slider = |id: u64, hinge: u64, value: f64| Joint {
        id,
        name: format!("J{id}"),
        kind: super::super::JointKind::Slider,
        a: side(&[hinge]),
        b: side(&[hinge, 31]),
        values: vec![value],
        limits: vec![None],
        flip: true,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
        dynamics: Vec::new(),
        reverse: false,
    };
    let mut doc = Document {
        occurrences: vec![
            Occurrence { grounded: true, ..occurrence(10, 1, 0, 100.0) },
            occurrence(11, 1, 0, 200.0),
            occurrence(20, 2, 1, 5.0),
            occurrence(21, 2, 1, 50.0),
            occurrence(31, 3, 2, 1.0),
        ],
        ..Document::default()
    };
    let tree = LinkTree {
        occurrences: BTreeMap::from([(1, 20), (2, 21), (3, 31)]),
        fixed: BTreeSet::from([20, 21]),
        nested: BTreeSet::from([20, 21]),
        flexible: BTreeMap::from([(10, BTreeMap::from([(7, 100), (8, 101)]))]),
        ..LinkTree::default()
    };
    doc.links.insert(
        1,
        crate::DesignLink {
            path: "unit.sc".into(),
            feature: 0,
            configuration: None,
            configuration_identity: None,
            parameters: Default::default(),
            inherited: Vec::new(),
            source_names: Vec::new(),
            inherited_metadata: Default::default(),
            file_sha256: None,
            step_names: None,
            canvases: None,
            importer: None,
            tree: Some(tree),
        },
    );
    doc.assembly.joints = vec![slider(100, 20, 3.0), slider(101, 21, 8.0)];
    let mut saved = IDENTITY;
    saved[3] = [1.0, 0.0, 4.0, 1.0];
    doc.assembly.poses = vec![PlacedPose { occurrence: 20, through: Vec::new(), inner: 31, transform: saved }];
    doc
}

/// Flexibility two levels down (`two_hinges_in_a_unit`): the flexible unit has one copy of the
/// arm under each of its two hinges, each moved by its own joint, and this design's poses come
/// before the one the linked design was saved with. The rigid unit goes on showing the linked
/// design as it was saved.
#[test]
fn a_flexible_occurrence_has_a_copy_under_each_flexible_occurrence_inside_it() {
    let doc = two_hinges_in_a_unit();
    let st = ModelState::default();
    let shown =
        |doc: &Document, path: &[u64]| doc.path_placement(path).map(|(_, m)| ((m[3][0] * 1e6).round() / 1e6, (m[3][2].abs() * 1e6).round() / 1e6));
    // Before any solve: the first hinge's arm is where the linked design was saved with it,
    // in both units; the second hinge's arm where its own design has it.
    assert_eq!((shown(&doc, &[10, 20, 31]), shown(&doc, &[11, 20, 31])), (Some((106.0, 4.0)), Some((206.0, 4.0))));
    assert_eq!((shown(&doc, &[10, 21, 31]), shown(&doc, &[11, 21, 31])), (Some((151.0, 0.0)), Some((251.0, 0.0))));
    // The solve has one copy of the arm for each hinge of the flexible unit: the same inner
    // occurrence, under hinge 20 and under hinge 21.
    let sol = super::super::solve(&doc, &st);
    assert!(sol.errors.is_empty() && sol.conflicts.is_empty(), "{:?} {:?}", sol.errors, sol.conflicts);
    let round = |v: f64| (v * 1e6).round() / 1e6;
    let placed: Vec<(u64, Vec<u64>, u64, f64, f64)> =
        sol.placed.iter().map(|c| (c.occurrence, c.through.clone(), c.inner, round(c.world[3][0]), round(c.world[3][2].abs()))).collect();
    // Each arm's origin on its hinge's (x 105 and 150), slid by its own joint's value.
    assert_eq!(placed, [(10, vec![20], 31, 105.0, 3.0), (10, vec![21], 31, 150.0, 8.0)]);
    let mut doc = doc;
    assert!(doc.apply_joint_solution(&sol));
    // This design's poses come before the one kept from the linked design, for the flexible
    // unit only: the rigid unit still shows the linked design as it was saved.
    assert_eq!((shown(&doc, &[10, 20, 31]), shown(&doc, &[10, 21, 31])), (Some((105.0, 3.0)), Some((150.0, 8.0))));
    assert_eq!((shown(&doc, &[11, 20, 31]), shown(&doc, &[11, 21, 31])), (Some((206.0, 4.0)), Some((251.0, 0.0))));
    let keys: Vec<(u64, Vec<u64>, u64)> = doc.assembly.poses.iter().map(|p| (p.occurrence, p.through.clone(), p.inner)).collect();
    assert_eq!(keys, [(10, vec![20], 31), (10, vec![21], 31), (20, vec![], 31)]);
    assert!(!doc.apply_joint_solution(&super::super::solve(&doc, &st)), "solved again, nothing moves");
    // What the solver moves for the arm picked in each place.
    let expanded = expand(&doc, &st);
    let stood = |path: &[u64]| stand_in(&doc, expanded.as_ref(), 31, path).0;
    assert_eq!((stood(&[10, 20, 31]), stood(&[10, 21, 31]), stood(&[11, 20, 31])), (32, 33, 11));
    // A side on each copy is its own; two sides on one copy are moved together.
    let frame = || Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) };
    let side = |inside: &[u64]| JointOrigin { occurrence: 10, inside: inside.to_vec(), snap: frame() };
    let sides = [side(&[20, 31]), side(&[21, 31]), side(&[20])];
    assert_eq!(
        doc.sides_inside(&sides.iter().collect::<Vec<_>>()),
        [Inside::Moved { top: 10, inner: 31, copy: 32 }, Inside::Moved { top: 10, inner: 31, copy: 33 }, Inside::With { top: 10 }]
    );
    // As a design that links this one carries them: a frame on the copy, named through the
    // unit, and a frame on the unit for what moves with it.
    let solved = doc.sides_as_solved(&st, &sides.iter().collect::<Vec<_>>());
    let named: Vec<(u64, Vec<u64>)> = solved.iter().map(|s| s.as_ref().map(|s| (s.occurrence, s.inside.clone())).unwrap()).collect();
    assert_eq!(named, [(10, vec![20, 31]), (10, vec![21, 31]), (10, vec![])]);
    assert_eq!(doc.flexible_at_any_depth(), BTreeSet::from([10, 20, 21]));
}

/// Component 1 is a unit, a linked subassembly placed once (10, flexible and grounded, at x 100).
/// Inside it are a base (20, at x 5), which its design holds still, and a carriage (21,
/// component 3, at x 50) with an arm (31, component 4) in it. The carriage is flexible in the
/// unit's own design, and that design's joints move it: the link keeps it as `nested` and not as
/// `fixed`, and the flexible unit has both of that design's sliders for itself. Joint 100 is
/// between the base and the carriage at 5, joint 101 between the carriage and its arm at 4, and
/// each puts its B side's origin on its A side's, slid along z by its value. The linked design
/// was saved with the arm at x 1 and z 2 in the carriage (the pose for 21).
fn an_arm_on_a_carriage_that_moves() -> Document {
    let frame = || Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) };
    let side = |inside: &[u64]| JointOrigin { occurrence: 10, inside: inside.to_vec(), snap: frame() };
    let slider = |id: u64, a: JointOrigin, b: JointOrigin, value: f64| Joint {
        id,
        name: format!("J{id}"),
        kind: super::super::JointKind::Slider,
        a,
        b,
        values: vec![value],
        limits: vec![None],
        flip: true,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
        dynamics: Vec::new(),
        reverse: false,
    };
    let mut doc = Document {
        occurrences: vec![
            Occurrence { grounded: true, ..occurrence(10, 1, 0, 100.0) },
            occurrence(20, 2, 1, 5.0),
            occurrence(21, 3, 1, 50.0),
            occurrence(31, 4, 3, 1.0),
        ],
        ..Document::default()
    };
    let tree = LinkTree {
        occurrences: BTreeMap::from([(1, 20), (2, 21), (3, 31)]),
        fixed: BTreeSet::from([20]),
        nested: BTreeSet::from([21]),
        flexible: BTreeMap::from([(10, BTreeMap::from([(7, 100), (8, 101)]))]),
        ..LinkTree::default()
    };
    doc.links.insert(
        1,
        crate::DesignLink {
            path: "unit.sc".into(),
            feature: 0,
            configuration: None,
            configuration_identity: None,
            parameters: Default::default(),
            inherited: Vec::new(),
            source_names: Vec::new(),
            inherited_metadata: Default::default(),
            file_sha256: None,
            step_names: None,
            canvases: None,
            importer: None,
            tree: Some(tree),
        },
    );
    doc.assembly.joints = vec![slider(100, side(&[20]), side(&[21]), 5.0), slider(101, side(&[21]), side(&[21, 31]), 4.0)];
    let mut saved = IDENTITY;
    saved[3] = [1.0, 0.0, 2.0, 1.0];
    doc.assembly.poses = vec![PlacedPose { occurrence: 21, through: Vec::new(), inner: 31, transform: saved }];
    doc
}

/// A copy inside another copy is posed in the copy above it as the same solve leaves that one.
/// The base's origin is at x 100 + 5, so the carriage first stands at (105, z 5) and its arm 4
/// on from it, at z 9. Then the carriage is driven to 10 while it has a pose already, and the
/// solve places the arm at 10 + 4 = 14. Read against the pose the carriage had before that solve
/// (5), the arm's own pose came to 14 - 5 = 9, and the world showed the arm at 10 + 9 = 19 until
/// the next solve.
#[test]
fn a_copy_inside_a_copy_that_moves_again_is_shown_where_the_solve_places_it() {
    let mut doc = an_arm_on_a_carriage_that_moves();
    let st = ModelState::default();
    let shown =
        |doc: &Document, path: &[u64]| doc.path_placement(path).map(|(_, m)| ((m[3][0] * 1e6).round() / 1e6, (m[3][2].abs() * 1e6).round() / 1e6));
    let solved = |doc: &mut Document| {
        let sol = super::super::solve(doc, &st);
        assert!(sol.errors.is_empty() && sol.conflicts.is_empty(), "{:?} {:?}", sol.errors, sol.conflicts);
        doc.apply_joint_solution(&sol)
    };
    assert!(solved(&mut doc));
    assert_eq!((shown(&doc, &[10, 21]), shown(&doc, &[10, 21, 31])), (Some((105.0, 5.0)), Some((105.0, 9.0))));
    // The carriage on to 10: it and the arm in it move in one solve, and both have a pose.
    doc.assembly.joints[0].values = vec![10.0];
    assert!(solved(&mut doc));
    assert_eq!((shown(&doc, &[10, 21]), shown(&doc, &[10, 21, 31])), (Some((105.0, 10.0)), Some((105.0, 14.0))));
    // The arm's pose is in the carriage, where its own joint has it: 4 along z, as before.
    let arm = doc.assembly.poses.iter().find(|p| (p.occurrence, p.inner) == (10, 31)).map(|p| p.transform[3]);
    assert_eq!(arm.map(|at| at.map(|v| (v.abs() * 1e6).round() / 1e6)), Some([0.0, 0.0, 4.0, 1.0]));
    assert!(!solved(&mut doc), "solved again, nothing moves");
}

/// `posed_worlds` lists each copy that has a pose where the world shows it, and that holds for
/// a pose kept from the linked design too. Before any solve that pose is the only one: the arm
/// at (1, z 2) in the carriage, which stands at x 100 + 50. Solved, the flexible unit has the
/// carriage at (105, z 5) and the arm at z 5 + 4 = 9 on it, and the unit is the first occurrence
/// of its component, so that is where the world shows the arm of the kept pose as well. Walked
/// down from the carriage alone, it was listed at the kept pose on the moved carriage,
/// (105 + 1, z 5 + 2), where the world shows nothing.
#[test]
fn a_pose_kept_from_the_linked_design_is_listed_where_the_flexible_occurrence_above_shows_it() {
    let mut doc = an_arm_on_a_carriage_that_moves();
    let st = ModelState::default();
    let listed = |doc: &Document| -> Vec<(u64, Vec<u64>, u64, f64, f64)> {
        let round = |v: f64| (v * 1e6).round() / 1e6;
        doc.posed_worlds().into_iter().map(|c| (c.occurrence, c.through, c.inner, round(c.world[3][0]), round(c.world[3][2].abs()))).collect()
    };
    assert_eq!(listed(&doc), [(21, vec![], 31, 151.0, 2.0)]);
    assert!(doc.apply_joint_solution(&super::super::solve(&doc, &st)));
    assert_eq!(listed(&doc), [(10, vec![], 21, 105.0, 5.0), (10, vec![21], 31, 105.0, 9.0), (21, vec![], 31, 105.0, 9.0)]);
    // The same transform as the placement the world shows, to the last bit.
    assert_eq!(doc.posed_worlds().last().map(|c| c.world), doc.path_placement(&[10, 21, 31]).map(|(_, m)| m));
}

/// `with_joint_solution` writes what `apply_joint_solution` writes, to the bit, on a copy it makes
/// at the first write, and makes none when nothing moves (#28896): poses of copies, placements,
/// and joint values (a joint the design has, or not).
#[test]
fn a_solution_written_to_a_copy_is_the_one_applied_in_place() {
    let st = ModelState::default();
    let bits = |d: &Document| format!("{:?} {:?}", d.occurrences, d.assembly);
    for mut doc in [two_flexible(), two_hinges_in_a_unit(), an_arm_on_a_carriage_that_moves()] {
        let first = doc.assembly.joints.first().map_or(0, |j| j.id);
        let values = |id: u64| Solution { values: BTreeMap::from([(id, vec![0.25])]), ..Solution::default() };
        // The solve's solution twice (the second time it moves nothing), then values alone.
        let solved = super::super::solve(&doc, &st);
        for sol in [solved.clone(), solved, values(9999), values(first)] {
            let copy = doc.with_joint_solution(&sol);
            let moved = doc.apply_joint_solution(&sol);
            assert_eq!(copy.is_some(), moved);
            assert!(copy.is_none_or(|copy| copy == doc && bits(&copy) == bits(&doc)));
        }
    }
}

// `occurrence_worlds` against `occurrence_world` called once for each occurrence, which is what
// it replaces (#27896): the same matrices to the bit, and far fewer steps for them.

thread_local! {
    /// How many times `occurrence_worlds` built its lookups.
    pub(super) static PASSES: Cell<usize> = const { Cell::new(0) };
    /// How many lookups the walks of `occurrence_worlds` made in them, without poses.
    pub(super) static PROBES: Cell<usize> = const { Cell::new(0) };
    /// How many occurrences were put in lists made to look occurrences up by id or component.
    pub(super) static INDEXED: Cell<usize> = const { Cell::new(0) };
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64 * 4.0 - 2.0
    }
}

/// [`occurrence`] with a whole transform.
fn placed_at(id: u64, component: u64, parent: u64, transform: Mat) -> Occurrence {
    Occurrence { transform, ..occurrence(id, component, parent, 0.0) }
}

fn random_transform(rng: &mut Rng) -> Mat {
    let mut m = IDENTITY;
    for row in &mut m {
        for x in row.iter_mut() {
            *x = rng.unit();
        }
    }
    m
}

/// A random design. Ids and components are drawn from small ranges, so some come twice, and
/// parents are components that may not exist; `acyclic` keeps every parent below its occurrence's
/// component, so that no chain loops.
fn random_design(rng: &mut Rng, acyclic: bool, with_poses: bool) -> Document {
    let n = 1 + rng.below(40);
    let mut occurrences = Vec::new();
    for k in 0..n {
        let id = if rng.below(8) == 0 { 1 + rng.below(n) } else { k + 1 };
        let component = 1 + rng.below(n / 2 + 1);
        let parent = match rng.below(4) {
            0 => 0,
            1 => 100 + rng.below(3),
            _ if acyclic => rng.below(component),
            _ => rng.below(n / 2 + 2),
        };
        occurrences.push(placed_at(id, component, parent, random_transform(rng)));
    }
    let mut doc = Document { occurrences, ..Document::default() };
    if with_poses {
        let ids: Vec<u64> = doc.occurrences.iter().map(|o| o.id).collect();
        let pick = |rng: &mut Rng| ids[rng.below(ids.len() as u64) as usize];
        for _ in 0..1 + rng.below(6) {
            let (top, inner) = (pick(rng), pick(rng));
            let through = if rng.below(3) == 0 { vec![pick(rng)] } else { Vec::new() };
            doc.assembly.poses.push(PlacedPose { occurrence: top, through, inner, transform: random_transform(rng) });
        }
        doc.assembly.order_poses();
    }
    doc
}

fn worlds_same_as_old(doc: &Document) {
    let bits = |m: &Mat| m.iter().flatten().map(|x| x.to_bits()).collect::<Vec<u64>>();
    let new = occurrence_worlds(doc);
    assert_eq!(new.len(), doc.occurrences.len());
    for (o, got) in doc.occurrences.iter().zip(&new) {
        assert_eq!(bits(got), bits(&crate::joints::occurrence_world(doc, o.id)), "occurrence {} (component {})", o.id, o.component);
    }
}

#[test]
fn the_worlds_are_those_of_one_search_for_each() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..600 {
        worlds_same_as_old(&random_design(&mut rng, round % 2 == 0, round % 3 == 0));
    }
}

#[test]
fn a_long_chain_stops_where_the_old_walk_stopped() {
    // Deeper than either walk goes: 70 nested components, and one that is its own parent.
    let mut rng = Rng(7);
    let mut occurrences: Vec<Occurrence> = (1..=70).map(|k| placed_at(k, k, k - 1, random_transform(&mut rng))).collect();
    occurrences.push(placed_at(71, 71, 71, random_transform(&mut rng)));
    let mut doc = Document { occurrences, ..Document::default() };
    worlds_same_as_old(&doc);
    doc.assembly.poses = vec![PlacedPose { occurrence: 3, through: Vec::new(), inner: 70, transform: random_transform(&mut rng) }];
    worlds_same_as_old(&doc);
}

#[test]
fn doubles_and_degenerate_transforms_keep_the_first() {
    let mut rng = Rng(11);
    let mut nan = IDENTITY;
    nan[0][0] = f64::NAN;
    let mut inf = IDENTITY;
    inf[1][3] = f64::INFINITY;
    let mut huge = IDENTITY;
    huge[2][2] = 1e300;
    let doc = Document {
        occurrences: vec![
            placed_at(1, 1, 0, random_transform(&mut rng)),
            // The same id and the same component again, placed elsewhere: neither is the first.
            placed_at(1, 1, 5, random_transform(&mut rng)),
            placed_at(2, 2, 1, nan),
            placed_at(3, 3, 2, inf),
            placed_at(4, 4, 3, huge),
            placed_at(5, 4, 1, huge),
            placed_at(6, 6, 9, IDENTITY),
        ],
        ..Document::default()
    };
    worlds_same_as_old(&doc);
    worlds_same_as_old(&Document::default());
}

/// The occurrences the old walk compared with for every occurrence of `doc`: a search of the
/// design for its id, then one for each parent's component on the way up, as
/// `occurrence_world_as_designed` walks (a search that finds nothing goes through the design).
fn old_comparisons(doc: &Document) -> usize {
    let found = |hit: Option<usize>| hit.map_or(doc.occurrences.len(), |at| at + 1);
    let mut old = 0;
    for o in &doc.occurrences {
        let mut cur = doc.occurrences.iter().position(|x| x.id == o.id);
        old += found(cur);
        for _ in 0..1000 {
            let Some(x) = cur.and_then(|at| doc.occurrences.get(at)) else { break };
            if x.parent == 0 {
                break;
            }
            cur = doc.occurrences.iter().position(|y| y.component == x.parent);
            old += found(cur);
        }
    }
    old
}

/// The steps `occurrence_worlds` takes for `doc`, counted as it runs: one for each occurrence its
/// lookups are made of, then one for each lookup its walks make.
fn new_steps(doc: &Document) -> usize {
    PASSES.with(|passes| passes.set(0));
    PROBES.with(|probes| probes.set(0));
    occurrence_worlds(doc);
    assert_eq!(PASSES.with(Cell::get), 1, "one set of lookups for the whole design");
    doc.occurrences.len() + PROBES.with(Cell::get)
}

/// `n` occurrences in 3 levels: 20 at the root, 100 in them, the rest in those.
fn three_levels(n: u64) -> Document {
    let mut rng = Rng(5);
    let mut occurrences = Vec::new();
    for id in 1..=n {
        let parent = match id {
            1..=20 => 0,
            21..=120 => 1 + id % 20,
            _ => 21 + id % 100,
        };
        occurrences.push(placed_at(id, id, parent, random_transform(&mut rng)));
    }
    Document { occurrences, ..Document::default() }
}

#[test]
fn the_design_is_searched_once_and_the_steps_drop_by_a_large_factor() {
    let doc = three_levels(1000);
    worlds_same_as_old(&doc);
    let (old, new) = (old_comparisons(&doc), new_steps(&doc));
    // One step for each occurrence the lookups are made of, then one lookup for each of its 1, 2 or 3
    // levels.
    assert_eq!(new, 1000 + 20 + 2 * 100 + 3 * 880);
    assert!(old > 100 * new, "{old} steps before, {new} after");
}

#[test]
#[ignore = "prints the step counts of the 5000-occurrence design"]
fn bench_three_levels() {
    let doc = three_levels(5000);
    let (old, new) = (old_comparisons(&doc), new_steps(&doc));
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, calls) in [("positions, one call (5000 occurrences, 3 levels)", 1), ("joint.reach, one frame (2 calls)", 2)] {
        let (before, after) = (old * calls, new * calls);
        println!("| {name} | {before} | {after} | {:.0}x |", before as f64 / after as f64);
    }
}

/// A revolute joint about Z at the origins of occurrences `a` and `b`.
fn revolute(id: u64, a: u64, b: u64) -> Joint {
    Joint {
        id,
        name: format!("J{id}"),
        kind: crate::joints::JointKind::Revolute,
        a: JointOrigin::new(a, Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) }),
        b: JointOrigin::new(b, Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) }),
        values: vec![0.0],
        limits: Vec::new(),
        flip: false,
        offset: 0.0,
        offset_xy: [0.0, 0.0],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
        dynamics: Vec::new(),
        reverse: false,
    }
}

/// A solve places the grounded parts, and holds one part of each group of joined parts nothing
/// grounded reaches, where the design has them: each was found by a search of the design, so a
/// solve of 100,000 placements, 80,000 of them grounded and the rest joined in pairs, took
/// seconds on every change to the design.
/// The time is the thread's CPU time: beside 80 busy processes the solve's wall-clock time passed
/// the bound in 2 runs of 3, with the work unchanged.
#[test]
fn a_solve_of_the_most_placements_finds_its_grounded_and_held_parts_in_one_look() {
    let n = crate::assembly::MAX_OCCURRENCES as u64;
    let pairs = crate::joints::MAX_JOINTS as u64;
    // The pairs are the last placements, so a search for one goes through the whole design.
    let mut doc = Document {
        occurrences: (1..=n).map(|id| Occurrence { grounded: id <= n - 2 * pairs, ..occurrence(id, 1, 0, id as f64) }).collect(),
        ..Document::default()
    };
    doc.assembly.joints = (0..pairs).map(|k| revolute(n + 1 + k, n - 2 * k, n - 2 * k - 1)).collect();
    let started = solidcraft_testkit::CpuClock::start();
    let sol = crate::joints::solve_holding_with_analysis(&doc, &ModelState::default(), &BTreeMap::new(), crate::joints::Analysis::Placement);
    let took = started.elapsed();
    assert!(sol.errors.is_empty(), "{:?}", sol.errors.first());
    // The root, every grounded placement and the A side of each pair are held where they are.
    let fixed: BTreeSet<u64> = sol.fixed.iter().copied().collect();
    let expected: BTreeSet<u64> = std::iter::once(0).chain(1..=n - 2 * pairs).chain((0..pairs).map(|k| n - 2 * k)).collect();
    assert_eq!(fixed, expected);
    // Each pair's B side is turned onto its A side, where the design has the A side.
    for k in [0, pairs / 2, pairs - 1] {
        let (a, b) = (n - 2 * k, n - 2 * k - 1);
        let placed = sol.world.get(&b).copied().unwrap_or_else(|| crate::joints::occurrence_world(&doc, b));
        assert_eq!(placed[3][0], a as f64, "pair {k}");
    }
    // Before, it took about 6 s on an Apple M-series laptop; now some milliseconds.
    assert!(took < std::time::Duration::from_secs(2), "the solve took {took:?}");
}

/// `scope: subassembly` on an occurrence inside a flexible linked subassembly: the slider that
/// moves the arm joins the base and a copy of the arm, both inside the subassembly, so it moves
/// as it does for the whole chain (its sides are on the subassembly's occurrence with the base
/// inside it, and on the arm's copy).
#[test]
fn a_subassembly_reach_inside_a_flexible_linked_subassembly_moves_its_joint() {
    use super::super::{Reach, ReachScope, reach};
    let doc = two_flexible();
    let st = ModelState::default();
    let ask =
        |scope| Reach { occurrence: 21, point: Vec3::ZERO, to: Vec3::new(105.0, 0.0, 7.0), axis: None, joints: None, path: vec![10, 21], scope };
    let chain = reach(&doc, &st, &ask(ReachScope::Chain)).expect("the chain moves the arm");
    let within = reach(&doc, &st, &ask(ReachScope::Subassembly)).expect("so does the subassembly's own joint");
    assert!(!chain.values.is_empty());
    assert_eq!(within.values, chain.values);
}

#[test]
fn sides_as_solved_with_reason_separates_elsewhere_from_not_found() {
    let doc = two_flexible();
    let st = ModelState::default();
    let frame = || Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) };
    let bad = JointOrigin::new(10, Snap::Frame { origin: Vec3::ZERO, z: Vec3::ZERO, x: None });
    let on_base = JointOrigin { occurrence: 10, inside: vec![20], snap: frame() };
    let on_second = JointOrigin { occurrence: 10, inside: vec![31, 40], snap: frame() };
    let got = doc.sides_as_solved_with_reason(&st, &[&on_base, &on_second, &bad]);
    assert!(matches!(got[0], SolvedSide::Resolved(ref o) if o.occurrence == 10 && o.inside.is_empty()), "{got:?}");
    assert_eq!(got[1], SolvedSide::Elsewhere);
    assert_eq!(got[2], SolvedSide::NotFound);
}

/// A bar (2) hinged on a grounded base (1), beside `idle` parts that nothing joins or moves.
fn hinge_beside(idle: u64) -> Document {
    let mut doc = Document { occurrences: (1..=2 + idle).map(|id| occurrence(id, id, 0, id as f64)).collect(), ..Document::default() };
    doc.occurrences[0].grounded = true;
    doc.assembly.joints = vec![revolute(1, 1, 2)];
    doc
}

/// One step of a drag of the hinge of [`hinge_beside`]: the solve with the hinge held at `angle`.
fn drive_step(doc: &mut Document, angle: f64) -> Solution {
    let from = std::mem::replace(&mut doc.assembly.joints[0].values, vec![angle])[0];
    let held = crate::joints::Held::from([((1, 0), from)]);
    let sol = crate::joints::solve_holding_with_analysis(doc, &ModelState::default(), &held, crate::joints::Analysis::Placement);
    assert!(sol.errors.is_empty(), "{:?}", sol.errors);
    assert!((sol.world[&2][0][0] - cad_geom::det::cos(angle)).abs() < 1e-12, "the bar turned to {angle}");
    sol
}

/// The sources of pattern copies are asked at every solve: in a design where no pattern placed a
/// copy, no occurrence is looked at for them, however many parts stand beside the moving ones.
#[test]
fn a_drive_step_without_pattern_copies_looks_at_no_occurrence_for_their_sources() {
    use crate::assembly::VISITED;
    let looked = |idle: u64| {
        let mut doc = hinge_beside(idle);
        VISITED.with(|v| v.set(0));
        drive_step(&mut doc, 0.25);
        VISITED.with(Cell::get)
    };
    assert_eq!([10, 1000].map(looked), [0, 0]);
}

/// A solve and the list of where every part is look up the occurrences they need in the design's
/// own list: they put none in a list of their own, however many parts stand beside the moving ones.
#[test]
fn a_drive_step_makes_no_list_of_the_parts_that_do_not_move() {
    let indexed = |idle: u64| {
        let mut doc = hinge_beside(idle);
        INDEXED.with(|indexed| indexed.set(0));
        drive_step(&mut doc, 0.25);
        occurrence_worlds(&doc);
        INDEXED.with(Cell::get)
    };
    assert_eq!([10, 1000].map(indexed), [0, 0]);
}

/// What a step moved is told from the parts it placed: no world transform is worked out for the
/// others, however many parts stand beside the moving ones.
#[test]
fn what_a_drive_step_moved_is_told_without_the_places_of_the_parts_that_do_not_move() {
    let read = |idle: u64| {
        let mut doc = hinge_beside(idle);
        let before = doc.clone();
        let sol = drive_step(&mut doc, 0.25);
        let after = doc.with_joint_solution(&sol).expect("the bar moved");
        PROBES.with(|probes| probes.set(0));
        let apart = worlds_apart(&before, &after).expect("the same occurrences");
        assert_eq!(apart.occurrences.iter().map(|(at, ..)| *at).collect::<Vec<_>>(), [1]);
        PROBES.with(Cell::get)
    };
    // The bar, in the one design and in the other.
    assert_eq!([10, 1000].map(read), [2, 2]);
}

/// [`worlds_apart`] names every occurrence and every copy that stands elsewhere, with the places the
/// lists of all of them have, in random designs: nested, with ids and components that come twice,
/// with poses and without, with a few placements and poses changed.
#[test]
fn what_stands_elsewhere_is_among_the_worlds_told_apart() {
    let bits = |m: &Mat| m.iter().flatten().map(|x| x.to_bits()).collect::<Vec<u64>>();
    let mut rng = Rng(0x1F3D_5B79_9775_3311);
    let (mut moved, mut stood, mut copies_moved) = (0, 0, 0);
    for round in 0..3000 {
        let before = random_design(&mut rng, round % 2 == 0, round % 3 == 0);
        let mut after = before.clone();
        for _ in 0..rng.below(4) {
            let at = rng.below(after.occurrences.len() as u64) as usize;
            after.occurrences[at].transform = random_transform(&mut rng);
        }
        if let Some(at) = rng.below(2 * after.assembly.poses.len() as u64 + 1).checked_sub(after.assembly.poses.len() as u64 + 1) {
            after.assembly.poses[at as usize].transform = random_transform(&mut rng);
        }
        let apart = worlds_apart(&before, &after).expect("the same occurrences");
        let (was, now) = (occurrence_worlds(&before), occurrence_worlds(&after));
        let mut told = apart.occurrences.iter().peekable();
        for (at, (was, now)) in was.iter().zip(&now).enumerate() {
            match told.next_if(|(told, ..)| *told == at) {
                Some((_, a, b)) => assert_eq!((bits(a), bits(b)), (bits(was), bits(now)), "round {round}, {at}"),
                None => assert_eq!(bits(was), bits(now), "round {round}, {at} moved and is not told"),
            }
            *if bits(was) == bits(now) { &mut stood } else { &mut moved } += 1;
        }
        assert!(told.next().is_none(), "round {round}");
        let mut told = apart.copies.iter().peekable();
        for (was, now) in before.posed_worlds().iter().zip(&after.posed_worlds()) {
            let same = bits(&was.world) == bits(&now.world);
            assert!(told.next_if(|(a, b)| (a, b) == (was, now)).is_some() || same, "round {round}: a copy moved and is not told");
            copies_moved += usize::from(!same);
        }
        assert!(told.next().is_none(), "round {round}");
    }
    assert!(moved > 500 && stood > 500 && copies_moved > 20, "{moved} moved, {stood} stood, {copies_moved} copies moved");
}

/// Designs that do not have the same occurrences, names or copies are not told apart.
#[test]
fn designs_with_other_occurrences_or_copies_are_not_told_apart() {
    let doc = two_of_one();
    assert!(worlds_apart(&doc, &doc).is_some_and(|apart| apart.occurrences.is_empty() && apart.copies.is_empty()));
    let changes: [fn(&mut Document); 5] = [
        |d| drop(d.occurrences.pop()),
        |d| d.occurrences[0].name.push('x'),
        |d| d.occurrences[0].parent += 90,
        |d| d.occurrences.swap(0, 1),
        |d| d.assembly.poses.push(pose(91, 92, 1.0)),
    ];
    for (i, change) in changes.iter().enumerate() {
        let mut other = doc.clone();
        change(&mut other);
        assert!(worlds_apart(&doc, &other).is_none(), "change {i}");
    }
}

/// The lookups find what a search of the design finds: the first occurrence with an id, the first
/// of a component, or none, in designs in order of id and in any other, with ids and components
/// that come twice.
#[test]
fn the_lookups_find_the_first_a_search_of_the_design_finds() {
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let mut in_order = 0;
    for round in 0..600 {
        let mut doc = random_design(&mut rng, true, false);
        match round % 3 {
            0 => doc.occurrences.sort_by_key(|o| o.id),
            1 => (1..doc.occurrences.len()).for_each(|i| doc.occurrences.swap(i, rng.below(i as u64 + 1) as usize)),
            _ => {}
        }
        let index = Index::of(&doc);
        in_order += usize::from(index.ids.sorted.is_none());
        let same = |found: Option<&Occurrence>, searched: Option<&Occurrence>| match (found, searched) {
            (Some(found), Some(searched)) => std::ptr::eq(found, searched),
            (found, searched) => found.is_none() && searched.is_none(),
        };
        for key in (0..=45).chain([100, u64::MAX]) {
            assert!(same(index.at(key), doc.occurrences.iter().find(|o| o.id == key)), "round {round}, id {key}");
            assert!(same(index.first(key), doc.occurrence_of(key)), "round {round}, component {key}");
        }
        worlds_same_as_old(&doc);
    }
    assert!((200..600).contains(&in_order), "{in_order} of 600 in order of id");
}

/// Writing a step's solution looks up only the occurrences it places: it makes no list of the
/// others, at the top of the design or inside another part.
#[test]
fn writing_a_drive_step_makes_no_list_of_the_parts_that_do_not_move() {
    let indexed = |idle: u64| {
        let mut doc = hinge_beside(idle);
        for o in doc.occurrences.iter_mut().skip(5) {
            o.parent = 3;
        }
        let sol = drive_step(&mut doc, 0.25);
        INDEXED.with(|indexed| indexed.set(0));
        assert!(doc.with_joint_solution(&sol).is_some(), "the bar moved");
        INDEXED.with(Cell::get)
    };
    assert_eq!([10, 1000].map(indexed), [0, 0]);
}

/// The placements `sol` writes, with the lookups made of the whole design in maps, as
/// `write_joint_solution` made them: the last parent of an id, the first occurrence of an id, and
/// the first active one of a component.
fn placed_with_maps(doc: &Document, sol: &Solution) -> Vec<Occurrence> {
    let parents: BTreeMap<u64, u64> = doc.occurrences.iter().map(|o| (o.id, o.parent)).collect();
    let inactive = doc.inactive_pattern_occurrences();
    let (mut occurrence_at, mut first_of) = (HashMap::new(), HashMap::new());
    for (i, o) in doc.occurrences.iter().enumerate() {
        occurrence_at.entry(o.id).or_insert(i);
        if !inactive.contains(&o.id) {
            first_of.entry(o.component).or_insert(i);
        }
    }
    let depth = |occ: u64| {
        let (mut c, mut d) = (parents.get(&occ).copied().unwrap_or(0), 0usize);
        while c != 0 && d < 1000 {
            d += 1;
            c = first_of.get(&c).map_or(0, |&i: &usize| doc.occurrences[i].parent);
        }
        d
    };
    let mut order: Vec<(usize, u64, &Mat)> = sol.world.iter().map(|(occ, world)| (depth(*occ), *occ, world)).collect();
    order.sort_by_key(|&(d, occ, _)| (d, occ));
    let mut out = doc.occurrences.clone();
    for (_, occ, world) in order {
        let parent = parents.get(&occ).copied().unwrap_or(0);
        let above = crate::assembly::transform_through(parent, |c| first_of.get(&c).map(|&i| &out[i]));
        let Some(local) = mat_inverse(&above).map(|inverse| mat_mul(&inverse, world)) else { continue };
        if let Some(&i) = occurrence_at.get(&occ)
            && placement_moved(&out[i].transform, &local)
        {
            out[i].transform = crate::exact_placement(&local).unwrap_or(local);
        }
    }
    out
}

/// The same placements to the bit as with the lookups made of the whole design: nested parts,
/// components placed twice, ids that come twice, lists out of order of id, occurrences a
/// configuration suppresses, and solutions that place occurrences the design has not got.
#[test]
fn a_solution_is_written_as_with_maps_of_the_whole_design() {
    let mut rng = Rng(0x9E6C_63D0_876A_68EE);
    let (mut nested, mut moved) = (0, 0);
    for round in 0..600 {
        let mut doc = random_design(&mut rng, round % 2 == 0, false);
        // Rigid placements, as a design has: the products of a deep nesting stay invertible.
        let turned = |rng: &mut Rng| rigid(Vec3::new(rng.unit(), rng.unit(), rng.unit()), Vec3::ZERO, Vec3::Z, rng.unit());
        for o in &mut doc.occurrences {
            o.transform = turned(&mut rng);
        }
        if round % 3 == 0 {
            doc.occurrences.sort_by_key(|o| o.id);
        }
        if round % 5 == 0 {
            let id = doc.occurrences[rng.below(doc.occurrences.len() as u64) as usize].id;
            doc.configs.columns.push(crate::config::Column::SuppressOccurrence(id));
            doc.configs.suppressed_occurrences.insert(id);
        }
        let mut sol = Solution::default();
        for _ in 0..1 + rng.below(6) {
            sol.world.insert(1 + rng.below(44), turned(&mut rng));
        }
        nested += usize::from(doc.occurrences.iter().any(|o| o.parent != 0 && sol.world.contains_key(&o.id)));
        let expected = placed_with_maps(&doc, &sol);
        let got = doc.with_joint_solution(&sol);
        moved += usize::from(got.is_some());
        assert_eq!(format!("{:?}", got.as_ref().unwrap_or(&doc).occurrences), format!("{expected:?}"), "round {round}");
    }
    assert!(nested > 200 && moved > 200, "{nested} with nested parts placed, {moved} that moved something");
}
