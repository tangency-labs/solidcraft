//! Merge Edge: two open rims become one, so that the surface runs smoothly across where they
//! met. The rims are on the edited Form, or one is on another Form, which then joins the edited
//! one: a fin or a canopy shaped on its own becomes part of the fuselage's cage.
//!
//! The pairing and the places of the points are the kernel's (`cad_geom::cage_merge`), the
//! creases and the words of a refusal are the feature's (`merge_edge` in feature-forms), and the
//! edit of the Form with its undo step, frozen points and symmetry is `Form::merge_edge`.
use super::{consume, form, keeps_net, other_form, params, parse, standalone};
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_feature_forms::merge_edge::Keep;

pub(super) fn merge_edge(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    let args: params::MergeEdge = parse(p)?;
    let keep = match args.keep {
        params::MergeKeep::Middle => Keep::Middle,
        params::MergeKeep::First => Keep::First,
        params::MergeKeep::Second => Keep::Second,
    };
    let told = if let Some(other) = args.other {
        standalone(s, "Merge Edge with another Form requires standalone Forms")?;
        let (definition, saved) = other_form(s, other, "to merge with")?;
        let f = form(s)?;
        let told = f.merge_edge_with(&definition, &args.first, args.second.as_deref(), keep)?;
        consume(f, other, saved)?;
        told
    } else {
        let Some(second) = args.second else {
            return Err(EngineError::Other("give the edges of the second rim (second), or another Form to merge with (other)".into()));
        };
        form(s)?.merge_edge(&args.first, &second, keep)?
    };
    let mut reply = form(s)?.inspect();
    reply["merge_edge"] = serde_json::to_value(told).map_err(|e| EngineError::Other(format!("Merge Edge could not tell its result: {e}")))?;
    Ok(reply)
}

#[cfg(test)]
mod tests {
    //! Expected point counts, places and messages are worked out by hand from the primitives:
    //! a plane lies in z = 0 around the origin, a box around the origin.
    use crate::Session;
    use crate::geom::PlaneGeom;
    use serde_json::{Value, json};
    use solidcraft_feature_forms::Cage;

