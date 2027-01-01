//! Frozen Form points (#32506): edits leave them where they are.
use crate::Session;
use serde_json::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;

fn form(s: &Session) -> &crate::forms_prototype::Form {
    s.forms_prototype.as_ref().unwrap()
}
fn undo(s: &Session) -> u64 {
    form(s).inspect()["undo"].as_u64().unwrap()
}
fn frozen(s: &Session) -> Vec<usize> {
    form(s).frozen.iter().copied().collect()
}
/// A flat 3 by 3 point grid, 10 mm square: its middle point and the two beside it along x.
fn grid() -> (Session, usize, [usize; 2]) {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[10,10,1],"segments":[2,2,1],"levels":1})).unwrap();
    let points = &form(&s).cage.points;
    assert_eq!(points.len(), 9);
    let centre = points.iter().fold(Vec3::ZERO, |sum, p| sum + *p) * (1.0 / 9.0);
    let middle = (0..9).min_by(|&a, &b| points[a].dist(centre).total_cmp(&points[b].dist(centre))).unwrap();
    let mut row: Vec<_> = (0..9).filter(|&i| i != middle && (points[i].y - points[middle].y).abs() < 1e-9).collect();
    row.sort_by(|&a, &b| points[a].x.total_cmp(&points[b].x));
    assert_eq!(row.len(), 2);
    (s, middle, [row[0], row[1]])
}
/// Puts a saved pick 0.5 mm beside its face or edge, as when the support has moved since.
const SHIFTED: crate::doc::Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.5, 0.0, 0.0, 1.0]];
fn lifted(s: &Session, ids: &[usize], dz: f64) -> serde_json::Value {
    let points = &form(s).cage.points;
    json!(ids.iter().map(|&i| [points[i].x, points[i].y, points[i].z + dz]).collect::<Vec<_>>())
}
fn message(result: crate::Result<serde_json::Value>) -> String {
    result.unwrap_err().to_string()
}
/// Opens `source` for editing with `frozen` as its saved frozen points.
fn reopen(source: &crate::doc::forms::Definition, frozen: &[usize]) -> Result<(), String> {
    let definition = crate::doc::forms::Definition { frozen: frozen.iter().copied().collect(), ..source.clone() };
    crate::forms_prototype::Form::from_definition(definition, 1, None).map(|_| ()).map_err(|e| e.to_string())
}

#[test]
fn frozen_points_hold_through_drags_and_a_drag_of_frozen_points_only_is_refused() {
    let (mut s, middle, [left, right]) = grid();
    let reply = s.execute("form.prototype.freeze", &json!({"vertices":[middle]})).unwrap();
    assert_eq!(reply["frozen"], json!([middle]));
    let before = form(&s).cage.points.clone();
    let ids = [left, middle, right];
    s.execute("form.prototype.set_vertices", &json!({"vertices":ids,"positions":lifted(&s, &ids, 2.0)})).unwrap();
    let points = &form(&s).cage.points;
    assert_eq!(points[middle], before[middle]);
    assert_eq!(points[left], before[left] + Vec3::Z * 2.0);
    assert_eq!(points[right], before[right] + Vec3::Z * 2.0);
    // Pulling the surface also leaves the frozen control alone.
    let target = form(&s).surface.vertices[left] + Vec3::Z;
    let surface = json!({"vertices":[left, middle],"positions":[[target.x,target.y,target.z],[0,0,9]]});
    s.execute("form.prototype.set_surface_vertices", &surface).unwrap();
    assert_eq!(form(&s).cage.points[middle], before[middle]);
    assert!(form(&s).surface.vertices[left].dist(target) < 1e-8);
    let source = form(&s).definition();
    let history = undo(&s);
    for command in ["form.prototype.set_vertices", "form.prototype.set_surface_vertices"] {
        let error = message(s.execute(command, &json!({"vertices":[middle],"positions":[[0,0,5]]})));
        assert_eq!(error, "the selected points are frozen");
        assert_eq!(form(&s).definition(), source);
        assert_eq!(undo(&s), history);
    }
}

#[test]
fn moving_every_point_places_the_whole_form_with_its_frozen_points() {
    let (mut s, middle, _) = grid();
    s.execute("form.prototype.freeze", &json!({"vertices":[middle]})).unwrap();
    let world = |s: &Session| {
        let f = form(s);
        f.cage.points.iter().map(|&p| f.placement.point(p)).collect::<Vec<_>>()
    };
    let before = world(&s);
    let all: Vec<_> = (0..9).collect();
    let moved = |scale: f64, shift: Vec3| {
        json!(
            before
                .iter()
                .map(|&p| {
                    let q = p * scale + shift;
                    [q.x, q.y, q.z]
                })
                .collect::<Vec<_>>()
        )
    };
    s.execute("form.prototype.set_vertices", &json!({"vertices":all,"positions":moved(1.0, Vec3::new(1.0, 2.0, 3.0))})).unwrap();
    let after = world(&s);
    assert!(after[middle].dist(before[middle] + Vec3::new(1.0, 2.0, 3.0)) < 1e-9, "{:?}", after[middle]);
    assert_eq!(frozen(&s), [middle]);
    // Scaling the whole Form goes the same way.
    s.execute("form.prototype.set_vertices", &json!({"vertices":all,"positions":moved(2.0, Vec3::ZERO)})).unwrap();
    let after = world(&s);
    assert!(after[middle].dist(before[middle] * 2.0) < 1e-9, "{:?}", after[middle]);
    assert_eq!(frozen(&s), [middle]);
}

#[test]
fn flattening_every_point_leaves_the_frozen_ones() {
    let (mut s, middle, [left, right]) = grid();
    s.execute("form.prototype.set_vertices", &json!({"vertices":[middle],"positions":lifted(&s, &[middle], 3.0)})).unwrap();
    s.execute("form.prototype.freeze", &json!({"vertices":[left]})).unwrap();
    let before = form(&s).cage.points.clone();
    s.execute("form.prototype.project", &json!({"tool":"flatten","vertices":(0..9).collect::<Vec<_>>(),"points":"control"})).unwrap();
    let points = &form(&s).cage.points;
    assert_eq!(points[left], before[left]);
    assert!(points[middle].dist(before[middle]) > 0.5);
    assert!(points[right].dist(before[right]) > 0.1);
}

