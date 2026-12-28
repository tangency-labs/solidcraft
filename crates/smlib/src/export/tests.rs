use super::*;

mod native_tests {
    use super::*;
    use crate::{CheckLevel, MEASURE_ACCURACY};
    use cad_geom::det::DetMath;
    use std::f64::consts::PI;

    /// SMLib's primitives with their closed-form volumes.
    #[allow(clippy::unwrap_used)] // test fixture
    fn primitives() -> Vec<(&'static str, Brep, f64)> {
        vec![
            ("box", Brep::make_box([1.0, 2.0, 3.0], [10.0, 20.0, 30.0]).unwrap(), 6000.0),
            ("cylinder", Brep::make_cylinder([1.0, 2.0, 3.0], 5.0, 10.0).unwrap(), PI * 25.0 * 10.0),
            ("sphere", Brep::make_sphere([1.0, 2.0, 3.0], 5.0).unwrap(), 4.0 / 3.0 * PI * 125.0),
            ("frustum", Brep::make_cone([0.0; 3], 5.0, 2.0, 10.0).unwrap(), PI * 10.0 / 3.0 * (25.0 + 10.0 + 4.0)),
            ("widening frustum", Brep::make_cone([0.0; 3], 2.0, 5.0, 10.0).unwrap(), PI * 10.0 / 3.0 * (25.0 + 10.0 + 4.0)),
            ("cone", Brep::make_cone([0.0; 3], 5.0, 0.0, 10.0).unwrap(), PI * 10.0 / 3.0 * 25.0),
            ("torus", Brep::make_torus([0.0; 3], 10.0, 3.0).unwrap(), 2.0 * PI * PI * 10.0 * 9.0),
        ]
    }

