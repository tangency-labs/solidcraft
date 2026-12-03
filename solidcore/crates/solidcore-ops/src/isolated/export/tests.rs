use super::*;
use solidcore::math::det;

mod native_tests {
    use super::*;
    use crate::isolated::{CheckLevel, MEASURE_ACCURACY};
    use std::f64::consts::PI;

    /// SMLib's primitives with their closed-form volumes.
    #[allow(clippy::unwrap_used)] // test fixture
    fn primitives() -> Vec<(&'static str, Brep, f64)> {
        vec![
            (
                "box",
                Brep::make_box([1.0, 2.0, 3.0], [10.0, 20.0, 30.0]).unwrap(),
                6000.0,
            ),
            (
                "cylinder",
                Brep::make_cylinder([1.0, 2.0, 3.0], 5.0, 10.0).unwrap(),
                PI * 25.0 * 10.0,
            ),
            (
                "sphere",
                Brep::make_sphere([1.0, 2.0, 3.0], 5.0).unwrap(),
                4.0 / 3.0 * PI * 125.0,
            ),
            (
                "frustum",
                Brep::make_cone([0.0; 3], 5.0, 2.0, 10.0).unwrap(),
                PI * 10.0 / 3.0 * (25.0 + 10.0 + 4.0),
            ),
            (
                "widening frustum",
                Brep::make_cone([0.0; 3], 2.0, 5.0, 10.0).unwrap(),
                PI * 10.0 / 3.0 * (25.0 + 10.0 + 4.0),
            ),
            (
                "cone",
                Brep::make_cone([0.0; 3], 5.0, 0.0, 10.0).unwrap(),
                PI * 10.0 / 3.0 * 25.0,
            ),
            (
                "torus",
                Brep::make_torus([0.0; 3], 10.0, 3.0).unwrap(),
                2.0 * PI * PI * 10.0 * 9.0,
            ),
        ]
    }

    #[test]
    fn every_primitive_exports_validates_and_keeps_its_volume() {
        for (name, b, exact) in primitives() {
            let check = b.check(CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{name}: {check}");
            let v = b.mass_properties(MEASURE_ACCURACY).unwrap().volume;
            assert!(
                (v - exact).abs() < 1e-6 * exact,
                "{name}: SMLib volume {v}, closed form {exact}"
            );
            let (native, report) = b
                .to_native_report()
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            crate::record_check::validate(&native).unwrap();
            crate::record_check::agreement(&native).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                report,
                Report {
                    nurbs_edges: report.nurbs_edges,
                    ..Report::default()
                },
                "{name}: every face agrees"
            );
            let [f, e, n] = b.counts().unwrap();
            assert_eq!(
                (
                    native.faces.len(),
                    native.edges.len(),
                    native.vertices.len()
                ),
                (f, e, n),
                "{name}"
            );
            // One closed shell bounding one material region; no NURBS edges left.
            assert_eq!(native.shells.len(), 1, "{name}");
            assert_eq!(native.regions.len(), 2, "{name}");
            assert!(!native.regions[0].void && !native.regions[1].void, "{name}");
            assert!(
                native
                    .edges
                    .iter()
                    .all(|e| matches!(e.curve, b::Curve::Line { .. } | b::Curve::Circle { .. })),
                "{name}"
            );
        }
    }

    #[test]
    fn every_primitive_goes_round_through_schema_4_unchanged() {
        for (name, s, _) in primitives() {
            let record = s.to_native().unwrap_or_else(|e| panic!("{name}: {e}"));
            let back = Brep::from_record(&record, true).unwrap_or_else(|e| panic!("{name}: {e}"));
            let check = back.check(CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{name}: {check}");
            assert_eq!(back.counts().unwrap(), s.counts().unwrap(), "{name}");
            let (v0, v1) = (
                s.mass_properties(MEASURE_ACCURACY).unwrap().volume,
                back.mass_properties(MEASURE_ACCURACY).unwrap().volume,
            );
            assert!((v1 - v0).abs() < 1e-7 * v0, "{name}: volume {v0} -> {v1}");
        }
    }

    /// A 20 mm cube with every edge rounded r 2: each of its eight corners is a sphere of radius 2
    /// about the corner pulled in by 2 along each axis. The record keeps each corner on that
    /// sphere; imported back, the body is valid and keeps its closed-form volume.
    #[test]
    fn a_rounded_cubes_corners_go_round_on_their_spheres() {
        let (a, r) = (20.0, 2.0);
        let h = a / 2.0;
        let mids: Vec<[f64; 3]> = [(0.0, 0.0), (a, 0.0), (0.0, a), (a, a)]
            .iter()
            .flat_map(|&(p, q)| [[h, p, q], [p, h, q], [p, q, h]])
            .collect();
        let f = Brep::make_box([0.0; 3], [a; 3])
            .unwrap()
            .fillet(&mids, 0.1, r)
            .unwrap();
        let record = f.to_native().unwrap();
        crate::record_check::validate(&record).unwrap();
        let corners: Vec<([f64; 3], f64)> = record
            .faces
            .iter()
            .filter_map(|face| match &face.surface {
                b::Surface::Sphere { frame, radius } => Some((frame.origin, *radius)),
                b::Surface::BallPatch { center, radius } => Some((*center, *radius)),
                _ => None,
            })
            .collect();
        assert_eq!(corners.len(), 8, "one sphere per corner");
        // Each corner's sphere is about the corner pulled in by r along each axis: one sphere each.
        let inset = [r, a - r];
        for i in 0..8 {
            let want = [inset[i >> 2], inset[(i >> 1) & 1], inset[i & 1]];
            let at = corners
                .iter()
                .filter(|(c, _)| (0..3).all(|k| (c[k] - want[k]).abs() < 1e-9))
                .count();
            assert_eq!(at, 1, "spheres about {want:?}: {corners:?}");
        }
        for (_, radius) in &corners {
            assert!((radius - r).abs() < 1e-12, "radius {radius}");
        }
        let back = Brep::from_record(&record, true).unwrap();
        let check = back.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        let b = a - 2.0 * r;
        let want = det::powi(b, 3)
            + 6.0 * b * b * r
            + 3.0 * PI * r * r * b
            + 4.0 / 3.0 * PI * det::powi(r, 3);
        for (name, body) in [("as built", &f), ("through the record", &back)] {
            let got = body.mass_properties(MEASURE_ACCURACY).unwrap().volume;
            assert!(
                (got - want).abs() < 1e-6 * want,
                "{name}: volume {got} vs {want}"
            );
        }
    }

    /// A tagged body's own history, renumbered with its export's order on both sides, is the
    /// identity in canonical order: the order says where each SMLib face and edge went.
    #[test]
    fn the_export_order_renumbers_a_history_into_the_record() {
        for (name, s, _) in primitives() {
            let t = s.tagged(0).unwrap();
            let (record, order) = t
                .to_native_ordered()
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                (order.faces.len(), order.edges.len()),
                (record.faces.len(), record.edges.len()),
                "{name}"
            );
            let h = t
                .history()
                .unwrap()
                .history(std::slice::from_ref(&order), &order)
                .unwrap();
            for (i, f) in h.faces.iter().enumerate() {
                assert_eq!(
                    f.origins,
                    vec![solidcore_record::brep::history::FaceOrigin::Face {
                        operand: 0,
                        face: i
                    }],
                    "{name}: face {i}"
                );
            }
            for (i, e) in h.edges.iter().enumerate() {
                assert_eq!(
                    e.origins,
                    vec![solidcore_record::brep::history::EdgeOrigin::Edge {
                        operand: 0,
                        edge: i
                    }],
                    "{name}: edge {i}"
                );
                // The faces it bounds, as the record's uses say.
                let mut faces: Vec<usize> = record.edges[i]
                    .uses
                    .iter()
                    .map(|u| u.face as usize)
                    .collect();
                faces.sort();
                faces.dedup();
                assert_eq!(e.faces, faces, "{name}: edge {i}");
            }
        }
    }