    fn form(s: &Session) -> &crate::forms_prototype::Form {
        s.forms_prototype.as_ref().unwrap()
    }
    fn undo(s: &Session) -> u64 {
        form(s).inspect()["undo"].as_u64().unwrap()
    }
    fn message(result: crate::Result<Value>) -> String {
        result.unwrap_err().to_string()
    }
    /// The point of `cage` at (x, y, z).
    fn at(cage: &Cage, [x, y, z]: [f64; 3]) -> usize {
        let near = |p: &solidcraft_kernel::api::Vec3| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9 && (p.z - z).abs() < 1e-9;
        let mut found = cage.points.iter().enumerate().filter(|(_, p)| near(p)).map(|(id, _)| id);
        let id = found.next().unwrap_or_else(|| panic!("no point at {x}, {y}, {z} in {:?}", cage.points));
        assert!(found.next().is_none(), "two points at {x}, {y}, {z}");
        id
    }
    /// The edges of the edited Form along the given points in z = 0.
    fn edges(s: &Session, along: &[[f64; 2]]) -> Vec<[usize; 2]> {
        let id = |&[x, y]: &[f64; 2]| at(&form(s).cage, [x, y, 0.0]);
        along.windows(2).map(|ends| [id(&ends[0]), id(&ends[1])]).collect()
    }
    /// The face of the edited Form whose corners lie around (x, y).
    fn face(s: &Session, [x, y]: [f64; 2]) -> usize {
        let cage = &form(s).cage;
        let centre = |face: &Vec<usize>| {
            let n = face.len() as f64;
            let sum = face.iter().fold([0.0, 0.0], |sum, &v| [sum[0] + cage.points[v].x, sum[1] + cage.points[v].y]);
            [sum[0] / n, sum[1] / n]
        };
        cage.faces.iter().position(|face| (centre(face)[0] - x).abs() < 1e-9 && (centre(face)[1] - y).abs() < 1e-9).unwrap()
    }
    /// The places of the points in thousandths of a millimetre, sorted.
    fn places(cage: &Cage) -> Vec<[i64; 3]> {
        let mut places: Vec<_> = cage.points.iter().map(|p| [p.x, p.y, p.z].map(|c| (c * 1000.0).round() as i64)).collect();
        places.sort_unstable();
        places
    }
    fn sorted(mut places: Vec<[i64; 3]>) -> Vec<[i64; 3]> {
        places.sort_unstable();
        places
    }
    fn plane(s: &mut Session, dimensions: [f64; 2], segments: [usize; 2]) {
        let [w, h] = dimensions;
        let [nx, ny] = segments;
        s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[w,h,1],"segments":[nx,ny,1],"levels":1})).unwrap();
    }
    /// Two saved Forms, each a plane of 20 x 10 mm with two faces along x: the first around the
    /// origin, the second moved by (`dx`, 12): its near edge lies 2 mm beyond the first one's
    /// edge at y = 5. The first is open for editing. `frozen` freezes all points of the second.
    fn two_planes(dx: f64, frozen: bool) -> (Session, u64, u64) {
        let mut s = Session::default();
        plane(&mut s, [20.0, 10.0], [2, 1]);
        let a = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        plane(&mut s, [20.0, 10.0], [2, 1]);
        s.execute("form.prototype.transform", &json!({"matrix":[[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [dx, 12, 0, 1]]})).unwrap();
        if frozen {
            s.execute("form.prototype.freeze", &json!({"all":true})).unwrap();
        }
        let b = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert_eq!(s.model.state().bodies.len(), 2);
        s.execute("form.edit", &json!({"feature":a})).unwrap();
        (s, a, b)
    }
    const FAR_EDGE: [[f64; 2]; 3] = [[-10.0, 5.0], [0.0, 5.0], [10.0, 5.0]];
    /// The nine points of the two planes merged halfway: the rows at y = -5, 6 and 17.
    fn merged_rows(middle: i64) -> Vec<[i64; 3]> {
        let row = |y: i64| [-10_000, 0, 10_000].map(|x| [x, y, 0]);
        sorted([row(-5_000), row(middle), row(17_000)].concat())
    }

    #[test]
    fn merging_two_stretches_of_one_opening_zips_a_notch_in_one_undo_step() {
        let mut s = Session::default();
        // Nine points 10 mm apart; without the face between (0, 0) and (10, 10) its corner
        // point goes too, and the two edges from (0, 0) along that face are open.
        plane(&mut s, [20.0, 20.0], [2, 2]);
        let corner = face(&s, [5.0, 5.0]);
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[corner]})).unwrap();
        assert_eq!((form(&s).cage.points.len(), form(&s).cage.faces.len()), (8, 3));
        let before = form(&s).definition();
        let history = undo(&s);
        let first = edges(&s, &[[0.0, 0.0], [10.0, 0.0]]);
        let second = edges(&s, &[[0.0, 0.0], [0.0, 10.0]]);
        // The pair takes the place of its point on the first rim; a dropped point before it moves it up.
        let (kept, dropped) = (first[0][1], second[0][1]);
        let reply = s.execute("form.prototype.merge_edge", &json!({"first":first,"second":second})).unwrap();
        // (10, 0) and (0, 10) are 200^0.5 apart and meet halfway; (0, 0) is in both rims and stays.
        assert_eq!(reply["merge_edge"], json!({"merged":1,"gap":200.0_f64.sqrt(),"flipped":false,"second":second,"copies":1}));
        let cage = &form(&s).cage;
        let expected = [[-10, -10], [0, -10], [10, -10], [-10, 0], [0, 0], [-10, 10], [5, 5]].map(|[x, y]| [x * 1000, y * 1000, 0]);
        assert_eq!(places(cage), sorted(expected.to_vec()));
        assert_eq!(cage.faces.len(), 3);
        assert_eq!(at(cage, [5.0, 5.0, 0.0]), kept - usize::from(dropped < kept));
        // The opening had eight edges; the two merged ones are inside the surface now.
        let openings = cage.boundary_loops().unwrap();
        assert_eq!(openings.iter().map(Vec::len).collect::<Vec<_>>(), [6]);
        assert_eq!(undo(&s), history + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(form(&s).definition(), before);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(form(&s).cage.points.len(), 7);
        // Where the merged points go is the caller's choice.
        s.execute("form.prototype.undo", &json!({})).unwrap();
        s.execute("form.prototype.merge_edge", &json!({"first":first,"second":second,"keep":"second"})).unwrap();
        let onto_second = [[-10, -10], [0, -10], [10, -10], [-10, 0], [0, 0], [-10, 10], [0, 10]].map(|[x, y]| [x * 1000, y * 1000, 0]);
        assert_eq!(places(&form(&s).cage), sorted(onto_second.to_vec()));
    }

    /// Finish the edited Form, check its one body, and open the saved design again: the Form
    /// there has the same cage.
    fn finishes_and_reopens(mut s: Session) {
        let cage = form(&s).cage.clone();
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert_eq!(s.model.state().bodies.len(), 1);
        assert!(s.model.result(feature).unwrap().error.is_none(), "{:?}", s.model.result(feature).unwrap().error);
        let mut reopened = Session::new(crate::doc::Document::from_json(&s.doc.to_json()).unwrap());
        reopened.refresh();
        assert_eq!(reopened.model.state().bodies.len(), 1);
        assert!(reopened.model.result(feature).unwrap().error.is_none(), "{:?}", reopened.model.result(feature).unwrap().error);
        reopened.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(form(&reopened).cage, cage);
    }

    #[test]
    fn a_zipped_notch_finishes_as_a_body_and_reopens() {
        let mut s = Session::default();
        // The notch of the test above: (10, 0) and (0, 10) meet at (5, 5), and the tip at (0, 0)
        // is inside the surface with its three faces around it.
        plane(&mut s, [20.0, 20.0], [2, 2]);
        let corner = face(&s, [5.0, 5.0]);
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[corner]})).unwrap();
        let first = edges(&s, &[[0.0, 0.0], [10.0, 0.0]]);
        let second = edges(&s, &[[0.0, 0.0], [0.0, 10.0]]);
        s.execute("form.prototype.merge_edge", &json!({"first":first,"second":second})).unwrap();
        let cage = &form(&s).cage;
        let tip = at(cage, [0.0, 0.0, 0.0]);
        assert_eq!(cage.faces.iter().filter(|face| face.contains(&tip)).count(), 3);
        assert_eq!(cage.boundary_loops().unwrap().iter().map(Vec::len).collect::<Vec<_>>(), [6]);
        finishes_and_reopens(s);
    }

    #[test]
    fn an_opening_zipped_flat_leaves_its_two_ends_with_two_edges_and_still_finishes() {
        let mut s = Session::default();
        // A box of 10 mm without its top face: the opening has the four corners at z = 5.
        s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let source = form(&s).cage.clone();
        let top = source.faces.iter().position(|face| face.iter().all(|&v| source.points[v].z == 5.0)).unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[top]})).unwrap();
        assert_eq!((form(&s).cage.points.len(), form(&s).cage.faces.len()), (8, 5));
        let corner = |x: f64, y: f64| at(&form(&s).cage, [x, y, 5.0]);
        let (a, b, c, d) = (corner(-5.0, -5.0), corner(5.0, -5.0), corner(5.0, 5.0), corner(-5.0, 5.0));
        // The halves a-b-c and c-d-a share both their ends, so only b and d are a pair. They are
        // 200^0.5 apart and meet over the middle of the box, and the box is closed.
        let reply = s.execute("form.prototype.merge_edge", &json!({"first":[[a,b],[b,c]],"second":[[c,d],[d,a]]})).unwrap();
        assert_eq!(reply["merge_edge"]["merged"], 1);
        assert_eq!(reply["merge_edge"]["gap"], 200.0_f64.sqrt());
        let cage = form(&s).cage.clone();
        assert_eq!((cage.points.len(), cage.faces.len()), (7, 5));
        assert!(cage.boundary_loops().unwrap().is_empty());
        let middle = at(&cage, [0.0, 0.0, 5.0]);
        // Each end keeps two edges: the one to the merged point and the one down its corner of
        // the box. The merged point has four: to both ends and down the two other corners.
        let neighbours = |point: usize| {
            let mut found = std::collections::BTreeSet::new();
            for face in cage.faces.iter().filter(|face| face.contains(&point)) {
                let i = face.iter().position(|&v| v == point).unwrap();
                found.extend([face[(i + 1) % face.len()], face[(i + face.len() - 1) % face.len()]]);
            }
            found
        };
        for (x, y) in [(-5.0, -5.0), (5.0, 5.0)] {
            let end = at(&cage, [x, y, 5.0]);
            let below = at(&cage, [x, y, -5.0]);
            assert_eq!(neighbours(end), std::collections::BTreeSet::from([middle, below]));
        }
        assert_eq!(neighbours(middle).len(), 4);
        finishes_and_reopens(s);
    }

    #[test]
    fn a_saved_form_joins_at_its_nearest_rim_and_the_merge_survives_finish_save_and_reopen() {
        let (mut s, a, b) = two_planes(0.0, false);
        let document = serde_json::to_value(s.doc.as_ref()).unwrap();
        let first = edges(&s, &FAR_EDGE);
        let request = json!({"first":first,"other":{"kind":"feature","feature":b}});
        // A preview stages the other Form and changes nothing in the document; Cancel lets go of it.
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        let preview = s.execute("form.prototype.tool.preview", &json!({"merge_edge":request})).unwrap();
        assert_eq!(preview["merge_edge"]["merged"], 3);
        assert_eq!(preview["merge_edge"]["gap"], 2.0);
        assert!(form(&s).consumes(b));
        assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert!(!form(&s).consumes(b));
        assert_eq!(form(&s).cage.points.len(), 6);
        let history = undo(&s);
        let reply = s.execute("form.prototype.merge_edge", &request).unwrap();
        // The second plane's edge at y = 7 is 2 mm away: three pairs meet at y = 6. Its far edge
        // is at 12 + 5.
        assert_eq!(reply["merge_edge"]["merged"], 3);
        assert_eq!(reply["merge_edge"]["gap"], 2.0);
        assert_eq!(reply["merge_edge"]["flipped"], false);
        assert_eq!(reply["merge_edge"]["copies"], 1);
        let crate::doc::FeatureKind::Form { definition, .. } = &s.doc.feature(b).unwrap().kind else { panic!("expected a Form") };
        let found: Vec<[usize; 2]> = serde_json::from_value(reply["merge_edge"]["second"].clone()).unwrap();
        assert_eq!(found.len(), 2);
        // In its own frame the other Form's near edge is at y = -5.
        assert!(found.iter().flatten().all(|&id| definition.cage.points[id].y == -5.0));
        let cage = form(&s).cage.clone();
        assert_eq!((cage.points.len(), cage.faces.len()), (9, 4));
        assert_eq!(places(&cage), merged_rows(6_000));
        // The edited Form's points keep their numbers.
        assert_eq!(edges(&s, &[[-10.0, 6.0], [0.0, 6.0], [10.0, 6.0]]), first);
        assert_eq!(cage.boundary_loops().unwrap().iter().map(Vec::len).collect::<Vec<_>>(), [8]);
        assert!(form(&s).consumes(b));
        assert_eq!(undo(&s), history + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert!(!form(&s).consumes(b));
        assert_eq!(form(&s).cage.points.len(), 6);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert!(form(&s).consumes(b));
        assert_eq!(form(&s).cage, cage);
        // Finish makes one body of the two and takes the other Form out of the design.
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        assert!(s.doc.feature(a).is_some() && s.doc.feature(b).is_none());
        assert_eq!(s.model.state().bodies.len(), 1);
        let saved = s.doc.to_json();
        let mut reopened = Session::new(crate::doc::Document::from_json(&saved).unwrap());
        reopened.refresh();
        assert_eq!(reopened.model.state().bodies.len(), 1);
        assert!(reopened.model.result(a).unwrap().error.is_none(), "{:?}", reopened.model.result(a).unwrap().error);
        reopened.execute("form.edit", &json!({"feature":a})).unwrap();
        assert_eq!(form(&reopened).cage, cage);
        // Undoing Finish brings the other Form back.
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc.feature(a).is_some() && s.doc.feature(b).is_some());
        assert_eq!(s.doc.features.len(), 2);
    }

    #[test]
    fn a_staged_part_merges_back_into_a_closed_box() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let original = form(&s).definition();
        // One face of the box becomes a part of its own; the rest keeps an opening of four edges.
        let face = &original.cage.faces[0];
        let seam: Vec<[usize; 2]> = face.iter().copied().zip(face.iter().copied().cycle().skip(1)).take(face.len()).map(|(a, b)| [a, b]).collect();
        s.execute("form.prototype.unweld", &json!({"edges":seam})).unwrap();
        let part = *form(&s).parts.keys().next().unwrap();
        let opening = form(&s).cage.boundary_loops().unwrap().remove(0);
        assert_eq!(opening.len(), 4);
        let first: Vec<[usize; 2]> = opening.iter().copied().zip(opening.iter().copied().cycle().skip(1)).take(4).map(|(a, b)| [a, b]).collect();
        let history = undo(&s);
        let reply = s.execute("form.prototype.merge_edge", &json!({"first":first,"other":{"kind":"draft","part":part}})).unwrap();
        // The two rims lie on one another: four pairs, no gap, and the box is closed again.
        assert_eq!(reply["merge_edge"]["merged"], 4);
        assert_eq!(reply["merge_edge"]["gap"], 0.0);
        assert_eq!(reply["merge_edge"]["flipped"], false);
        let f = form(&s);
        assert!(f.parts.is_empty());
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (8, 6));
        assert!(f.cage.boundary_loops().unwrap().is_empty());
        let corners: Vec<[i64; 3]> =
            [-5_000, 5_000].into_iter().flat_map(|x| [-5_000, 5_000].into_iter().flat_map(move |y| [-5_000, 5_000].map(|z| [x, y, z]))).collect();
        assert_eq!(places(&f.cage), sorted(corners));
        assert_eq!(undo(&s), history + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(form(&s).parts.len(), 1);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert!(form(&s).parts.is_empty());
    }

    #[test]
    fn refusals_leave_the_form_as_it_was_and_say_why() {
        let (mut s, _, b) = two_planes(0.0, false);
        let first = edges(&s, &FAR_EDGE);
        let other = json!({"kind":"feature","feature":b});
        let source = form(&s).definition();
        let history = undo(&s);
        let refused = |s: &mut Session, request: Value, expected: &str| {
            assert_eq!(message(s.execute("form.prototype.merge_edge", &request)), expected);
            assert_eq!(form(s).definition(), source);
            assert_eq!(undo(s), history);
            assert!(!form(s).consumes(b));
        };
        refused(&mut s, json!({"first":first}), "give the edges of the second rim (second), or another Form to merge with (other)");
        // The other plane's points are numbered like this one's before the merge.
        refused(
            &mut s,
            json!({"first":first,"second":[first[0]],"other":other}),
            "subdivision: the first rim has 2 edges and the second has 1 edge; the points are paired one to one, so both rims need the same number of \
             edges: insert an edge across the shorter rim, delete edges along the longer one, or bridge the two openings instead",
        );
        // The far edge and the left edge of the left face meet at (-10, 5): their other ends,
        // (0, 5) and (-10, -5), would become one point of that face.
        let side = edges(&s, &[[-10.0, -5.0], [-10.0, 5.0]]);
        let (p, q) = (first[0][1], side[0][0]);
        refused(
            &mut s,
            json!({"first":[first[0]],"second":side}),
            &format!("subdivision: points {p} and {q} would become one point, but both are corners of one face, which would lose a side"),
        );
        refused(&mut s, json!({"first":first,"other":{"kind":"feature","feature":999}}), "no such Form feature");
    }

    #[test]
    fn frozen_points_stay_or_refuse_the_merge() {
        let (mut s, _, b) = two_planes(0.0, false);
        let first = edges(&s, &FAR_EDGE);
        let middle = first[0][1];
        s.execute("form.prototype.freeze", &json!({"vertices":[middle]})).unwrap();
        let source = form(&s).definition();
        let request = |keep: &str| json!({"first":first,"other":{"kind":"feature","feature":b},"keep":keep});
        // Halfway, or onto the other Form's rim, the frozen point at (0, 5) would move.
        for keep in ["middle", "second"] {
            let refusal = message(s.execute("form.prototype.merge_edge", &request(keep)));
            assert_eq!(refusal, format!("this edit would move frozen points {middle}; unfreeze them first"));
            assert_eq!(form(&s).definition(), source);
            assert!(!form(&s).consumes(b));
        }
        // Onto this Form's rim it stays, and stays frozen.
        s.execute("form.prototype.merge_edge", &request("first")).unwrap();
        assert_eq!(places(&form(&s).cage), merged_rows(5_000));
        assert_eq!(form(&s).frozen.iter().copied().collect::<Vec<_>>(), [middle]);
        // Frozen points of the other Form are not taken over.
        let (mut s, _, b) = two_planes(0.0, true);
        let first = edges(&s, &FAR_EDGE);
        let refusal = message(s.execute("form.prototype.merge_edge", &json!({"first":first,"other":{"kind":"feature","feature":b}})));
        assert_eq!(refusal, "the other Form has frozen points; unfreeze them there first");
        // On one Form a frozen point of the second rim stays where the pair goes onto that rim,
        // under the number of its partner on the first rim. The notch is the one zipped above:
        // (10, 0) on the first rim pairs with the frozen (0, 10) on the second.
        let mut s = Session::default();
        plane(&mut s, [20.0, 20.0], [2, 2]);
        let corner = face(&s, [5.0, 5.0]);
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[corner]})).unwrap();
        let first = edges(&s, &[[0.0, 0.0], [10.0, 0.0]]);
        let second = edges(&s, &[[0.0, 0.0], [0.0, 10.0]]);
        let (kept, frozen) = (first[0][1], second[0][1]);
        s.execute("form.prototype.freeze", &json!({"vertices":[frozen]})).unwrap();
        let refusal = message(s.execute("form.prototype.merge_edge", &json!({"first":first,"second":second,"keep":"first"})));
        assert_eq!(refusal, format!("this edit would move frozen points {frozen}; unfreeze them first"));
        s.execute("form.prototype.merge_edge", &json!({"first":first,"second":second,"keep":"second"})).unwrap();
        let merged = kept - usize::from(frozen < kept);
        assert_eq!(at(&form(&s).cage, [0.0, 10.0, 0.0]), merged);
        assert_eq!(form(&s).frozen.iter().copied().collect::<Vec<_>>(), [merged]);
    }

    #[test]
    fn a_refined_form_is_refused() {
        let (mut s, _, b) = two_planes(0.0, false);
        let first = edges(&s, &FAR_EDGE);
        s.execute("form.prototype.topology", &json!({"tool":"subdivide","faces":[0]})).unwrap();
        assert!(form(&s).hierarchy.is_some());
        let refusal = message(s.execute("form.prototype.merge_edge", &json!({"first":first,"other":{"kind":"feature","feature":b}})));
        assert_eq!(refusal, "Merge Edge requires a base cage without local refinement or dissolved seams");
    }

    #[test]
    fn symmetry_merges_the_mirrored_rims_too_and_is_kept() {
        let mut s = Session::default();
        // Fifteen points 10 mm apart, five along x. Without the two upper corner faces their
        // corner points go; each leaves a notch with two open edges from (10, 0) and (-10, 0).
        plane(&mut s, [40.0, 20.0], [4, 2]);
        let corners = [face(&s, [15.0, 5.0]), face(&s, [-15.0, 5.0])];
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":corners})).unwrap();
        assert_eq!((form(&s).cage.points.len(), form(&s).cage.faces.len()), (13, 6));
        let first = edges(&s, &[[10.0, 0.0], [20.0, 0.0]]);
        let second = edges(&s, &[[10.0, 0.0], [10.0, 10.0]]);
        let request = json!({"first":first,"second":second});
        let mirrored = |x: i64| {
            let mut all: Vec<[i64; 2]> = [-20, -10, 0, 10, 20].into_iter().map(|x| [x, -10]).collect();
            all.extend([[-10, 0], [0, 0], [10, 0], [0, 10], [15, 5]]);
            all.extend(if x < 0 { vec![[-15, 5]] } else { vec![[-20, 0], [-10, 10]] });
            sorted(all.into_iter().map(|[x, y]| [x * 1000, y * 1000, 0]).collect())
        };
        // With symmetry off only the notch on the right closes: 12 points.
        let reply = s.execute("form.prototype.merge_edge", &request).unwrap();
        assert_eq!(reply["merge_edge"]["copies"], 1);
        assert_eq!(places(&form(&s).cage), mirrored(1));
        s.execute("form.prototype.undo", &json!({})).unwrap();
        // Mirrored about x = 0, the notch on the left closes with it, in the same undo step.
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let history = undo(&s);
        let reply = s.execute("form.prototype.merge_edge", &request).unwrap();
        assert_eq!(reply["merge_edge"], json!({"merged":2,"gap":200.0_f64.sqrt(),"flipped":false,"second":second,"copies":2}));
        assert_eq!(reply["symmetry"], 0);
        assert_eq!(places(&form(&s).cage), mirrored(-1));
        assert_eq!(form(&s).cage.faces.len(), 6);
        assert_eq!(undo(&s), history + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(form(&s).cage.points.len(), 13);
        // Onto the second rim on the right is onto the second rim on the left: (20, 0) goes to
        // (10, 10) and (-20, 0) to (-10, 10).
        s.execute("form.prototype.merge_edge", &json!({"first":first,"second":second,"keep":"second"})).unwrap();
        let mut onto_second: Vec<[i64; 2]> = [-20, -10, 0, 10, 20].into_iter().map(|x| [x, -10]).collect();
        onto_second.extend([[-10, 0], [0, 0], [10, 0], [-10, 10], [0, 10], [10, 10]]);
        assert_eq!(places(&form(&s).cage), sorted(onto_second.into_iter().map(|[x, y]| [x * 1000, y * 1000, 0]).collect()));
    }

    #[test]
    fn symmetry_refuses_what_it_cannot_mirror() {
        // The bottom edge of a mirrored plane, 40 mm in four edges, and its top edge.
        let mut s = Session::default();
        plane(&mut s, [40.0, 20.0], [4, 2]);
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let bottom = edges(&s, &[[-10.0, -10.0], [0.0, -10.0], [10.0, -10.0], [20.0, -10.0]]);
        let top = edges(&s, &[[-10.0, 10.0], [0.0, 10.0], [10.0, 10.0], [20.0, 10.0]]);
        let source = form(&s).definition();
        // Three edges from x = -10 to 20 and their mirror images from 10 to -20 share two edges.
        let refusal = message(s.execute("form.prototype.merge_edge", &json!({"first":bottom,"second":top})));
        assert_eq!(
            refusal,
            "with symmetry on, the two rims and their copies on the other side share some edges but not all; select rims that lie on one side, or \
             that are their own copies, or turn symmetry off"
        );
        assert_eq!(form(&s).definition(), source);
        // Another Form that lies off the mirror plane would leave this one unmirrored.
        let (mut s, _, b) = two_planes(3.0, false);
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let first = edges(&s, &FAR_EDGE);
        let request = json!({"first":first,"other":{"kind":"feature","feature":b}});
        let source = form(&s).definition();
        let refusal = message(s.execute("form.prototype.merge_edge", &request));
        assert_eq!(
            refusal,
            "the merged Form would not keep its symmetry (no matching symmetry partner); merge rims whose copies on the other side merge the same way, \
             or turn symmetry off first"
        );
        assert_eq!(form(&s).definition(), source);
        assert!(!form(&s).consumes(b));
        // So would one whose points are mirrored and whose faces are not: the two faces beside the
        // plane, cut from (10, 7) to (-10, 17) instead of along it.
        let mut cut = s.scratch();
        let mut other = definition(&cut, b).clone();
        other.placement = form(&cut).placement.clone();
        other.cage.points = [[-10.0, 7.0], [0.0, 7.0], [10.0, 7.0], [10.0, 17.0], [0.0, 17.0], [-10.0, 17.0]]
            .map(|[x, y]| solidcraft_kernel::api::Vec3::new(x, y, 0.0))
            .to_vec();
        other.cage.faces = vec![vec![2, 3, 4, 5], vec![5, 0, 1, 2]];
        let part = crate::forms_prototype::Part { name: "Cut".into(), definition: std::sync::Arc::new(other), levels: None };
        cut.forms_prototype.as_mut().unwrap().parts.insert(7, part);
        let request = json!({"first":first,"other":{"kind":"draft","part":7}});
        let refusal = message(cut.execute("form.prototype.merge_edge", &request));
        assert!(refusal.starts_with("the merged Form would not keep its symmetry (cage topology must be mirrored); "), "{refusal}");
        assert_eq!(form(&cut).definition(), source);
        // With symmetry off they merge.
        cut.execute("form.prototype.symmetry", &json!({"axis":null})).unwrap();
        cut.execute("form.prototype.merge_edge", &request).unwrap();
        assert_eq!(places(&form(&cut).cage), merged_rows(6_000));
        // One that lies across the plane like this Form keeps the symmetry.
        let (mut s, _, b) = two_planes(0.0, false);
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let first = edges(&s, &FAR_EDGE);
        let reply = s.execute("form.prototype.merge_edge", &json!({"first":first,"other":{"kind":"feature","feature":b}})).unwrap();
        assert_eq!(reply["symmetry"], 0);
        assert_eq!(places(&form(&s).cage), merged_rows(6_000));
    }

    /// How many points of `cage` have this x.
    fn on_x(cage: &Cage, x: f64) -> usize {
        cage.points.iter().filter(|p| (p.x - x).abs() < 1e-9).count()
    }
    fn definition(s: &Session, feature: u64) -> &crate::doc::forms::Definition {
        let crate::doc::FeatureKind::Form { definition, .. } = &s.doc.feature(feature).unwrap().kind else { panic!("expected a Form") };
        definition
    }
    /// Moves the edited Form as a whole. Its cage keeps its own places; the move is in how the
    /// Form is placed, and another Form joins the cage at where it is shown less this move.
    fn moved(s: &mut Session, [x, y, z]: [f64; 3]) {
        s.execute("form.prototype.transform", &json!({"matrix":[[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [x, y, z, 1]]})).unwrap();
    }
    /// A saved Form Extrude that follows its sketch: a rectangle `width` by 30 mm from the origin
    /// of the XY plane, 20 mm high, in three rings of sixteen points at z = 0, 10 and 20, with
    /// open ends. It is saved at a width of 40 mm, and the parameter `width` is then set to 50 mm:
    /// it is shown 50 mm wide, with its points every 10 mm along all four sides, while the cage in
    /// its record is still the one of 40 mm, with points every 8 mm along x.
    ///
    /// `sculpted` lowers its first point by 1 mm before it is saved. A sculpted extrusion keeps
    /// its cage and no longer follows the sketch: it is still shown 40 mm wide.
    fn widened_extrusion(s: &mut Session, sculpted: bool) -> u64 {
        s.execute("parameters.change", &json!({"name":"width","expression":"40 mm"})).unwrap();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY","name":"Plate"})).unwrap()["sketch"].as_u64().unwrap();
        let r = s.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[38,29]})).unwrap();
        let lines: Vec<String> = r["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect();
        let active = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
        let solidcraft_sketch::CurveKind::Line { a, .. } = active.curves[0].kind else { panic!("expected a line") };
        let start = active.points[a].id.clone();
        s.execute("sketch.constraint.coincident", &json!({"a":start,"b":"origin"})).unwrap();
        s.execute("sketch.dimension", &json!({"entities":[lines[0]],"value":"width"})).unwrap();
        s.execute("sketch.dimension", &json!({"entities":[lines[1]],"value":30})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("form.extrude", &json!({"sketch":sketch,"distance":20,"caps":false})).unwrap();
        if sculpted {
            let p = form(s).control_positions()[0];
            s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x, p.y, p.z - 1.0]]})).unwrap();
        }
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        s.execute("parameters.change", &json!({"name":"width","expression":"50 mm"})).unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none(), "{:?}", s.model.result(feature).unwrap().error);
        let saved = &definition(s, feature).cage;
        assert_eq!((saved.points.len(), saved.faces.len()), (48, 32));
        // Four points on the side x = 40 in each ring, and none at 50.
        assert_eq!((on_x(saved, 40.0), on_x(saved, 50.0)), (12, 0), "{:?}", saved.points);
        feature
    }

    #[test]
    fn a_form_that_follows_its_sketch_joins_as_it_is_shown_and_comes_back_as_it_was_saved() {
        let mut s = Session::default();
        let extrusion = widened_extrusion(&mut s, false);
        let record = s.doc.feature(extrusion).unwrap().clone();
        // A plane of 20 x 10 mm in z = 0, moved by (22, -15) to lie beside the extrusion's side
        // y = 0: its points are shown at x = 12, 22 and 32 and y = -20 and -10. Its edge from
        // (12, -10) to (22, -10) is the one from (-10, 5) to (0, 5) in its own cage.
        plane(&mut s, [20.0, 10.0], [2, 1]);
        moved(&mut s, [22.0, -15.0, 0.0]);
        let first = edges(&s, &[[-10.0, 5.0], [0.0, 5.0]]);
        let request = json!({"first":first,"other":{"kind":"feature","feature":extrusion},"keep":"first"});
        let reply = s.execute("form.prototype.merge_edge", &request).unwrap();
        // As shown the ring at z = 0 has its points on y = 0 at x = 0, 10, ... 50. The edge from 10
        // to 20 is nearest: each end 2 along x and 10 along y away, √104. In the saved cage the
        // nearest edge runs from 16 to 24, with one end 4 and 10 away: √116.
        assert_eq!(reply["merge_edge"]["merged"], 2);
        assert!((reply["merge_edge"]["gap"].as_f64().unwrap() - 104.0_f64.sqrt()).abs() < 1e-6, "{}", reply["merge_edge"]);
        let cage = form(&s).cage.clone();
        assert_eq!((cage.points.len(), cage.faces.len()), (6 + 48 - 2, 2 + 32));
        // The two merged points lie on the plane's edge; the rest of the extrusion is where it is
        // shown: four points on the side x = 50 in each of three rings, and nothing beyond. In the
        // plane's cage that is x = 50 - 22.
        assert_eq!(on_x(&cage, 28.0), 12, "{:?}", cage.points);
        assert!(cage.points.iter().all(|p| p.x < 28.0 + 1e-9), "{:?}", cage.points);
        assert!(form(&s).consumes(extrusion));
        // Finish takes the extrusion out of the design, and undoing Finish brings it back as it
        // was saved, still following its sketch.
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        assert!(s.doc.feature(extrusion).is_none());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.feature(extrusion), Some(&record));
    }

    #[test]
    fn a_sculpted_extrusion_joins_with_the_cage_it_was_saved_with() {
        let mut s = Session::default();
        let extrusion = widened_extrusion(&mut s, true);
        // The same plane and edge as for the extrusion that follows its sketch.
        plane(&mut s, [20.0, 10.0], [2, 1]);
        moved(&mut s, [22.0, -15.0, 0.0]);
        let first = edges(&s, &[[-10.0, 5.0], [0.0, 5.0]]);
        let request = json!({"first":first,"other":{"kind":"feature","feature":extrusion},"keep":"first"});
        let reply = s.execute("form.prototype.merge_edge", &request).unwrap();
        // The sculpted cage is the Form: its points on y = 0 stay every 8 mm, and the nearest
        // edge runs from 16 to 24, with (12, -10) 4 and 10 away from its end at 16: √116.
        assert!((reply["merge_edge"]["gap"].as_f64().unwrap() - 116.0_f64.sqrt()).abs() < 1e-6, "{}", reply["merge_edge"]);
        // The side x = 40 is at 40 - 22 in the plane's cage, and nothing lies at 50 - 22.
        let cage = &form(&s).cage;
        assert_eq!((on_x(cage, 18.0), on_x(cage, 28.0)), (12, 0), "{:?}", cage.points);
    }

    #[test]
    fn weld_takes_a_form_that_follows_its_sketch_as_it_is_shown() {
        // `other_form` is the one way both Weld and Merge Edge take another Form.
        let mut s = Session::default();
        let extrusion = widened_extrusion(&mut s, false);
        // An edge of the ring at z = 0 on the side x = 0, where the points lie every 10 mm at
        // either width.
        let saved = &definition(&s, extrusion).cage;
        let second = [at(saved, [0.0, 0.0, 0.0]), at(saved, [0.0, 10.0, 0.0])];
        // A plane of 20 x 20 mm in four by four faces, moved by (25, 15, -10) to lie 10 mm below
        // the middle of the extrusion: sixteen edges round, shown from x = 15 to 35. In its own
        // cage it lies around the origin in z = 0.
        plane(&mut s, [20.0, 20.0], [4, 4]);
        moved(&mut s, [25.0, 15.0, -10.0]);
        let first = edges(&s, &[[-10.0, -10.0], [-5.0, -10.0]])[0];
        let request = json!({"other":{"kind":"feature","feature":extrusion},"first_edge":first,"second_edge":second});
        s.execute("form.prototype.weld", &request).unwrap();
        // The sixteen pairs meet halfway: the plane's 25 points stay, and 32 of the extrusion's.
        let cage = &form(&s).cage;
        assert_eq!((cage.points.len(), cage.faces.len()), (25 + 48 - 16, 16 + 32));
        // The rings at z = 10 and 20 keep their places, four points each on the side x = 50: in
        // the plane's cage x = 50 - 25. The welded ring lies halfway to the plane, within
        // (10 + 25) / 2 there.
        assert_eq!(on_x(cage, 25.0), 8, "{:?}", cage.points);
        assert!(cage.points.iter().all(|p| p.x < 25.0 + 1e-9), "{:?}", cage.points);
        assert!(form(&s).consumes(extrusion));
    }

    /// A box of 8 x 8 x 1 mm with its top face in z = 0 around the origin, and a saved Form
    /// Surface of two by two faces on that face: nine points, eight edges round. A Form Surface
    /// reshapes that face of the box and makes no body of its own, so Finish would have no body
    /// to replace with the joined one.
    fn form_surface(s: &mut Session) -> u64 {
        s.execute("solid.box", &json!({"length":8,"width":8,"height":1,"corner":[-4,-4,-1],"body_name":"Support"})).unwrap();
        let body = s.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        s.execute("form.surface", &json!({"body":"Support","face":top,"segments":[2,2],"partition":false})).unwrap();
        let surface = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(definition(s, surface).profile.is_some());
        surface
    }

    #[test]
    fn merge_edge_refuses_a_form_surface_as_the_other_form() {
        let mut s = Session::default();
        let surface = form_surface(&mut s);
        // A plane beside the side y = -4 of the box.
        plane(&mut s, [20.0, 10.0], [2, 1]);
        moved(&mut s, [2.0, -12.0, 0.0]);
        let first = edges(&s, &[[-10.0, 5.0], [0.0, 5.0]]);
        let source = form(&s).definition();
        let request = json!({"first":first,"other":{"kind":"feature","feature":surface}});
        assert_eq!(
            message(s.execute("form.prototype.merge_edge", &request)),
            "the other Form is a Form Surface, which reshapes a face of its support and has no body of its own; select a standalone Form to merge \
             with"
        );
        assert_eq!(form(&s).definition(), source);
        assert!(!form(&s).consumes(surface));
    }

    #[test]
    fn weld_refuses_a_form_surface_as_the_other_form() {
        let mut s = Session::default();
        let surface = form_surface(&mut s);
        let rim = definition(&s, surface).cage.boundary_loops().unwrap().remove(0);
        assert_eq!(rim.len(), 8);
        // A plane of 8 x 8 mm in two by two faces, moved 4 mm above the box: eight edges round.
        plane(&mut s, [8.0, 8.0], [2, 2]);
        moved(&mut s, [0.0, 0.0, 4.0]);
        let first = edges(&s, &[[-4.0, -4.0], [0.0, -4.0]])[0];
        let source = form(&s).definition();
        let request = json!({"other":{"kind":"feature","feature":surface},"first_edge":first,"second_edge":[rim[0], rim[1]]});
        assert_eq!(
            message(s.execute("form.prototype.weld", &request)),
            "the other Form is a Form Surface, which reshapes a face of its support and has no body of its own; select a standalone Form to weld"
        );
        assert_eq!(form(&s).definition(), source);
        assert!(!form(&s).consumes(surface));
    }

    const LOST: &str = "the other Form has an opening matched to a support, and that opening would stay open without its match; join the whole matched opening, or select a Form without a match ";

    /// A box of 4 x 6 x 8 mm around the z axis and a saved Form on its top face, whose opening is
    /// matched to the boundary of that face.
    fn matched_patch(s: &mut Session) -> u64 {
        s.execute("solid.box", &json!({"length":4,"width":6,"height":8,"corner":[-2,-3,0],"operation":"new","body_name":"Support"})).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,2],"levels":2})).unwrap();
        matched_to_the_top(s, 0.0, 1)
    }

    #[test]
    fn merge_edge_refuses_another_form_with_a_matched_opening() {
        let mut s = Session::default();
        let matched = matched_patch(&mut s);
        // A plane moved to the height of the top face, beyond its side y = 3: its edge at y = -5
        // in its own cage is shown at y = 5.
        // The merge would close two of the eight edges of the matched opening and take the
        // point between them off every rim; the other six edges stay open.
        plane(&mut s, [20.0, 10.0], [2, 1]);
        moved(&mut s, [0.0, 10.0, 8.0]);
        let first = edges(&s, &[[-10.0, -5.0], [0.0, -5.0], [10.0, -5.0]]);
        let source = form(&s).definition();
        let request = json!({"first":first,"other":{"kind":"feature","feature":matched}});
        assert_eq!(message(s.execute("form.prototype.merge_edge", &request)), format!("{LOST}to merge with"));
        assert_eq!(form(&s).definition(), source);
        assert!(!form(&s).consumes(matched));
    }

    /// The rim of the opening of `cage` whose points all lie at this height, as its edges in order.
    fn rim_at(cage: &Cage, z: f64) -> Vec<[usize; 2]> {
        let ring = cage.boundary_loops().unwrap().into_iter().find(|ring| ring.iter().all(|&v| (cage.points[v].z - z).abs() < 1e-9));
        let ring = ring.unwrap_or_else(|| panic!("no opening at z = {z} in {:?}", cage.points));
        ring.iter().copied().zip(ring.iter().copied().cycle().skip(1)).take(ring.len()).map(|(a, b)| [a, b]).collect()
    }
    /// Opens a new Form for editing: a box of the given size around the z axis with its lower end
    /// at `z`, one face a side, every edge sharp, without its lower face and, when `both`, without
    /// the upper one. In its own cage the lower rim is at -height / 2.
    fn open_box(s: &mut Session, [x, y, height]: [f64; 3], z: f64, both: bool) {
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[x,y,height],"segments":[1,1,1],"levels":2})).unwrap();
        let cage = form(s).cage.clone();
        let half = height / 2.0;
        let ends: Vec<usize> = (0..cage.faces.len())
            .filter(|&f| {
                cage.faces[f].iter().all(|&v| cage.points[v].z == -half) || (both && cage.faces[f].iter().all(|&v| cage.points[v].z == half))
            })
            .collect();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":ends})).unwrap();
        let edges = form(s).cage.edges().unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"crease","edges":edges,"distance":10})).unwrap();
        moved(s, [0.0, 0.0, z + half]);
    }
    /// Opens a new Form for editing: one face around the z axis at `z`, turned over to face down.
    /// It closes the lower opening of a box whose sides face outwards, as Weld wants it: Weld
    /// pairs two openings as the rims of one surface that faces one way.
    fn floor(s: &mut Session, [x, y]: [f64; 2], z: f64) {
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[x,y,1],"segments":[1,1,1],"levels":2})).unwrap();
        s.execute("form.prototype.transform", &json!({"matrix":[[1, 0, 0, 0], [0, -1, 0, 0], [0, 0, -1, 0], [0, 0, z, 1]]})).unwrap();
    }
    /// Matches the opening of the edited Form at `z` in its own cage to the rim of the top face of
    /// the body Support in this order, and finishes the Form as a new body.
    fn matched_to_the_top(s: &mut Session, z: f64, order: usize) -> u64 {
        let body = s.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        let edge = rim_at(&form(s).cage, z)[0];
        s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":edge,"order":order})).unwrap();
        let feature = s.execute("form.prototype.commit", &json!({"operation":"new","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(definition(s, feature).matching.is_some());
        feature
    }
    /// A box of 57.6 x 39.8 mm around the z axis, `top` high, with its lower face in z = 0, and a
    /// saved Form of one face on its top, facing down and matched to the rim of the top.
    fn matched_floor(s: &mut Session, top: &str) -> u64 {
        s.execute("parameters.change", &json!({"name":"top","expression":top})).unwrap();
        let support = json!({"length":57.6,"width":39.8,"height":"top","corner":[-28.8,-19.9,0],"operation":"new","body_name":"Support"});
        s.execute("solid.box", &support).unwrap();
        floor(s, [57.6, 39.8], 10.0);
        matched_to_the_top(s, 0.0, 0)
    }
    /// The cage of a saved Form where its record places it.
    fn placed(s: &Session, feature: u64) -> Cage {
        let saved = definition(s, feature);
        let mut cage = saved.cage.clone();
        for p in &mut cage.points {
            *p = saved.placement.point(*p);
        }
        cage
    }
    /// The heights at which the edited Form shows its points, in thousandths of a millimetre,
    /// sorted.
    fn heights(s: &Session) -> Vec<i64> {
        let mut heights: Vec<_> = form(s).control_positions().iter().map(|p| (p.z * 1000.0).round() as i64).collect();
        heights.sort_unstable();
        heights
    }
    /// Finishes the box that the floor on a support 10 mm high closed: one solid of 57.6 x 39.8 mm
    /// from z = 11.5 to 33, without a match, also after saving and opening again, that no longer
    /// follows the support. Undoing Finish brings the floor back as it was saved.
    fn the_closed_box_finishes(s: &mut Session, floor: u64) {
        let record = s.doc.feature(floor).unwrap().clone();
        let joined = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        // The match named a face of the support, and that is gone with the floor.
        let check = |s: &Session| {
            assert!(s.doc.feature(floor).is_none() && definition(s, joined).matching.is_none());
            assert!(s.model.result(joined).unwrap().error.is_none(), "{:?}", s.model.result(joined).unwrap().error);
            assert_eq!(s.model.state().bodies.len(), 2);
            let state = s.model.state();
            let made = state.bodies.iter().find(|b| b.feature == joined).unwrap();
            assert!(!made.body.is_surface() && made.body.validity().is_empty());
            // 57.6 * 39.8 * 21.5 = 2292.48 * 21.5
            let volume = made.volume().unwrap();
            assert!((volume - 49_288.32).abs() < 0.5, "{volume}");
            let bounds = made.body.exact_bounds().unwrap();
            assert!((bounds.min.z - 11.5).abs() < 1e-6 && (bounds.max.z - 33.0).abs() < 1e-6, "{bounds:?}");
        };
        check(s);
        let mut reopened = Session::new(crate::doc::Document::from_json(&s.doc.to_json()).unwrap());
        reopened.refresh();
        check(&reopened);
        reopened.execute("parameters.change", &json!({"name":"top","expression":"4 mm"})).unwrap();
        check(&reopened);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.feature(floor), Some(&record));
        assert!(s.model.result(floor).unwrap().error.is_none());
    }

    #[test]
    fn weld_closes_the_matched_opening_of_another_form_and_its_match_goes_with_it() {
        let mut s = Session::default();
        let saved = matched_floor(&mut s, "10 mm");
        let second = rim_at(&placed(&s, saved), 10.0)[0];
        // An open box of the same size, 3 mm above the floor: its lower rim is at z = 13 and its
        // upper end at 33. The four pairs of corners meet at 11.5.
        open_box(&mut s, [57.6, 39.8, 20.0], 13.0, false);
        let first = rim_at(&form(&s).cage, -10.0)[0];
        let request = json!({"other":{"kind":"feature","feature":saved},"first_edge":first,"second_edge":second});
        s.execute("form.prototype.weld", &request).unwrap();
        // The eight corners and five faces of the box, and the floor's one face.
        assert_eq!((form(&s).cage.points.len(), form(&s).cage.faces.len()), (8, 6));
        assert!(form(&s).cage.boundary_loops().unwrap().is_empty());
        assert_eq!(heights(&s), [11_500, 11_500, 11_500, 11_500, 33_000, 33_000, 33_000, 33_000]);
        assert!(form(&s).consumes(saved) && form(&s).matching.is_none());
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert!(!form(&s).consumes(saved));
        s.execute("form.prototype.redo", &json!({})).unwrap();
        the_closed_box_finishes(&mut s, saved);
    }

    #[test]
    fn merging_a_whole_matched_opening_closes_it_and_its_match_goes_with_it() {
        // With one edge left out of each rim the two edges left have the same ends once the rims
        // are merged: they are one edge too, and the opening is closed as well.
        for taken in [4, 3] {
            let mut s = Session::default();
            let saved = matched_floor(&mut s, "10 mm");
            open_box(&mut s, [57.6, 39.8, 20.0], 13.0, false);
            // The first `taken` edges of the rim of 57.6 x 39.8 mm at `z`, from corner to corner.
            let place = |cage: &Cage, z: f64| -> Vec<[usize; 2]> {
                let corner = |x: f64, y: f64| at(cage, [x, y, z]);
                let ring = [corner(-28.8, -19.9), corner(28.8, -19.9), corner(28.8, 19.9), corner(-28.8, 19.9)];
                (0..taken).map(|i| [ring[i], ring[(i + 1) % 4]]).collect()
            };
            let first = place(&form(&s).cage, -10.0);
            let second = place(&placed(&s, saved), 10.0);
            let request = json!({"first":first,"second":second,"other":{"kind":"feature","feature":saved}});
            let reply = s.execute("form.prototype.merge_edge", &request).unwrap();
            assert_eq!(reply["merge_edge"]["merged"], 4);
            assert!((reply["merge_edge"]["gap"].as_f64().unwrap() - 3.0).abs() < 1e-9, "{}", reply["merge_edge"]);
            assert_eq!((form(&s).cage.points.len(), form(&s).cage.faces.len()), (8, 6));
            assert_eq!(heights(&s), [11_500, 11_500, 11_500, 11_500, 33_000, 33_000, 33_000, 33_000]);
            assert!(form(&s).cage.boundary_loops().unwrap().is_empty());
            assert!(form(&s).consumes(saved) && form(&s).matching.is_none());
        }
    }

    #[test]
    fn a_match_is_not_lost_while_its_opening_is_still_open() {
        // On a box of 4 x 6 x 8 mm a saved Form of four sides, 5 mm high: its lower opening is
        // matched to the top of the box at z = 8, its upper one at z = 13 is free.
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":4,"width":6,"height":8,"corner":[-2,-3,0],"operation":"new","body_name":"Support"})).unwrap();
        open_box(&mut s, [4.0, 6.0, 5.0], 8.0, true);
        let matched = matched_to_the_top(&mut s, -2.5, 0);
        let other = json!({"kind":"feature","feature":matched});
        let (lower, upper) = (rim_at(&placed(&s, matched), 8.0), rim_at(&placed(&s, matched), 13.0));
        // One face of the same size, 1 mm below the matched opening.
        floor(&mut s, [4.0, 6.0], 7.0);
        let first = rim_at(&form(&s).cage, 0.0);
        let source = form(&s).definition();
        // Weld and Merge Edge at the free opening, and Merge Edge along one edge of the
        // matched one: the matched opening would still be open, wholly or in part.
        let weld = |second: &[[usize; 2]]| json!({"other":other,"first_edge":first[0],"second_edge":second[0]});
        assert_eq!(message(s.execute("form.prototype.weld", &weld(&upper))), format!("{LOST}to weld"));
        let whole = json!({"first":first,"second":upper,"other":other});
        assert_eq!(message(s.execute("form.prototype.merge_edge", &whole)), format!("{LOST}to merge with"));
        let stretch = json!({"first":[first[0]],"second":[lower[0]],"other":other});
        assert_eq!(message(s.execute("form.prototype.merge_edge", &stretch)), format!("{LOST}to merge with"));
        assert_eq!(form(&s).definition(), source);
        assert!(!form(&s).consumes(matched));
        // The other opening may stay open: the matched one of the same Form is welded.
        s.execute("form.prototype.weld", &weld(&lower)).unwrap();
        assert_eq!(heights(&s), [7_500, 7_500, 7_500, 7_500, 13_000, 13_000, 13_000, 13_000]);
        assert_eq!((form(&s).cage.faces.len(), form(&s).cage.boundary_loops().unwrap().len()), (5, 1));
        assert!(form(&s).consumes(matched) && form(&s).matching.is_none());
    }

    #[test]
    fn a_form_with_a_matched_opening_joins_where_its_support_is_now() {
        // The floor is saved on a support 10 mm high, which then grows to 12 mm.
        let mut s = Session::default();
        let saved = matched_floor(&mut s, "10 mm");
        let second = rim_at(&placed(&s, saved), 10.0)[0];
        s.execute("parameters.change", &json!({"name":"top","expression":"12 mm"})).unwrap();
        open_box(&mut s, [57.6, 39.8, 20.0], 13.0, false);
        let first = rim_at(&form(&s).cage, -10.0)[0];
        let request = json!({"other":{"kind":"feature","feature":saved},"first_edge":first,"second_edge":second});
        s.execute("form.prototype.weld", &request).unwrap();
        // Halfway between 12 and 13; the saved cage would give 11.5.
        assert_eq!(heights(&s), [12_500, 12_500, 12_500, 12_500, 33_000, 33_000, 33_000, 33_000]);
    }

    #[test]
    fn a_form_whose_support_is_gone_is_not_welded() {
        let mut s = Session::default();
        let saved = matched_floor(&mut s, "10 mm");
        let second = rim_at(&placed(&s, saved), 10.0)[0];
        let support = s.doc.features[0].id;
        s.execute("timeline.suppress", &json!({"feature":support,"suppressed":true})).unwrap();
        open_box(&mut s, [57.6, 39.8, 20.0], 13.0, false);
        let first = rim_at(&form(&s).cage, -10.0)[0];
        let source = form(&s).definition();
        let request = json!({"other":{"kind":"feature","feature":saved},"first_edge":first,"second_edge":second});
        let refusal = message(s.execute("form.prototype.weld", &request));
        assert!(refusal.starts_with("the other Form cannot be rebuilt from its source: "), "{refusal}");
        assert_eq!(form(&s).definition(), source);
        assert!(!form(&s).consumes(saved));
    }

    #[test]
    fn a_form_whose_component_moves_after_the_merge_stays_where_it_was_merged() {
        let mut s = Session::default();
        plane(&mut s, [20.0, 10.0], [2, 1]);
        let a = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        // The second plane is saved around the origin of a component of its own, which then moves
        // 12 mm along y: the plane's near edge is shown at y = 7.
        let created = s.execute("component.create", &json!({"name":"Fin","grounded":false})).unwrap();
        plane(&mut s, [20.0, 10.0], [2, 1]);
        let b = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert_eq!(s.doc.feature(b).unwrap().component, created["component"].as_u64().unwrap());
        s.execute("occurrence.move", &json!({"occurrence":created["occurrence"],"translate":[0,12,0],"capture":true})).unwrap();
        s.execute("component.activate", &json!({"component":0})).unwrap();
        s.execute("form.edit", &json!({"feature":a})).unwrap();
        let first = edges(&s, &FAR_EDGE);
        let reply = s.execute("form.prototype.merge_edge", &json!({"first":first,"other":{"kind":"feature","feature":b}})).unwrap();
        // The other plane joins where its component shows it: 2 mm away, the pairs meet at y = 6.
        assert_eq!(reply["merge_edge"]["gap"], 2.0);
        let cage = form(&s).cage.clone();
        assert_eq!(places(&cage), merged_rows(6_000));
        // Its points are part of the edited Form now. The component moving on changes neither
        // the edited Form nor what Finish saves: the Form as it was shown when Finish was asked.
        s.execute("occurrence.move", &json!({"occurrence":created["occurrence"],"translate":[5,0,0],"capture":true})).unwrap();
        assert_eq!(form(&s).cage, cage);
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        assert!(s.doc.feature(a).is_some() && s.doc.feature(b).is_none());
        assert_eq!(s.model.state().bodies.len(), 1);
        s.execute("form.edit", &json!({"feature":a})).unwrap();
        assert_eq!(form(&s).cage, cage);
    }
}
