use solidcraft_values::Vec3;

use crate::kernel;

use crate::*;

/// The case: a 104 x 64 x 42 box from (-52, -32, 0), hollowed 2 mm from the inside and open at
/// the bottom (the hollow 100 x 60 x 41 from (-50, -30, -1)), all in `component`; then an R7
/// round of the outer top edge at y = 32, z = 42. Its arc, centred at (32 - r, 42 - r) in the
/// yz section, uncovers the hollow's top corner (30, 40) for any r past 4 + 2√2 = 6.83: the
/// kernel refuses it, naming where its face breaks into the hollow. The round's id.
fn refused_round(doc: &mut Document, component: u64) -> u64 {
    let feature = |doc: &mut Document, kind: FeatureKind| {
        let id = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(id).unwrap().component = component;
        id
    };
    let solid = |corner: Vec3, [l, w, h]: [f64; 3], operation| FeatureKind::Box {
        corner: point_expr(corner),
        length: l.to_string().into(),
        width: w.to_string().into(),
        height: h.to_string().into(),
        operation,
        centred: false,
        turn: None,
    };
    feature(doc, solid(Vec3::new(-52.0, -32.0, 0.0), [104.0, 64.0, 42.0], Operation::NewBody));
    feature(doc, solid(Vec3::new(-50.0, -30.0, -1.0), [100.0, 60.0, 41.0], Operation::Cut));
    feature(
        doc,
        FeatureKind::Fillet {
            faces: Vec::new(),
            edges: vec![Position(Vec3::new(0.0, 32.0, 42.0))],
            radius: "7".into(),
            body: None,
            style: Default::default(),
            fit: Default::default(),
            corner: Default::default(),
            setbacks: Vec::new(),
            corner_styles: Vec::new(),
            turn: Default::default(),
            tangent_chain: true,
            edge_radii: Vec::new(),
            overflow: crate::FilletOverflow::RollPast,
            curved_end: crate::FilletEnd::NEW,
            keeps_alone: false,
            ends: crate::BlendEnd::NEW,
            end_styles: Vec::new(),
            saved_radii: Vec::new(),
        },
    )
}

/// Where the round fails: the point it names is where its face breaks into the hollow, where the
/// R7 arc (centred at y = 25, z = 35 in the section) crosses the hollow's top face z = 40:
/// y = 25 + √(7² − 5²) = 25 + √24, within the box's length (|x| <= 52).
fn assert_where_the_wall_opens(location: &kernel::FailureLocation, shift: [f64; 3]) {
    let [x, y, z] = location.point.expect("a point");
    let tol = 1e-9;
    let opens = 25.0 + 24.0_f64.sqrt();
    assert!((y - shift[1] - opens).abs() < tol && (z - shift[2] - 40.0).abs() < tol && (x - shift[0]).abs() <= 52.0, "{:?}", location.point);
}

/// A round refused where it breaks through a wall carries the point of the break on its result,
/// as the kernel's data (#34569); the world is the design's own frame.
#[test]
fn a_refused_round_carries_where_it_breaks_through() {
    let mut doc = Document::new("thin wall");
    let round = refused_round(&mut doc, 0);
    let mut model = Model::new();
    model.evaluate(&doc);
    let r = model.result(round).expect("a result");
    let error = r.error.clone().unwrap_or_default();
    assert!(error.contains("break through a wall into the hollow"), "{error}");
    let location = r.location.as_deref().expect("a location");
    assert_where_the_wall_opens(location, [0.0; 3]);
    let world = crate::failure_location::in_world(&doc, &model.state(), r).expect("in the world");
    assert_eq!(world.point, location.point);
}

/// The same round in a part placed 100 mm along x and 5 down: its result keeps the place in the
/// part's frame, and the world place moves with the placement.
#[test]
fn a_refused_round_in_a_moved_part_is_located_where_the_part_is() {
    let mut doc = Document::new("thin wall, placed");
    let component = doc.add_component(Some("Case"), 0).unwrap();
    let placed = doc.occurrences.iter_mut().find(|o| o.component == component).expect("its placement");
    placed.transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, -5.0, 1.0]];
    let round = refused_round(&mut doc, component);
    let mut model = Model::new();
    model.evaluate(&doc);
    let r = model.result(round).expect("a result");
    let location = r.location.as_deref().expect("a location");
    assert_where_the_wall_opens(location, [0.0; 3]);
    let world = crate::failure_location::in_world(&doc, &model.state(), r).expect("in the world");
    assert_where_the_wall_opens(&world, [100.0, 0.0, -5.0]);
    let [lx, ly, lz] = location.point.unwrap_or_default();
    assert_eq!(world.point, Some([lx + 100.0, ly, lz - 5.0]));
}