    #[test]
    fn edges_are_on_smlibs_curves() {
        let cyl = Brep::make_cylinder([0.0; 3], 5.0, 10.0)
            .unwrap()
            .to_native()
            .unwrap();
        let side = cyl
            .faces
            .iter()
            .find(|f| matches!(f.surface, b::Surface::Cylinder { .. }))
            .unwrap();
        // The side is on SMLib's NURBS form of the cylinder (its domain is the form's): the whole
        // turn, so its domain's two u ends meet, from the base to the top.
        let form = crate::isolated::eval::SurfaceEval::new(side.parameters()).unwrap();
        let [[u0, u1], [v0, v1]] = side.domain;
        for v in [v0, v1] {
            let (a, z) = (form.point([u0, v]).unwrap(), form.point([u1, v]).unwrap());
            assert!(a.dist(z) < 1e-9, "{a:?} {z:?}");
        }
        let heights = [
            form.point([u0, v0]).unwrap().z,
            form.point([u0, v1]).unwrap().z,
        ];
        assert!(
            heights.iter().any(|h| h.abs() < 1e-9)
                && heights.iter().any(|h| (h - 10.0).abs() < 1e-9),
            "{heights:?}"
        );
        for e in &cyl.edges {
            // Evaluated on the curve its interval is on (a circle's NURBS form).
            let eval = crate::isolated::eval::CurveEval::new(e.parameters()).unwrap();
            let [a, z] = e.interval;
            // Ends on the edge's vertices.
            for (t, v) in [(a, e.vertices[0]), (z, e.vertices[1])] {
                let p = eval.point(t).unwrap();
                let q = cyl.vertices[v as usize].point;
                assert!(
                    (p - Vec3::new(q[0], q[1], q[2])).len() < 1e-9,
                    "{:?} at {t}",
                    e.curve
                );
            }
            if let b::Curve::Circle { radius, .. } = e.curve {
                let [a, z] = crate::label::edge_curve_interval(e).unwrap();
                assert!((radius - 5.0).abs() < 1e-12 && (z - a - TAU).abs() < 1e-9);
            }
        }
        // The narrowing cone keeps SMLib's negative half angle.
        let cone = Brep::make_cone([0.0; 3], 5.0, 0.0, 10.0)
            .unwrap()
            .to_native()
            .unwrap();
        let half = cone.faces.iter().find_map(|f| {
            if let b::Surface::Cone { half_angle, .. } = f.surface {
                Some(half_angle)
            } else {
                None
            }
        });
        assert!((half.unwrap() + det::atan(0.5f64)).abs() < 1e-12);
    }

    /// A cone whose half angle is within rounding of zero (a52's thread bosses: 1e-13) is exported as
    /// a cylinder; as a cone the portable record's validation refuses it.
    #[test]
    fn a_cone_of_rounding_angle_is_exported_as_a_cylinder() {
        let near = Brep::make_cone([0.0; 3], 4.0, 4.0 - 1e-12, 10.0)
            .unwrap()
            .to_native()
            .unwrap();
        assert!(near
            .faces
            .iter()
            .any(|f| matches!(f.surface, b::Surface::Cylinder { .. })));
        assert!(!near
            .faces
            .iter()
            .any(|f| matches!(f.surface, b::Surface::Cone { .. })));
        crate::record_check::validate(&near).unwrap();
    }