    #[test]
    fn every_primitive_exports_validates_and_keeps_its_volume() {
        for (name, b, exact) in primitives() {
            let check = b.check(CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{name}: {check}");
            let v = b.mass_properties(MEASURE_ACCURACY).unwrap().volume;
            assert!((v - exact).abs() < 1e-6 * exact, "{name}: SMLib volume {v}, closed form {exact}");
            let (native, report) = b.to_native_report().unwrap_or_else(|e| panic!("{name}: {e}"));
            solidcore_ops::record_check::validate(&native).unwrap();
            solidcore_ops::record_check::agreement(&native).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(report, Report { nurbs_edges: report.nurbs_edges, ..Report::default() }, "{name}: every face agrees");
            let [f, e, n] = b.counts().unwrap();
            assert_eq!((native.faces.len(), native.edges.len(), native.vertices.len()), (f, e, n), "{name}");
            // One closed shell bounding one material region; no NURBS edges left.
            assert_eq!(native.shells.len(), 1, "{name}");
            assert_eq!(native.regions.len(), 2, "{name}");
            assert!(!native.regions[0].void && !native.regions[1].void, "{name}");
            assert!(native.edges.iter().all(|e| matches!(e.curve, b::Curve::Line { .. } | b::Curve::Circle { .. })), "{name}");
        }
    }

    /// A 50 x 50 x 6 box cut by a through cylinder of radius 5, each trim's end knots then moved
    /// 4e-9 of its interval past its edge's, as on an imported part whose booleans were refused
    /// (solidcraft#32173). The rims are on their circles' splines, which have no point past
    /// their end knots, so those trims were not found on their edges. They are within tolerance:
    /// the record is a closed solid of 50 * 50 * 6 - pi * 5^2 * 6 mm^3.
    #[test]
    fn a_boolean_with_overhanging_spline_trims_keeps_its_closed_volume() {
        let block = Brep::make_box([0.0; 3], [50.0, 50.0, 6.0]).unwrap();
        let tool = Brep::make_cylinder([25.0, 25.0, -1.0], 5.0, 8.0).unwrap();
        let cut = block.boolean(&tool, crate::BooleanOp::Subtract).unwrap().unwrap();
        let mut arrays = cut.arrays().unwrap();
        let counts = arrays.ints[&EDGEUSE_NURBS_VERTEX_COUNT].clone();
        let orders = arrays.ints[&EDGEUSE_NURBS_ORDER].clone();
        let knots = arrays.reals.get_mut(&EDGEUSE_NURBS_KNOTS).unwrap();
        let mut offset = 0;
        for (n, order) in counts.iter().zip(&orders) {
            let (n, order) = (*n as usize, *order as usize);
            if n == 0 {
                continue;
            }
            let k = &mut knots[offset..offset + n + order];
            let (a, z) = (k[order - 1], k[n]);
            let gap = 4e-9 * (z - a);
            for t in k {
                if *t == a {
                    *t -= gap;
                } else if *t == z {
                    *t += gap;
                }
            }
            offset += n + order;
        }
        // The uses this is about: more than a rounding past an edge whose spline ends there.
        let flat = View(&arrays);
        let uses = flat.i(EDGEUSE_EDGE);
        let (edges, _) = curves(flat, flat.i(EDGE_CURVE_TYPE).len()).unwrap();
        let faces = surfaces(flat, flat.i(FACE_LOOP_COUNT).len()).unwrap();
        let face_loops = blocks(flat.i(FACE_LOOP_COUNT), flat.i(LOOP_EDGEUSE_COUNT).len(), "loops").unwrap();
        let loop_uses = blocks(flat.i(LOOP_EDGEUSE_COUNT), uses.len(), "edgeuses").unwrap();
        // What the overhang bound says of each such use, told where the body is refused.
        let mut told = Vec::new();
        let mut past = 0;
        for (u, trim) in trims(View(&arrays), uses.len()).unwrap().iter().enumerate() {
            let (curve, form, [a, z], Some(map)) = &edges[uses[u] as usize] else { continue };
            let (Some(trim), Some(edge)) = (trim, solidcore_ops::pcurve::EdgePointEval::new(form.as_ref().unwrap_or(curve))) else { continue };
            let same = arrays.ints[&EDGEUSE_ORIENTATION][u] == 1;
            let [lo, hi] = trim.interval().unwrap();
            let ends = if same { [lo, hi] } else { [-hi, -lo] };
            let beyond = ends.iter().any(|t| edge.point(map[0] * t + map[1]).is_none());
            let refused = mapped(trim, same, *map, [a.min(*z), a.max(*z)], &|_, _| false, &|_| false).is_err();
            past += usize::from(beyond && refused);
            if beyond && refused {
                let f = face_loops.iter().position(|loops| loops.clone().any(|l| loop_uses[l].contains(&u))).unwrap();
                let (surface, nurbs) = &faces[f];
                let params = nurbs.as_ref().unwrap_or(surface);
                let reach = arrays.reals.get(&EDGE_TOLERANCE).map(|t| t[uses[u] as usize]);
                let within = |start: bool, t: f64| reach.map(|r| overhang_within(trim, params, same, *map, start, t, r));
                let plane = matches!(params, b::Surface::Plane { .. });
                let [start, end] = [within(true, a.min(*z)), within(false, a.max(*z))];
                told.push(format!("use {u}, face {f} (plane: {plane}), reach {reach:?}: start {start:?}, end {end:?}"));
            }
        }
        assert!(past > 0, "no trim runs past its edge's spline");
        let (record, _) = native(&arrays).unwrap_or_else(|e| panic!("{e}; {told:#?}"));
        solidcore_ops::record_check::validate(&record).unwrap();
        let back = Brep::from_record(&record, true).unwrap();
        assert!(back.is_manifold_solid().unwrap());
        let want = 50.0 * 50.0 * 6.0 - PI * 25.0 * 6.0;
        let got = back.mass_properties(MEASURE_ACCURACY).unwrap().volume;
        assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
    }

    #[test]
    fn every_primitive_goes_round_through_schema_4_unchanged() {
        for (name, s, _) in primitives() {
            let record = s.to_native().unwrap_or_else(|e| panic!("{name}: {e}"));
            let back = Brep::from_record(&record, true).unwrap_or_else(|e| panic!("{name}: {e}"));
            let check = back.check(CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{name}: {check}");
            assert_eq!(back.counts().unwrap(), s.counts().unwrap(), "{name}");
            let (v0, v1) = (s.mass_properties(MEASURE_ACCURACY).unwrap().volume, back.mass_properties(MEASURE_ACCURACY).unwrap().volume);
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
        let mids: Vec<[f64; 3]> = [(0.0, 0.0), (a, 0.0), (0.0, a), (a, a)].iter().flat_map(|&(p, q)| [[h, p, q], [p, h, q], [p, q, h]]).collect();
        let f = Brep::make_box([0.0; 3], [a; 3]).unwrap().fillet(&mids, 0.1, r).unwrap();
        let record = f.to_native().unwrap();
        solidcore_ops::record_check::validate(&record).unwrap();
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
            let at = corners.iter().filter(|(c, _)| (0..3).all(|k| (c[k] - want[k]).abs() < 1e-9)).count();
            assert_eq!(at, 1, "spheres about {want:?}: {corners:?}");
        }
        for (_, radius) in &corners {
            assert!((radius - r).abs() < 1e-12, "radius {radius}");
        }
        let back = Brep::from_record(&record, true).unwrap();
        let check = back.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        let b = a - 2.0 * r;
        let want = b.det_powi(3) + 6.0 * b * b * r + 3.0 * PI * r * r * b + 4.0 / 3.0 * PI * r.det_powi(3);
        for (name, body) in [("as built", &f), ("through the record", &back)] {
            let got = body.mass_properties(MEASURE_ACCURACY).unwrap().volume;
            assert!((got - want).abs() < 1e-6 * want, "{name}: volume {got} vs {want}");
        }
    }

    /// A tagged body's own history, renumbered with its export's order on both sides, is the
    /// identity in canonical order: the order says where each SMLib face and edge went.
    #[test]
    fn the_export_order_renumbers_a_history_into_the_record() {
        for (name, s, _) in primitives() {
            let t = s.tagged(0).unwrap();
            let (record, order) = t.to_native_ordered().unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((order.faces.len(), order.edges.len()), (record.faces.len(), record.edges.len()), "{name}");
            let h = t.history().unwrap().history(std::slice::from_ref(&order), &order).unwrap();
            for (i, f) in h.faces.iter().enumerate() {
                assert_eq!(f.origins, vec![solidcore_record::brep::history::FaceOrigin::Face { operand: 0, face: i }], "{name}: face {i}");
            }
            for (i, e) in h.edges.iter().enumerate() {
                assert_eq!(e.origins, vec![solidcore_record::brep::history::EdgeOrigin::Edge { operand: 0, edge: i }], "{name}: edge {i}");
                // The faces it bounds, as the record's uses say.
                let mut faces: Vec<usize> = record.edges[i].uses.iter().map(|u| u.face as usize).collect();
                faces.sort();
                faces.dedup();
                assert_eq!(e.faces, faces, "{name}: edge {i}");
            }
        }
    }

    #[test]
    fn edges_are_on_smlibs_curves() {
        let cyl = Brep::make_cylinder([0.0; 3], 5.0, 10.0).unwrap().to_native().unwrap();
        let side = cyl.faces.iter().find(|f| matches!(f.surface, b::Surface::Cylinder { .. })).unwrap();
        // The side is on SMLib's NURBS form of the cylinder (its domain is the form's): the whole
        // turn, so its domain's two u ends meet, from the base to the top.
        let form = solidcore_ops::eval_surface::ExactSurface::new(side.parameters()).unwrap();
        let [[u0, u1], [v0, v1]] = side.domain;
        for v in [v0, v1] {
            let (a, z) = (form.point([u0, v]).unwrap(), form.point([u1, v]).unwrap());
            assert!(a.dist(z) < 1e-9, "{a:?} {z:?}");
        }
        let heights = [form.point([u0, v0]).unwrap().z, form.point([u0, v1]).unwrap().z];
        assert!(heights.iter().any(|h| h.abs() < 1e-9) && heights.iter().any(|h| (h - 10.0).abs() < 1e-9), "{heights:?}");
        for e in &cyl.edges {
            // Evaluated on the curve its interval is on (a circle's NURBS form).
            let eval = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).unwrap();
            let [a, z] = e.interval;
            // Ends on the edge's vertices.
            for (t, v) in [(a, e.vertices[0]), (z, e.vertices[1])] {
                let p = eval.point(t).unwrap();
                let q = cyl.vertices[v as usize].point;
                assert!((p - Vec3::new(q[0], q[1], q[2])).len() < 1e-9, "{:?} at {t}", e.curve);
            }
            if let b::Curve::Circle { radius, .. } = e.curve {
                let [a, z] = solidcore_ops::label::edge_curve_interval(e).unwrap();
                assert!((radius - 5.0).abs() < 1e-12 && (z - a - TAU).abs() < 1e-9);
            }
        }
        // The narrowing cone keeps SMLib's negative half angle.
        let cone = Brep::make_cone([0.0; 3], 5.0, 0.0, 10.0).unwrap().to_native().unwrap();
        let half = cone.faces.iter().find_map(|f| if let b::Surface::Cone { half_angle, .. } = f.surface { Some(half_angle) } else { None });
        assert!((half.unwrap() + 0.5f64.det_atan()).abs() < 1e-12);
    }

    /// The body made about +Z, its Z axis turned to the unit `axis` and its origin moved to
    /// `along` mm out along it.
    #[allow(clippy::unwrap_used)] // test fixture
    fn turned(body: &Brep, axis: [f64; 3], along: f64) -> Brep {
        let z = Vec3::from(axis);
        let x = z.cross(Vec3::new(0.0, 0.0, 1.0));
        let x = x * (1.0 / x.len());
        let y = z.cross(x);
        let [x, y, o] = [x, y, z * along].map(|v| [v.x, v.y, v.z]);
        let column = |v: [f64; 3], w: f64| [v[0], v[1], v[2], w];
        body.transformed(&[column(x, 0.0), column(y, 0.0), column(axis, 0.0), column(o, 1.0)]).unwrap()
    }

    /// Unit directions along no axis of the coordinates.
    const LEANING: [[f64; 3]; 4] = [
        [-0.7658445824936209, 0.04838791220892316, 0.6412025307320871],
        [2.0 / 7.0, 3.0 / 7.0, 6.0 / 7.0],
        [-6.0 / 11.0, 2.0 / 11.0, 9.0 / 11.0],
        [0.36, 0.48, 0.8],
    ];

    /// A straight edge's record keeps the edge's direction however long the edge and however far
    /// from the origin it runs: the seam of a leaning cylinder lies on the cylinder at both its
    /// ends, `radius` from the axis, on one of 50 mm and on one of 100 m. A second point 1 mm from
    /// the first gave a direction off by the rounding of coordinates of 70 m, and a far end of the
    /// seam between 1e-9 and 1e-6 mm off the cylinder. The small one keeps its point 1 mm on.
    #[test]
    fn a_long_far_line_keeps_its_direction_in_the_record() {
        for axis in LEANING {
            for (radius, height) in [(5.0, 50.0), (5000.0, 100_000.0)] {
                let body = turned(&Brep::make_cylinder([0.0; 3], radius, height).unwrap(), axis, 4000.0 - height);
                let record = body.to_native().unwrap();
                let seam = record.edges.iter().find(|e| matches!(e.curve, b::Curve::Line { .. })).unwrap();
                let b::Curve::Line { start, end } = seam.curve else { panic!("{:?}", seam.curve) };
                let step = Vec3::from(end).dist(Vec3::from(start));
                assert!(((seam.interval[1] - seam.interval[0]).abs() * step - height).abs() < 1e-9 * height, "{step} {:?}", seam.interval);
                if height < 100.0 {
                    assert!((step - 1.0).abs() < 1e-12, "{step}");
                }
                let line = solidcore_ops::eval_curve::ExactCurve::read(&seam.curve).unwrap();
                let z = Vec3::from(axis);
                for (t, v) in seam.interval.into_iter().zip(seam.vertices) {
                    let p = line.point(t).unwrap();
                    let off = (p - z * p.dot(z)).len() - radius;
                    assert!(off.abs() < 3e-9, "{axis:?} {height}: {off:e}");
                    assert!(p.dist(Vec3::from(record.vertices[v as usize].point)) < 3e-9);
                }
                // Read back and written again, the record is the same line.
                let again = Brep::from_record(&record, true).unwrap().to_native().unwrap();
                assert!(again.edges.iter().any(|e| e.curve == seam.curve && e.interval == seam.interval), "{axis:?} {height}");
            }
        }
    }

    /// A hole of radius 2.5 m down the middle of a leaning disc of radius 10 m and height 2 m, its
    /// cutter running 50 m on past the disc as a through hole's does, both read from their records:
    /// pi (R^2 - r^2) h is left. The cutter's seam left the disc a hair beside the wall's seam, and
    /// the check refused the result.
    #[test]
    fn a_long_cutter_leaves_a_large_leaning_disc_its_volume() {
        let (big, small, height) = (10_000.0, 2500.0, 2000.0);
        let want = PI * (big * big - small * small) * height;
        for axis in LEANING {
            let read = |b: Brep| Brep::from_record(&b.to_native().unwrap(), true).unwrap();
            let disc = read(turned(&Brep::make_cylinder([0.0; 3], big, height).unwrap(), axis, 0.0));
            let tool = read(turned(&Brep::make_cylinder([0.0; 3], small, 50_000.0).unwrap(), axis, height + 1.0 - 50_000.0));
            let cut = disc.boolean(&tool, crate::BooleanOp::Subtract).unwrap().unwrap();
            let check = cut.check(CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{axis:?}: {check}");
            let got = cut.mass_properties(MEASURE_ACCURACY).unwrap().volume;
            assert!((got - want).abs() < 1e-7 * want, "{axis:?}: {got} for {want}");
        }
    }

    /// A cone whose half angle is within rounding of zero (a52's thread bosses: 1e-13) is exported as
    /// a cylinder; as a cone the portable record's validation refuses it.
    #[test]
    fn a_cone_of_rounding_angle_is_exported_as_a_cylinder() {
        let near = Brep::make_cone([0.0; 3], 4.0, 4.0 - 1e-12, 10.0).unwrap().to_native().unwrap();
        assert!(near.faces.iter().any(|f| matches!(f.surface, b::Surface::Cylinder { .. })));
        assert!(!near.faces.iter().any(|f| matches!(f.surface, b::Surface::Cone { .. })));
        solidcore_ops::record_check::validate(&near).unwrap();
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
        let r = block.boolean(&hole, crate::BooleanOp::Subtract).unwrap().unwrap();
        assert!(!r.is_manifold_solid().unwrap(), "SMLib keeps the touching boundary as one non-manifold shell");
        let (record, order) = r.to_native_ordered().unwrap();
        let [f, e, v] = r.counts().unwrap();
        assert_eq!((record.faces.len(), record.edges.len(), record.vertices.len()), (f, e + 1, v));
        assert_eq!((record.shells.len(), record.regions.len()), (1, 2));
        assert!(record.edges.iter().all(|e| e.uses.len() == 2));
        solidcore_ops::record_check::agreement(&record).unwrap();
        let on_line = |e: &b::Edge| {
            e.vertices.iter().all(|v| {
                let p = record.vertices[*v as usize].point;
                p[0].abs() < 1e-9 && (p[1] - 14.5).abs() < 1e-9
            })
        };
        // On the curve the interval is on (a circle's NURBS form).
        let middle =
            |e: &b::Edge| solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).unwrap().point(0.5 * (e.interval[0] + e.interval[1])).unwrap();
        let copies: Vec<&b::Edge> = record.edges.iter().filter(|e| on_line(e)).collect();
        assert_eq!(copies.len(), 2);
        for copy in copies {
            // Each face's other edges lie on one side of y = 14.5: the same side for both faces.
            let sides: Vec<f64> = copy
                .uses
                .iter()
                .map(|u| {
                    let b::Loop::Edges { edges } = &record.faces[u.face as usize].loops[u.r#loop as usize] else { panic!("vertex loop") };
                    let others: Vec<f64> =
                        edges.iter().map(|o| &record.edges[o.edge as usize]).filter(|o| !on_line(o)).map(|o| middle(o).y - 14.5).collect();
                    others.iter().sum::<f64>() / others.len() as f64
                })
                .collect();
            assert!(sides[0] * sides[1] > 0.0, "the copy joins faces on opposite sides of the line: {sides:?}");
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
        let r = block.boolean(&hole, crate::BooleanOp::Subtract).unwrap().unwrap();
        let (record, _) = r.to_native_ordered().unwrap();
        assert!(record.edges.iter().all(|e| e.uses.len() == 2));
        solidcore_ops::record_check::agreement(&record).unwrap();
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
                let faces: Vec<&b::Face> = e.uses.iter().map(|u| &record.faces[u.face as usize]).collect();
                let side = |f: &b::Face| matches!(f.surface, b::Surface::Plane { .. });
                (faces.iter().all(|f| side(f)), e.uses[0].face == e.uses[1].face)
            })
            .collect();
        assert!(kinds.contains(&(true, true)), "one copy is the side's crack: {kinds:?}");
        assert!(kinds.contains(&(false, false)), "the other joins the hole's halves: {kinds:?}");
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
        use crate::sweeps::Curve;
        let block = Brep::make_box([0.0; 3], [100.0, 60.0, 30.0]).unwrap();
        let rect = |pts: [[f64; 3]; 4]| -> Vec<Curve> { (0..4).map(|i| Curve::Line { start: pts[i], end: pts[(i + 1) % 4] }).collect() };
        let pad = rect([[2.0, 2.0, 11.0], [12.0, 2.0, 11.0], [12.0, 12.0, 11.0], [2.0, 12.0, 11.0]]);
        let top = rect([[0.0, 0.0, 20.0], [100.0, 0.0, 20.0], [100.0, 60.0, 20.0], [0.0, 60.0, 20.0]]);
        let tool = Brep::loft(&[pad, top], 1, true).unwrap();
        let r = block.boolean(&tool, crate::BooleanOp::Subtract).unwrap().unwrap();
        assert!(r.check(CheckLevel::All).unwrap().is_valid());
        let arrays = r.arrays().unwrap();
        let types = arrays.ints.get(&crate::flat::REGION_TYPE).cloned().unwrap_or_default();
        assert_eq!(types.iter().skip(1).filter(|t| **t != 0).count(), 1, "SMLib keeps the pocket as a void: {types:?}");
        let record = r.to_native().unwrap();
        assert_eq!(record.shells.len(), 2);
        assert_eq!(record.regions.len(), 3);
        assert!(record.regions.iter().all(|g| !g.void));
        assert_eq!(record.regions[0].shells.len(), 2, "the infinite region lists both solids");
        solidcore_ops::record_check::agreement(&record).unwrap();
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
        let r = rounded.fillet_variable([27.5, 40.0, 20.0], 0.1, [0.0, 40.0, 20.0], 1, &[0.0, 0.0, 1.0, 1.0], &[1.0, 5.0]).unwrap();
        let arrays = r.arrays().unwrap();
        let kinds = arrays.ints.get(&EDGE_CURVE_TYPE).cloned().unwrap_or_default();
        let counts = arrays.ints.get(&EDGE_NURBS_VERTEX_COUNT).cloned().unwrap_or_default();
        let orders = arrays.ints.get(&EDGE_NURBS_ORDER).cloned().unwrap_or_default();
        let forms = arrays.ints.get(&EDGE_NURBS_FORM).cloned().unwrap_or_default();
        let knots = arrays.reals.get(&EDGE_NURBS_KNOTS).cloned().unwrap_or_default();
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
        solidcore_ops::record_check::validate(&record).unwrap();
        assert!(record.edges.iter().any(|x| x.interval[0] == first && x.interval[1] <= last), "an interval on the NURBS's first knot");
        assert!(
            native(&shifted(1e-3)).map(|(r, _)| solidcore_ops::record_check::validate(&r)).map_or(true, |v| v.is_err()),
            "a real overshoot is not moved"
        );
    }

    /// [`outer_area`] as it was: every edge of the body copied into a record for each face.
    #[allow(clippy::unwrap_used)] // test reference
    fn outer_area_copying_every_edge(face: &Face, edges: &[Edge], tolerance: f64) -> Res<f64> {
        let Some(Loop::Edges(outer)) = face.loops.first() else { return Ok(0.0) };
        let records: Vec<b::Edge> = edges
            .iter()
            .map(|e| b::Edge {
                nurbs: e.nurbs.clone().map(Into::into),
                curve: e.curve.clone(),
                interval: e.interval,
                vertices: e.vertices,
                tolerance,
                uses: Vec::new(),
            })
            .collect();
        let lookup = |e: u32| {
            let edge = records.get(e as usize)?;
            Some(EdgeGeometry { curve: edge.nurbs.as_deref().unwrap_or(&edge.curve), interval: edge.interval, tolerance: edge.tolerance })
        };
        let given = face.given.first().map(std::slice::from_ref).unwrap_or(&[]);
        let curves = pcurves(face.nurbs.as_ref().unwrap_or(&face.surface), face.domain, &[Loop::Edges(outer.clone())], given, lookup, tolerance)?;
        let mut pts: Vec<[f64; 2]> = Vec::new();
        for (pc, &(e, forward)) in curves.first().map(Vec::as_slice).unwrap_or(&[]).iter().zip(outer) {
            let [a, z] = edges.get(e as usize).unwrap().interval;
            let Some([lo, hi]) = pc.interval() else { continue };
            let mut run: Vec<[f64; 2]> = (0..=32)
                .filter_map(|i| solidcore_ops::pcurve::eval(pc, (if i == 32 { z } else { a + (z - a) * f64::from(i) / 32.0 }).clamp(lo, hi)))
                .collect();
            if !forward {
                run.reverse();
            }
            pts.extend(run);
        }
        let n = pts.len();
        Ok(0.5 * (0..n).map(|k| (pts[k], pts[(k + 1) % n])).map(|(p, q)| p[0] * q[1] - q[0] * p[1]).sum::<f64>())
    }

    /// A face's outer area reads only its own loop's edges, and is bit for bit what copying every
    /// edge of the body gave: the export's face turns, and so its records and numbering, are
    /// unchanged. Each body's record faces are counter-clockwise by convention, so positive.
    #[test]
    fn a_faces_outer_area_reads_only_its_own_loop_and_is_unchanged() {
        let block = Brep::make_box([0.0; 3], [31.0, 29.0, 10.0]).unwrap();
        let hole = Brep::make_cylinder([12.0, 14.5, -1.0], 5.0, 12.0).unwrap();
        let rounded = Brep::make_box([0.0; 3], [60.0, 40.0, 20.0]).unwrap().fillet(&[[60.0, 40.0, 10.0]], 0.1, 5.0).unwrap();
        let mut bodies: Vec<(&str, Brep)> = primitives().into_iter().map(|(name, b, _)| (name, b)).collect();
        bodies.push(("box minus cylinder", block.boolean(&hole, crate::BooleanOp::Subtract).unwrap().unwrap()));
        bodies.push(("rounded box", rounded));
        for (name, body) in bodies {
            let record = body.to_native().unwrap_or_else(|e| panic!("{name}: {e}"));
            let edges: Vec<Edge> = record
                .edges
                .iter()
                .map(|e| Edge {
                    curve: e.curve.clone(),
                    nurbs: e.nurbs.clone().map(b::Shared::into_inner),
                    interval: e.interval,
                    vertices: e.vertices,
                    reversed: false,
                    trim_map: None,
                    grown: 0.0,
                })
                .collect();
            for (f, rf) in record.faces.iter().enumerate() {
                // Without SMLib's trims (the pcurve routine) and with the record's pcurves as them.
                for with_given in [false, true] {
                    let loops: Vec<Loop> = rf
                        .loops
                        .iter()
                        .map(|l| match l {
                            b::Loop::Edges { edges } => Loop::Edges(edges.iter().map(|u| (u.edge, u.forward)).collect()),
                            b::Loop::Vertex { vertex } => Loop::Vertex(*vertex),
                        })
                        .collect();
                    let given = rf
                        .loops
                        .iter()
                        .map(|l| match l {
                            b::Loop::Edges { edges } => edges.iter().map(|u| with_given.then(|| (*u.pcurve).clone())).collect(),
                            b::Loop::Vertex { .. } => Vec::new(),
                        })
                        .collect();
                    let records = loops.iter().map(|_| Vec::new()).collect();
                    let face = Face {
                        nurbs: rf.nurbs.clone().map(b::Shared::into_inner),
                        surface: rf.surface.clone(),
                        domain: rf.domain,
                        agrees: true,
                        loops,
                        records,
                        given,
                    };
                    let now = outer_area(&face, &edges, record.tolerance).unwrap_or_else(|e| panic!("{name}: face {f}: {e}"));
                    let before = outer_area_copying_every_edge(&face, &edges, record.tolerance).unwrap();
                    assert_eq!(now.to_bits(), before.to_bits(), "{name}: face {f}, trims given {with_given}: {now} != {before}");
                    assert!(now > 0.0, "{name}: face {f}, trims given {with_given}: area {now}");
                }
            }
        }
    }

    #[test]
    fn hostile_arrays_are_errors_never_panics() {
        let good = Brep::make_box([0.0; 3], [1.0, 2.0, 3.0]).unwrap().arrays().unwrap();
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
                f.reals.get_mut(&id).unwrap().iter_mut().for_each(|v| *v = x);
                let _ = native(&f);
            }
        }
    }
}