#[test]
fn straightening_a_selection_leaves_its_frozen_point() {
    for points in ["control", "surface"] {
        let (mut s, middle, [left, right]) = grid();
        s.execute("form.prototype.set_vertices", &json!({"vertices":[middle],"positions":lifted(&s, &[middle], 3.0)})).unwrap();
        s.execute("form.prototype.freeze", &json!({"vertices":[left]})).unwrap();
        // The row runs along x through the origin. Onto a line 1 mm above it, its points keep their x.
        let line = json!({"tool":"straighten","vertices":[left, middle, right],"points":points,"direction":[1,0,0],"origin":[0,0,1]});
        s.execute("form.prototype.project", &line).unwrap();
        let f = form(&s);
        assert_eq!(f.cage.points[left], Vec3::new(-5.0, 0.0, 0.0), "{points}");
        let moved = if points == "control" { &f.cage.points } else { &f.surface.vertices };
        assert!(moved[middle].dist(Vec3::Z) < 1e-8, "{points}: {:?}", moved[middle]);
        assert!(moved[right].dist(Vec3::new(5.0, 0.0, 1.0)) < 1e-8, "{points}: {:?}", moved[right]);
    }
}

#[test]
fn flattening_every_point_by_one_shift_leaves_the_frozen_one() {
    for points in ["control", "surface"] {
        let (mut s, middle, [left, right]) = grid();
        s.execute("form.prototype.freeze", &json!({"vertices":[left]})).unwrap();
        // The sheet lies at z = 0. Onto the plane 1 mm above it every point goes up 1 mm, one
        // shift for all of them; the frozen point stays all the same.
        let flatten = json!({"tool":"flatten","vertices":(0..9).collect::<Vec<_>>(),"points":points,"direction":[0,0,1],"origin":[0,0,1]});
        s.execute("form.prototype.project", &flatten).unwrap();
        let f = form(&s);
        let world = f.control_positions();
        assert_eq!(world[left], Vec3::new(-5.0, 0.0, 0.0), "{points}");
        let moved = if points == "control" { &world } else { &f.surface.vertices };
        assert!(moved[middle].dist(Vec3::Z) < 1e-8, "{points}: {:?}", moved[middle]);
        assert!(moved[right].dist(Vec3::new(5.0, 0.0, 1.0)) < 1e-8, "{points}: {:?}", moved[right]);
        assert_eq!(frozen(&s), [left]);
        // Frozen points only (Flatten takes three at least) are refused, and the Form stays as it is.
        s.execute("form.prototype.freeze", &json!({"vertices":[middle, right]})).unwrap();
        let before = form(&s).inspect();
        let only = json!({"tool":"flatten","vertices":[left, middle, right],"points":points,"direction":[0,0,1],"origin":[0,0,2]});
        assert_eq!(message(s.execute("form.prototype.project", &only)), "the selected points are frozen", "{points}");
        assert_eq!(form(&s).inspect(), before, "{points}");
    }
}

#[test]
fn smoothing_that_shrinks_the_whole_box_leaves_its_frozen_point() {
    for points in ["control", "surface"] {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[1,1,1],"levels":1})).unwrap();
        let world = |s: &Session| if points == "control" { form(s).control_positions() } else { form(s).surface.vertices[..8].to_vec() };
        let before = world(&s);
        let corner = form(&s).control_positions().iter().position(|&p| p == Vec3::new(-20.0, -20.0, 20.0)).unwrap();
        s.execute("form.prototype.freeze", &json!({"vertices":[corner]})).unwrap();
        // Every point, strength 0.5: smoothing a box shrinks it, one scale for all its points.
        s.execute("form.prototype.smooth", &json!({"points":points})).unwrap();
        assert_eq!(form(&s).control_positions()[corner], Vec3::new(-20.0, -20.0, 20.0), "{points}");
        assert_eq!(frozen(&s), [corner]);
        // The box is symmetric, so the three neighbours of each point, control or surface, average
        // a third of the way from the centre to it; half of that step leaves two thirds.
        for (i, (&p, &q)) in before.iter().zip(&world(&s)).enumerate().filter(|&(i, _)| i != corner) {
            assert!(q.dist(p * (2.0 / 3.0)) < 1e-9, "{points}: point {i} at {q:?}, from {p:?}");
        }
    }
}

#[test]
fn smoothing_steps_toward_a_frozen_point_where_it_is_through_every_iteration() {
    for points in ["control", "surface"] {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":1})).unwrap();
        let at = |s: &Session, x: f64, y: f64| form(s).control_positions().iter().position(|p| p.x == x && p.y == y).unwrap();
        let [centre, beside, above, below] = [at(&s, 0.0, 0.0), at(&s, 10.0, 0.0), at(&s, 10.0, 10.0), at(&s, 10.0, -10.0)];
        s.execute("form.prototype.set_vertices", &json!({"vertices":[centre],"positions":[[0,0,6]]})).unwrap();
        s.execute("form.prototype.freeze", &json!({"vertices":[centre]})).unwrap();
        let world = |s: &Session| if points == "control" { form(s).control_positions() } else { form(s).surface.vertices.clone() };
        // The surface point of an inner control with four edges lies at 4/9 of it, 1/9 of each edge
        // neighbour and 1/36 of each diagonal one: the centre's at 8/3 mm, the point beside it at
        // 2/3 mm, the two diagonal to the centre at 1/6 mm; the rim point beyond stays at 0.
        if points == "surface" {
            let z = world(&s);
            for (id, expected) in [(centre, 8.0 / 3.0), (beside, 2.0 / 3.0), (above, 1.0 / 6.0), (below, 1.0 / 6.0)] {
                assert!((z[id].z - expected).abs() < 1e-9, "point {id} at {:?}", z[id]);
            }
        }
        // Both selected, full strength, two iterations. The point beside the frozen centre steps to
        // the average of the centre where it is and three other points, in both iterations: of 6 mm
        // and three at 0, 1.5 mm; of 8/3, 0, 1/6 and 1/6 mm on the surface, 3/4 mm. Were the centre
        // smoothed with it and only put back afterwards, it would come down in the first iteration
        // (to 0, or to 2/3 mm on the surface) and take the point beside it to 0, or to 1/4 mm, in
        // the second.
        s.execute("form.prototype.smooth", &json!({"vertices":[centre, beside],"points":points,"strength":1,"iterations":2})).unwrap();
        assert_eq!(form(&s).control_positions()[centre], Vec3::new(0.0, 0.0, 6.0), "{points}");
        let step = if points == "control" { 1.5 } else { 0.75 };
        let moved = world(&s)[beside];
        assert!(moved.dist(Vec3::new(10.0, 0.0, step)) < 1e-9, "{points}: {moved:?}");
        // Frozen points only: nothing moves, and the Form stays as it is.
        let before = form(&s).inspect();
        let error = message(s.execute("form.prototype.smooth", &json!({"vertices":[centre],"points":points})));
        assert!(error.starts_with("nothing moves") && error.contains("frozen points"), "{points}: {error}");
        assert_eq!(form(&s).inspect(), before, "{points}");
    }
}