    /// A hole tangent to the block's outline from inside: the material touches itself along the
    /// tangent line, where SMLib's one shell uses the edge four times. The record has two copies
    /// of that edge, each bounding one wedge of material (a face of the side and the half of the
    /// hole on the same side of the line), so every edge has two uses; the line's two vertices
    /// stay shared. The record goes back into SMLib as a valid solid of the same volume.
    #[test]
    fn a_hole_tangent_to_the_outline_comes_back_as_a_manifold_boundary() {
        let block = Brep::make_box([0.0; 3], [31.0, 29.0, 10.0]).unwrap();
        let hole = Brep::make_cylinder([5.0, 14.5, -1.0], 5.0, 12.0).unwrap();
        let r = block
            .boolean(&hole, crate::isolated::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        assert!(
            !r.is_manifold_solid().unwrap(),
            "SMLib keeps the touching boundary as one non-manifold shell"
        );
        let (record, order) = r.to_native_ordered().unwrap();
        let [f, e, v] = r.counts().unwrap();
        assert_eq!(
            (
                record.faces.len(),
                record.edges.len(),
                record.vertices.len()
            ),
            (f, e + 1, v)
        );
        assert_eq!((record.shells.len(), record.regions.len()), (1, 2));
        assert!(record.edges.iter().all(|e| e.uses.len() == 2));
        crate::record_check::agreement(&record).unwrap();
        let on_line = |e: &b::Edge| {
            e.vertices.iter().all(|v| {
                let p = record.vertices[*v as usize].point;
                p[0].abs() < 1e-9 && (p[1] - 14.5).abs() < 1e-9
            })
        };
        // On the curve the interval is on (a circle's NURBS form).
        let middle = |e: &b::Edge| {
            crate::isolated::eval::CurveEval::new(e.parameters())
                .unwrap()
                .point(0.5 * (e.interval[0] + e.interval[1]))
                .unwrap()
        };
        let copies: Vec<&b::Edge> = record.edges.iter().filter(|e| on_line(e)).collect();
        assert_eq!(copies.len(), 2);
        for copy in copies {
            // Each face's other edges lie on one side of y = 14.5: the same side for both faces.
            let sides: Vec<f64> = copy
                .uses
                .iter()
                .map(|u| {
                    let b::Loop::Edges { edges } =
                        &record.faces[u.face as usize].loops[u.r#loop as usize]
                    else {
                        panic!("vertex loop")
                    };
                    let others: Vec<f64> = edges
                        .iter()
                        .map(|o| &record.edges[o.edge as usize])
                        .filter(|o| !on_line(o))
                        .map(|o| middle(o).y - 14.5)
                        .collect();
                    others.iter().sum::<f64>() / others.len() as f64
                })
                .collect();
            assert!(
                sides[0] * sides[1] > 0.0,
                "the copy joins faces on opposite sides of the line: {sides:?}"
            );
        }
        // SMLib's history of the tangent line goes to both copies.
        assert_eq!(order.pieces.len(), 2);
        let back = Brep::from_record(&record, true).unwrap();
        let check = back.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        let want = 31.0 * 29.0 * 10.0 - PI * 25.0 * 10.0;
        let got = back.mass_properties(MEASURE_ACCURACY).unwrap().volume;
        assert!((got - want).abs() < 1e-6 * want, "volume {got} vs {want}");
    }

    /// A blind hole from z = 2 tangent to the block's side y = 20 from inside: the side is one
    /// face on both sides of the tangent line (joined below the hole), so pairing the faces round
    /// the line across the material would give it two coincident copies of the line, which
    /// SMLib refuses. The line is then copied across the empty sectors: the side uses one copy
    /// twice (a crack, as SMLib keeps a face meeting itself), the hole's two halves the other.
    #[test]
    fn a_blind_hole_tangent_to_a_side_leaves_the_side_a_crack() {
        let block = Brep::make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
        let hole = Brep::make_cylinder([10.0, 15.0, 2.0], 5.0, 9.0).unwrap();
        let r = block
            .boolean(&hole, crate::isolated::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let (record, _) = r.to_native_ordered().unwrap();
        assert!(record.edges.iter().all(|e| e.uses.len() == 2));
        crate::record_check::agreement(&record).unwrap();
        let on_line = |e: &b::Edge| {
            e.vertices.iter().all(|v| {
                let p = record.vertices[*v as usize].point;
                (p[0] - 10.0).abs() < 1e-9 && (p[1] - 20.0).abs() < 1e-9
            })
        };
        let copies: Vec<&b::Edge> = record.edges.iter().filter(|e| on_line(e)).collect();
        assert_eq!(copies.len(), 2);
        let kinds: Vec<(bool, bool)> = copies
            .iter()
            .map(|e| {
                let faces: Vec<&b::Face> = e
                    .uses
                    .iter()
                    .map(|u| &record.faces[u.face as usize])
                    .collect();
                let side = |f: &b::Face| matches!(f.surface, b::Surface::Plane { .. });
                (
                    faces.iter().all(|f| side(f)),
                    e.uses[0].face == e.uses[1].face,
                )
            })
            .collect();
        assert!(
            kinds.contains(&(true, true)),
            "one copy is the side's crack: {kinds:?}"
        );
        assert!(
            kinds.contains(&(false, false)),
            "the other joins the hole's halves: {kinds:?}"
        );
        let back = Brep::from_record(&record, true).unwrap();
        let check = back.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        let want = 6000.0 - PI * 25.0 * 8.0;
        let got = back.mass_properties(MEASURE_ACCURACY).unwrap().volume;
        assert!((got - want).abs() < 1e-6 * want, "volume {got} vs {want}");
    }

    /// A 100 x 60 x 30 block less a loft from its whole 100 x 60 outline at z = 20 (flush with its
    /// sides) down to a 10 x 10 pad at z = 11: the slab above z = 20 is cut loose, touching the
    /// rest along the outline's four edges round the pocket the loft leaves. SMLib keeps the
    /// pocket as a void of its own, bounded by the slab's underside and the loft's faces, so each
    /// solid's one boundary faces both the void and the space round the solids. The record has
    /// the two solids' closed shells, each listed by its solid and by the infinite region (the
    /// pocket is part of the empty space once the solids' shared edges are split), and no void.
    #[test]
    fn solids_touching_round_a_pocket_have_one_shell_each_and_no_void() {
        use crate::isolated::sweeps::Curve;
        let block = Brep::make_box([0.0; 3], [100.0, 60.0, 30.0]).unwrap();
        let rect = |pts: [[f64; 3]; 4]| -> Vec<Curve> {
            (0..4)
                .map(|i| Curve::Line {
                    start: pts[i],
                    end: pts[(i + 1) % 4],
                })
                .collect()
        };
        let pad = rect([
            [2.0, 2.0, 11.0],
            [12.0, 2.0, 11.0],
            [12.0, 12.0, 11.0],
            [2.0, 12.0, 11.0],
        ]);
        let top = rect([
            [0.0, 0.0, 20.0],
            [100.0, 0.0, 20.0],
            [100.0, 60.0, 20.0],
            [0.0, 60.0, 20.0],
        ]);
        let tool = Brep::loft(&[pad, top], 1, true).unwrap();
        let r = block
            .boolean(&tool, crate::isolated::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        assert!(r.check(CheckLevel::All).unwrap().is_valid());
        let arrays = r.arrays().unwrap();
        let types = arrays.ints.get(&REGION_TYPE).cloned().unwrap_or_default();
        assert_eq!(
            types.iter().skip(1).filter(|t| **t != 0).count(),
            1,
            "SMLib keeps the pocket as a void: {types:?}"
        );
        let record = r.to_native().unwrap();
        assert_eq!(record.shells.len(), 2);
        assert_eq!(record.regions.len(), 3);
        assert!(record.regions.iter().all(|g| !g.void));
        assert_eq!(
            record.regions[0].shells.len(),
            2,
            "the infinite region lists both solids"
        );
        crate::record_check::agreement(&record).unwrap();
        // V = 180000 - h/6 (A0 + 4 Am + A1), h = 9, Am = 55 x 35.
        let want = 180000.0 - 9.0 / 6.0 * (100.0 + 4.0 * 55.0 * 35.0 + 6000.0);
        let back = Brep::from_record(&record, true).unwrap();
        let check = back.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        let got = back.mass_properties(MEASURE_ACCURACY).unwrap().volume;
        assert!((got - want).abs() < 1e-6 * want, "volume {got} vs {want}");
    }

    /// The variable round r1 -> r5 along a box's top back edge run on into the R5 round of its
    /// corner (ladder 07-fillets/012): its end trimmed by the R5 cylinder is a NURBS edge, whose
    /// interval SMLib gave 7e-15 before the first knot. The record's interval is the NURBS's own
    /// where it overshoots it by rounding, and the record validates; farther past it stays an error.
    #[test]
    fn a_nurbs_edge_interval_a_rounding_past_its_knots_is_moved_onto_them() {
        let block = Brep::make_box([0.0; 3], [60.0, 40.0, 20.0]).unwrap();
        let rounded = block.fillet(&[[60.0, 40.0, 10.0]], 0.1, 5.0).unwrap();
        let r = rounded
            .fillet_variable(
                [27.5, 40.0, 20.0],
                0.1,
                [0.0, 40.0, 20.0],
                1,
                &[0.0, 0.0, 1.0, 1.0],
                &[1.0, 5.0],
            )
            .unwrap();
        let arrays = r.arrays().unwrap();
        let kinds = arrays
            .ints
            .get(&EDGE_CURVE_TYPE)
            .cloned()
            .unwrap_or_default();
        let counts = arrays
            .ints
            .get(&EDGE_NURBS_VERTEX_COUNT)
            .cloned()
            .unwrap_or_default();
        let orders = arrays
            .ints
            .get(&EDGE_NURBS_ORDER)
            .cloned()
            .unwrap_or_default();
        let forms = arrays
            .ints
            .get(&EDGE_NURBS_FORM)
            .cloned()
            .unwrap_or_default();
        let knots = arrays
            .reals
            .get(&EDGE_NURBS_KNOTS)
            .cloned()
            .unwrap_or_default();
        // Each NURBS block's first and last knots of its domain, in edge order.
        let (mut at, mut block_of) = (0usize, Vec::new());
        for (n, o) in counts.iter().zip(&orders) {
            let (n, o) = (*n as usize, *o as usize);
            block_of.push((knots[at + o - 1], knots[at + n]));
            at += n + o;
        }
        let mut nurbs = 0usize;
        let mut edge = None;
        for (e, kind) in kinds.iter().enumerate() {
            let has_block = *kind == CURVE_NURBS || forms.get(e) == Some(&1);
            if *kind == CURVE_NURBS && edge.is_none() {
                edge = Some((e, block_of[nurbs]));
            }
            nurbs += usize::from(has_block);
        }
        let (e, (first, last)) = edge.expect("the round's end on the cylinder is a NURBS edge");
        let shifted = |by: f64| {
            let mut a = arrays.clone();
            a.reals.get_mut(&EDGE_RANGE).unwrap()[2 * e] = first - by;
            a
        };
        let (record, _) = native(&shifted(7e-15)).unwrap();
        crate::record_check::validate(&record).unwrap();
        assert!(
            record
                .edges
                .iter()
                .any(|x| x.interval[0] == first && x.interval[1] <= last),
            "an interval on the NURBS's first knot"
        );
        assert!(
            native(&shifted(1e-3))
                .map(|(r, _)| crate::record_check::validate(&r))
                .map_or(true, |v| v.is_err()),
            "a real overshoot is not moved"
        );
    }

    /// [`outer_area`] as it was: every edge of the body copied into a record for each face.
    #[allow(clippy::unwrap_used)] // test reference
    fn outer_area_copying_every_edge(face: &Face, edges: &[Edge], tolerance: f64) -> Res<f64> {
        let Some(Loop::Edges(outer)) = face.loops.first() else {
            return Ok(0.0);
        };
        let records: Vec<b::Edge> = edges
            .iter()
            .map(|e| b::Edge {
                nurbs: e.nurbs.clone(),
                curve: e.curve.clone(),
                interval: e.interval,
                vertices: e.vertices,
                tolerance,
                uses: Vec::new(),
            })
            .collect();
        let lookup = |e: u32| {
            let edge = records.get(e as usize)?;
            Some(EdgeGeometry {
                curve: edge.nurbs.as_ref().unwrap_or(&edge.curve),
                interval: edge.interval,
                tolerance: edge.tolerance,
            })
        };
        let given = face.given.first().map(std::slice::from_ref).unwrap_or(&[]);
        let curves = pcurves(
            face.nurbs.as_ref().unwrap_or(&face.surface),
            face.domain,
            &[Loop::Edges(outer.clone())],
            given,
            lookup,
            tolerance,
        )?;
        let mut pts: Vec<[f64; 2]> = Vec::new();
        for (pc, &(e, forward)) in curves
            .first()
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .zip(outer)
        {
            let [a, z] = edges.get(e as usize).unwrap().interval;
            let Some([lo, hi]) = pc.interval() else {
                continue;
            };
            let mut run: Vec<[f64; 2]> = (0..=32)
                .filter_map(|i| {
                    crate::pcurve::eval(
                        pc,
                        (if i == 32 {
                            z
                        } else {
                            a + (z - a) * f64::from(i) / 32.0
                        })
                        .clamp(lo, hi),
                    )
                })
                .collect();
            if !forward {
                run.reverse();
            }
            pts.extend(run);
        }
        let n = pts.len();
        Ok(0.5
            * (0..n)
                .map(|k| (pts[k], pts[(k + 1) % n]))
                .map(|(p, q)| p[0] * q[1] - q[0] * p[1])
                .sum::<f64>())
    }

    /// A face's outer area reads only its own loop's edges, and is bit for bit what copying every
    /// edge of the body gave: the export's face turns, and so its records and numbering, are
    /// unchanged. Each body's record faces are counter-clockwise by convention, so positive.
    #[test]
    fn a_faces_outer_area_reads_only_its_own_loop_and_is_unchanged() {
        let block = Brep::make_box([0.0; 3], [31.0, 29.0, 10.0]).unwrap();
        let hole = Brep::make_cylinder([12.0, 14.5, -1.0], 5.0, 12.0).unwrap();
        let rounded = Brep::make_box([0.0; 3], [60.0, 40.0, 20.0])
            .unwrap()
            .fillet(&[[60.0, 40.0, 10.0]], 0.1, 5.0)
            .unwrap();
        let mut bodies: Vec<(&str, Brep)> = primitives()
            .into_iter()
            .map(|(name, b, _)| (name, b))
            .collect();
        bodies.push((
            "box minus cylinder",
            block
                .boolean(&hole, crate::isolated::BooleanOp::Subtract)
                .unwrap()
                .unwrap(),
        ));
        bodies.push(("rounded box", rounded));
        for (name, body) in bodies {
            let record = body.to_native().unwrap_or_else(|e| panic!("{name}: {e}"));
            let edges: Vec<Edge> = record
                .edges
                .iter()
                .map(|e| Edge {
                    curve: e.curve.clone(),
                    nurbs: e.nurbs.clone(),
                    interval: e.interval,
                    vertices: e.vertices,
                    reversed: false,
                    trim_map: None,
                })
                .collect();
            for (f, rf) in record.faces.iter().enumerate() {
                // Without SMLib's trims (the pcurve routine) and with the record's pcurves as them.
                for with_given in [false, true] {
                    let loops: Vec<Loop> = rf
                        .loops
                        .iter()
                        .map(|l| match l {
                            b::Loop::Edges { edges } => {
                                Loop::Edges(edges.iter().map(|u| (u.edge, u.forward)).collect())
                            }
                            b::Loop::Vertex { vertex } => Loop::Vertex(*vertex),
                        })
                        .collect();
                    let given = rf
                        .loops
                        .iter()
                        .map(|l| match l {
                            b::Loop::Edges { edges } => edges
                                .iter()
                                .map(|u| with_given.then(|| u.pcurve.clone()))
                                .collect(),
                            b::Loop::Vertex { .. } => Vec::new(),
                        })
                        .collect();
                    let records = loops.iter().map(|_| Vec::new()).collect();
                    let face = Face {
                        nurbs: rf.nurbs.clone(),
                        surface: rf.surface.clone(),
                        domain: rf.domain,
                        agrees: true,
                        loops,
                        records,
                        given,
                    };
                    let now = outer_area(&face, &edges, record.tolerance)
                        .unwrap_or_else(|e| panic!("{name}: face {f}: {e}"));
                    let before =
                        outer_area_copying_every_edge(&face, &edges, record.tolerance).unwrap();
                    assert_eq!(
                        now.to_bits(),
                        before.to_bits(),
                        "{name}: face {f}, trims given {with_given}: {now} != {before}"
                    );
                    assert!(
                        now > 0.0,
                        "{name}: face {f}, trims given {with_given}: area {now}"
                    );
                }
            }
        }
    }

    #[test]
    fn hostile_arrays_are_errors_never_panics() {
        let good = Brep::make_box([0.0; 3], [1.0, 2.0, 3.0])
            .unwrap()
            .arrays()
            .unwrap();
        assert!(native(&good).is_ok());
        assert!(native(&Arrays::default()).is_err());
        let ids: Vec<i32> = good.ints.keys().copied().collect();
        for id in ids {
            for edit in 0..4 {
                let mut f = good.clone();
                let a = f.ints.get_mut(&id).unwrap();
                match edit {
                    0 => a.clear(),
                    1 => a.iter_mut().for_each(|x| *x = 1 << 40),
                    2 => a.iter_mut().for_each(|x| *x = -1),
                    _ => a.push(7),
                }
                let _ = native(&f);
            }
        }
        let ids: Vec<i32> = good.reals.keys().copied().collect();
        for id in ids {
            for x in [f64::NAN, f64::INFINITY, 1e300, 0.0] {
                let mut f = good.clone();
                f.reals
                    .get_mut(&id)
                    .unwrap()
                    .iter_mut()
                    .for_each(|v| *v = x);
                let _ = native(&f);
            }
        }
    }
}

/// `mapped`: SMLib's UV trim moved onto the edge record's parameter (solidcraft#12365).
mod mapped_tests {
    use super::*;
    use crate::pcurve::eval;
    use solidcore_record::brep::{check_curve2, Budget};

    /// A cubic trim on [3, 5]: clamped, one interior knot.
    fn base() -> b::Curve2 {
        b::Curve2::Spline {
            knots: vec![3.0, 3.0, 3.0, 3.0, 4.0, 5.0, 5.0, 5.0, 5.0],
            points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.5, 1.0], [5.0, 0.5]],
        }
    }

    fn same_curve_on(a: &b::Curve2, want: &b::Curve2, [t0, t1]: [f64; 2]) {
        for i in 0..=8 {
            let t = t0 + (t1 - t0) * f64::from(i) / 8.0;
            let (p, q) = (eval(a, t).unwrap(), eval(want, t).unwrap());
            assert!(
                (p[0] - q[0]).abs() < 1e-9 && (p[1] - q[1]).abs() < 1e-9,
                "at {t}: {p:?} vs {q:?}"
            );
        }
    }

    /// The trim SMLib hands over can end a rounding past the edge record's interval with a dead
    /// span there (its last span 3e-11 long after the edge's end, knots `5 x4, 5.00000000003 x4`:
    /// the slot of a sloped bar, solidcraft#12365). Moving its end knots onto the edge's end
    /// used to leave a run of 8 at 5, which the record refuses as "knot multiplicity", and the
    /// body was lost. The remap drops the dead span: the record is valid and the curve on the
    /// edge is unchanged.
    #[test]
    fn a_trim_ending_a_dead_span_past_the_edges_end_is_cut_to_the_edge() {
        let e = 3e-11;
        let trim = b::Curve2::Spline {
            knots: vec![
                3.0,
                3.0,
                3.0,
                3.0,
                4.0,
                5.0,
                5.0,
                5.0,
                5.0,
                5.0 + e,
                5.0 + e,
                5.0 + e,
                5.0 + e,
            ],
            points: vec![
                [0.0, 0.0],
                [1.0, 2.0],
                [2.0, -1.0],
                [3.5, 1.0],
                [5.0, 0.5],
                [5.0, 0.5],
                [5.0, 0.5],
                [5.0, 0.5],
                [5.0, 0.5],
            ],
        };
        let out = mapped(&trim, true, [1.0, 0.0], [3.0, 5.0], &|_, _| false, &|_| {
            true
        })
        .unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some([3.0, 5.0]));
        same_curve_on(&out, &base(), [3.0, 5.0]);
    }

    /// The other form seen in solidcraft#12365: the last interior knot run a rounding past the
    /// end knots (`3.0000000000000004 x3, 3 x4`), an unordered knot vector by one ulp. Knots past
    /// an end by rounding are that end, and the dead span they leave is dropped.
    #[test]
    fn a_trims_interior_knots_a_rounding_past_its_end_are_the_end() {
        let u = 3.0 + 4e-16;
        let trim = b::Curve2::Spline {
            knots: vec![1.0, 1.0, 1.0, 1.0, 2.0, u, u, u, 3.0, 3.0, 3.0, 3.0],
            points: vec![
                [0.0, 0.0],
                [1.0, 2.0],
                [2.0, -1.0],
                [3.5, 1.0],
                [5.0, 0.5],
                [5.0, 0.5],
                [5.0, 0.5],
                [5.0, 0.5],
            ],
        };
        let want = b::Curve2::Spline {
            knots: vec![1.0, 1.0, 1.0, 1.0, 2.0, 3.0, 3.0, 3.0, 3.0],
            points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.5, 1.0], [5.0, 0.5]],
        };
        let out = mapped(&trim, true, [1.0, 0.0], [1.0, 3.0], &|_, _| false, &|_| {
            true
        })
        .unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some([1.0, 3.0]));
        same_curve_on(&out, &want, [1.0, 3.0]);
    }

    /// The same dead span on an edgeuse that runs against its edge: `mapped` reverses the trim
    /// about its own ends first, so the dead span is at the start (`3 x4, 3.00000000003 x4`, a
    /// run that is a rounding inside the edge's start), and the start-side drop runs. The dead
    /// span's control points are distinct here, so a drop at the wrong end would show.
    #[test]
    fn a_reversed_trim_with_a_dead_span_is_cut_at_the_edges_start() {
        let e = 3e-11;
        let trim = b::Curve2::Spline {
            knots: vec![
                3.0,
                3.0,
                3.0,
                3.0,
                4.0,
                5.0,
                5.0,
                5.0,
                5.0,
                5.0 + e,
                5.0 + e,
                5.0 + e,
                5.0 + e,
            ],
            points: vec![
                [0.0, 0.0],
                [1.0, 2.0],
                [2.0, -1.0],
                [3.5, 1.0],
                [5.0, 0.5],
                [6.0, 1.0],
                [7.0, 2.0],
                [8.0, 3.0],
                [9.0, 4.0],
            ],
        };
        let out = mapped(&trim, false, [1.0, 0.0], [3.0, 5.0], &|_, _| false, &|_| {
            true
        })
        .unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some([3.0, 5.0]));
        let want = b::Curve2::Spline {
            knots: vec![3.0, 3.0, 3.0, 3.0, 4.0, 5.0, 5.0, 5.0, 5.0],
            points: vec![[5.0, 0.5], [3.5, 1.0], [2.0, -1.0], [1.0, 2.0], [0.0, 0.0]],
        };
        let b::Curve2::Spline { points, .. } = &out else {
            panic!("{out:?}")
        };
        assert_eq!(
            points,
            &vec![[5.0, 0.5], [3.5, 1.0], [2.0, -1.0], [1.0, 2.0], [0.0, 0.0]]
        );
        same_curve_on(&out, &want, [3.0, 5.0]);
    }

    /// A 1.26 µm edge at the start of a straight Bézier whose knots span 1.02e-7 (Siemens NX
    /// writes both, solidcraft#15065) lies on [0, 6.4e-12], and the rest of the curve's edge
    /// starts there, its trim a rounding before it (SMLib's, as handed over). A floor of 1 on the
    /// rounding (10⁻⁹ absolute) snapped every knot of the micro edge's trim onto its start, an
    /// empty domain the record refuses, and the solid was lost. Each trim maps onto its edge as
    /// a valid record, unchanged on it.
    #[test]
    fn a_micro_edges_trim_on_a_tiny_interval_keeps_its_span() {
        let (t, end) = (6.430814112915728e-12, 1.020781457822e-7);
        let line = |a: f64, b: f64| b::Curve2::Spline {
            knots: vec![a, a, b, b],
            points: vec![[a, 0.0], [b, 0.0]],
        };
        for (trim, edge) in [
            (line(0.0, t), [0.0, t]),
            (line(6.430814112910789e-12, end), [t, end]),
        ] {
            let out = mapped(&trim, true, [1.0, 0.0], edge, &|_, _| false, &|_| true).unwrap();
            check_curve2(&out, &mut Budget::input()).unwrap();
            assert_eq!(out.interval(), Some(edge));
            let at = |c: &b::Curve2, s: f64| eval(c, s).unwrap()[0];
            for s in edge {
                assert!((at(&out, s) - s).abs() <= 1e-9 * edge[1], "{out:?} at {s}");
            }
        }
        // A trim genuinely off that edge is still refused, even where the caller finds its ends
        // on the edge: SMLib's [0, 1] (the issue's message), and one on [0, 5e-10], which the
        // floor took for a rounding of [0, 6.4e-12].
        for z in [1.0, 5e-10] {
            assert!(
                mapped(
                    &line(0.0, z),
                    true,
                    [1.0, 0.0],
                    [0.0, t],
                    &|_, _| true,
                    &|_| true
                )
                .is_err(),
                "[0, {z}]"
            );
        }
    }

    /// An edge on an interval of at most `SM_EFF_ZERO` (10⁻¹²) is below SMLib's knot resolution:
    /// SMLib's check takes its trim's end knots for one ("Bad Knot Count") and its mass properties
    /// find a trim of fewer than two knots. Such a trim is refused, its interval named, even when
    /// it lies exactly on the edge (a 1.283 nm edge on solidcraft#15065's Bézier, [0, 6.549e-15]);
    /// an interval just above the resolution maps.
    #[test]
    fn a_trim_on_an_interval_below_smlibs_knot_resolution_is_refused() {
        let line = |b: f64| b::Curve2::Spline {
            knots: vec![0.0, 0.0, b, b],
            points: vec![[0.0, 0.0], [b, 0.0]],
        };
        for t in [6.5490500023792094e-15, 1e-12] {
            let e = mapped(&line(t), true, [1.0, 0.0], [0.0, t], &|_, _| true, &|_| {
                true
            })
            .unwrap_err();
            let e = e.to_string();
            assert!(
                e.contains(&format!("its edge on [0, {t}]"))
                    && e.contains("no longer than SMLib's knot resolution"),
                "{e}"
            );
        }
        let out = mapped(
            &line(2e-12),
            true,
            [1.0, 0.0],
            [0.0, 2e-12],
            &|_, _| false,
            &|_| true,
        )
        .unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        // Each other refusal says which end is off, not the knot resolution.
        let e = mapped(
            &line(0.9),
            true,
            [1.0, 0.0],
            [0.0, 0.5],
            &|_, _| false,
            &|_| true,
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("its end 0.4 from the edge's")
                && !e.contains("its start")
                && !e.contains("knot resolution"),
            "{e}"
        );
    }

    /// An edge on a spline whose knots run from 5e-12 to 2.5e-4 (a file may write knots in
    /// metres), its start vertex projecting 4e-12 inside the curve's first knot (0.29 nm along
    /// it), and SMLib's trim of the use against it starting on that knot: one point of the edge, so
    /// the trim is the edge's. Reversing the trim took its start to (k + 2.5e-4) − 2.5e-4, 2e-20
    /// below the knot and off the curve, so it was not found on the edge and the solid came in as
    /// no body.
    #[test]
    fn a_reversed_trim_starting_on_its_curves_first_knot_near_zero_is_the_edges() {
        let (k0, k1) = (5e-12, 2.5e-4);
        let edge = [k0 + 4e-12, k1];
        let curve = b::Curve::Spline {
            knots: vec![k0, k0, k0, k0, k1, k1, k1, k1],
            points: vec![
                [0.0, 0.0, 0.0],
                [6.0, 1.0, 0.0],
                [6.0, 9.0, 0.0],
                [0.0, 10.0, 0.0],
            ],
        };
        assert!(
            (k0 + edge[1]) - edge[1] < k0,
            "the rounding this case is about"
        );
        let edge_eval = crate::pcurve::EdgePointEval::new(&curve).unwrap();
        let on_edge = |s: f64, t: f64| match (edge_eval.point(s), edge_eval.point(t)) {
            (Some(p), Some(q)) => {
                (0..3)
                    .map(|c| det::powi(p[c] - q[c], 2))
                    .sum::<f64>()
                    .sqrt()
                    <= 2.5e-3
            }
            _ => false,
        };
        // SMLib's trim, along the use (against the edge): from the edge's end to the curve's knot.
        let (a, z) = (k0, edge[1]);
        let trim = b::Curve2::Spline {
            knots: vec![a, a, a, a, z, z, z, z],
            points: vec![[3.0, 2.5], [2.0, 2.4], [1.0, 2.2], [0.0, 2.0]],
        };
        let out = mapped(&trim, false, [1.0, 0.0], edge, &on_edge, &|_| true)
            .unwrap_or_else(|e| panic!("{e}"));
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some(edge));
        // Reversed: the use's end is the edge's start.
        assert_eq!(eval(&out, edge[0]), eval(&trim, z));
        assert_eq!(eval(&out, edge[1]), eval(&trim, a));
    }

    /// A trim already on its edge is left as it is.
    #[test]
    fn a_trim_on_its_edge_is_unchanged() {
        let out = mapped(
            &base(),
            true,
            [1.0, 0.0],
            [3.0, 5.0],
            &|_, _| false,
            &|_| true,
        )
        .unwrap();
        assert_eq!(out, base());
    }

    /// A circle's edge on its NURBS form (a whole turn of four quarters, knots 0 to 4) whose end
    /// lies a rounding past the quarter line SMLib's trim stops on: the edge ends at 1.00000012,
    /// the trim at 1, 1.2e-7 of the form's parameter apart, as a file's quarter arc measures once
    /// its end angle is converted. On a 50 mm circle the two parameters are 0.01 µm apart, one
    /// point of the edge within its tolerance, so the trim's end is the edge's and the face is
    /// kept; the engine block and cylinder head of an assembly were lost whole on it.
    #[test]
    fn a_trim_ending_on_the_quarter_line_its_circle_edge_ends_a_rounding_past_is_the_edges() {
        let r = 50.0;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        // The NURBS form of a circle of radius r about z: four rational quadratic quarters.
        let corners = [
            [r, 0.0],
            [r, r],
            [0.0, r],
            [-r, r],
            [-r, 0.0],
            [-r, -r],
            [0.0, -r],
            [r, -r],
            [r, 0.0],
        ];
        let circle = b::Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
            homogeneous: corners
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let k = if i % 2 == 1 { w } else { 1.0 };
                    [p[0] * k, p[1] * k, 0.0, k]
                })
                .collect(),
        };
        let end = 1.0 + 1.2e-7;
        let edge_eval = crate::pcurve::EdgePointEval::new(&circle).unwrap();
        let (p, q) = (edge_eval.point(1.0).unwrap(), edge_eval.point(end).unwrap());
        assert!(((p[0] - 0.0).abs() + (p[1] - r).abs()) < 1e-9, "{p:?}");
        let gap = (0..3)
            .map(|c| det::powi(p[c] - q[c], 2))
            .sum::<f64>()
            .sqrt();
        assert!(gap > 1e-9 && gap < 1e-4, "{gap}");
        let tolerance = 1e-3;
        let on_edge = |s: f64, t: f64| match (edge_eval.point(s), edge_eval.point(t)) {
            (Some(p), Some(q)) => {
                (0..3)
                    .map(|c| det::powi(p[c] - q[c], 2))
                    .sum::<f64>()
                    .sqrt()
                    <= tolerance
            }
            _ => false,
        };
        // SMLib's trim of the quarter arc in the face's (u, v), on [0, 1].
        let trim = b::Curve2::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [0.3, 0.1], [0.7, 0.2], [1.0, 0.4]],
        };
        let out = mapped(&trim, true, [1.0, 0.0], [0.0, end], &on_edge, &|_| true).unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some([0.0, end]));
        assert_eq!(eval(&out, end), eval(&trim, 1.0));
        // The same gap where the edge's points there are farther apart than its tolerance is
        // not the edge's end: the trim is refused, as one a quarter short would be.
        assert!(
            mapped(&trim, true, [1.0, 0.0], [0.0, end], &|_, _| false, &|_| {
                true
            })
            .is_err()
        );
        // (Its unit-interval form, [0, 1] on an edge [0, 1.5], is the case of a short edge on a spline
        // face, carried onto the edge's interval; a trim ending at 0.9 there is refused.)
        assert!(mapped(&trim, true, [0.9, 0.0], [0.0, 1.5], &on_edge, &|_| true).is_err());
    }

    /// SMLib gives the trim of an edge that runs off its face further than it tolerates on the unit
    /// interval, whatever the edge's own parameter (solidcraft#20530). That trim is the edge's
    /// where it is carried onto the edge's interval and lies along the edge there: the face's
    /// point at each of its parameters is the edge's point at the same parameter. A [0, 1] trim
    /// on an edge [0, 0.5] that is not the edge's unit trim is refused as it was, naming its end.
    #[test]
    fn a_unit_trim_is_carried_onto_its_edge_only_where_it_lies_along_the_edge() {
        let plane = b::Surface::Plane {
            origin: [0.0; 3],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        };
        let line = b::Curve::Line {
            start: [0.0; 3],
            end: [1.0, 0.0, 0.0],
        };
        let edge = [0.0, 0.5];
        let reach = 1e-6;
        let line_eval = crate::pcurve::EdgePointEval::new(&line).unwrap();
        let along = |c: &b::Curve2| along_edge(c, &plane, Some(&line_eval), edge, reach);
        let unit = |to: f64| b::Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [to, 0.0]],
        };
        // The edge's own unit trim: the plane's x runs 0 to 0.5 along it.
        let out = mapped(&unit(0.5), true, [1.0, 0.0], edge, &|_, _| false, &along).unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some(edge));
        assert_eq!(eval(&out, 0.5), Some([0.5, 0.0]));
        // A [0, 1] trim that reaches x = 1 over the same interval is the edge's at its ends only:
        // half way along, it is at x = 0.5 where the edge is at 0.25.
        let e = mapped(&unit(1.0), true, [1.0, 0.0], edge, &|_, _| false, &along)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("its end 0.5 from the edge's") && e.contains("more than a rounding"),
            "{e}"
        );
        // The same trim on the same edge, off its face by a hair within the tolerance, is the edge's.
        let near = |c: &b::Curve2| along_edge(c, &plane, Some(&line_eval), edge, 1e-3);
        let hair = b::Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [0.5 + 1e-4, 0.0]],
        };
        assert!(mapped(&hair, true, [1.0, 0.0], edge, &|_, _| false, &near).is_ok());
    }

    /// A trim that runs past its edge's end by more than a rounding but within the edge's
    /// tolerance has its overhang dropped, and an interior knot inside the edge's interval
    /// nearer its end than the overhang stays where it is: the curve on the edge is unchanged.
    #[test]
    fn a_trim_past_its_edge_within_tolerance_keeps_its_interior_knots() {
        let g = 1e-7;
        // Interior knot 5 − g/2 (inside the edge, nearer its end than the overhang), end at 5 + g.
        let trim = b::Curve2::Spline {
            knots: vec![
                3.0,
                3.0,
                3.0,
                3.0,
                5.0 - 0.5 * g,
                5.0 + g,
                5.0 + g,
                5.0 + g,
                5.0 + g,
            ],
            points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.5, 1.0], [5.0, 0.5]],
        };
        let out = mapped(&trim, true, [1.0, 0.0], [3.0, 5.0], &|_, _| true, &|_| true).unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some([3.0, 5.0]));
        let b::Curve2::Spline { knots, .. } = &out else {
            panic!("{out:?}")
        };
        assert!(knots.contains(&(5.0 - 0.5 * g)), "{knots:?}");
        for i in 0..=8 {
            let t = 3.0 + 2.0 * f64::from(i) / 8.0 * (1.0 - 1e-6);
            let (p, q) = (eval(&out, t).unwrap(), eval(&trim, t).unwrap());
            assert!(
                (p[0] - q[0]).abs() < 1e-5 && (p[1] - q[1]).abs() < 1e-5,
                "at {t}: {p:?} vs {q:?}"
            );
        }
    }
}