/// `mapped`: SMLib's UV trim moved onto the edge record's parameter (solidcraft#12365).
mod mapped_tests {
    use super::*;
    use cad_geom::det::DetMath;
    use solidcore_ops::pcurve::eval;
    use solidcore_record::brep::{Budget, check_curve2};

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
            assert!((p[0] - q[0]).abs() < 1e-9 && (p[1] - q[1]).abs() < 1e-9, "at {t}: {p:?} vs {q:?}");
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
            knots: vec![3.0, 3.0, 3.0, 3.0, 4.0, 5.0, 5.0, 5.0, 5.0, 5.0 + e, 5.0 + e, 5.0 + e, 5.0 + e],
            points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.5, 1.0], [5.0, 0.5], [5.0, 0.5], [5.0, 0.5], [5.0, 0.5], [5.0, 0.5]],
        };
        let out = mapped(&trim, true, [1.0, 0.0], [3.0, 5.0], &|_, _| false, &|_| true).unwrap();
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
            points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.5, 1.0], [5.0, 0.5], [5.0, 0.5], [5.0, 0.5], [5.0, 0.5]],
        };
        let want = b::Curve2::Spline {
            knots: vec![1.0, 1.0, 1.0, 1.0, 2.0, 3.0, 3.0, 3.0, 3.0],
            points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.5, 1.0], [5.0, 0.5]],
        };
        let out = mapped(&trim, true, [1.0, 0.0], [1.0, 3.0], &|_, _| false, &|_| true).unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some([1.0, 3.0]));
        same_curve_on(&out, &want, [1.0, 3.0]);
    }

    /// The same dead span on an edgeuse that runs against its edge, whose trim the arrays carry
    /// reversed by t ↦ −t (on [−5, −3], the dead span past its end at −3): `mapped` reverses it
    /// back first, so the dead span is at the start (`2.99999999997 x4, 3 x4`, a run a rounding
    /// before the edge's start), and the start-side drop runs. The dead span's control points are
    /// distinct here, so a drop at the wrong end would show.
    #[test]
    fn a_reversed_trim_with_a_dead_span_is_cut_at_the_edges_start() {
        let e = 3e-11;
        let trim = b::Curve2::Spline {
            knots: vec![-5.0, -5.0, -5.0, -5.0, -4.0, -3.0, -3.0, -3.0, -3.0, -3.0 + e, -3.0 + e, -3.0 + e, -3.0 + e],
            points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.5, 1.0], [5.0, 0.5], [6.0, 1.0], [7.0, 2.0], [8.0, 3.0], [9.0, 4.0]],
        };
        let out = mapped(&trim, false, [1.0, 0.0], [3.0, 5.0], &|_, _| false, &|_| true).unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some([3.0, 5.0]));
        let want = b::Curve2::Spline {
            knots: vec![3.0, 3.0, 3.0, 3.0, 4.0, 5.0, 5.0, 5.0, 5.0],
            points: vec![[5.0, 0.5], [3.5, 1.0], [2.0, -1.0], [1.0, 2.0], [0.0, 0.0]],
        };
        let b::Curve2::Spline { points, .. } = &out else { panic!("{out:?}") };
        assert_eq!(points, &vec![[5.0, 0.5], [3.5, 1.0], [2.0, -1.0], [1.0, 2.0], [0.0, 0.0]]);
        same_curve_on(&out, &want, [3.0, 5.0]);
    }

    /// A knot repeated past degree + 1 inside a trim, which the record refuses as "knot
    /// multiplicity": the control point with no support goes with it.
    #[test]
    fn a_trims_interior_knot_run_past_degree_plus_one_is_cut_to_it() {
        let trim = b::Curve2::Spline {
            knots: vec![3.0, 3.0, 4.0, 4.0, 4.0, 5.0, 5.0],
            points: vec![[0.0, 0.0], [1.0, 2.0], [9.0, 9.0], [2.0, -1.0], [3.0, 0.0]],
        };
        let want = b::Curve2::Spline { knots: vec![3.0, 3.0, 4.0, 4.0, 5.0, 5.0], points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.0, 0.0]] };
        let out = mapped(&trim, true, [1.0, 0.0], [3.0, 5.0], &|_, _| false, &|_| true).unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out, want);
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
        let line = |a: f64, b: f64| b::Curve2::Spline { knots: vec![a, a, b, b], points: vec![[a, 0.0], [b, 0.0]] };
        for (trim, edge) in [(line(0.0, t), [0.0, t]), (line(6.430814112910789e-12, end), [t, end])] {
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
            assert!(mapped(&line(0.0, z), true, [1.0, 0.0], [0.0, t], &|_, _| true, &|_| true).is_err(), "[0, {z}]");
        }
    }

    /// A 2e-5 edge at a parameter in the tens of thousands (the short side of a top face drafted
    /// down to 0.00002 wide on a block 60000 long): 1e-9 of the
    /// parameter, the remap's rounding, is 3e-5, wider than the edge's interval, and snapped both
    /// ends of its trim onto its start, an empty domain the record refuses. The rounding is at
    /// most a quarter of the interval: the trim maps onto its edge as a valid record, unchanged
    /// on it, whether its ends are the edge's or a rounding off them.
    #[test]
    fn a_short_edges_trim_at_a_large_parameter_keeps_its_span() {
        let (t0, t1) = (30000.0, 30000.00002);
        let line = |a: f64, b: f64| b::Curve2::Spline { knots: vec![a, a, b, b], points: vec![[0.0, 0.0], [1.0, 0.0]] };
        for trim in [line(t0, t1), line(t0 - 1e-11, t1 + 1e-11)] {
            let out = mapped(&trim, true, [1.0, 0.0], [t0, t1], &|_, _| false, &|_| true).unwrap();
            check_curve2(&out, &mut Budget::input()).unwrap();
            assert_eq!(out.interval(), Some([t0, t1]));
            for s in [t0, t1] {
                let (got, want) = (eval(&out, s).unwrap(), eval(&trim, s).unwrap());
                assert!((got[0] - want[0]).abs() <= 1e-6, "{out:?} at {s}");
            }
        }
    }

    /// The same short edge with a trim of two spans, its interior knot a fifth of the interval from
    /// its start: that knot is a span of the trim, not a rounding of the end, so it stays, and the
    /// trim maps onto the edge unchanged ([0, 0], [0, 1], [1, 0] at its start, knot and end).
    /// Snapped onto the start, the first span and its control point went, and the trim began at
    /// [0, 1].
    #[test]
    fn a_short_edges_interior_knot_at_a_large_parameter_keeps_its_span() {
        let (t0, t1) = (30000.0, 30000.00002);
        let m = t0 + 0.2 * (t1 - t0);
        let trim = b::Curve2::Spline { knots: vec![t0, t0, m, t1, t1], points: vec![[0.0, 0.0], [0.0, 1.0], [1.0, 0.0]] };
        let out = mapped(&trim, true, [1.0, 0.0], [t0, t1], &|_, _| false, &|_| true).unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some([t0, t1]));
        for (s, want) in [(t0, [0.0, 0.0]), (m, [0.0, 1.0]), (t1, [1.0, 0.0])] {
            let got = eval(&out, s).unwrap();
            assert!((got[0] - want[0]).abs() <= 1e-9 && (got[1] - want[1]).abs() <= 1e-9, "{out:?} at {s}: {got:?}");
        }
    }

    /// A short edge whose interval, 2e-9 of its parameter, is still wider than the remap's rounding
    /// (1e-9 of it): the trim maps as it did before the cap, which only binds where that rounding
    /// leaves the trim no domain. An interior knot 0.5e-9 of the parameter from the start is that
    /// start, its span dropped with its control point (the trim begins at [0, 1]), and a trim
    /// starting 0.4 of the interval before the edge, within the rounding, still maps onto it.
    #[test]
    fn a_short_edge_wider_than_the_rounding_maps_its_trim_as_before() {
        let (t0, t1) = (10000.0, 10000.00002);
        let m = t0 + 0.000005;
        let trim = b::Curve2::Spline { knots: vec![t0, t0, m, t1, t1], points: vec![[0.0, 0.0], [0.0, 1.0], [1.0, 0.0]] };
        let out = mapped(&trim, true, [1.0, 0.0], [t0, t1], &|_, _| false, &|_| true).unwrap();
        assert_eq!(out, b::Curve2::Spline { knots: vec![t0, t0, t1, t1], points: vec![[0.0, 1.0], [1.0, 0.0]] });
        let line = b::Curve2::Spline { knots: vec![t0 - 0.000008, t0 - 0.000008, t1, t1], points: vec![[0.0, 0.0], [1.0, 0.0]] };
        let out = mapped(&line, true, [1.0, 0.0], [t0, t1], &|_, _| false, &|_| true).unwrap();
        assert_eq!(out, b::Curve2::Spline { knots: vec![t0, t0, t1, t1], points: vec![[0.0, 0.0], [1.0, 0.0]] });
    }

    /// An edge on an interval of at most `SM_EFF_ZERO` (10⁻¹²) is below SMLib's knot resolution:
    /// SMLib's check takes its trim's end knots for one ("Bad Knot Count") and its mass properties
    /// find a trim of fewer than two knots. Such a trim is refused, its interval named, even when
    /// it lies exactly on the edge (a 1.283 nm edge on solidcraft#15065's Bézier, [0, 6.549e-15]);
    /// an interval just above the resolution maps.
    #[test]
    fn a_trim_on_an_interval_below_smlibs_knot_resolution_is_refused() {
        let line = |b: f64| b::Curve2::Spline { knots: vec![0.0, 0.0, b, b], points: vec![[0.0, 0.0], [b, 0.0]] };
        for t in [6.5490500023792094e-15, 1e-12] {
            let e = mapped(&line(t), true, [1.0, 0.0], [0.0, t], &|_, _| true, &|_| true).unwrap_err();
            let e = e.to_string();
            assert!(e.contains(&format!("its edge on [0, {t}]")) && e.contains("no longer than SMLib's knot resolution"), "{e}");
        }
        let out = mapped(&line(2e-12), true, [1.0, 0.0], [0.0, 2e-12], &|_, _| false, &|_| true).unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        // Each other refusal says which end is off, not the knot resolution.
        let e = mapped(&line(0.9), true, [1.0, 0.0], [0.0, 0.5], &|_, _| false, &|_| true).unwrap_err().to_string();
        assert!(e.contains("its end 0.4 from the edge's") && !e.contains("its start") && !e.contains("knot resolution"), "{e}");
    }

    /// An edge on a spline whose knots run from 5e-12 to 2.5e-4 (a file may write knots in
    /// metres), its start vertex projecting 4e-12 inside the curve's first knot (0.29 nm along
    /// it), and the trim of the use against it ending on that knot: one point of the edge, so the
    /// trim is the edge's. Reversing the trim about its domain took its start to
    /// (k + 2.5e-4) − 2.5e-4, 2e-20 below the knot and off the curve, so it was not found on the
    /// edge and the solid came in as no body. Reversed by t ↦ −t, it lands on the knot exactly.
    #[test]
    fn a_reversed_trim_starting_on_its_curves_first_knot_near_zero_is_the_edges() {
        let (k0, k1) = (5e-12, 2.5e-4);
        let edge = [k0 + 4e-12, k1];
        let curve = b::Curve::Spline {
            knots: vec![k0, k0, k0, k0, k1, k1, k1, k1],
            points: vec![[0.0, 0.0, 0.0], [6.0, 1.0, 0.0], [6.0, 9.0, 0.0], [0.0, 10.0, 0.0]],
        };
        assert!((k0 + edge[1]) - edge[1] < k0, "the rounding this case is about");
        let edge_eval = solidcore_ops::pcurve::EdgePointEval::new(&curve).unwrap();
        let on_edge = |s: f64, t: f64| match (edge_eval.point(s), edge_eval.point(t)) {
            (Some(p), Some(q)) => (0..3).map(|c| (p[c] - q[c]).det_powi(2)).sum::<f64>().sqrt() <= 2.5e-3,
            _ => false,
        };
        // The trim along the use (against the edge), as the arrays carry it (t ↦ −t): from the
        // edge's end to the curve's knot.
        let (a, z) = (k0, edge[1]);
        let trim = b::Curve2::Spline { knots: vec![-z, -z, -z, -z, -a, -a, -a, -a], points: vec![[3.0, 2.5], [2.0, 2.4], [1.0, 2.2], [0.0, 2.0]] };
        let out = mapped(&trim, false, [1.0, 0.0], edge, &on_edge, &|_| true).unwrap_or_else(|e| panic!("{e}"));
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some(edge));
        // Reversed: the use's end is the edge's start.
        assert_eq!(eval(&out, edge[0]), eval(&trim, -a));
        assert_eq!(eval(&out, edge[1]), eval(&trim, -z));
    }

    /// The trim of solidcraft#32173, which starts 4.235e-9 before its edge's spline: on a plane at
    /// unit speed, 4.235e-9 mm along the face, within the edge's 1e-6 mm, so it is the edge's.
    /// Asked of the edge's spline, which has no point there, it was refused. The same for the use
    /// against the edge (the trim reversed by t -> -t, its last end past the edge's start), and
    /// for an edge parameter mapped by 2t - 1. A trim moving 1e6 mm per unit there is 4.235e-3 mm
    /// off the edge's start, over the tolerance: still refused.
    #[test]
    fn an_imported_trim_overhanging_its_spline_domain_maps_to_its_edge() {
        let (a, t0, t1) = (3.9999999957650445, 4.0, 4.088763269888404);
        let plane = b::Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
        let line = |from: f64, to: f64, speed: f64| b::Curve2::Spline {
            knots: vec![from, from, to, to],
            points: vec![[speed * from.abs(), 0.0], [speed * to.abs(), 0.0]],
        };
        let run = |trim: &b::Curve2, same: bool, map: [f64; 2]| {
            let edge = [map[0] * t0 + map[1], map[0] * t1 + map[1]];
            let curve = b::Curve::Spline { knots: vec![edge[0], edge[0], edge[1], edge[1]], points: vec![[t0, 0.0, 0.0], [t1, 0.0, 0.0]] };
            let evaluator = solidcore_ops::pcurve::EdgePointEval::new(&curve).unwrap();
            assert!(evaluator.point(map[0] * a + map[1]).is_none(), "the edge has no point before its first knot");
            let on_edge = |_: f64, t: f64| overhang_within(trim, &plane, same, map, t == edge[0], t, 1e-6);
            let along = |c: &b::Curve2| along_edge(c, &plane, Some(&evaluator), edge, 1e-6);
            mapped(trim, same, map, edge, &on_edge, &along).map(|out| {
                check_curve2(&out, &mut Budget::input()).unwrap();
                assert_eq!(out.interval(), Some(edge));
                assert!(along(&out), "{out:?}");
            })
        };
        for map in [[1.0, 0.0], [2.0, -1.0]] {
            run(&line(a, t1, 1.0), true, map).unwrap_or_else(|e| panic!("{map:?}: {e}"));
            run(&line(-t1, -a, 1.0), false, map).unwrap_or_else(|e| panic!("{map:?}, reversed: {e}"));
        }
        let e = run(&line(a, t1, 1e6), true, [1.0, 0.0]).unwrap_err().to_string();
        assert!(e.contains("its start") && e.contains("not at one point of the edge within its tolerance"), "{e}");
    }

    /// Both ends coincide, but the quadratic's middle reaches y = 0.5.
    #[test]
    fn a_trim_overhang_that_leaves_and_returns_is_refused() {
        let a = 4.0 - 1.0 / 1_048_576.0;
        let plane = b::Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
        let trim = b::Curve2::Spline {
            knots: vec![a, a, a, 4.0, 4.0, 5.0, 5.0, 5.0],
            points: vec![[0.0, 0.0], [0.0, 1.0], [0.0, 0.0], [0.5, 0.0], [1.0, 0.0]],
        };
        assert!(!solidcore_ops::pcurve::trim_overhang_within(&trim, &plane, true, 4.0, 1e-6));
        let issue_trim = b::Curve2::Spline {
            knots: vec![3.9999999957650445, 3.9999999957650445, 4.088763269888404, 4.088763269888404],
            points: vec![[3.9999999957650445, 0.0], [4.088763269888404, 0.0]],
        };
        assert!(solidcore_ops::pcurve::trim_overhang_within(&issue_trim, &plane, true, 4.0, 1e-6));
    }

    /// A rim of a cylinder's NURBS form lies on the patch's last v knot and starts and ends on its
    /// u knots, so the box of an overhang there passes those knots by the interval arithmetic's
    /// rounding (solidcraft#32173): 4e-9 of a quarter turn of radius 5 is within 1e-6 mm. A trim
    /// whose control points run 1e-6 past the u knots is off the patch: still refused.
    #[test]
    fn a_trim_overhang_along_a_nurbs_face_boundary_is_within_its_edge() {
        let (w, g) = (std::f64::consts::FRAC_1_SQRT_2, 4e-9);
        let row = |x: f64, y: f64, w: f64| vec![[w * x, w * y, w, w], [w * x, w * y, w * 7.0, w]];
        let quarter = b::Surface::RationalSpline {
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![1.0, 1.0, 7.0, 7.0],
            homogeneous: vec![row(5.0, 0.0, 1.0), row(5.0, 5.0, w), row(0.0, 5.0, 1.0)],
        };
        let rim = |from: f64| b::Curve2::Spline { knots: vec![-g, -g, 1.0 + g, 1.0 + g], points: vec![[from, 7.0], [1.0, 7.0]] };
        for (first, at) in [(true, 0.0), (false, 1.0)] {
            assert!(solidcore_ops::pcurve::trim_overhang_within(&rim(0.0), &quarter, first, at, 1e-6), "first: {first}");
        }
        assert!(!solidcore_ops::pcurve::trim_overhang_within(&rim(-1e-6), &quarter, true, 0.0, 1e-6));
    }

    /// A trim already on its edge is left as it is.
    #[test]
    fn a_trim_on_its_edge_is_unchanged() {
        let out = mapped(&base(), true, [1.0, 0.0], [3.0, 5.0], &|_, _| false, &|_| true).unwrap();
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
        let corners = [[r, 0.0], [r, r], [0.0, r], [-r, r], [-r, 0.0], [-r, -r], [0.0, -r], [r, -r], [r, 0.0]];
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
        let edge_eval = solidcore_ops::pcurve::EdgePointEval::new(&circle).unwrap();
        let (p, q) = (edge_eval.point(1.0).unwrap(), edge_eval.point(end).unwrap());
        assert!(((p[0] - 0.0).abs() + (p[1] - r).abs()) < 1e-9, "{p:?}");
        let gap = (0..3).map(|c| (p[c] - q[c]).det_powi(2)).sum::<f64>().sqrt();
        assert!(gap > 1e-9 && gap < 1e-4, "{gap}");
        let tolerance = 1e-3;
        let on_edge = |s: f64, t: f64| match (edge_eval.point(s), edge_eval.point(t)) {
            (Some(p), Some(q)) => (0..3).map(|c| (p[c] - q[c]).det_powi(2)).sum::<f64>().sqrt() <= tolerance,
            _ => false,
        };
        // SMLib's trim of the quarter arc in the face's (u, v), on [0, 1].
        let trim = b::Curve2::Spline { knots: vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0], points: vec![[0.0, 0.0], [0.3, 0.1], [0.7, 0.2], [1.0, 0.4]] };
        let out = mapped(&trim, true, [1.0, 0.0], [0.0, end], &on_edge, &|_| true).unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some([0.0, end]));
        assert_eq!(eval(&out, end), eval(&trim, 1.0));
        // The same gap where the edge's points there are farther apart than its tolerance is
        // not the edge's end: the trim is refused, as one a quarter short would be.
        assert!(mapped(&trim, true, [1.0, 0.0], [0.0, end], &|_, _| false, &|_| true).is_err());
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
        let plane = b::Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
        let line = b::Curve::Line { start: [0.0; 3], end: [1.0, 0.0, 0.0] };
        let edge = [0.0, 0.5];
        let reach = 1e-6;
        let line_eval = solidcore_ops::pcurve::EdgePointEval::new(&line).unwrap();
        let along = |c: &b::Curve2| along_edge(c, &plane, Some(&line_eval), edge, reach);
        let unit = |to: f64| b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0, 0.0], [to, 0.0]] };
        // The edge's own unit trim: the plane's x runs 0 to 0.5 along it.
        let out = mapped(&unit(0.5), true, [1.0, 0.0], edge, &|_, _| false, &along).unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some(edge));
        assert_eq!(eval(&out, 0.5), Some([0.5, 0.0]));
        // A [0, 1] trim that reaches x = 1 over the same interval is the edge's at its ends only:
        // half way along, it is at x = 0.5 where the edge is at 0.25.
        let e = mapped(&unit(1.0), true, [1.0, 0.0], edge, &|_, _| false, &along).unwrap_err().to_string();
        assert!(e.contains("its end 0.5 from the edge's") && e.contains("more than a rounding"), "{e}");
        // The same trim on the same edge, off its face by a hair within the tolerance, is the edge's.
        let near = |c: &b::Curve2| along_edge(c, &plane, Some(&line_eval), edge, 1e-3);
        let hair = b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0, 0.0], [0.5 + 1e-4, 0.0]] };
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
            knots: vec![3.0, 3.0, 3.0, 3.0, 5.0 - 0.5 * g, 5.0 + g, 5.0 + g, 5.0 + g, 5.0 + g],
            points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.5, 1.0], [5.0, 0.5]],
        };
        let out = mapped(&trim, true, [1.0, 0.0], [3.0, 5.0], &|_, _| true, &|_| true).unwrap();
        check_curve2(&out, &mut Budget::input()).unwrap();
        assert_eq!(out.interval(), Some([3.0, 5.0]));
        let b::Curve2::Spline { knots, .. } = &out else { panic!("{out:?}") };
        assert!(knots.contains(&(5.0 - 0.5 * g)), "{knots:?}");
        for i in 0..=8 {
            let t = 3.0 + 2.0 * f64::from(i) / 8.0 * (1.0 - 1e-6);
            let (p, q) = (eval(&out, t).unwrap(), eval(&trim, t).unwrap());
            assert!((p[0] - q[0]).abs() < 1e-5 && (p[1] - q[1]).abs() < 1e-5, "at {t}: {p:?} vs {q:?}");
        }
    }
}