#[test]
fn freeze_is_one_undo_step_and_survives_commit_and_edit() {
    let (mut s, middle, [left, _]) = grid();
    let history = undo(&s);
    s.execute("form.prototype.freeze", &json!({"edges":[[left, middle]]})).unwrap();
    assert_eq!(undo(&s), history + 1);
    assert_eq!(frozen(&s), [left.min(middle), left.max(middle)]);
    // Freezing what is frozen already changes nothing and adds no step.
    s.execute("form.prototype.freeze", &json!({"vertices":[middle]})).unwrap();
    assert_eq!(undo(&s), history + 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert!(form(&s).frozen.is_empty());
    s.execute("form.prototype.redo", &json!({})).unwrap();
    assert_eq!(form(&s).frozen.len(), 2);
    let source = form(&s).definition();
    assert_eq!(serde_json::to_value(&source).unwrap()["frozen"], json!([left.min(middle), left.max(middle)]));
    let finish = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
    let id = finish["feature"].as_u64().unwrap();
    let saved = solidcraft_io::write_design(s.doc.as_ref()).unwrap();
    let mut s = Session::new(solidcraft_io::read_design(&saved).unwrap());
    s.execute("form.edit", &json!({"feature":id})).unwrap();
    assert_eq!(form(&s).definition(), source);
    s.execute("form.prototype.freeze", &json!({"all":true,"freeze":false})).unwrap();
    assert!(form(&s).frozen.is_empty());
    // A Form with no frozen points saves no key, so older designs read back unchanged.
    assert!(serde_json::to_value(form(&s).definition()).unwrap().get("frozen").is_none());
}

#[test]
fn mirror_partners_freeze_and_unfreeze_together() {
    let (mut s, middle, [left, right]) = grid();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let partner = form(&s).symmetry.as_ref().unwrap().partners[right];
    assert_eq!(partner, left);
    let reply = s.execute("form.prototype.freeze", &json!({"vertices":[right]})).unwrap();
    assert_eq!(reply["frozen"], json!([left.min(right), left.max(right)]));
    // A symmetric drag of the middle point cannot pull a frozen point through its partner.
    let before = form(&s).cage.points.clone();
    s.execute("form.prototype.set_vertices", &json!({"vertices":[middle],"positions":lifted(&s, &[middle], 2.0)})).unwrap();
    assert_eq!(form(&s).cage.points[left], before[left]);
    assert_eq!(form(&s).cage.points[right], before[right]);
    let reply = s.execute("form.prototype.freeze", &json!({"vertices":[left],"freeze":false})).unwrap();
    assert_eq!(reply["frozen"], json!([]));
}

fn radius(p: Vec3) -> f64 {
    cad_geom::det::hypot(p.x, p.y)
}
/// A tube with eight points around each ring, repeating eight times around its Z axis when
/// `circular`: a point of its outer ring at +X, and that ring, which are the point's turned copies.
fn tube(circular: bool) -> (Session, usize, Vec<usize>) {
    let mut s = Session::default();
    let tube = json!({"primitive":"tube","dimensions":[40,40,30],"radii":[20,12],"segments":[2,2,1],"levels":1});
    s.execute("form.prototype.create", &tube).unwrap();
    if circular {
        s.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":8})).unwrap();
    }
    let points = &form(&s).cage.points;
    let kept = (0..points.len()).find(|&i| points[i].x > 15.0 && points[i].y.abs() < 1e-9).unwrap();
    let ring: Vec<_> =
        (0..points.len()).filter(|&i| (radius(points[i]) - 20.0).abs() < 1e-9 && (points[i].z - points[kept].z).abs() < 1e-9).collect();
    assert_eq!(ring.len(), 8);
    (s, kept, ring)
}

#[test]
fn turned_copies_freeze_and_unfreeze_together() {
    let (mut s, kept, ring) = tube(true);
    let reply = s.execute("form.prototype.freeze", &json!({"vertices":[kept]})).unwrap();
    assert_eq!(reply["frozen"], json!(ring));
    let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
    assert!(s.model.result(feature).unwrap().error.is_none(), "{:?}", s.model.result(feature).unwrap().error);
    s.execute("form.edit", &json!({"feature":feature})).unwrap();
    assert_eq!(frozen(&s), ring);
    // A drag of the frozen copy across the axis and the free inner point beside it, on the same
    // height, lifts the inner ring and cannot pull the frozen ring along.
    let before = form(&s).cage.points.clone();
    let across = ring.iter().copied().find(|&i| before[i].x < -15.0).unwrap();
    let level = |i: usize| (before[i].z - before[across].z).abs() < 1e-9;
    let inner_ring: Vec<_> = (0..before.len()).filter(|&i| level(i) && (radius(before[i]) - 12.0).abs() < 1e-9).collect();
    assert_eq!(inner_ring.len(), 8);
    let inner = inner_ring.iter().copied().find(|&i| before[i].x < -5.0 && before[i].y.abs() < 1e-9).unwrap();
    let ids = [across, inner];
    s.execute("form.prototype.set_vertices", &json!({"vertices":ids,"positions":lifted(&s, &ids, 2.0)})).unwrap();
    let after = &form(&s).cage.points;
    for &i in &ring {
        assert_eq!(after[i], before[i], "{i}");
    }
    // Each copy is turned about Z with it, which keeps its x and y.
    for i in inner_ring {
        assert!(after[i].dist(before[i] + Vec3::Z * 2.0) < 1e-9, "{i}: {:?} {:?}", before[i], after[i]);
    }
    // Unfreezing the copy across the axis frees the whole ring.
    let reply = s.execute("form.prototype.freeze", &json!({"vertices":[across],"freeze":false})).unwrap();
    assert_eq!(reply["frozen"], json!([]));
}

#[test]
fn make_circular_freezes_the_turned_copies_of_frozen_points() {
    let (mut s, kept, ring) = tube(false);
    s.execute("form.prototype.freeze", &json!({"vertices":[kept]})).unwrap();
    let history = undo(&s);
    s.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":8})).unwrap();
    assert_eq!(frozen(&s), ring);
    assert_eq!(undo(&s), history + 1);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(frozen(&s), [kept]);
    // A frozen copy that keeping the sector of `kept` would pull back down is refused.
    let across = ring.iter().copied().find(|&i| form(&s).cage.points[i].x < -15.0).unwrap();
    s.execute("form.prototype.set_vertices", &json!({"vertices":[across],"positions":lifted(&s, &[across], 2.0)})).unwrap();
    s.execute("form.prototype.freeze", &json!({"vertices":[across]})).unwrap();
    let source = form(&s).inspect();
    let request = json!({"axis":2,"sectors":8,"keep":"sector","sector_point":kept});
    let error = message(s.execute("form.prototype.make_circular", &request));
    assert_eq!(error, format!("this edit would move frozen points {across}; unfreeze them first"));
    assert_eq!(form(&s).inspect(), source);
}

#[test]
fn a_saved_frozen_point_without_all_its_turned_copies_is_refused() {
    let (s, kept, ring) = tube(true);
    let source = form(&s).definition();
    assert_eq!(reopen(&source, &ring), Ok(()));
    // The first copy missing is named, whichever way round the ring the record runs.
    let missing = ring.iter().copied().find(|&i| i != kept).unwrap();
    assert_eq!(reopen(&source, &[kept]), Err(format!("Form point {missing} is a turned copy of a frozen point but is not frozen")));
    // A forged sector count is checked after the frozen points, so it must not make their walk
    // around the ring endless.
    let mut forged = source.clone();
    let symmetry = forged.symmetry.as_mut().unwrap();
    symmetry.circular.as_mut().unwrap().sectors = usize::MAX;
    symmetry.partners[kept] = kept;
    assert_eq!(reopen(&forged, &[kept]), Err("subdivision: invalid saved symmetry".into()));
}

#[test]
fn make_symmetric_refuses_to_rebuild_a_frozen_point_and_keeps_the_frozen_ones_of_the_kept_side() {
    let (mut s, middle, [left, right]) = grid();
    s.execute("form.prototype.set_vertices", &json!({"vertices":[right],"positions":lifted(&s, &[right], 2.0)})).unwrap();
    s.execute("form.prototype.freeze", &json!({"vertices":[left]})).unwrap();
    let source = form(&s).inspect();
    // Keeping the lifted side puts the left point at z = 2, and the average of both at z = 1.
    for keep in ["positive", "average"] {
        let error = message(s.execute("form.prototype.make_symmetric", &json!({"axis":0,"keep":keep})));
        assert_eq!(error, format!("this edit would move frozen points {left}; unfreeze them first"), "{keep}");
        assert_eq!(form(&s).inspect(), source, "{keep}");
    }
    // Keeping the frozen side flattens the other one. Its partner is frozen with it from now on.
    s.execute("form.prototype.make_symmetric", &json!({"axis":0,"keep":"negative"})).unwrap();
    assert_eq!(form(&s).cage.points[left], Vec3::new(-5.0, 0.0, 0.0));
    assert_eq!(form(&s).cage.points[right], Vec3::new(5.0, 0.0, 0.0));
    assert_eq!(frozen(&s), [left.min(right), left.max(right)]);
    assert_eq!(undo(&s), source["undo"].as_u64().unwrap() + 1);
    // A point paired with itself goes onto the plane, so a frozen one beside it is refused.
    let (mut s, ..) = grid();
    s.execute("form.prototype.set_vertices", &json!({"vertices":[middle],"positions":[[0.5, 0, 0]]})).unwrap();
    s.execute("form.prototype.freeze", &json!({"vertices":[middle]})).unwrap();
    let error = message(s.execute("form.prototype.make_symmetric", &json!({"axis":0})));
    assert_eq!(error, format!("this edit would move frozen points {middle}; unfreeze them first"));
    assert_eq!(form(&s).cage.points[middle], Vec3::new(0.5, 0.0, 0.0));
}

#[test]
fn thicken_adds_a_second_skin_and_leaves_the_frozen_points() {
    let (mut s, middle, [left, _]) = grid();
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    s.execute("form.prototype.freeze", &json!({"vertices":[left, middle]})).unwrap();
    let before = form(&s).cage.points.clone();
    let held = frozen(&s);
    for (distance, sharp) in [(2.0, false), (-2.0, true)] {
        let mut thick = s.scratch();
        thick.execute("form.prototype.topology", &json!({"tool":"thicken","distance":distance,"sharp":sharp})).unwrap();
        let points = &form(&thick).cage.points;
        assert_eq!(points.len(), 18);
        assert_eq!(points[..9], before);
        assert_eq!(frozen(&thick), held);
        // The new skin lies beside the flat sheet, point over point.
        for (new, old) in points[9..].iter().zip(&before) {
            assert!(new.dist(*old + Vec3::Z * distance) < 1e-12, "{new:?} over {old:?}");
        }
    }
}

#[test]
fn insert_edge_adds_points_beside_the_frozen_ones() {
    let (mut s, middle, [left, _]) = grid();
    s.execute("form.prototype.set_vertices", &json!({"vertices":[middle],"positions":lifted(&s, &[middle], 4.0)})).unwrap();
    s.execute("form.prototype.freeze", &json!({"vertices":[left, middle]})).unwrap();
    let before = form(&s).cage.points.clone();
    let held = frozen(&s);
    s.execute("form.prototype.insert_loop", &json!({"edge":[left, middle],"fraction":0.5})).unwrap();
    let points = &form(&s).cage.points;
    assert_eq!(points.len(), 12);
    assert_eq!(points[..9], before);
    // The new point halves the edge from (-5, 0, 0) to (0, 0, 4).
    assert!(points[9..].contains(&Vec3::new(-2.5, 0.0, 2.0)));
    assert_eq!(frozen(&s), held);
}

#[test]
fn bevel_edge_adds_points_beside_the_frozen_ones() {
    let (mut s, middle, [left, right]) = grid();
    s.execute("form.prototype.freeze", &json!({"vertices":[left, middle]})).unwrap();
    let before = form(&s).cage.points.clone();
    let held = frozen(&s);
    // The row y = 0 from rim to rim, with a band of 1 mm: a new point 1 mm to each side of its
    // three points, and no point of the row moves.
    s.execute("form.prototype.topology", &json!({"tool":"bevel_edges","edges":[[left, middle],[middle, right]],"distance":1})).unwrap();
    let points = &form(&s).cage.points;
    assert_eq!(points.len(), 15);
    assert_eq!(points[..9], before);
    for x in [-5.0, 0.0, 5.0] {
        for y in [-1.0, 1.0] {
            assert!(points[9..].iter().any(|p| p.dist(Vec3::new(x, y, 0.0)) < 1e-12), "no point at ({x}, {y})");
        }
    }
    assert_eq!(frozen(&s), held);
}

#[test]
fn weld_refuses_a_frozen_point_and_renumbers_the_others() {
    let (mut s, ..) = grid();
    let points = form(&s).cage.points.clone();
    assert_eq!([points[0], points[1], points[8]], [Vec3::new(-5.0, -5.0, 0.0), Vec3::new(0.0, -5.0, 0.0), Vec3::new(5.0, 5.0, 0.0)]);
    let weld = json!({"tool":"weld","vertices":[0, 1]});
    // Weld puts the first point in the middle of both and drops the other.
    for (id, verb) in [(0, "move"), (1, "remove")] {
        let mut held = s.scratch();
        held.execute("form.prototype.freeze", &json!({"vertices":[id]})).unwrap();
        let source = form(&held).inspect();
        let error = message(held.execute("form.prototype.topology", &weld));
        assert_eq!(error, format!("this edit would {verb} frozen points {id}; unfreeze them first"));
        assert_eq!(form(&held).inspect(), source);
    }
    s.execute("form.prototype.freeze", &json!({"vertices":[8]})).unwrap();
    s.execute("form.prototype.topology", &weld).unwrap();
    assert_eq!(form(&s).cage.points[0], Vec3::new(-2.5, -5.0, 0.0));
    assert_eq!(frozen(&s), [7]);
    assert_eq!(form(&s).cage.points[7], points[8]);
}

#[test]
fn refined_drags_hold_the_frozen_controls_they_would_carry_along() {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[10,10,1],"segments":[2,2,1],"levels":1})).unwrap();
    s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
    let f = form(&s);
    let h = f.hierarchy.as_ref().unwrap();
    // A coarse control and a finer one that follows it.
    let (coarse, fine, follows) = h
        .controls
        .iter()
        .filter(|(_, level)| **level == 0)
        .flat_map(|(&c, _)| {
            let basis = h.basis(c).unwrap();
            h.controls.iter().filter(|(_, level)| **level == 1).map(move |(&v, _)| (c, v, basis.points[v].x)).collect::<Vec<_>>()
        })
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .unwrap();
    assert!(follows > 0.1, "{follows}");
    let target = f.surface.vertices[coarse] + Vec3::Z;
    let drag = |dz: f64, checkpoint: bool| {
        let t = target + Vec3::Z * (dz - 1.0);
        json!({"vertices":[coarse],"positions":[[t.x,t.y,t.z]],"checkpoint":checkpoint})
    };
    let mut free = s.scratch();
    free.execute("form.prototype.set_surface_vertices", &drag(1.0, true)).unwrap();
    let start = f.cage.points[fine];
    assert!(form(&free).cage.points[fine].dist(start) > 0.05, "without Freeze the finer control moves");
    s.execute("form.prototype.freeze", &json!({"vertices":[fine]})).unwrap();
    let history = undo(&s);
    // The second step of the drag reuses the cached response.
    for (dz, checkpoint) in [(1.0, true), (2.0, false)] {
        s.execute("form.prototype.set_surface_vertices", &drag(dz, checkpoint)).unwrap();
        let f = form(&s);
        assert_eq!(f.cage.points[fine], start);
        assert!(f.surface.vertices[coarse].dist(target + Vec3::Z * (dz - 1.0)) < 1e-7);
    }
    assert_eq!(undo(&s), history + 1);
}