/// Compare the shared curve evaluators against the former independent de Boor reference.
/// Plain and rational splines cover degrees 1 to 3 and the maximum record degree (16),
/// endpoints and parameters outside the knot range. Degree 17 is refused for record edges.
/// The kernel uses basis-function sums, so compare coordinates to rounding rather than bits.
mod spline_point_tests {
    use super::*;

    fn reference<const D: usize>(
        knots: &[f64],
        pts: &[[f64; D]],
        t: f64,
        clamp: bool,
    ) -> Option<Vec<f64>> {
        let n = pts.len();
        let p = knots.len().checked_sub(n + 1)?;
        let t = if clamp {
            t.clamp(*knots.get(p)?, *knots.get(n)?)
        } else {
            t
        };
        if !clamp && !(*knots.get(p)? <= t && t <= *knots.get(n)?) {
            return None;
        }
        let mut s = p;
        while s + 1 < n && *knots.get(s + 1)? <= t {
            s += 1;
        }
        let mut d: Vec<[f64; D]> = (0..=p)
            .map(|j| pts.get(s + j - p).copied())
            .collect::<Option<_>>()?;
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = s + j - p;
                let den = knots.get(i + p + 1 - r)? - knots.get(i)?;
                let a = if den == 0.0 {
                    0.0
                } else {
                    (t - knots.get(i)?) / den
                };
                let (lo, hi) = (*d.get(j - 1)?, *d.get(j)?);
                *d.get_mut(j)? = std::array::from_fn(|c| (1.0 - a) * lo[c] + a * hi[c]);
            }
        }
        let q = d.get(p)?;
        let w = q[D - 1];
        (w != 0.0).then(|| q[..D - 1].iter().map(|x| x / w).collect())
    }

    fn knots(n: usize, p: usize) -> Vec<f64> {
        let mut k = vec![0.0; p + 1];
        let inner = n - p - 1;
        k.extend((1..=inner).map(|i| i as f64 / (inner + 1) as f64 * 3.0));
        k.extend(vec![3.0; p + 1]);
        k
    }

    fn assert_same_point(got: Option<Vec<f64>>, want: Option<Vec<f64>>, p: usize, t: f64) {
        match (&got, &want) {
            (Some(got), Some(want)) => {
                assert_eq!(got.len(), want.len());
                // Both algorithms evaluate the same positive-weight spline, with different
                // floating-point operation order. The bound is 1e-12 relative, with an
                // absolute floor at unit scale, far below the trim tolerances in these tests.
                assert!(
                    got.iter()
                        .zip(want)
                        .all(|(a, b)| (a - b).abs() <= 1e-12 * b.abs().max(1.0)),
                    "p {p} t {t}: {got:?} vs {want:?}"
                );
            }
            _ => assert_eq!(got, want, "p {p} t {t}"),
        }
    }

    #[test]
    fn spline_points_match_de_boor_on_copied_points() {
        for p in [1usize, 2, 3, 16, 17] {
            let n = p + 6;
            let k = knots(n, p);
            let p3: Vec<[f64; 3]> = (0..n)
                .map(|i| [i as f64, det::sin(i as f64), det::cos(i as f64 * 0.7)])
                .collect();
            let h4: Vec<[f64; 4]> = p3
                .iter()
                .enumerate()
                .map(|(i, q)| {
                    let w = 1.0 + 0.1 * i as f64;
                    [q[0] * w, q[1] * w, q[2] * w, w]
                })
                .collect();
            let p2: Vec<[f64; 2]> = p3.iter().map(|q| [q[0], q[1]]).collect();
            let h3: Vec<[f64; 3]> = h4.iter().map(|q| [q[0], q[1], q[3]]).collect();
            let spline3 = b::Curve::Spline {
                knots: k.clone(),
                points: p3.clone(),
            };
            let rational3 = b::Curve::RationalSpline {
                knots: k.clone(),
                homogeneous: h4.clone(),
            };
            let spline2 = b::Curve2::Spline {
                knots: k.clone(),
                points: p2.clone(),
            };
            let rational2 = b::Curve2::RationalSpline {
                knots: k.clone(),
                homogeneous: h3.clone(),
            };
            let w3: Vec<[f64; 4]> = p3.iter().map(|q| [q[0], q[1], q[2], 1.0]).collect();
            let w2: Vec<[f64; 3]> = p2.iter().map(|q| [q[0], q[1], 1.0]).collect();
            let spline_eval = crate::pcurve::EdgePointEval::new(&spline3);
            let rational_eval = crate::pcurve::EdgePointEval::new(&rational3);
            if p > solidcore_record::brep::MAX_SPLINE_DEGREE {
                assert!(
                    spline_eval.is_none() && rational_eval.is_none(),
                    "unsupported record degree {p}"
                );
            } else {
                assert!(
                    spline_eval.is_some() && rational_eval.is_some(),
                    "record degree {p}"
                );
            }
            for i in -3..=33 {
                let t = f64::from(i) * 0.1;
                if let (Some(spline), Some(rational)) = (&spline_eval, &rational_eval) {
                    assert_same_point(
                        spline.point(t).map(|q| q.to_vec()),
                        reference(&k, &w3, t, false),
                        p,
                        t,
                    );
                    assert_same_point(
                        rational.point(t).map(|q| q.to_vec()),
                        reference(&k, &h4, t, false),
                        p,
                        t,
                    );
                }
                let clamped = t.clamp(0.0, 3.0);
                assert_same_point(
                    crate::pcurve::eval(&spline2, clamped).map(|q| q.to_vec()),
                    reference(&k, &w2, t, true),
                    p,
                    t,
                );
                assert_same_point(
                    crate::pcurve::eval(&rational2, clamped).map(|q| q.to_vec()),
                    reference(&k, &h3, t, true),
                    p,
                    t,
                );
            }
        }
    }
}