/// Compare the shared curve evaluators against the former independent de Boor reference.
/// Plain and rational splines cover degrees 1 to 3 and the maximum record degree (16),
/// endpoints and parameters outside the knot range. Degree 17 is refused for record edges.
/// The kernel uses basis-function sums, so compare coordinates to rounding rather than bits.
mod spline_point_tests {
    use super::*;
    use cad_geom::det::DetMath;

    fn reference<const D: usize>(knots: &[f64], pts: &[[f64; D]], t: f64, clamp: bool) -> Option<Vec<f64>> {
        let n = pts.len();
        let p = knots.len().checked_sub(n + 1)?;
        let t = if clamp { t.clamp(*knots.get(p)?, *knots.get(n)?) } else { t };
        if !clamp && !(*knots.get(p)? <= t && t <= *knots.get(n)?) {
            return None;
        }
        let mut s = p;
        while s + 1 < n && *knots.get(s + 1)? <= t {
            s += 1;
        }
        let mut d: Vec<[f64; D]> = (0..=p).map(|j| pts.get(s + j - p).copied()).collect::<Option<_>>()?;
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = s + j - p;
                let den = knots.get(i + p + 1 - r)? - knots.get(i)?;
                let a = if den == 0.0 { 0.0 } else { (t - knots.get(i)?) / den };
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
                assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 1e-12 * b.abs().max(1.0)), "p {p} t {t}: {got:?} vs {want:?}");
            }
            _ => assert_eq!(got, want, "p {p} t {t}"),
        }
    }

    #[test]
    fn spline_points_match_de_boor_on_copied_points() {
        for p in [1usize, 2, 3, 16, 17] {
            let n = p + 6;
            let k = knots(n, p);
            let p3: Vec<[f64; 3]> = (0..n).map(|i| [i as f64, (i as f64).det_sin(), (i as f64 * 0.7).det_cos()]).collect();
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
            let spline3 = b::Curve::Spline { knots: k.clone(), points: p3.clone() };
            let rational3 = b::Curve::RationalSpline { knots: k.clone(), homogeneous: h4.clone() };
            let spline2 = b::Curve2::Spline { knots: k.clone(), points: p2.clone() };
            let rational2 = b::Curve2::RationalSpline { knots: k.clone(), homogeneous: h3.clone() };
            let w3: Vec<[f64; 4]> = p3.iter().map(|q| [q[0], q[1], q[2], 1.0]).collect();
            let w2: Vec<[f64; 3]> = p2.iter().map(|q| [q[0], q[1], 1.0]).collect();
            let spline_eval = solidcore_ops::pcurve::EdgePointEval::new(&spline3);
            let rational_eval = solidcore_ops::pcurve::EdgePointEval::new(&rational3);
            if p > solidcore_record::brep::MAX_SPLINE_DEGREE {
                assert!(spline_eval.is_none() && rational_eval.is_none(), "unsupported record degree {p}");
            } else {
                assert!(spline_eval.is_some() && rational_eval.is_some(), "record degree {p}");
            }
            for i in -3..=33 {
                let t = f64::from(i) * 0.1;
                if let (Some(spline), Some(rational)) = (&spline_eval, &rational_eval) {
                    assert_same_point(spline.point(t).map(|q| q.to_vec()), reference(&k, &w3, t, false), p, t);
                    assert_same_point(rational.point(t).map(|q| q.to_vec()), reference(&k, &h4, t, false), p, t);
                }
                let clamped = t.clamp(0.0, 3.0);
                assert_same_point(solidcore_ops::pcurve::eval(&spline2, clamped).map(|q| q.to_vec()), reference(&k, &w2, t, true), p, t);
                assert_same_point(solidcore_ops::pcurve::eval(&rational2, clamped).map(|q| q.to_vec()), reference(&k, &h3, t, true), p, t);
            }
        }
    }
}