#[test]
fn refine_of_a_curved_cage_keeps_the_surface_and_the_frozen_points() {
    let (mut s, middle, [left, _]) = grid();
    s.execute("form.prototype.set_vertices", &json!({"vertices":[middle],"positions":lifted(&s, &[middle], 4.0)})).unwrap();
    s.execute("form.prototype.freeze", &json!({"vertices":[left, middle]})).unwrap();
    let before = form(&s).cage.points.clone();
    let surface = form(&s).surface.vertices.clone();
    s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
    let f = form(&s);
    assert_eq!(frozen(&s), [left.min(middle), left.max(middle)]);
    for id in [left, middle] {
        // The coarse cage keeps them, and the surface through them does not change.
        assert!(f.hierarchy.as_ref().unwrap().evaluate_at_depth(0).unwrap().points[id].dist(before[id]) < 1e-9);
        assert!(f.surface.vertices[id].dist(surface[id]) < 1e-9, "{}", f.surface.vertices[id].dist(surface[id]));
    }
    // On the finer cage the lifted point takes its subdivided place, (F + 2R + P) / 4 of the 4 mm lift
    // with face points lifted 1 mm and edge midpoints 2 mm: 2.25 mm up, 1.75 mm below where it was. The
    // flat edge point stays.
    assert!((f.cage.points[middle].dist(before[middle]) - 1.75).abs() < 1e-9, "{}", f.cage.points[middle].dist(before[middle]));
    assert!(f.cage.points[left].dist(before[left]) < 1e-9);
}