/// A lost reference keeps its saved pick point, and the edge there on the body it was picked on:
/// the box 10 x 20 x 30's edge along x at y = z = 0, picked at its middle.
#[test]
fn a_lost_reference_is_located_at_its_saved_pick_and_edge() {
    kernel::failure::clear();
    let body = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let e = crate::failure_location::reselect_at("Edge7", Vec3::new(5.0, 0.0, 0.0), Some(&body)).in_feature("Fillet1");
    let location = crate::failure_location::of_error(&e, &ModelState::default()).expect("located");
    assert_eq!(location.point, Some([5.0, 0.0, 0.0]));
    let edge = location.edge.as_ref().expect("the edge");
    let (expected, _) = body.nearest_edge(Vec3::new(5.0, 0.0, 0.0), 1e-6).unwrap().unwrap();
    assert_eq!(edge.index, Some(expected));
    assert!(edge.lines.iter().flatten().all(|p| p[1].abs() < 1e-9 && p[2].abs() < 1e-9), "{:?}", edge.lines);
    kernel::failure::clear();
}

/// A live preview's evaluation (fast, unchecked, its steps recorded, as a feature window's preview
/// runs it) keeps the place of the refusal too.
#[test]
fn a_previewed_refusal_carries_where_it_breaks_through() {
    let mut doc = Document::new("thin wall, previewed");
    let round = refused_round(&mut doc, 0);
    let mut model = Model::new();
    model.set_preview(true);
    model.set_validation(kernel::Validation::Off);
    model.set_records_unchecked(true);
    model.evaluate(&doc);
    let r = model.result(round).expect("a result");
    assert!(r.error.is_some(), "the round is refused");
    assert_where_the_wall_opens(r.location.as_deref().expect("a location"), [0.0; 3]);
}

/// APP-7: a warning that names several places keeps them all, the first as its location and
/// the rest as its `more`, each moved into the world by the part's placement. A 20 mm cube from
/// the origin, in a part placed 100 mm along x and 5 down, its vertical edge at x = y = 0 rounded
/// R2, so the round meets the faces x = 0 and y = 0 tangentially along (0, 2, z) and (2, 0, z);
/// then an R1 round of those two tangent edges and the sharp edge at (20, 0, 10). The two
/// tangent picks are skipped, each said where it was picked, in the order picked.
#[test]
fn a_warning_that_names_several_places_keeps_them_all() {
    let mut doc = Document::new("skipped picks, placed");
    let component = doc.add_component(Some("Part"), 0).unwrap();
    let placed = doc.occurrences.iter_mut().find(|o| o.component == component).expect("its placement");
    placed.transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, -5.0, 1.0]];
    let round = |edges: Vec<Vec3>, radius: &str| FeatureKind::Fillet {
        faces: Vec::new(),
        edges: edges.into_iter().map(Position).collect(),
        radius: radius.into(),
        body: None,
        style: Default::default(),
        fit: Default::default(),
        corner: Default::default(),
        setbacks: Vec::new(),
        corner_styles: Vec::new(),
        turn: Default::default(),
        tangent_chain: false,
        edge_radii: Vec::new(),
        overflow: crate::FilletOverflow::RollPast,
        curved_end: crate::FilletEnd::NEW,
        keeps_alone: false,
        ends: crate::BlendEnd::NEW,
        end_styles: Vec::new(),
        saved_radii: Vec::new(),
    };
    let cube = FeatureKind::Box {
        corner: point_expr(Vec3::ZERO),
        length: "20".into(),
        width: "20".into(),
        height: "20".into(),
        operation: Operation::NewBody,
        centred: false,
        turn: None,
    };
    let mut last = 0;
    for kind in [
        cube,
        round(vec![Vec3::new(0.0, 0.0, 10.0)], "2"),
        round(vec![Vec3::new(0.0, 2.0, 10.0), Vec3::new(2.0, 0.0, 10.0), Vec3::new(20.0, 0.0, 10.0)], "1"),
    ] {
        last = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(last).unwrap().component = component;
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    let r = model.result(last).expect("a result");
    assert!(r.error.is_none(), "{:?}", r.error);
    let location = r.location.as_deref().unwrap_or_else(|| panic!("a place: {:?}", r.warning));
    let points: Vec<_> = location.places().filter_map(|p| p.point).collect();
    assert_eq!(points, vec![[0.0, 2.0, 10.0], [2.0, 0.0, 10.0]], "{:?}", r.warning);
    assert!(location.more.iter().all(|m| m.more.is_empty() && m.unused_corner_picks.is_empty()));
    let world = crate::failure_location::in_world(&doc, &model.state(), r).expect("in the world");
    let points: Vec<_> = world.places().filter_map(|p| p.point).collect();
    assert_eq!(points, vec![[100.0, 2.0, 5.0], [102.0, 0.0, 5.0]]);
}