#[allow(clippy::unwrap_used, clippy::indexing_slicing)] // test fixtures
mod long_spline_tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// A clamped cubic spline through `m` samples of a helix over `[t0, t1]`, as a chain of cubic
    /// Beziers (knots of multiplicity 3), the way a fine trace is held.
    fn helix_chain(m: usize, [t0, t1]: [f64; 2]) -> b::Curve {
        let w = 6.0 * std::f64::consts::PI;
        let at = |t: f64| {
            let u = (t - t0) / (t1 - t0);
            (
                [3.0 * (w * u).det_cos(), 3.0 * (w * u).det_sin(), 20.0 * u],
                [-3.0 * w * (w * u).det_sin() / (t1 - t0), 3.0 * w * (w * u).det_cos() / (t1 - t0), 20.0 / (t1 - t0)],
            )
        };
        let h = (t1 - t0) / (m - 1) as f64;
        let mut knots = vec![t0; 4];
        let mut points = Vec::new();
        for k in 0..m - 1 {
            let (a, z) = (t0 + k as f64 * h, t0 + (k + 1) as f64 * h);
            let ((p0, d0), (p1, d1)) = (at(a), at(z));
            if k == 0 {
                points.push(p0);
            }
            points.push([0, 1, 2].map(|c| p0[c] + d0[c] * h / 3.0));
            points.push([0, 1, 2].map(|c| p1[c] - d1[c] * h / 3.0));
            points.push(p1);
            if k + 1 < m - 1 {
                knots.extend([z; 3]);
            }
        }
        knots.extend([t1; 4]);
        b::Curve::Spline { knots, points }
    }

    fn count(c: &b::Curve) -> usize {
        match c {
            b::Curve::Spline { points, .. } => points.len(),
            b::Curve::RationalSpline { homogeneous, .. } => homogeneous.len(),
            _ => 0,
        }
    }

    /// (Upstream now evaluates through the cached EdgePointEval; this independent de Boor oracle stays for these tests.) An edge curve's point at `t` within its domain: a line's, or a spline's (de Boor on the
    /// homogeneous coefficients); none for other kinds, or outside the domain.
    fn point3(c: &b::Curve, t: f64) -> Option<[f64; 3]> {
        // the homogeneous control point `i`, read in place: a copy of all of them per point was
        // most of an export's cost on a long curve
        let (knots, n, at): (&[f64], usize, &dyn Fn(usize) -> Option<[f64; 4]>) = match c {
            b::Curve::Line { start, end } => return Some([0, 1, 2].map(|k| start[k] + t * (end[k] - start[k]))),
            b::Curve::Spline { knots, points } => (knots, points.len(), &|i| points.get(i).map(|p| [p[0], p[1], p[2], 1.0])),
            b::Curve::RationalSpline { knots, homogeneous } => (knots, homogeneous.len(), &|i| homogeneous.get(i).copied()),
            _ => return None,
        };
        let p = knots.len().checked_sub(n + 1)?;
        if !(*knots.get(p)? <= t && t <= *knots.get(n)?) {
            return None;
        }
        let mut s = p;
        while s + 1 < n && *knots.get(s + 1)? <= t {
            s += 1;
        }
        // de Boor's points, on the stack for the degrees records hold
        let mut stack = [[0.0; 4]; 16];
        let mut heap: Vec<[f64; 4]>;
        let d: &mut [[f64; 4]] = if p < stack.len() {
            let d = stack.get_mut(..=p)?;
            for (j, x) in d.iter_mut().enumerate() {
                *x = at(s + j - p)?;
            }
            d
        } else {
            heap = (0..=p).map(|j| at(s + j - p)).collect::<Option<Vec<_>>>()?;
            &mut heap
        };
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = s + j - p;
                let den = knots.get(i + p + 1 - r)? - knots.get(i)?;
                let a = if den == 0.0 { 0.0 } else { (t - knots.get(i)?) / den };
                let (lo, hi) = (*d.get(j - 1)?, *d.get(j)?);
                *d.get_mut(j)? = [0, 1, 2, 3].map(|c| (1.0 - a) * lo[c] + a * hi[c]);
            }
        }
        let q = d.get(p)?;
        (q[3] != 0.0).then(|| [q[0] / q[3], q[1] / q[3], q[2] / q[3]])
    }
    fn point(c: &b::Curve, t: f64) -> [f64; 3] {
        point3(c, t).unwrap()
    }

    fn gap(a: &b::Curve, z: &b::Curve, [t0, t1]: [f64; 2]) -> f64 {
        (0..=2000)
            .map(|i| {
                let t = t0 + (t1 - t0) * f64::from(i) / 2000.0;
                let (p, q) = (point(a, t), point(z, t));
                (0..3).map(|c| (p[c] - q[c]).det_powi(2)).sum::<f64>().sqrt()
            })
            .fold(0.0, f64::max)
    }

    /// A trace of 4201 points comes down to the record's 4096, within the budget it is given, by the
    /// bound solidcore proves; the bound is what an edge's tolerance grows by.
    #[test]
    fn a_trace_over_the_cap_comes_down_to_it_within_its_budget() {
        let curve = helix_chain(1401, [0.0, 1.0]);
        assert_eq!(count(&curve), 4201);
        let budget = 2e-3;
        let r = long_spline::within_cap(curve.clone(), None, [0.0, 1.0], budget).unwrap();
        assert!(count(&r.curve) <= long_spline::MAX_POINTS && r.nurbs.is_none());
        assert!(r.bound > 0.0 && r.bound <= budget, "bound {} budget {budget}", r.bound);
        assert!(gap(&curve, &r.curve, [0.0, 1.0]) <= r.bound);
        assert!(b::check_curve(&r.curve, &mut b::Budget::input()).is_ok());
    }

    /// An edge on a strict part of its spline's knots keeps the points at the ends of that part, so
    /// they stay within the vertices' tolerance.
    #[test]
    fn the_ends_of_a_trimmed_edge_do_not_move() {
        let curve = helix_chain(1401, [-0.2, 1.2]);
        let r = long_spline::within_cap(curve.clone(), None, [0.0, 1.0], 4e-3).unwrap();
        assert!(count(&r.curve) <= long_spline::MAX_POINTS);
        for t in [-0.2, 0.0, 1.0, 1.2] {
            let (p, q) = (point(&curve, t), point(&r.curve, t));
            let moved = (0..3).map(|c| (p[c] - q[c]).det_powi(2)).sum::<f64>().sqrt();
            assert!(moved < 1e-11, "at {t}: {moved}");
        }
    }

    /// A budget that is not a usable number is refused, at once.
    #[test]
    fn a_budget_that_is_not_a_usable_number_is_refused() {
        let curve = helix_chain(1401, [0.0, 1.0]);
        for budget in [f64::NAN, f64::INFINITY, 0.0, -1.0, 1e-322] {
            assert!(long_spline::within_cap(curve.clone(), None, [0.0, 1.0], budget).is_err(), "{budget}");
        }
    }

    /// A trace that cannot come down to the cap within its budget is kept as it is, its tolerance
    /// not grown: the record holds it. Half of what the cap would take is such a budget, and so is
    /// one next to nothing.
    #[test]
    fn a_trace_that_cannot_be_reduced_within_its_budget_is_kept() {
        let curve = helix_chain(1401, [0.0, 1.0]);
        let needed = long_spline::within_cap(curve.clone(), None, [0.0, 1.0], 2e-3).unwrap().bound;
        assert!(needed > 0.0, "{needed}");
        for budget in [needed / 2.0, 1e-300] {
            let r = long_spline::within_cap(curve.clone(), None, [0.0, 1.0], budget).unwrap();
            assert_eq!((&r.curve, r.nurbs.as_ref(), r.bound), (&curve, None, 0.0), "{budget}");
            assert!(b::check_curve(&r.curve, &mut b::Budget::input()).is_ok());
        }
    }

    /// Past the record's own cap (131,072 points; 43,692 pieces make 131,077) such a trace is
    /// refused, with how far the curve that reaches the cap is from it: a distance past the budget.
    #[test]
    fn a_trace_past_the_records_cap_is_refused_with_the_distance_it_would_take() {
        let curve = helix_chain(43_693, [0.0, 1.0]);
        assert!(count(&curve) > b::MAX_SPLINE_CONTROLS);
        let budget = 1e-300;
        let e = long_spline::within_cap(curve, None, [0.0, 1.0], budget).err().unwrap().to_string();
        assert!(e.contains("cannot be reduced") && e.contains(&format!("the {} the record holds", b::MAX_SPLINE_CONTROLS)), "{e}");
        let said: f64 = e.rsplit(' ').next().map(|w| w.trim_end_matches(')')).and_then(|w| w.parse().ok()).unwrap();
        assert!(said > budget, "{e}");
    }

    /// A corner of the trace is kept, and a trace within the cap is left as it is.
    #[test]
    fn a_trace_within_the_cap_is_left_alone() {
        let curve = helix_chain(100, [0.0, 1.0]);
        let r = long_spline::within_cap(curve.clone(), None, [0.0, 1.0], 1e-3).unwrap();
        assert_eq!((r.curve, r.bound), (curve, 0.0));
        // exactly at the cap is left alone too, and one point over it is brought down to it: the
        // kernel's reduction is what tells the two apart
        let at_cap = helix_chain((long_spline::MAX_POINTS - 1) / 3 + 1, [0.0, 1.0]);
        assert_eq!(count(&at_cap), long_spline::MAX_POINTS);
        let r = long_spline::within_cap(at_cap.clone(), None, [0.0, 1.0], 1e-3).unwrap();
        assert_eq!((r.curve, r.bound), (at_cap.clone(), 0.0));
        // a knot put in the middle of the first piece (Boehm's insertion: each of its three new
        // points halfway between two neighbours): the same curve, one point over the cap
        let (knots, points) = match &at_cap {
            b::Curve::Spline { knots, points } => (knots.clone(), points.clone()),
            _ => (Vec::new(), Vec::new()),
        };
        assert!(points.len() > 4, "a chain is a spline");
        let mid = |p: [f64; 3], q: [f64; 3]| [0, 1, 2].map(|c| (p[c] + q[c]) / 2.0);
        let mut over_points = vec![points[0], mid(points[0], points[1]), mid(points[1], points[2]), mid(points[2], points[3])];
        over_points.extend_from_slice(&points[3..]);
        let mut over_knots = knots[..4].to_vec();
        over_knots.push((knots[3] + knots[4]) / 2.0);
        over_knots.extend_from_slice(&knots[4..]);
        let over = b::Curve::Spline { knots: over_knots, points: over_points };
        assert_eq!(count(&over), long_spline::MAX_POINTS + 1);
        let r = long_spline::within_cap(over.clone(), None, [0.0, 1.0], 1e-3).unwrap();
        assert_eq!(count(&r.curve), long_spline::MAX_POINTS);
        assert!(r.bound <= 1e-3 && gap(&over, &r.curve, [0.0, 1.0]) <= r.bound);
    }

    /// Under the cap nothing is reduced or changed, whatever the curve: a rational spline (a
    /// weighted, quarter-circle-like arc) and an unclamped periodic-style spline go through with
    /// the same points, weights and knots, and no growth of the edge's tolerance.
    #[test]
    fn a_rational_or_unclamped_spline_under_the_cap_is_left_alone() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let rational = b::Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![[2.0, 0.0, 1.0, 1.0], [2.0 * w, 2.0 * w, w, w], [0.0, 2.0, 0.0, 1.0]],
        };
        let unclamped = b::Curve::Spline {
            knots: (0..9).map(|i| f64::from(i) * 0.5).collect(),
            points: (0..5).map(|i| [f64::from(i), f64::from(i * i) * 0.1, 1.0]).collect(),
        };
        for curve in [rational, unclamped] {
            let r = long_spline::within_cap(curve.clone(), Some(curve.clone()), [0.0, 1.0], 1e-3).unwrap();
            assert_eq!((&r.curve, r.nurbs.as_ref(), r.bound), (&curve, Some(&curve), 0.0));
        }
    }

    /// A rational spline between 4096 and the record's own cap (`b::MAX_SPLINE_CONTROLS`) is kept
    /// untouched without growing the edge's tolerance (#28105).
    #[test]
    fn a_rational_spline_within_the_record_cap_is_kept() {
        let circle = b::Curve::Circle { frame: b::Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 5.0 };
        for n in [5_185, b::MAX_SPLINE_CONTROLS] {
            let rational = b::Curve::RationalSpline {
                knots: [vec![0.0; 2], (1..n - 1).map(|i| i as f64).collect(), vec![n as f64 - 1.0; 2]].concat(),
                homogeneous: (0..n).map(|i| [i as f64, 0.0, 0.0, if i % 2 == 0 { 1.0 } else { 1.2 }]).collect(),
            };
            let r = long_spline::within_cap(rational.clone(), None, [0.0, (n - 1) as f64], 1e-3).unwrap();
            assert_eq!((&r.curve, r.nurbs.as_ref(), r.bound), (&rational, None, 0.0));
            assert!(b::check_curve(&r.curve, &mut b::Budget::input()).is_ok());

            let r = long_spline::within_cap(circle.clone(), Some(rational.clone()), [0.0, (n - 1) as f64], 1e-3).unwrap();
            assert_eq!((&r.curve, r.nurbs.as_ref(), r.bound), (&circle, Some(&rational), 0.0));
        }
    }

    /// A rational spline over the record's cap still gets a refusal that says why and names the
    /// record's size limit (the record's own check refused it before, as "spline degree or size").
    #[test]
    fn a_rational_spline_over_the_cap_names_the_size_limit_and_rational() {
        let n = b::MAX_SPLINE_CONTROLS + 1;
        let rational = b::Curve::RationalSpline {
            knots: [vec![0.0; 2], (1..n - 1).map(|i| i as f64).collect(), vec![n as f64 - 1.0; 2]].concat(),
            homogeneous: (0..n).map(|i| [i as f64, 0.0, 0.0, 1.0]).collect(),
        };
        let e = long_spline::within_cap(rational, None, [0.0, 1.0], 1e-3).err().unwrap();
        let text = e.to_string();
        assert!(matches!(e, ExportError::Unsupported(_)), "{text}");
        assert!(
            text.contains("rational") && text.contains(&format!("{n} control points")) && text.contains(&b::MAX_SPLINE_CONTROLS.to_string()),
            "{text}"
        );
    }

    /// A rational spline over the record's cap is refused with the reason, whether it is the edge's
    /// curve or the NURBS form of its circle or ellipse: not left for the record's check to fail it.
    #[test]
    fn a_rational_spline_over_the_cap_is_refused_with_its_reason() {
        let n = b::MAX_SPLINE_CONTROLS + 5;
        let rational = b::Curve::RationalSpline {
            knots: [vec![0.0; 2], (1..n - 1).map(|i| i as f64).collect(), vec![n as f64 - 1.0; 2]].concat(),
            homogeneous: (0..n).map(|i| [i as f64, 0.0, 0.0, 1.0]).collect(),
        };
        let circle = b::Curve::Circle { frame: b::Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 5.0 };
        for (curve, nurbs) in [(rational.clone(), None), (circle.clone(), Some(rational.clone()))] {
            let e = long_spline::within_cap(curve, nurbs, [0.0, 1.0], 1e-3).err().unwrap();
            assert!(matches!(e, ExportError::Unsupported(_)) && e.to_string().contains("rational"), "{e}");
        }
    }

    /// The NURBS form of a circle or ellipse over the cap is brought down with the edge's curve,
    /// and the edge's tolerance grows by the larger of the two bounds.
    #[test]
    fn the_nurbs_form_of_a_circle_over_the_cap_is_reduced_too() {
        let form = helix_chain(1401, [0.0, 1.0]);
        let circle = b::Curve::Circle { frame: b::Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 5.0 };
        let r = long_spline::within_cap(circle.clone(), Some(form.clone()), [0.0, 1.0], 2e-3).unwrap();
        assert_eq!(r.curve, circle);
        let reduced = r.nurbs.unwrap();
        assert!(count(&reduced) <= long_spline::MAX_POINTS);
        assert!(r.bound > 0.0 && gap(&form, &reduced, [0.0, 1.0]) <= r.bound);
    }

    /// An edge reduced to within a bound is carried past the face's tolerance by that bound: the
    /// outer loop's pcurves and the edge-lookup check accept what the edge's grown tolerance does.
    #[test]
    fn a_reduced_edge_is_checked_against_its_grown_tolerance_on_every_path() {
        // A square loop one hundredth above the plane z = 0, a degree-1 closed spline.
        let off = 0.008;
        let corners = [[0.0, 0.0, off], [1.0, 0.0, off], [1.0, 1.0, off], [0.0, 1.0, off], [0.0, 0.0, off]];
        let curve = b::Curve::Spline { knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0], points: corners.to_vec() };
        let plane = b::Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
        let face = Face {
            nurbs: None,
            surface: plane,
            domain: [[-10.0, 10.0], [-10.0, 10.0]],
            agrees: true,
            loops: vec![Loop::Edges(vec![(0, true)])],
            records: vec![vec![0]],
            given: vec![vec![None]],
        };
        let edge =
            |grown: f64| Edge { curve: curve.clone(), nurbs: None, interval: [0.0, 4.0], vertices: [0, 0], reversed: false, trim_map: None, grown };
        // 0.008 off the plane is past half of 0.01, within half of 0.02
        assert!(outer_pcurves(&face, &[(0, true)], &[edge(0.0)], 0.01).is_err());
        assert!(outer_pcurves(&face, &[(0, true)], &[edge(0.01)], 0.01).is_ok());
    }

    #[test]
    fn closed_all_void_sheet_union_exports_round_trips_and_stitches_to_solid() {
        use crate::sweeps::Curve;
        use crate::{CheckLevel, MEASURE_ACCURACY};
        let open_half_box = |x0: f64, x1: f64, open_min_x: bool| -> Brep {
            let quad = |pts: [[f64; 3]; 4]| -> Brep {
                let curves: Vec<Curve> = (0..4).map(|i| Curve::Line { start: pts[i], end: pts[(i + 1) % 4] }).collect();
                Brep::planar_faces(&curves).unwrap()
            };
            let (y0, y1, z0, z1) = (-5.0, 5.0, -5.0, 5.0);
            let mut faces = vec![
                quad([[x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [x1, y0, z0]]),
                quad([[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]]),
                quad([[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]]),
                quad([[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]]),
            ];
            if open_min_x {
                faces.push(quad([[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]]));
            } else {
                faces.push(quad([[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]]));
            }
            let refs: Vec<&Brep> = faces.iter().collect();
            Brep::union_all(&refs).unwrap()
        };

        let right = open_half_box(0.0, 5.0, true);
        let left = open_half_box(-5.0, 0.0, false);
        let joined = right.boolean(&left, crate::BooleanOp::Union).unwrap().unwrap();
        let record = joined.to_native().unwrap();
        assert_eq!(record.shells.len(), 1);
        assert_eq!(record.faces.len(), 6);
        assert_eq!(record.edges.len(), 12);
        assert_eq!(record.vertices.len(), 8);
        assert_eq!(record.regions.len(), 2);
        assert!(!record.regions[0].void && record.regions[1].void);
        assert!(record.material_regions().is_empty());

        let back = Brep::from_record(&record, true).unwrap();
        let back_rec = back.to_native().unwrap();
        assert_eq!(back_rec.regions, record.regions);
        assert_eq!(back_rec.shells, record.shells);
        assert_eq!(back_rec.faces.len(), 6);
        assert_eq!(back_rec.edges.len(), 12);
        assert_eq!(back_rec.vertices.len(), 8);
        assert!(back.check(CheckLevel::All).unwrap().is_valid());
        let sheet_mass = back.mass_properties(MEASURE_ACCURACY).unwrap();
        assert!((sheet_mass.area - 600.0).abs() < 1e-4, "area={}", sheet_mass.area);
        assert!(sheet_mass.volume.abs() < 1e-9, "volume={}", sheet_mass.volume);

        let (stitched, closed) = back.stitch(1e-6).unwrap();
        assert!(closed);
        let stitched_rec = stitched.to_native().unwrap();
        assert_eq!(stitched_rec.regions.len(), 2);
        assert!(!stitched_rec.regions[0].void && !stitched_rec.regions[1].void);
        let solid_mass = stitched.mass_properties(MEASURE_ACCURACY).unwrap();
        assert!((solid_mass.volume - 1000.0).abs() < 1e-4, "volume={}", solid_mass.volume);
        assert!((solid_mass.area - 600.0).abs() < 1e-4, "area={}", solid_mass.area);
    }
}

/// The marks of SMLib's faces go to the record's faces, sorted, and a face the record leaves out
/// (`usize::MAX` in the order) takes its mark with it (solidcraft#32957's review); an empty order
/// is the record's own.
#[test]
fn a_mark_of_a_face_the_record_leaves_out_is_dropped() {
    let own = vec![(0, 0.1), (1, 0.2), (3, 0.3), (9, 0.4)];
    let order = Order { faces: vec![2, usize::MAX, 1, 0], ..Order::default() };
    assert_eq!(in_record_order(own.clone(), &order), [(0, 0.3), (2, 0.1)]);
    assert_eq!(in_record_order(own.clone(), &Order::default()), own);
}