#[test]
fn edits_that_renumber_points_carry_the_frozen_ones_along() {
    let (mut s, _, _) = grid();
    let faces = form(&s).cage.faces.clone();
    // The corner only face 0 uses, and the last point, which face 0 does not use.
    let corner = faces[0].iter().copied().find(|v| faces.iter().filter(|f| f.contains(v)).count() == 1).unwrap();
    let far = (0..9).rev().find(|v| !faces[0].contains(v)).unwrap();
    assert!(corner < far);
    s.execute("form.prototype.freeze", &json!({"vertices":[far]})).unwrap();
    let before = form(&s).cage.points[far];
    s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[0]})).unwrap();
    // Deleting face 0 drops its corner, so the far point moves down one number and stays put.
    assert_eq!(form(&s).cage.points.len(), 8);
    assert_eq!(frozen(&s), [far - 1]);
    assert_eq!(form(&s).cage.points[far - 1], before);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // Removing a frozen point is refused and names it.
    s.execute("form.prototype.freeze", &json!({"vertices":[corner]})).unwrap();
    let snapshot = form(&s).inspect();
    let error = message(s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[0]})));
    assert_eq!(error, format!("this edit would remove frozen points {corner}; unfreeze them first"));
    assert_eq!(form(&s).inspect(), snapshot);
    // The same on a refined Form.
    s.execute("form.prototype.refine", &json!({"faces":[3],"counts":[2,2]})).unwrap();
    let snapshot = form(&s).inspect();
    let error = message(s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[0]})));
    assert_eq!(error, format!("this edit would remove frozen points {corner}; unfreeze them first"));
    assert_eq!(form(&s).inspect(), snapshot);
}

