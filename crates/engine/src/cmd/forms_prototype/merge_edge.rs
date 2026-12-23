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
        // One that lies across the plane like this Form keeps the symmetry.
        let (mut s, _, b) = two_planes(0.0, false);
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let first = edges(&s, &FAR_EDGE);
        let reply = s.execute("form.prototype.merge_edge", &json!({"first":first,"other":{"kind":"feature","feature":b}})).unwrap();
        assert_eq!(reply["symmetry"], 0);
        assert_eq!(places(&form(&s).cage), merged_rows(6_000));
    }
}