#[test]
fn bridge_on_a_refined_form_carries_a_far_frozen_point_through_materializing() {
    use solidcraft_feature_forms::{hierarchy::Hierarchy, primitives::Parameters};
    // One refined face with a corner cell deleted, and a separate face 4 mm above it.
    let parameters = Parameters { kind: "face".into(), segments: [1; 3], dimensions: [10.0; 3], ..Default::default() };
    let mut cage = parameters.build().unwrap();
    for f in &mut cage.faces {
        f.reverse();
    }
    let other = Parameters { segments: [2; 3], ..parameters.clone() }.build().unwrap();
    let offset = cage.points.len();
    cage.points.extend(other.points.iter().map(|p| *p + Vec3::Z * 4.0));
    cage.faces.extend(other.faces.iter().map(|f| f.iter().map(|v| v + offset).collect()));
    let h = Hierarchy::new(cage).unwrap().subdivide(&[0], [2, 2]).unwrap();
    let cell = h.layout().unwrap().faces.iter().position(|face| face.contains(&0)).unwrap();
    let h = h.delete_faces(&[cell]).unwrap();
    let far = offset + other.points.len() - 1;
    let (material, remap) = h.materialize().unwrap();
    // Deleting the cell left base point 0 unused, so every later point moves down one number.
    assert_eq!(remap.get(&0), None);
    assert_eq!(remap[&far], far - 1);
    let loops = material.boundary_loops().unwrap();
    let seeds: Vec<_> = loops.iter().map(|l| *remap.iter().find(|(_, new)| **new == l[0]).unwrap().0).collect();
    let definition = crate::doc::forms::Definition {
        placement: Default::default(),
        cage: h.evaluate().unwrap(),
        parameters,
        symmetry: None,
        hierarchy: Some(h),
        imported: None,
        pipe: None,
        profile: None,
        matching: None,
        frozen: [far].into(),
        result: None,
    };
    let before = definition.cage.points[far];
    let mut s = Session {
        forms_prototype: Some(Box::new(crate::forms_prototype::Form::from_definition(definition, 1, None).unwrap())),
        ..Default::default()
    };
    s.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":seeds})).unwrap();
    assert!(form(&s).hierarchy.is_none());
    assert_eq!(frozen(&s), [far - 1]);
    assert_eq!(form(&s).cage.points[far - 1], before);
}

#[test]
fn tools_that_would_move_frozen_points_are_refused_and_others_keep_them() {
    let (mut s, middle, [left, _]) = grid();
    let corner = form(&s).cage.faces[0].iter().copied().find(|&v| v != middle && v != left).unwrap();
    s.execute("form.prototype.freeze", &json!({"vertices":[corner, middle]})).unwrap();
    let snapshot = form(&s).inspect();
    // Scaling the unsculpted grid moves every point.
    let error = message(s.execute("form.prototype.parameters", &json!({"dimensions":[20,10,1]})));
    assert!(error.starts_with("this edit would move frozen points "), "{error}");
    assert_eq!(form(&s).inspect(), snapshot);
    // Extrude leaves the frozen points at the foot of the new walls.
    let before = form(&s).cage.points.clone();
    s.execute("form.prototype.topology", &json!({"tool":"extrude_faces","faces":[0],"displacement":[0,0,3]})).unwrap();
    assert_eq!(form(&s).cage.points[corner], before[corner]);
    assert_eq!(form(&s).cage.points[middle], before[middle]);
    assert_eq!(form(&s).frozen.len(), 2);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    // Placing the whole Form moves frozen points with it.
    let shift = crate::doc::rigid(Vec3::new(0.0, 0.0, 7.0), Vec3::ZERO, Vec3::Z, 0.0);
    s.execute("form.prototype.transform", &json!({"matrix":shift})).unwrap();
    assert_eq!(form(&s).frozen.len(), 2);
    let placed = form(&s).control_positions();
    assert!(placed.iter().zip(&before).all(|(new, old)| new.dist(*old + Vec3::Z * 7.0) < 1e-9), "{placed:?}");
}

#[test]
fn freeze_requests_and_saved_frozen_points_are_checked() {
    let (mut s, middle, [left, right]) = grid();
    let source = form(&s).definition();
    for (bad, expected) in [
        (json!({}), "select points, edges or faces"),
        (json!({"vertices":[middle],"all":true}), "give points, edges and faces, or all, not both"),
        (json!({"vertices":[99]}), "point 99 is not an editable point of this Form"),
        (json!({"faces":[99]}), "face 99 is not a face of this Form"),
        (json!({"edges":[[middle, 99]]}), "point 99 is not an editable point of this Form"),
    ] {
        assert_eq!(message(s.execute("form.prototype.freeze", &bad)), expected, "{bad}");
        assert_eq!(form(&s).definition(), source);
    }
    // A face freezes its points, and all freezes every point.
    let face = form(&s).logical.faces[0].iter().copied().collect::<std::collections::BTreeSet<_>>();
    s.execute("form.prototype.freeze", &json!({"faces":[0]})).unwrap();
    assert_eq!(form(&s).frozen, face);
    s.execute("form.prototype.freeze", &json!({"all":true})).unwrap();
    assert_eq!(frozen(&s), (0..9).collect::<Vec<_>>());
    let mut mirrored = s.scratch();
    mirrored.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let mirrored = form(&mirrored).definition();
    assert_eq!(reopen(&source, &[middle]), Ok(()));
    assert_eq!(reopen(&source, &[9]), Err("frozen Form point 9 is not a point of the Form".into()));
    assert_eq!(reopen(&mirrored, &[middle]), Ok(()));
    assert_eq!(reopen(&mirrored, &[left]), Err(format!("Form point {right} is the mirror partner of a frozen point but is not frozen")));
}

#[test]
fn the_fixed_rim_of_a_form_surface_is_left_out() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":8,"width":8,"height":1,"body_name":"Support"})).unwrap();
    let support = s.model.state().body("Support").unwrap().body.clone();
    let top = (0..support.face_count()).find(|&i| support.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
    s.execute("form.surface", &json!({"body":"Support","face":top,"segments":[2,2],"partition":false})).unwrap();
    let rim = form(&s).profile.as_ref().unwrap().boundary();
    let inside: Vec<_> = (0..form(&s).cage.points.len()).filter(|id| !rim.contains(id)).collect();
    assert!(!inside.is_empty() && !rim.is_empty());
    let edge = *rim.first().unwrap();
    assert_eq!(
        message(s.execute("form.prototype.freeze", &json!({"vertices":[edge]}))),
        "the rim points of a Form Surface or a trim wall stay fixed and cannot be frozen"
    );
    s.execute("form.prototype.freeze", &json!({"all":true})).unwrap();
    assert_eq!(frozen(&s), inside);
    // Another guide count on the same face keeps the points or is refused, also where the face's pick is out of date.
    for moved in [false, true] {
        if moved {
            s.forms_prototype.as_mut().unwrap().profile.as_mut().unwrap().source.transform_picks(&SHIFTED);
        }
        let source = form(&s).definition();
        let error = message(s.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,3],"partition":false})));
        assert!(error.contains("frozen points "), "{error}");
        assert_eq!(form(&s).definition(), source);
    }
}

#[test]
fn a_pipe_keeps_frozen_points_only_while_it_keeps_its_path() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"body_name":"Support"})).unwrap();
    s.execute("form.pipe", &json!({"body":"Support","edges":[0],"diameter":2})).unwrap();
    s.execute("form.prototype.freeze", &json!({"vertices":[0]})).unwrap();
    assert!(!form(&s).pipe.as_ref().unwrap().follow_path);
    // Regenerating it as it was moves nothing. The pipe keeps the point, so it still does not follow.
    s.execute("form.pipe", &json!({"diameter":2,"regenerate":true})).unwrap();
    assert_eq!(frozen(&s), [0]);
    assert!(!form(&s).pipe.as_ref().unwrap().follow_path);
    s.scratch().execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
    // A thicker pipe on the same path moves the point.
    let source = form(&s).definition();
    let error = message(s.execute("form.pipe", &json!({"diameter":3,"regenerate":true})));
    assert!(error.starts_with("this edit would move frozen points "), "{error}");
    assert_eq!(form(&s).definition(), source);
    // So it is where the pick of its edge is out of date.
    s.forms_prototype.as_mut().unwrap().pipe.as_mut().unwrap().source.transform_picks(&SHIFTED);
    let source = form(&s).definition();
    let error = message(s.execute("form.pipe", &json!({"body":"Support","edges":[0],"diameter":3,"regenerate":true})));
    assert!(error.starts_with("this edit would move frozen points "), "{error}");
    assert_eq!(form(&s).definition(), source);
    // A pipe on another path is a new source and starts with no frozen points.
    s.execute("form.pipe", &json!({"body":"Support","edges":[1],"diameter":2,"regenerate":true})).unwrap();
    assert!(form(&s).frozen.is_empty());
    assert!(form(&s).pipe.as_ref().unwrap().follow_path);
    s.execute("form.prototype.undo", &json!({})).unwrap();
    assert_eq!(form(&s).definition(), source);
}

#[test]
fn surface_extrusion_carries_the_frozen_points_it_renumbers() {
    let (mut s, middle, _) = grid();
    // Extruding the whole sheet drops its middle point, so the last point moves down one number and stays put.
    let last = 8;
    assert!(middle < last);
    s.execute("form.prototype.freeze", &json!({"vertices":[last]})).unwrap();
    let before = form(&s).cage.points[last];
    // With the middle point frozen too, it is refused.
    let mut held = s.scratch();
    held.execute("form.prototype.freeze", &json!({"vertices":[middle]})).unwrap();
    let source = form(&held).inspect();
    let drag = json!({"surface":true,"faces":[0,1,2,3],"displacement":[0,0,2],"checkpoint":true});
    let error = message(held.execute("form.prototype.extrude_drag", &drag));
    assert_eq!(error, format!("this edit would remove frozen points {middle}; unfreeze them first"));
    assert_eq!(form(&held).inspect(), source);
    for (height, checkpoint) in [(2.0, true), (3.0, false)] {
        let drag = json!({"surface":true,"faces":[0,1,2,3],"displacement":[0,0,height],"checkpoint":checkpoint});
        s.execute("form.prototype.extrude_drag", &drag).unwrap();
        assert_eq!(frozen(&s), [last - 1]);
        assert!(form(&s).cage.points[last - 1].dist(before) < 1e-9);
    }
}

#[test]
fn surface_extrusion_of_a_coarse_box_keeps_the_frozen_points_on_the_coarse_level() {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"box","segments":[1,1,1]})).unwrap();
    let f = form(&s);
    let height = |i: usize| f.cage.faces[i].iter().map(|&v| f.cage.points[v].z).sum::<f64>();
    let top = (0..f.cage.faces.len()).max_by(|&a, &b| height(a).total_cmp(&height(b))).unwrap();
    // A corner at the foot of the extrusion and one of the bottom.
    let corner = f.cage.faces[top][0];
    let bottom = (0..8).find(|v| !f.cage.faces[top].contains(v)).unwrap();
    s.execute("form.prototype.freeze", &json!({"vertices":[corner, bottom]})).unwrap();
    let before = form(&s).cage.points.clone();
    let surface = form(&s).surface.vertices.clone();
    s.execute("form.prototype.extrude_drag", &json!({"surface":true,"faces":[top],"displacement":[0,0,5],"checkpoint":true})).unwrap();
    let f = form(&s);
    // The extrusion refines the box once; its coarse level keeps both points.
    assert_eq!(f.hierarchy.as_ref().unwrap().depth, 1);
    assert_eq!(frozen(&s), [corner.min(bottom), corner.max(bottom)]);
    let coarse = f.hierarchy.as_ref().unwrap().evaluate_at_depth(0).unwrap();
    for id in [corner, bottom] {
        assert!(coarse.points[id].dist(before[id]) < 1e-9);
    }
    assert!(f.surface.vertices[bottom].dist(surface[bottom]) < 1e-9);
    // The new walls meet at the top corner, so the surface there changes while the point stays.
    let changed = f.surface.vertices[corner].dist(surface[corner]);
    assert!((1.2..1.25).contains(&changed), "{changed}");
}

/// The positions of the frozen points of a definition, in a fixed order.
fn frozen_at(definition: &crate::doc::forms::Definition) -> Vec<[f64; 3]> {
    let mut points: Vec<_> = definition.frozen.iter().map(|&id| definition.cage.points[id]).map(|p| [p.x, p.y, p.z]).collect();
    points.sort_by(|a, b| a.partial_cmp(b).unwrap());
    points
}

#[test]
fn unweld_keeps_frozen_points_in_the_part_they_land_in() {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"size":10,"segments":[2,2,2],"levels":1})).unwrap();
    let source = form(&s).definition();
    let points = &source.cage.points;
    // A side of the box without face 0: its four faces, its centre and its eight rim points. The side is
    // the second part, and the first part, the rest, loses the centre.
    let (side, centre) = [0, 1, 2]
        .into_iter()
        .flat_map(|axis| [(axis, false), (axis, true)])
        .filter_map(|(axis, high)| {
            let at = |id: usize| [points[id].x, points[id].y, points[id].z][axis];
            let bound = (0..points.len()).map(at).reduce(if high { f64::max } else { f64::min }).unwrap();
            let side: Vec<_> = source.cage.faces.iter().filter(|f| f.iter().all(|&v| (at(v) - bound).abs() < 1e-9)).cloned().collect();
            let centre = side[0].iter().copied().find(|v| side.iter().all(|f| f.contains(v))).unwrap();
            (!side.contains(&source.cage.faces[0])).then_some((side, centre))
        })
        .min_by_key(|(_, centre)| *centre)
        .unwrap();
    let edges: Vec<_> = side
        .iter()
        .flat_map(|f| f.iter().zip(f.iter().cycle().skip(1)).take(4).map(|(&a, &b)| [a, b]))
        .filter(|edge| !edge.contains(&centre))
        .collect();
    assert_eq!((side.len(), edges.len()), (4, 8));
    // Both frozen points follow the centre, so they get a lower number in the rest, and the seam point in the side.
    let on = side.iter().flatten().copied().max().unwrap();
    let off = (0..points.len()).rev().find(|v| side.iter().all(|f| !f.contains(v))).unwrap();
    assert!(on > centre && off > centre && on > 8, "{centre} {on} {off}");
    s.execute("form.prototype.freeze", &json!({"vertices":[on, off]})).unwrap();
    let sorted = |ids: &[usize]| {
        let mut points: Vec<_> = ids.iter().map(|&id| points[id]).map(|p| [p.x, p.y, p.z]).collect();
        points.sort_by(|a, b| a.partial_cmp(b).unwrap());
        points
    };
    // One Form: the seam point is frozen on both sides of the cut, the other point once.
    let mut joined = s.scratch();
    joined.execute("form.prototype.unweld", &json!({"edges":edges,"separate":false})).unwrap();
    assert_eq!(frozen_at(&form(&joined).definition()), sorted(&[on, on, off]));
    // Two Forms: the rest keeps both, the side the seam point.
    s.execute("form.prototype.unweld", &json!({"edges":edges})).unwrap();
    let part = form(&s).parts.values().next().unwrap().definition.clone();
    assert_eq!(frozen_at(&form(&s).definition()), sorted(&[on, off]));
    assert_eq!(frozen_at(&part), sorted(&[on]));
    assert_eq!(frozen(&s).iter().max(), Some(&(on.max(off) - 1)), "the rest lost one point");
    // Welding a part with frozen points back is refused until they are unfrozen there.
    let id = *form(&s).parts.keys().next().unwrap();
    let ring = |cage: &solidcraft_feature_forms::Cage| {
        let ring = cage.boundary_loops().unwrap().remove(0);
        [ring[0], ring[1]]
    };
    let weld = json!({"other":{"kind":"draft","part":id},"first_edge":ring(&form(&s).cage),"second_edge":ring(&part.cage)});
    let before = form(&s).inspect();
    assert_eq!(message(s.execute("form.prototype.weld", &weld)), "the other Form has frozen points; unfreeze them there first");
    assert_eq!(form(&s).inspect(), before);
}
