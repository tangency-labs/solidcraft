use super::*;

/// Seeds on a motorcycle trace start at the spacing of the boundary it leaves and grow
/// geometrically to the spacing at its other end (here 0.1 to 1 over 5 mm).
#[test]
fn trace_seeds_grade_from_one_end_to_the_other() {
    let t = graded([0.0, 0.0], [5.0, 0.0], 0.1, 1.0, 10.0, [1.0, 1.0], &|_, _| true);
    let all: Vec<f64> = std::iter::once(0.0).chain(t.iter().copied()).chain(std::iter::once(1.0)).map(|f| f * 5.0).collect();
    let sizes: Vec<f64> = all.windows(2).map(|w| w[1] - w[0]).collect();
    assert!((sizes[0] - 0.1).abs() < 0.03, "first {}", sizes[0]);
    assert!((sizes[sizes.len() - 1] - 1.0).abs() < 0.3, "last {}", sizes[sizes.len() - 1]);
    assert!(sizes.windows(2).all(|w| w[1] >= w[0] - 1e-12), "growing: {sizes:?}");
    // Equal ends: even; a segment no longer than its spacing: no seeds.
    let even = graded([0.0, 0.0], [4.0, 0.0], 1.0, 1.0, 10.0, [1.0, 1.0], &|_, _| true);
    assert_eq!(even.len(), 3);
    assert!(graded([0.0, 0.0], [0.5, 0.0], 1.0, 1.0, 10.0, [1.0, 1.0], &|_, _| true).is_empty());
}

/// Graded seeds are the same bits on every target: the spacing ratio's powers `q^j` have a
/// run-time exponent. These are the bits on x86_64-unknown-linux-gnu; with `f64::powi` behind
/// `det::powi`, x86_64-pc-windows-msvc gives nine of the eleven one or two units in the last
/// place higher (`...66de`, `...a718`, `...ce62`, ...), and a chord-only mesh of the same body
/// then differs between the two.
#[test]
fn graded_seeds_are_the_same_bits_on_every_target() {
    let t = graded([0.0, 0.0], [5.0, 0.0], 0.1, 1.0, 10.0, [1.0, 1.0], &|_, _| true);
    let bits: Vec<u64> = t.iter().map(|f| f.to_bits()).collect();
    let want: [u64; 11] = [
        0x3f96_1cf8_94ac_39f2,
        0x3fa8_99d4_8bcc_66dd,
        0x3fb4_98a9_edfe_a717,
        0x3fbe_c241_824f_ce60,
        0x3fc5_9a9a_6599_9c0d,
        0x3fcd_3a9c_3571_b335,
        0x3fd3_48e8_d06d_3496,
        0x3fd9_0186_556a_240b,
        0x3fe0_01d6_d8f6_64b0,
        0x3fe4_4cc2_2806_69f5,
        0x3fe9_8eef_35ad_3d36,
    ];
    assert_eq!(bits, want, "{bits:#x?}");
}

/// Thinning keeps a grid within its cap whatever the rounding, both ends of each direction,
/// and never fewer than two lines a direction (a cap below four points takes four).
#[test]
fn thinned_grid_lines_stay_within_the_cap() {
    let lines = |n: usize| (0..n).map(|i| i as f64 / (n - 1) as f64).collect::<Vec<f64>>();
    for (nu, nv, cap) in [(1237, 122, 150_000), (8192, 3, 1000), (3, 8192, 10), (2, 2, 1), (5000, 5000, 4)] {
        let (mut us, mut vs) = (lines(nu), lines(nv));
        grid::thin(&mut us, &mut vs, cap);
        assert!(us.len() * vs.len() <= cap.max(4), "{nu}x{nv} to {cap}: {}x{}", us.len(), vs.len());
        assert!(us.len() >= 2 && vs.len() >= 2);
        assert!(us.first() == Some(&0.0) && us.last() == Some(&1.0) && vs.first() == Some(&0.0) && vs.last() == Some(&1.0));
    }
}

/// Boundary nodes at the very same (u, v) are one vertex to the triangulation: two holes that
/// touch at a vertex they share (a ring standing on a perforated plate, tangent to the holes
/// beside it) bound a face the triangles follow, though each hole has its own copy of the node.
#[test]
fn loops_touching_at_a_shared_vertex_bound_the_face() {
    let outer = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
    let left = [[1.0, 1.0], [1.0, 3.0], [2.0, 2.0]];
    let right = [[2.0, 2.0], [3.0, 3.0], [3.0, 1.0]];
    let uvs: Vec<[f64; 2]> = outer.iter().chain(&left).chain(&right).copied().collect();
    let fixed: Vec<Vec3> = uvs.iter().map(|q| Vec3::new(q[0], q[1], 0.0)).collect();
    let ranges = vec![0..4, 4..7, 7..10];
    let fill = cdt::Fill { seeds: &[], refine: None, shape: false, lenient: false, flat: None };
    let Some((_, triangles)) = cdt::triangulate(&uvs, &ranges, fill) else { panic!("triangulates") };
    assert!(closed_boundary(&ranges, &fixed, &uvs, &triangles), "the triangles follow both holes through their shared vertex");
}

/// The face [-1, 3] x [-1, 2] of the plane z = 0 less two round holes of radius 0.5 about
/// (0.5, 0.5) and (1.5, 0.5), which touch at (1, 0.5), a point inside both hole edges: copper
/// beside two round pads that touch, as `PCBCraft` meshes it. Each hole's edge is a closed circle
/// from its top, counter-clockwise, as the quadratic rational curve on nine control points (the
/// side midpoints of its box at weight 1, the corners at weight 1/sqrt 2), used clockwise by its
/// hole. `shift` moves the left circle's control point at the touch, (1, 0.5), along the tangent
/// there (+v): the curve passes through that point, so the edge moves there by `shift`.
fn circle_holes_touching(shift: f64) -> brep::Brep {
    let tol = 1e-5;
    let knots = vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0];
    let outer = [[-1.0, -1.0], [3.0, -1.0], [3.0, 2.0], [-1.0, 2.0]];
    let mut vertices: Vec<brep::Vertex> = outer.iter().map(|p| brep::Vertex { point: [p[0], p[1], 0.0], tolerance: tol }).collect();
    let mut edges = Vec::new();
    let mut sides = Vec::new();
    for (position, (a, b)) in (0u32..).zip(outer.iter().zip(outer.iter().cycle().skip(1))) {
        edges.push(brep::Edge {
            curve: Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] },
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [position, (position + 1) % 4],
            tolerance: tol,
            uses: vec![brep::EdgeUseRef { face: 0, r#loop: 0, position, upper: false }],
        });
        sides.push(brep::OrientedEdge { edge: position, forward: true, pcurve: brep::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![*a, *b] }.into() });
    }
    let mut loops = vec![Loop::Edges { edges: sides }];
    // Top, left, bottom, right, top again: the side midpoints in the circle's turning order.
    let dirs = [[0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [1.0, 0.0], [0.0, 1.0]];
    for (hole, (centre, moved)) in (1u32..).zip([([0.5, 0.5], shift), ([1.5, 0.5], 0.0)]) {
        let control: Vec<[f64; 3]> = (0..9)
            .map(|i| {
                let (p, q) = (dirs[i / 2], dirs[i.div_ceil(2)]);
                let w = if i % 2 == 0 { 1.0 } else { std::f64::consts::FRAC_1_SQRT_2 };
                let along = if i == 6 { moved } else { 0.0 };
                let (x, y) = if i % 2 == 0 { (p[0], p[1]) } else { (p[0] + q[0], p[1] + q[1]) };
                [(centre[0] + 0.5 * x) * w, (centre[1] + 0.5 * y + along) * w, w]
            })
            .collect();
        let vertex = u32::try_from(vertices.len()).unwrap();
        vertices.push(brep::Vertex { point: [centre[0], centre[1] + 0.5, 0.0], tolerance: tol });
        edges.push(brep::Edge {
            curve: Curve::Circle { frame: brep::Frame { origin: [centre[0], centre[1], 0.0], x_axis: [0.0, 1.0, 0.0], y_axis: [-1.0, 0.0, 0.0] }, radius: 0.5 },
            nurbs: Some(Curve::RationalSpline { knots: knots.clone(), homogeneous: control.iter().map(|c| [c[0], c[1], 0.0, c[2]]).collect() }.into()),
            interval: [0.0, 1.0],
            vertices: [vertex, vertex],
            tolerance: tol,
            uses: vec![brep::EdgeUseRef { face: 0, r#loop: hole, position: 0, upper: true }],
        });
        let edge = u32::try_from(edges.len() - 1).unwrap();
        loops.push(Loop::Edges { edges: vec![brep::OrientedEdge { edge, forward: false, pcurve: brep::Curve2::RationalSpline { knots: knots.clone(), homogeneous: control }.into() }] });
    }
    brep::Brep {
        version: brep::VERSION,
        tolerance: 2.0 * tol,
        regions: vec![brep::Region { shells: vec![0], void: false }],
        shells: vec![Shell::Faces { faces: vec![brep::OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
        faces: vec![brep::Face {
            surface: brep::Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] },
            nurbs: None,
            domain: [[-1.0, 3.0], [-1.0, 2.0]],
            loops,
        }],
        edges,
        vertices,
    }
}

/// Two round holes touching at one point inside both their edges bound a face the display mesh
/// follows, at `PCBCraft`'s chord (500 nm). Its area: the face's, 12 less the holes' 2 (pi / 4),
/// and no more above it than the chords cut off the holes. A hole's nodes lie on its circle, so
/// the mesh's hole is the polygon inside it, and each chord cuts off a cap no larger than its
/// arc's length times its sag, at most the chord tolerance: the mesh's area lies within
/// [12 - pi / 2, 12 - pi / 2 + 2 pi chord] (the holes' perimeters are pi each).
#[test]
fn circle_holes_touching_inside_their_edges_mesh() {
    assert_touching_holes_mesh(0.0);
}

/// [`circle_holes_touching`] at `shift` meshes at the display chord 500 nm, with nothing filled
/// leniently, and its area is within [`circle_holes_touching_inside_their_edges_mesh`]'s bounds.
fn assert_touching_holes_mesh(shift: f64) {
    let chord = 5e-4;
    let (p, stats) = plan(&circle_holes_touching(shift), &crate::MeshTolerance::display(chord), 1.0).unwrap();
    assert!(stats.lenient.is_empty() && stats.unmeshed.is_empty(), "shift {shift:e}: {stats:?}");
    let (mesh, refused) = p.evaluate();
    assert!(refused.is_empty(), "shift {shift:e}: {refused:?}");
    let area: f64 = mesh
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
            0.5 * ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs()
        })
        .sum();
    let face = 12.0 - std::f64::consts::FRAC_PI_2;
    assert!(area > face - 1e-12 && area < face + std::f64::consts::TAU * chord, "shift {shift:e}: area {area}, the face's {face}");
}

/// The face of [`circle_holes_touching_inside_their_edges_mesh`] with the left circle's control
/// point at the touch moved down the tangent there: by 3 * 2^-54 (to 0.49999999999999983, three
/// doubles below 0.5, where `PCBCraft`'s construction of the same face, its circles turned onto
/// the face's (u, v), leaves it), by 1e-12 and by 1e-9, and up by 1e-12. Either way the holes
/// still touch, well within the edges' 1e-5, and the face is the same within its tolerance: it
/// meshes as that test's does, the two circles' nodes there one point of the face
/// (tangency-labs/solidcraft#27250).
#[test]
fn circle_holes_touching_a_hair_off_the_same_point_mesh() {
    for shift in [0.75 * f64::EPSILON, 1e-12, 1e-9, -1e-12] {
        assert_touching_holes_mesh(-shift);
    }
}

/// [`circle_holes_touching`] at `shift` with a second face on its plane, beside it: the thin
/// lune between two circular arcs from (5, 0) to (7, 0), bulging up by 0.2 and by 0.2003. The
/// arcs part by 3e-4 at most, less than the chord tolerance 5e-4, so their sampled chords cross
/// and untangling splits them; they meet only at their ends, where they leave each other at an
/// angle, so the splitting parts them.
fn circle_holes_touching_and_a_lune(shift: f64) -> brep::Brep {
    let mut b = circle_holes_touching(shift);
    let tol = 1e-5;
    let first = u32::try_from(b.vertices.len()).unwrap();
    for x in [5.0, 7.0] {
        b.vertices.push(brep::Vertex { point: [x, 0.0, 0.0], tolerance: tol });
    }
    // One rational quadratic from (5, 0) to (7, 0) bulging up by `h`: its middle control point
    // where the end tangents meet, weighted by the cosine of the half angle.
    // `c` reparametrises it (the weights 1, w c, c^2 draw the same arc), so the two arcs' nodes
    // fall at different places and their chords cross.
    let arc = |h: f64, c: f64| {
        let r = (1.0 + h * h) / (2.0 * h);
        let half = det::asin(1.0 / r);
        let w = det::cos(half) * c;
        let control = vec![[5.0, 0.0, 1.0], [6.0 * w, det::tan(half) * w, w], [7.0 * c * c, 0.0, c * c]];
        let curve = Curve::Circle { frame: brep::Frame { origin: [6.0, h - r, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: r };
        (curve, control)
    };
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let face = u32::try_from(b.faces.len()).unwrap();
    let mut sides = Vec::new();
    // The lower arc forward (5 to 7), the upper one back: the lune on the loop's left.
    for (position, (h, c, forward)) in (0u32..).zip([(0.2, 1.0, true), (0.2003, 2.0, false)]) {
        let (curve, control) = arc(h, c);
        b.edges.push(brep::Edge {
            curve,
            nurbs: Some(Curve::RationalSpline { knots: knots.clone(), homogeneous: control.iter().map(|c| [c[0], c[1], 0.0, c[2]]).collect() }.into()),
            interval: [0.0, 1.0],
            vertices: [first, first + 1],
            tolerance: tol,
            uses: vec![brep::EdgeUseRef { face, r#loop: 0, position, upper: !forward }],
        });
        let edge = u32::try_from(b.edges.len() - 1).unwrap();
        sides.push(brep::OrientedEdge { edge, forward, pcurve: brep::Curve2::RationalSpline { knots: knots.clone(), homogeneous: control }.into() });
    }
    b.faces.push(brep::Face {
        surface: brep::Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] },
        nurbs: None,
        domain: [[5.0, 7.0], [0.0, 0.25]],
        loops: vec![Loop::Edges { edges: sides }],
    });
    if let Some(Shell::Faces { faces, .. }) = b.shells.first_mut() {
        faces.push(brep::OrientedFace { face, forward: true });
    }
    b
}

/// A round of untangling that makes two nodes one point (the touching holes, a hair apart)
/// splits nothing else that round; a face crossing itself elsewhere in the body (the lune
/// beside them) is split in the next round, not dropped from the untangling with its chords
/// still crossing: both faces mesh, with nothing filled leniently.
#[test]
fn a_weld_on_one_face_leaves_another_face_crossing_itself_to_be_split() {
    let (_, alone) = plan(&circle_holes_touching_and_a_lune(0.0), &crate::MeshTolerance::display(5e-4), 1.0).unwrap();
    assert!(alone.lenient.is_empty() && alone.unmeshed.is_empty(), "the lune untangles on its own: {alone:?}");
    let (p, stats) = plan(&circle_holes_touching_and_a_lune(-1e-9), &crate::MeshTolerance::display(5e-4), 1.0).unwrap();
    assert!(stats.lenient.is_empty() && stats.unmeshed.is_empty(), "{stats:?}");
    let (_, refused) = p.evaluate();
    assert!(refused.is_empty(), "{refused:?}");
}

/// A face meeting itself along a line (a hole's wall tangent inside the wall round it, cut from
/// the boss side's top rim down to the hole's bottom): its loop runs up the slit and back down
/// it, with the face on both sides. The iso-line grid's band beside the slit is the face on
/// either side of it, and the triangles follow the slit both ways and cover the whole square.
#[test]
fn a_slit_in_a_trimmed_face_has_the_face_on_both_sides() {
    // The square [0, 8] × [0, 4], its loop starting at the slit's tip (3, 1) up to the top, round
    // the square and back down the slit.
    let mut uvs: Vec<[f64; 2]> = (1..=4).map(|k| [3.0, k as f64]).collect();
    uvs.extend((0..3).rev().map(|k| [k as f64, 4.0]));
    uvs.extend((0..4).rev().map(|k| [0.0, k as f64]));
    uvs.extend((1..=8).map(|k| [k as f64, 0.0]));
    uvs.extend((1..=4).map(|k| [8.0, k as f64]));
    uvs.extend((3..8).rev().map(|k| [k as f64, 4.0]));
    uvs.extend((2..4).rev().map(|k| [3.0, k as f64]));
    let fixed: Vec<Vec3> = uvs.iter().map(|q| Vec3::new(q[0], q[1], 0.0)).collect();
    let ranges = [std::ops::Range { start: 0, end: uvs.len() }];
    let traces = motorcycle::traces(&uvs, &ranges, [1.0, 1.0], 0.0);
    let lines = |n: usize, top: f64| (0..=n).map(|k| top * k as f64 / n as f64).collect::<Vec<f64>>();
    let Some((extra, triangles)) = cutgrid::cut_grid(&uvs, &ranges, &lines(16, 8.0), &lines(8, 4.0), &traces, [1.0, 1.0]) else { panic!("meshes") };
    assert!(closed_boundary(&ranges, &fixed, &uvs, &triangles), "the triangles follow the slit both ways");
    let mut all = uvs.clone();
    all.extend(extra);
    let area: f64 = triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| all[i as usize]);
            0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]))
        })
        .sum();
    assert!((area - 32.0).abs() < 1e-12, "area {area}");
}

/// A doubly curved patch 40 mm across, and a loop on it in (u, v) whose right side folds back
/// past itself near the top: the last chord of the fold crosses the side, as a cusp or a sliver
/// whose sides sag across each other leaves a face's boundary.
fn a_face_crossing_itself() -> (EvalSurface, seam::Loop, size::Rules) {
    let mut ctrl = Vec::new();
    for j in 0..3 {
        for i in 0..3 {
            let bump = if i == 1 && j == 1 { 12.0 } else { 0.0 };
            ctrl.push([20.0 * f64::from(i), 20.0 * f64::from(j), bump, 1.0]);
        }
    }
    let s = EvalSurface::Nurbs {
        degree: [2, 2],
        knots: [vec![0., 0., 0., 1., 1., 1.], vec![0., 0., 0., 1., 1., 1.]],
        count: [3, 3],
        ctrl,
        closed: [false, false],
    };
    let corners = [[0.1, 0.1], [0.9, 0.1], [0.9, 0.7], [0.7, 0.95], [0.86, 0.8], [0.1, 0.9]];
    let mut uv: Vec<[f64; 2]> = Vec::new();
    for k in 0..corners.len() {
        let (a, b) = (corners[k], corners[(k + 1) % corners.len()]);
        for t in 0..8 {
            let f = f64::from(t) / 8.0;
            uv.push([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]);
        }
    }
    let pts: Vec<Vec3> = uv.iter().filter_map(|q| s.derivs(q[0], q[1]).map(crate::vec::k3).map(|(p, _, _)| p)).collect();
    assert_eq!(pts.len(), uv.len());
    (s, seam::Loop { uv, pts }, size::Rules::new(0.05, 40.0, None))
}

/// A curved face crossing itself in (u, v) is refused by every method; the lenient fill leaves
/// the crossing side out and plans the rest in (u, v), with points inside the face on its surface
/// (the GPU evaluates them there), not flat between boundary nodes.
#[test]
fn a_curved_face_crossing_itself_is_filled_on_its_surface() {
    let (s, l, rules) = a_face_crossing_itself();
    let size = size::face_size(&s, &uv::domain(&s), &rules);
    let loops = std::slice::from_ref(&l);
    let mut stats = PlanStats::default();
    assert!(plan_face(0, "spline", &poles::Face::new(s.clone(), 0.0), loops, &[], &rules, size, 0.0, &mut stats, Lenient::No, Purpose::Display).is_err());
    let Ok(Planned::Face(fp)) = plan_face(0, "spline", &poles::Face::new(s.clone(), 0.0), loops, &[], &rules, size, 0.0, &mut stats, Lenient::Yes, Purpose::Display) else { panic!("a lenient fill") };
    assert!(!fp.triangles.is_empty());
    assert!(fp.uv.len() > fp.fixed.len(), "{} points, {} on the boundary", fp.uv.len(), fp.fixed.len());
    // Each point inside the face on the surface where its parameters put it.
    let mesh = TessPlan { surfaces: vec![s.clone()], faces: vec![FacePlan { surface: Some(0), ..fp.clone() }], ..TessPlan::default() }.evaluate().0;
    for (q, p) in fp.uv.iter().zip(&mesh.positions).skip(fp.fixed.len()) {
        let Some((on, _, _)) = s.derivs(q[0], q[1]).map(crate::vec::k3) else { panic!("evaluates at {q:?}") };
        assert!(on.dist(solidcore_convert::vec3(*p)) < 1e-9, "{q:?}");
    }
}

/// The face filled leniently is named in the plan's stats with why the strict plan refused it, and
/// counted under no method: the display has no hole, and the defect is still reported.
#[test]
fn a_face_filled_leniently_is_named_in_the_stats() {
    let (s, l, rules) = a_face_crossing_itself();
    let size = size::face_size(&s, &uv::domain(&s), &rules);
    let Ok((Planned::Face(fp), stats)) = plan_or_fill(7, "spline", &poles::Face::new(s.clone(), 0.0), std::slice::from_ref(&l), &[], &rules, size, 0.0, None, Purpose::Display) else { panic!("filled leniently") };
    assert!(!fp.triangles.is_empty());
    assert_eq!((stats.planar, stats.structured, stats.delaunay), (0, 0, 0));
    let [lenient] = stats.lenient.as_slice() else { panic!("one lenient face: {:?}", stats.lenient) };
    assert_eq!(lenient.face, 7);
    assert!(lenient.reason.contains("face 7 (spline)"), "{}", lenient.reason);
}

/// A face whose boundary still crosses itself after untangling (two edges leaving a vertex
/// tangentially: their chords cross however often they are halved, as on one of Poppy
/// Humanoid's faces) is filled leniently straight away with that reason, and named: the body's
/// other faces are planned as usual instead of the whole body failing with it.
#[test]
fn a_face_untangling_cannot_resolve_is_filled_leniently_and_named() {
    let (s, l, rules) = a_face_crossing_itself();
    let size = size::face_size(&s, &uv::domain(&s), &rules);
    let why = "face 7 (spline): boundary crosses itself: edges [1, 2] run closer together than their chords can follow";
    let Ok((Planned::Face(fp), stats)) = plan_or_fill(7, "spline", &poles::Face::new(s.clone(), 0.0), std::slice::from_ref(&l), &[], &rules, size, 0.0, Some(why), Purpose::Display) else { panic!("filled leniently") };
    assert!(!fp.triangles.is_empty());
    let [lenient] = stats.lenient.as_slice() else { panic!("one lenient face: {:?}", stats.lenient) };
    assert_eq!(lenient.face, 7);
    assert!(lenient.reason.contains(why), "{}", lenient.reason);
}

/// A sheet whose section is an S (a cubic 30 long, 1.5 off its chord each way, its middle on the
/// chord), straight across, meshed as fans with one triangle flat on the chord across its middle
/// (A, B at the sides, C a hair above the chord a third along). The chord's middle lies on the
/// surface while the triangle's short sides sag: splitting those left a child with the chord and
/// its vertex nearer to it, without end (a loft side of a bike frame refined to slivers until the
/// point budget ran out, its area counted three times). The flat triangle now splits the chord,
/// and refinement ends within its budget with no sliver.
#[test]
fn sag_refinement_across_an_inflection_ends_without_slivers() {
    let mut ctrl = Vec::new();
    for j in 0..2 {
        for (i, z) in [0.0, 4.0, -4.0, 0.0].into_iter().enumerate() {
            ctrl.push([10.0 * i as f64, 10.0 * f64::from(j), z, 1.0]);
        }
    }
    let s = EvalSurface::Nurbs {
        degree: [3, 1],
        knots: [vec![0., 0., 0., 0., 1., 1., 1., 1.], vec![0., 0., 1., 1.]],
        count: [4, 2],
        ctrl,
        closed: [false, false],
    };
    // Boundary: bottom and top rows of n + 1 nodes (their sides within the tolerance, 0.5), A and
    // B halfway up the ends. Inside: C. Bottom fan from A, the triangle A B C, top fan from C.
    let n = 6u32;
    let mut uv: Vec<[f64; 2]> = Vec::new();
    for i in 0..=n {
        uv.push([f64::from(i) / f64::from(n), 0.0]);
    }
    for i in 0..=n {
        uv.push([f64::from(i) / f64::from(n), 1.0]);
    }
    let (bottom, top) = (0u32, n + 1);
    let (a, b, c) = (2 * n + 2, 2 * n + 3, 2 * n + 4);
    uv.extend([[0.0, 0.5], [1.0, 0.5], [1.0 / 3.0, 0.5 + 1e-3]]);
    let mut tris: Vec<[u32; 3]> = vec![[a, bottom, bottom + 1]];
    tris.extend((1..n).map(|i| [a, bottom + i, bottom + i + 1]));
    tris.push([a, bottom + n, b]);
    tris.push([a, b, c]);
    tris.push([c, b, top + n]);
    tris.extend((0..n).rev().map(|i| [c, top + i + 1, top + i]));
    tris.push([c, top, a]);
    // The sides along the ends are straight.
    let fixed: Vec<Vec3> = Vec::new();
    let tol = 0.5;
    let start = uv.len();
    let face = poles::Face::new(s.clone(), 0.0);
    sag::refine(&face, tol, &sag::Poles::new(&face, 1e-9), &fixed, &mut uv, &mut tris, sag::RefineLimits { points: 20_000, seam_periods: [None; 2] });
    assert!(uv.len() - start < 1_000, "{} points added: refinement ran to its budget", uv.len() - start);
    for t in &tris {
        let [p, q, r] = t.map(|i| uv[i as usize]);
        let area = (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
        let longest = [(p, q), (q, r), (r, p)].iter().map(|(x, y)| det::hypot(x[0] - y[0], x[1] - y[1])).fold(0.0, f64::max);
        assert!(area > 1e-6 * longest * longest, "a sliver {t:?}: {p:?} {q:?} {r:?}");
    }
}

/// The two triangles are flat on the support in (u, v), but their held vertices are
/// above it. Subdividing their shared side cannot repair the boundary displacement.
#[test]
fn sag_refinement_keeps_a_displaced_flat_boundary_without_splitting() {
    let offset = 0.05;
    let tol = 0.01;
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let fixed = corners.map(|[u, v]| Vec3::new(u, v, offset));
    let mut uv = corners.to_vec();
    let mut triangles = vec![[0, 1, 2], [0, 2, 3]];
    let face = poles::Face::new(EvalSurface::Plane { origin: Vec3::ZERO.into(), du: Vec3::X.into(), dv: Vec3::Y.into() }, offset);
    let poles = sag::Poles::new(&face, 1e-9);
    let refinement = sag::refine(&face, tol, &poles, &fixed, &mut uv, &mut triangles, sag::RefineLimits { points: 64, seam_periods: [None; 2] });
    assert!(!refinement.capped && refinement.boundary_has_residual(&face, tol, &poles, &fixed, &uv, &triangles));
    assert_eq!(uv.len(), corners.len(), "added {} points to a flat support", uv.len() - corners.len());
    assert_eq!(triangles, [[0, 1, 2], [0, 2, 3]]);
    let (measured, unmeasured) = sag::worst(&face, &poles, &fixed, &uv, &triangles);
    assert_eq!(unmeasured, 0);
    assert!((measured - offset).abs() < 1e-12, "measured {measured} mm, wanted {offset} mm");
}

/// A radius-4 cylinder over two radians and six millimetres. Its boundary lies at
/// radius `4 + offset`, within its own tolerance. Four rational quadratic arcs in
/// the same parameter make the face's two rims and its surface's two control rows.
fn cylinder_with_displaced_boundary(offset: f64) -> brep::Brep {
    let radius = 4.0;
    let height = 6.0;
    let rim = radius + offset;
    let tol = offset.max(1e-6);
    let angle = |i: u32| 0.5 + 0.25 * f64::from(i);
    let point = |a: f64, z| [rim * det::cos(a), rim * det::sin(a), z];
    let points = [point(angle(0), 0.0), point(angle(8), 0.0), point(angle(8), height), point(angle(0), height)];
    let arc_knots = vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0];
    let control = |r, z, i| {
        let a = angle(i);
        let w = if i % 2 == 0 { 1.0 } else { det::cos(0.25_f64) };
        [r * det::cos(a), r * det::sin(a), z * w, w]
    };
    let arc = |z| Curve::RationalSpline { knots: arc_knots.clone(), homogeneous: (0..=8).map(|i| control(rim, z, i)).collect() };
    let line = |a: usize, b: usize| Curve::Line { start: points[a], end: points[b] };
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut edges = Vec::new();
    let mut uses = Vec::new();
    for (i, (curve, vertices, forward)) in [
        (arc(0.0), [0, 1], true),
        (line(1, 2), [1, 2], true),
        (arc(height), [3, 2], false),
        (line(0, 3), [0, 3], false),
    ].into_iter().enumerate() {
        let position = u32::try_from(i).unwrap();
        let pcurve = brep::Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vertices.map(|j| corners[j as usize]).to_vec(),
        };
        edges.push(brep::Edge {
            curve,
            nurbs: None,
            interval: [0.0, 1.0],
            vertices,
            tolerance: tol,
            uses: vec![brep::EdgeUseRef { face: 0, r#loop: 0, position, upper: !forward }],
        });
        uses.push(brep::OrientedEdge { edge: position, forward, pcurve: pcurve.into() });
    }
    brep::Brep {
        version: brep::VERSION,
        tolerance: tol,
        regions: vec![brep::Region { shells: vec![0], void: false }],
        shells: vec![Shell::Faces { faces: vec![brep::OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
        faces: vec![brep::Face {
            surface: brep::Surface::Cylinder {
                frame: brep::Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] },
                radius,
            },
            nurbs: Some(brep::Surface::RationalSpline {
                u_knots: arc_knots,
                v_knots: vec![0.0, 0.0, 1.0, 1.0],
                homogeneous: (0..=8).map(|i| vec![control(radius, 0.0, i), control(radius, height, i)]).collect(),
            }.into()),
            domain: [[0.0, 1.0], [0.0, 1.0]],
            loops: vec![Loop::Edges { edges: uses }],
        }],
        edges,
        vertices: points.into_iter().map(|point| brep::Vertex { point, tolerance: tol }).collect(),
    }
}

/// A curve that stops 0.2 mm short of its corner, as a repaired import keeps it: the radius-4
/// rim starts at 0.5 rad and its vertex stands at 0.45 rad, 2 * 4 * sin(0.025) =
/// 8 * (0.025 - 0.025^3 / 6) = 0.1999792 mm from it. That is how far the pcurve is off the rim's
/// end node (the vertex), and `(1 - s)` of it along the line that leaves the same vertex. A chord
/// of 0.01 mm accepts ten times itself, 0.1 mm, so only the vertex's own 0.2 mm covers the gap.
#[test]
fn a_curve_short_of_its_vertex_meshes_within_the_vertex_tolerance() {
    let corner = [4.0 * det::cos(0.45), 4.0 * det::sin(0.45), 0.0];
    for (tolerance, meshes) in [(1e-6, false), (0.2, true)] {
        let mut record = cylinder_with_displaced_boundary(0.0);
        record.vertices[0] = brep::Vertex {
            point: corner,
            tolerance,
        };
        let Curve::Line { start, .. } = &mut record.edges[3].curve else { panic!("edge 3 is a line") };
        *start = corner;
        match plan(&record, &crate::MeshTolerance::chord(0.01), 8.0) {
            Ok((plan, stats)) => {
                assert!(
                    meshes && stats.unmeshed.is_empty(),
                    "tolerance {tolerance}: {stats:?}"
                );
                let (mesh, refused) = plan.evaluate();
                assert!(refused.is_empty() && !mesh.triangles.is_empty(), "{refused:?}");
                let kept = mesh.positions.iter().any(|p| [p.x, p.y, p.z] == corner);
                assert!(kept, "the mesh keeps the vertex's point");
            }
            // The only face is refused, so the plan is.
            Err(e) => {
                let why = e.to_string();
                assert!(
                    !meshes && why.contains("edge 0: node 0: its pcurve is 0.199979"),
                    "{why}"
                );
            }
        }
    }
}

#[test]
fn solid_mesh_cancels_only_a_same_face_exact_retrace() {
    let mut b = cylinder_with_displaced_boundary(0.0);
    let mut edge = b.edges[0].clone();
    let id = u32::try_from(b.edges.len()).unwrap();
    edge.uses.push(brep::EdgeUseRef { face: 0, r#loop: 0, position: 1, upper: true });
    b.edges.push(edge);
    let Loop::Edges { edges } = &mut b.faces[0].loops[0] else { panic!("edge loop") };
    let pcurve = edges[0].pcurve.clone();
    edges.insert(0, brep::OrientedEdge { edge: id, forward: true, pcurve: pcurve.clone() });
    edges.insert(1, brep::OrientedEdge { edge: id, forward: false, pcurve: pcurve.clone() });
    assert_eq!(retraced_sides(&b, 0, match &b.faces[0].loops[0] {
        Loop::Edges { edges } => edges,
        Loop::Vertex { .. } => panic!("edge loop"),
    }), [0, 1]);

    let Loop::Edges { edges } = &mut b.faces[0].loops[0] else { panic!("edge loop") };
    edges[1].pcurve = edges[3].pcurve.clone();
    let uses = edges.clone();
    assert!(retraced_sides(&b, 0, &uses).is_empty(), "a seam keeps its different charts");
    let mut uses = uses;
    uses[1].pcurve = pcurve;
    b.edges[id as usize].uses[1].face = 1;
    assert!(retraced_sides(&b, 0, &uses).is_empty(), "a shared edge keeps its neighbour");
}

#[test]
fn sag_refinement_keeps_displaced_cylinder_rims_and_reports_their_gap() {
    let chord = 0.01;
    let area = 4.0 * 2.0 * 6.0;
    for offset in [0.0, 0.05, 0.1] {
        let record = cylinder_with_displaced_boundary(offset);
        record.validate().unwrap();
        let (plan, stats) = plan(&record, &crate::MeshTolerance::chord(chord), 8.0).unwrap();
        let (mesh, refused) = plan.evaluate();
        assert!(refused.is_empty() && stats.unmeshed.is_empty() && stats.lenient.is_empty(), "offset {offset}: {refused:?} {stats:?}");
        assert!(!mesh.triangles.is_empty() && mesh.triangles.len() < 5_000, "offset {offset}: {} triangles", mesh.triangles.len());

        let [face] = plan.faces.as_slice() else { panic!("expected one face") };
        assert_eq!(plan.edges.len(), 4);
        assert!(plan.edges.iter().all(|edge| edge.len() >= 2));
        for point in plan.edges.iter().flatten() {
            assert!(face.fixed.contains(point), "edge sample {point:?} moved or went missing");
            assert!((det::hypot(point.x, point.y) - (4.0 + offset)).abs() < 1e-9, "edge sample {point:?} left its radius");
        }
        assert!(face.fixed.iter().all(|point| plan.edges.iter().flatten().any(|p| p == point)));
        assert_eq!(&mesh.positions[..face.fixed.len()], face.fixed.as_slice(), "the evaluated mesh retains the shared edge samples");

        let total: f64 = mesh.triangles.iter().map(|triangle| {
            let [a, b, c] = triangle.map(|i| kernel::vec3(mesh.positions[i as usize]));
            let cross = (b - a).cross(c - a);
            let radial = a + b + c;
            assert!(cross.dot(Vec3::new(radial.x, radial.y, 0.0)) > 0.0, "offset {offset}: reversed or degenerate triangle {triangle:?}");
            0.5 * cross.length()
        }).sum();
        assert!((total - area).abs() <= 0.02 * area, "offset {offset}: area {total} mm², wanted {area} mm²");

        if offset == 0.0 {
            assert!(stats.over_tolerance.is_empty(), "{stats:?}");
        } else {
            let [residual] = stats.over_tolerance.as_slice() else { panic!("offset {offset}: {stats:?}") };
            assert_eq!(residual.face, 0);
            assert_eq!(residual.tol, chord);
            assert_eq!(residual.unmeasured, 0);
            assert!(residual.caps.is_empty(), "boundary displacement is not a budget cap: {residual:?}");
            assert!(!residual.within && residual.sag >= offset - 1e-9, "vertical boundary midpoint retains {offset} mm of sag: {residual:?}");
        }
    }
}

/// A sheet curved across (a parabola 20 wide, 3.2 high at a tenth in from either side) and two
/// triangles standing on a chord across the curve: their corners on the surface, their planes
/// across it, so they count far more than the area under them. The flip lays them along the
/// sheet, on the straight side along it.
#[test]
fn triangles_standing_across_a_curved_sheet_are_flipped_along_it() {
    let mut ctrl = Vec::new();
    for j in 0..2 {
        for (i, z) in [5.0, -5.0, 5.0].into_iter().enumerate() {
            ctrl.push([10.0 * i as f64 - 10.0, 10.0 * f64::from(j), z, 1.0]);
        }
    }
    let s = EvalSurface::Nurbs {
        degree: [2, 1],
        knots: [vec![0., 0., 0., 1., 1., 1.], vec![0., 0., 1., 1.]],
        count: [3, 2],
        ctrl,
        closed: [false, false],
    };
    let uv = vec![[0.1, 0.5], [0.9, 0.5], [0.5, 0.52], [0.5, 0.48]];
    let mut tris = vec![[0, 1, 2], [1, 0, 3]];
    let area = |tris: &[[u32; 3]]| -> f64 {
        tris.iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| s.eval(uv[i as usize][0], uv[i as usize][1]).0);
                (b - a).cross(c - a).len() / 2.0
            })
            .sum()
    };
    let before = area(&tris);
    let face = poles::Face::new(s.clone(), 0.0);
    sag::flip(&face, 0.1, &sag::Poles::new(&face, 1e-9), &[], &uv, &mut tris);
    let after = area(&tris);
    let sides: Vec<(u32, u32)> = tris.iter().flat_map(|t| (0..3).map(move |k| (t[k].min(t[(k + 1) % 3]), t[k].max(t[(k + 1) % 3])))).collect();
    assert!(sides.contains(&(2, 3)) && !sides.contains(&(0, 1)), "{tris:?}");
    assert!(after < 0.5 * before, "{before} -> {after}");
}

/// #33085: a flank turned round its axis (a cone near flat, its normal near the axis) bounded
/// outside by a circle of radius 3. A side of 0.4 rad of that circle has its chord 3 (1 - cos 0.2)
/// = 0.060 mm inside the circle, across the face, so a node inside the face closer to the circle
/// than that lies beyond the chord, and the triangle on the side turns over against the surface
/// (the ball screw's journal end: a node 0.017 mm inside a sag of 0.041 mm). That side, and only
/// it, is asked to be halved; with the node clear of the chord (0.1 mm in), nothing is.
#[test]
fn a_boundary_side_whose_chord_passes_a_node_inside_is_asked_to_be_halved() {
    let face = poles::Face::new(
        EvalSurface::Revolved {
            profile: solidcore::eval::plan::EvalCurve { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[2.0, 0.0, 0.0, 1.0], [3.0, 0.0, 0.05, 1.0]] },
            origin: (Vec3::ZERO).into(),
            axis: (Vec3::Z).into(),
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
            swap: false,
        },
        1e-6,
    );
    // u along the profile (radius 2 + u), v the angle; the side from angle 0 to 0.4 on radius 3.
    let point = |u: f64, v: f64| face.derivs(u, v).expect("evaluates").0;
    let (a, b) = (point(1.0, 0.0), point(1.0, 0.4));
    let plan = |inner: f64| FacePlan { uv: vec![[1.0, 0.0], [1.0, 0.4], [inner, 0.2]], fixed: vec![a.into(), b.into()], triangles: vec![[0, 1, 2]], ..Default::default() };
    // Radius 2.99, beyond the chord at 3 cos 0.2 = 2.940: the side is asked to be halved.
    let sides = turned_sides(&face, &plan(0.99));
    assert_eq!(sides.len(), 1, "one side asked for");
    let side = sides.first().expect("a side");
    assert!((side.from, side.to) == (a, b) || (side.from, side.to) == (b, a), "the boundary side");
    assert_eq!(side.at, vec![0.5]);
    // Radius 2.9, short of the chord: the triangle keeps its turn, and nothing is asked.
    assert!(turned_sides(&face, &plan(0.9)).is_empty());
}

/// An export asks for no node where a triangle is turned by next to nothing (#33085): on a flat ring
/// 3 mm out, a node 0.00001 mm past the chord of a side turns a triangle of that height. Its side is
/// asked for when every turned triangle counts, and not when one has to be 0.0001 mm high. A node
/// 0.05 mm past the chord is asked for either way.
#[test]
fn a_triangle_turned_by_less_than_the_least_height_asks_for_no_node() {
    let face = poles::Face::new(
        EvalSurface::Revolved {
            profile: solidcore::eval::plan::EvalCurve { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[2.0, 0.0, 0.0, 1.0], [3.0, 0.0, 0.0, 1.0]] },
            origin: (Vec3::ZERO).into(),
            axis: (Vec3::Z).into(),
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
            swap: false,
        },
        1e-6,
    );
    let point = |u: f64, v: f64| face.derivs(u, v).expect("evaluates").0;
    let fixed = [point(1.0, 0.0), point(1.0, 0.4)];
    // The chord's middle lies at radius 3 cos 0.2; u is the radius less 2.
    let chord = 3.0 * det::cos(0.2) - 2.0;
    let asked = |past: f64, least: f64| turned_sides_of(&face, &fixed, &[[1.0, 0.0], [1.0, 0.4], [chord + past, 0.2]], &[[0, 1, 2]], least).len();
    assert_eq!([asked(1e-5, 0.0), asked(1e-5, 1e-4), asked(0.05, 0.0), asked(0.05, 1e-4)], [1, 0, 1, 1]);
}

/// A flat face asks for no size: a box's faces are meshed as their boundary alone, two
/// triangles each (#13266), at the display and the export tolerance alike.
#[test]
fn a_box_is_two_triangles_a_face() {
    for name in ["box_40x30x20", "box_2x3x4"] {
        let (b, size) = (crate::fixtures::fixture(name), crate::fixtures::size_of(name));
        for t in [crate::MeshTolerance::display_of(size), crate::MeshTolerance::export_of(size)] {
            let Ok((p, _)) = plan(&b, &t, size) else { panic!("{name}: plans") };
            assert_eq!(p.evaluate().0.triangles.len(), 12, "{name} at {t:?}");
        }
    }
}

/// SolidCraft's coil from SMLib, its lower half (`793-coil-split-by-a-plane-across-its-axis`), at
/// the display and export tolerances: the triangle counts pin the planner, and no face is named
/// over its tolerance. Its longest side is a fifth of its extent over its vertices and its edges' points
/// (57.3 mm); its two vertices alone, the coil's ends, lie 20.4 mm apart.
/// (#33085) Its long boundaries go in in a randomized order: where four nodes lie on one
/// circle the Delaunay triangulation is not unique, and the export plan now ends 6 triangles
/// lower (30 672 against 30 678), every face within its tolerance.
/// The 22 and 28 triangles over 15 392 and 30 672 are the edge where the plane cuts the coil: it bends
/// in the spline's (u, v), and at the display tolerance the coil was drawn up to 0.018 mm past it
/// (now 0.005 mm, see `a_face_ends_at_a_straight_edge_that_bends_in_its_parameters`).
#[test]
fn the_spline_coil_keeps_its_triangles() {
    let name = "smlib_coil_lower_half";
    let (b, size) = (crate::fixtures::fixture(name), crate::fixtures::size_of(name));
    for (t, want) in [(crate::MeshTolerance::display_of(size), 15_414), (crate::MeshTolerance::export_of(size), 30_700)] {
        let Ok((p, stats)) = plan(&b, &t, size) else { panic!("plans") };
        assert_eq!(p.evaluate().0.triangles.len(), want);
        assert!(stats.over_tolerance.is_empty(), "{:?}", stats.over_tolerance);
    }
}

/// A circle's edges are sampled without its direction ([`edges::sample_edge_sized`]): the point
/// rules alone give the same nodes, to the last bit, as with the direction at every middle, for
/// arcs from a hundredth of a turn to a whole one, at any place along the parameter (`warp`: the
/// middle parameter off the arc's middle, as a rational spline's is), from flat to finely
/// divided, with the facet angle and without it.
#[test]
fn an_arc_is_divided_the_same_with_and_without_its_direction() {
    use crate::tolerance::ToleranceRules as _;
    let mut most = 0;
    for r in [0.01, 1.0, 2.5, 400.0] {
        for tol in [1e-3, 0.03, 0.3, 5.0] {
            let (chord, facet) = crate::MeshTolerance { chord: tol, angle: Some(crate::DISPLAY_ANGLE) }.rules(0.0);
            for turn in [facet, facet.and_then(|t| t.relaxed(1)), None] {
                for share in [0.01, 0.1, 0.25, 0.4, 0.5, 0.7, 0.99, 1.0] {
                    for warp in [0.0, 0.05, 0.3] {
                        let angle = |t: f64| std::f64::consts::TAU * share * (t + warp * t * (1.0 - t));
                        let speed = |t: f64| std::f64::consts::TAU * share * (1.0 + warp * (1.0 - 2.0 * t));
                        let point = |t: f64| Vec3::new(r * det::cos(angle(t)), r * det::sin(angle(t)), 0.0);
                        let at = |t: f64| -> Result<Vec3> { Ok(point(t)) };
                        let along = |t: f64| Some(Vec3::new(-r * det::sin(angle(t)), r * det::cos(angle(t)), 0.0) * speed(t));
                        let rules = size::Rules { tol: chord, max_len: f64::INFINITY, turn, focus: None };
                        let initial = if share == 1.0 { 4 } else { 1 };
                        let nodes = |direction: &dyn Fn(f64) -> Option<Vec3>| {
                            let between = edges::Between { direction, strays: &|_, _| false };
                            let n = edges::bisect(&at, &between, [0.0, 1.0], [point(0.0), point(1.0)], initial, &rules, f64::INFINITY).unwrap();
                            assert!(n.capped.is_none());
                            n.params.iter().map(|t| t.to_bits()).collect::<Vec<u64>>()
                        };
                        let (with, without) = (nodes(&along), nodes(&|_: f64| None));
                        assert_eq!(with, without, "radius {r}, chord {tol}, {share} of a turn, warp {warp}, {turn:?}");
                        most = most.max(with.len());
                    }
                }
            }
        }
    }
    assert!(most > 32, "some arcs are divided finely: {most}");
}


/// A narrow band's finer sampling replaces an edge's first nodes only when no bound stopped it
/// (#33085 review): a capped pass with more nodes than the first is still coarser at its tail, so
/// the first nodes and parameters stay; an uncapped pass with as many nodes or more replaces them,
/// and one with fewer never does. The capped pass is reported, so the unmet target is not lost.
#[test]
fn a_finer_band_pass_a_bound_stopped_leaves_the_first_nodes() {
    let nodes = |n: usize, capped: Option<(crate::EdgeCap, f64, f64)>, tol: f64| edges::Nodes {
        points: (0..n).map(|i| Vec3::new(i as f64, 0.0, 0.0)).collect(),
        params: (0..n).map(|i| i as f64).collect(),
        capped,
        tol,
        ..Default::default()
    };
    let mut first = nodes(5, None, 0.1);
    let why = take_finer(&mut first, nodes(9, Some((crate::EdgeCap::Nodes, 0.2, 2.0)), 0.01));
    assert_eq!((first.points.len(), first.params.len(), first.capped, first.tol), (5, 5, None, 0.1), "a capped pass is dropped");
    assert!(why.as_deref().is_some_and(|w| w.contains("Nodes bound")), "and the unmet target is named: {why:?}");
    assert_eq!(take_finer(&mut first, nodes(4, None, 0.01)), None, "a pass with fewer nodes is dropped without a report");
    assert_eq!(first.points.len(), 5, "a pass with fewer nodes is dropped");
    assert_eq!(take_finer(&mut first, nodes(9, None, 0.01)), None);
    assert_eq!((first.points.len(), first.tol), (9, 0.01), "a whole finer pass replaces the first nodes");
}

/// A capped edge sampled to a narrow band's finer tolerance is judged against that tolerance, not
/// the plan's: a sag of 0.005 mm on an edge sampled to 0.001 mm is past it (#33085 review), though
/// within a plan tolerance of 0.01 mm. Judged against the plan's it would read as within.
#[test]
fn a_capped_edge_is_judged_against_its_own_tolerance() {
    let n = edges::Nodes { capped: Some((crate::EdgeCap::Depth, 0.005, 5.0)), tol: 0.001, ..Default::default() };
    let Some(c) = capped_edge(3, &n) else { panic!("a capped edge is named") };
    assert_eq!((c.edge, c.cap, c.tol), (3, crate::EdgeCap::Depth, 0.001), "{c:?}");
    assert!(!c.within, "0.005 mm is past the edge's own 0.001 mm: {c:?}");
    let uncapped = edges::Nodes { tol: 0.001, ..Default::default() };
    assert!(capped_edge(3, &uncapped).is_none());
}

mod refusals {
    use crate::fixtures::{fixture, size_of};
    use crate::{MeshTolerance, Result, TessPlan, plan};
    use solidcore_record::brep::{self, Loop};

    fn ok<T>(r: Result<T>) -> T {
        match r {
            Ok(v) => v,
            Err(e) => panic!("{e}"),
        }
    }

    /// An edge bent sharply at a corner no halving reaches (a spline turning back on itself at a
    /// third of its parameter) is halved at the corner until the depth bound: there its chords
    /// follow it to a hair, but no segment across the corner turns less than a quarter turn. The
    /// plan names it with that bound, its sag within the tolerance, and how far it exceeds its
    /// rules. Ported from solidcore-tess's own planner.
    #[test]
    fn an_edge_stopped_at_its_depth_bound_is_named_within_its_tolerance() {
        let mut b = fixture("box_10x6x4");
        b.edges[2].curve = brep::Curve::Spline { knots: vec![0.0, 0.0, 1.0 / 3.0, 1.0, 1.0], points: vec![[10.0, 0.0, 4.0], [10.0, 2.0, 20.0], [10.0, 6.0, 4.0]] };
        b.edges[2].nurbs = None;
        let (_, stats) = ok(plan(&b, &MeshTolerance::chord(0.01), size_of("box_10x6x4")));
        let [capped] = stats.edges_capped.as_slice() else { panic!("{:?}", stats.edges_capped) };
        assert_eq!((capped.edge, capped.cap), (2, crate::EdgeCap::Depth), "{capped:?}");
        assert!(capped.within && capped.sag <= capped.tol, "{capped:?}");
        assert!(capped.excess > 1.0, "{capped:?}");
    }

    /// A torus (radii 6 and 1.5) at a chord of 2e-4 mm, no facet angle: its sag refinement adds
    /// all the points it may with triangles still off the surface, and the face is still meshed
    /// and named in `PlanStats::over_tolerance` with that bound and the sag its triangles reach,
    /// past the tolerance. Ported from solidcore-tess's own planner.
    #[test]
    fn a_face_whose_refinement_reaches_its_bound_is_named_with_its_sag() {
        let tol = 2e-4;
        let b = fixture("torus_6_1_5");
        let (p, stats) = ok(plan(&b, &MeshTolerance::chord(tol), size_of("torus_6_1_5")));
        assert!(stats.unmeshed.is_empty(), "{stats:?}");
        let [o] = stats.over_tolerance.as_slice() else { panic!("{:?}", stats.over_tolerance) };
        assert_eq!((o.face, o.caps.as_slice()), (0, [crate::Cap::Refine].as_slice()), "{o:?}");
        assert!(o.sag > tol && o.sag < 10.0 * tol && o.tol == tol && !o.within, "{o:?}");
        assert!(!p.faces[0].triangles.is_empty());
    }

    fn meshed_faces(p: &TessPlan) -> Vec<u32> {
        p.faces.iter().filter(|f| !f.triangles.is_empty()).map(|f| f.face).collect()
    }

    /// Face `face`'s first pcurve in `b`, moved `du` along u: off its edge.
    fn move_pcurve(b: &mut brep::Brep, face: usize, du: f64) -> u32 {
        let Loop::Edges { edges } = &mut b.faces[face].loops[0] else { panic!("an edge loop") };
        let oe = &mut edges[0];
        match &mut *oe.pcurve {
            brep::Curve2::Spline { points, .. } => {
                for p in points.iter_mut() {
                    p[0] += du;
                }
            }
            brep::Curve2::RationalSpline { homogeneous, .. } => {
                for p in homogeneous.iter_mut() {
                    p[0] += du * p[2];
                }
            }
        }
        oe.edge
    }

    /// A cylinder face without its NURBS form (a label alone, an unvalidated record): the mesher
    /// takes the label as the revolution it is, on the label's own parameters, which its edges'
    /// pcurves (made for the form) do not follow, so the face is left out, naming it, through
    /// `plan()`; its two end discs are meshed.
    #[test]
    fn a_face_whose_surface_does_not_evaluate_is_refused_through_plan() {
        let mut b = fixture("cylinder_r10_h5");
        assert!(b.faces[0].nurbs.is_some());
        b.faces[0].nurbs = None;
        let (p, stats) = ok(plan(
            &b,
            &MeshTolerance::chord(0.01),
            size_of("cylinder_r10_h5"),
        ));
        let reasons: Vec<(usize, &str)> = stats
            .unmeshed
            .iter()
            .map(|r| (r.face, r.reason.as_str()))
            .collect();
        assert_eq!(reasons.len(), 1, "{stats:?}");
        assert_eq!(reasons[0].0, 0);
        assert!(reasons[0].1.contains("face 0 (cylinder): edge "), "{}", reasons[0].1);
        assert_eq!(meshed_faces(&p), vec![1, 2]);
    }

    /// A box one of whose faces has a pcurve 1 mm off its edge: that face is refused, naming the
    /// face and the edge, and the other five are meshed. The pcurve's error was the whole body's.
    #[test]
    fn a_face_whose_pcurve_is_off_its_edge_is_refused_and_the_rest_meshed() {
        let mut b = fixture("box_10x6x4");
        let edge = move_pcurve(&mut b, 2, 1.0);
        let (p, stats) = ok(plan(&b, &MeshTolerance::chord(0.01), size_of("box_10x6x4")));
        assert_eq!(stats.unmeshed.len(), 1, "{stats:?}");
        let refused = &stats.unmeshed[0];
        assert_eq!(refused.face, 2);
        assert!(
            refused.reason.contains(&format!(
                "face 2 (plane): edge {edge}: node 0: its pcurve is"
            )),
            "{}",
            refused.reason
        );
        assert_eq!(meshed_faces(&p), vec![0, 1, 3, 4, 5]);
        assert_eq!(p.faces.len(), 6);
        let (m, refused) = p.evaluate();
        assert!(refused.is_empty(), "{refused:?}");
        assert!(!m.triangles.is_empty() && !m.tri_face.contains(&2));
    }

    /// An edge that bounds no face (a free edge beside a box) and cannot be sampled is left out of
    /// the plan and named in the stats with why; the box is meshed whole, not refused as a body.
    #[test]
    fn a_free_edge_that_cannot_be_sampled_is_named_and_the_body_meshed() {
        let mut b = fixture("box_10x6x4");
        let mut free = b.edges[3].clone();
        free.uses.clear();
        free.interval = [1.0, 0.0];
        b.edges.push(free);
        let ei = b.edges.len() - 1;
        let (p, stats) = ok(plan(&b, &MeshTolerance::chord(0.01), size_of("box_10x6x4")));
        assert!(stats.unmeshed.is_empty(), "{stats:?}");
        assert_eq!(stats.unsampled_edges.len(), 1, "{stats:?}");
        assert_eq!(stats.unsampled_edges[0].edge, ei);
        assert!(
            stats.unsampled_edges[0]
                .reason
                .contains(&format!("tessellation: edge {ei}: interval [1, 0]")),
            "{}",
            stats.unsampled_edges[0].reason
        );
        assert_eq!(meshed_faces(&p), (0..6u32).collect::<Vec<u32>>());
        assert!(p.edges[ei].is_empty());
        assert!(p.edge_faces[ei].is_empty());
        assert!(p.edges[..ei].iter().all(|n| n.len() >= 2));
    }

    /// A box with an edge whose interval is reversed: the edge cannot be sampled, and both faces it
    /// bounds are refused, each naming itself and the edge, with no nodes for the edge. The other
    /// four faces are meshed. The edge's error was the whole body's.
    #[test]
    fn an_edge_that_cannot_be_sampled_refuses_both_its_faces_by_name() {
        let mut b = fixture("box_10x6x4");
        let ei = 3;
        b.edges[ei].interval = [1.0, 0.0];
        let mut faces: Vec<usize> = b.edges[ei].uses.iter().map(|u| u.face as usize).collect();
        faces.sort_unstable();
        faces.dedup();
        assert_eq!(faces.len(), 2);
        let (p, stats) = ok(plan(&b, &MeshTolerance::chord(0.01), size_of("box_10x6x4")));
        let refused: Vec<usize> = stats.unmeshed.iter().map(|r| r.face).collect();
        assert_eq!(refused, faces, "{stats:?}");
        for r in &stats.unmeshed {
            assert!(
                r.reason.contains(&format!(
                    "face {} (plane): tessellation: edge {ei}: interval [1, 0]",
                    r.face
                )),
                "{}",
                r.reason
            );
        }
        let meshed: Vec<u32> = (0..6u32)
            .filter(|f| !faces.contains(&(*f as usize)))
            .collect();
        assert_eq!(meshed_faces(&p), meshed);
        assert!(p.edges[ei].is_empty());
        assert!(
            p.edges
                .iter()
                .enumerate()
                .all(|(e, n)| e == ei || n.len() >= 2)
        );
    }

    /// A face with a loop of edges too short to bound anything (here none): the face is refused,
    /// naming the loop, and the rest of the body is meshed. The loop was left out, and the face
    /// meshed without it.
    #[test]
    #[ignore = "SolidCraft's mesher fills a face past a loop with no nodes; refusing it, as solidcore-tess did, is still to come"]
    fn a_face_with_a_loop_of_fewer_than_two_nodes_is_refused_naming_the_loop() {
        let mut b = fixture("box_10x6x4");
        b.faces[4].loops.push(Loop::Edges { edges: Vec::new() });
        let (p, stats) = ok(plan(&b, &MeshTolerance::chord(0.01), size_of("box_10x6x4")));
        let reasons: Vec<(usize, &str)> = stats
            .unmeshed
            .iter()
            .map(|r| (r.face, r.reason.as_str()))
            .collect();
        assert_eq!(
            reasons,
            vec![(
                4,
                "the operation failed: not supported yet: tessellation: face 4 (plane): loop 1 has 0 nodes (0 edge uses)"
            )]
        );
        assert_eq!(meshed_faces(&p), vec![0, 1, 2, 3, 5]);
    }
}

/// A sliver far below the display tolerance, bounded by two edges whose pcurves lie apart in
/// (u, v) (a gap within the edges' tolerance), sampled coarsely: six boundary nodes that are
/// three points in space, each twice. Its sides cross, so it is filled leniently, and every
/// Delaunay triangle has two corners on one point: the fill was left empty and the
/// face not drawn ("1 face(s) could not be meshed", a crankshaft's oil drilling in an engine
/// assembly). It is now fanned from its own boundary nodes, each triangle on three distinct
/// nodes, and still named as filled leniently.
#[test]
fn a_sliver_whose_vertices_come_twice_is_still_drawn() {
    let (s, _, rules) = a_face_crossing_itself();
    let uv = vec![[0.40, 0.40], [0.40, 0.46], [0.42, 0.50], [0.42, 0.40], [0.45, 0.46], [0.45, 0.50]];
    let mut pts: Vec<Vec3> = uv.iter().filter_map(|q| s.derivs(q[0], q[1]).map(crate::vec::k3).map(|(p, _, _)| p)).collect();
    assert_eq!(pts.len(), uv.len());
    // At this tolerance the sliver is three points in space, each sampled twice along the loop
    // with (u, v) apart: nodes 0 and 1 are one point, 2 and 3 another, 4 and 5 the third.
    pts[1] = pts[0];
    pts[3] = pts[2];
    pts[5] = pts[4];
    let l = seam::Loop { uv, pts: pts.clone() };
    let size = size::face_size(&s, &uv::domain(&s), &rules);
    let Ok((Planned::Face(fp), stats)) = plan_or_fill(7, "spline", &poles::Face::new(s.clone(), 0.0), std::slice::from_ref(&l), &[], &rules, size, 0.0, None, Purpose::Display) else { panic!("planned") };
    assert!(!fp.triangles.is_empty(), "the face has triangles");
    assert_eq!(stats.lenient.len(), 1, "{:?}", stats.lenient);
    for t in &fp.triangles {
        let p = t.map(|i| fp.fixed.get(i as usize).copied());
        assert!(p[0] != p[1] && p[1] != p[2] && p[2] != p[0], "a triangle on one node twice: {t:?}");
    }
}

/// A crossing near an end is an event, not a request to bisect the whole segment. Sixteen
/// midpoint splits can still miss it. Keep its fraction on both chords (and on a reversed
/// use), so the edge sampler can evaluate a new point on each real curve there.
#[test]
fn crossing_refinement_keeps_the_crossing_parameter_near_an_end() {
    let s = poles::Face::new(
        EvalSurface::Plane {
            origin: (Vec3::ZERO).into(),
            du: (Vec3::X).into(),
            dv: (Vec3::Y).into(),
        },
        0.0,
    );
    let f = det::powi(2.0_f64, -20);
    let loop_at = |uv: Vec<[f64; 2]>| seam::Loop {
        pts: uv.iter().map(|q| Vec3::new(q[0], q[1], 0.0)).collect(),
        uv,
    };
    for reversed in [false, true] {
        let mut a = vec![[0.0, 0.0], [1.0, 0.0], [1.0, -2.0], [0.0, -2.0]];
        if reversed {
            a.reverse();
            a.rotate_left(2);
        }
        let b = vec![[f, -1.0], [f, 1.0], [-1.0, 1.0], [-1.0, -1.0]];
        let events = tangle::splits(&s, 0.0, &[loop_at(a), loop_at(b)]);
        let fraction = events
            .iter()
            .find(|(l, k, _)| (*l, *k) == (0, 0))
            .expect("the first chord crosses")
            .2;
        assert_eq!(fraction, if reversed { 1.0 - f } else { f });
        assert!(events.contains(&(1, 0, 0.5)), "{events:?}");
    }
}

/// Rebuild two four-edge loops from shared nodes, optionally traversing both backwards.
fn crossing_test_boundary(nodes: &[edges::Nodes], reversed: bool, scale: [f64; 2]) -> Boundary {
    let mut out = Boundary::default();
    for group in 0..2 {
        let mut lp = seam::Loop {
            pts: Vec::new(),
            uv: Vec::new(),
        };
        let mut segments = Vec::new();
        let ids: Vec<usize> = (group * 4..group * 4 + 4).collect();
        for e in if reversed {
            ids.into_iter().rev().collect::<Vec<_>>()
        } else {
            ids
        } {
            let n = &nodes[e];
            let js: Vec<usize> = (0..n.points.len() - 1).collect();
            for j in if reversed {
                js.into_iter().rev().collect::<Vec<_>>()
            } else {
                js
            } {
                let p = n.points[if reversed { j + 1 } else { j }];
                lp.pts.push(p);
                lp.uv.push([p.x * scale[0], p.y * scale[1]]);
                segments.push((e as u32, j as u32));
            }
        }
        out.loops.push(lp);
        out.segments.push(segments);
    }
    out
}

fn crossing_test_nodes(f: f64) -> Vec<edges::Nodes> {
    let loops = [
        [[0.0, 0.0], [1.0, 0.0], [1.0, -2.0], [0.0, -2.0]],
        [[f, -1.0], [f, 1.0], [-1.0, 1.0], [-1.0, -1.0]],
    ];
    loops
        .into_iter()
        .flat_map(|lp| {
            (0..4).map(move |k| edges::Nodes {
                points: [lp[k], lp[(k + 1) % 4]]
                    .map(|q| Vec3::new(q[0], q[1], 0.0))
                    .to_vec(),
                params: vec![0.0, 1.0],
                ..Default::default()
            })
        })
        .collect()
}

#[test]
fn near_end_crossings_part_in_one_round_on_forward_and_reversed_uses() {
    let b = crate::fixtures::fixture("box_10x6x4");
    let evals = [poles::Face::new(
        EvalSurface::Plane {
            origin: (Vec3::ZERO).into(),
            du: (Vec3::X).into(),
            dv: (Vec3::Y).into(),
        },
        0.0,
    )];
    let f = det::powi(2.0_f64, -20);
    for reversed in [false, true] {
        let mut nodes = crossing_test_nodes(f);
        let boundaries = [crossing_test_boundary(&nodes, reversed, [1.0; 2])];
        let split = crossing_parameters(&[0], &boundaries, &evals, &nodes);
        assert_eq!(split[&0], vec![f]);
        for (e, ts) in split {
            edges::insert_crossings(&b, e as usize, &mut nodes[e as usize], &ts).expect("inserted");
        }
        assert_eq!(nodes[0].params, vec![0.0, f, 1.0]);
        let after = crossing_test_boundary(&nodes, reversed, [1.0; 2]);
        assert!(
            tangle::crossing(&evals[0], 0.0, &after.loops).is_empty(),
            "one round parts every crossing"
        );
    }
}

#[test]
fn two_faces_report_one_crossing_event_despite_metric_rounding() {
    let b = crate::fixtures::fixture("box_10x6x4");
    let mut nodes = crossing_test_nodes(0.3);
    let evals: Vec<_> = (0..2)
        .map(|_| {
            poles::Face::new(
                EvalSurface::Plane {
                    origin: (Vec3::ZERO).into(),
                    du: (Vec3::X).into(),
                    dv: (Vec3::Y).into(),
                },
                0.0,
            )
        })
        .collect();
    let boundaries = [
        crossing_test_boundary(&nodes, false, [1.0; 2]),
        crossing_test_boundary(&nodes, true, [7.3, 0.9]),
    ];
    let first = crossing_parameters(&[0], &boundaries, &evals, &nodes);
    let second = crossing_parameters(&[1], &boundaries, &evals, &nodes);
    assert_ne!(first[&0][0], second[&0][0], "the metrics round differently");
    let split = crossing_parameters(&[1, 0], &boundaries, &evals, &nodes);
    assert_eq!(
        split[&0], first[&0],
        "one canonical parameter for both faces"
    );
    edges::insert_crossings(&b, 0, &mut nodes[0], &split[&0]).expect("inserted");
    assert_eq!(nodes[0].points.len(), 3, "one node for the event");
}

#[test]
fn terminal_touch_keeps_a_strictly_interior_near_end_node() {
    let f = det::powi(2.0_f64, -20);
    let mut nodes = crossing_test_nodes(f);
    nodes[4].points[0] = Vec3::new(f, 0.0, 0.0);
    nodes[7].points[1] = nodes[4].points[0];
    for reversed in [false, true] {
        let fb = crossing_test_boundary(&nodes, reversed, [1.0; 2]);
        let at = fb.segments[0]
            .iter()
            .position(|&seg| seg == (0, 0))
            .expect("first edge");
        assert_eq!(
            touch(&fb, &nodes, (0, at), (0, 0), 0.0),
            Some((f, nodes[4].points[0]))
        );
        let s = poles::Face::new(
            EvalSurface::Plane {
                origin: (Vec3::ZERO).into(),
                du: (Vec3::X).into(),
                dv: (Vec3::Y).into(),
            },
            0.0,
        );
        assert!(
            tangle::events(&s, 0.0, &fb.loops)
                .iter()
                .any(|event| event.at == (0, at) && event.end.is_some())
        );
    }
}

/// Two chords that end on one vertex (the same point in space) meet only there, even where
/// their (u, v) ends differ by a rounding, as a seam's two copies do: no crossing and no node on
/// the other chord, which would split a segment a rounding from the vertex round after round
/// (the bowl rim cut by a cylinder, #1753, welded those nodes into over-shared mesh edges).
#[test]
fn chords_ending_on_one_vertex_never_cross() {
    let s = poles::Face::new(
        EvalSurface::Plane {
            origin: (Vec3::ZERO).into(),
            du: (Vec3::X).into(),
            dv: (Vec3::Y).into(),
        },
        0.0,
    );
    let a = seam::Loop {
        uv: vec![[0.0, 0.0], [1.0, 0.0], [1.0, -1.0], [0.0, -1.0]],
        pts: vec![
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
        ],
    };
    let b = seam::Loop {
        uv: vec![[1e-13, 0.0], [0.0, 1.0], [-1.0, 1.0], [-1.0, 0.0]],
        pts: vec![
            Vec3::ZERO,
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
        ],
    };
    assert!(tangle::events(&s, 0.0, &[a, b]).is_empty());
}


/// A ring 1000 mm across with a 1 mm tube, cut in half at z = 0, with a 0.12 mm cube joined to its
/// flat face (the stress corpus's S0437): every vertex lies within about a millimetre of the cube.
/// The longest side was a fifth of an extent taken from the vertices alone, a fifth of a
/// millimetre for the flat face's two circles 3142 mm long: at 1/10000 of the body they took
/// 19352 and 19840 segments, a few hundred short of [`edges::MAX_EDGE_NODES`], which SolidCraft's
/// join of this body passed. The extent counts the edges' points: at that tolerance and at the
/// display's the body is planned whole, and the tolerance alone splits each circle, into at most
/// twice the segments a chord sagging the tolerance needs (bisection halves a chord at most once
/// past it).
#[test]
fn a_thin_half_torus_is_sized_by_its_edges_not_its_vertices() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{BooleanOp, make_box, make_torus};
    use crate::vec::VecExt as _;
    let torus = make_torus([0.0; 3], 500.0, 0.5).expect("torus");
    let below = make_box([-501.5, -501.5, -1.5], [1003.0, 1003.0, 1.5]).expect("box");
    let half = boolean(torus, below, BooleanOp::Subtract).expect("cut").expect("a half torus");
    let cube = make_box([499.94, -0.06, -0.12], [0.12, 0.12, 0.12]).expect("cube");
    let joined = boolean(half, cube, BooleanOp::Union).expect("join").expect("a body");
    let b = joined.to_record().expect("the record").0;
    // The torus face, the flat face and the cube's five other faces; the flat face's two circles
    // and the torus's seam, the cube's twelve edges; two seam vertices and the cube's eight.
    assert_eq!((b.faces.len(), b.edges.len(), b.vertices.len()), (7, 15, 10));
    // SolidCraft's size of the body: the box diagonal of its vertices and its edges' points.
    let size = 2f64.sqrt() * 1001.0;
    for t in [crate::MeshTolerance::chord(size * 1e-4), crate::MeshTolerance::display_of(size)] {
        let (p, stats) = plan(&b, &t, size).expect("planned");
        assert!(stats.unmeshed.is_empty(), "{t:?}: {:?}", stats.unmeshed);
        let (tol, _) = t.rules(size);
        // The flat face is a ring 1 mm wide (radius 499.5 to 500.5): where that is narrower than
        // twice the tolerance (the display's), its circles keep their chords within half the
        // width (#33086), so the two circles' chords can't cross.
        let tol = if 1.0 < 2.0 * tol { (1.0f64 / 2.0).max(tol / 16.0) } else { tol };
        // The chord that sags that tolerance on the smaller circle (radius 499.5).
        let chord = (8.0 * 499.5 * tol).sqrt();
        let circles: Vec<(f64, usize)> = p
            .edges
            .iter()
            .map(|n| (n.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>(), n.len() - 1))
            .filter(|(len, _)| *len > 3000.0)
            .collect();
        assert_eq!(circles.len(), 2, "{t:?}: {circles:?}");
        for (len, segments) in circles {
            assert!(segments as f64 <= 2.0 * (len / chord).ceil(), "{t:?}: {segments} segments over {len} mm at a chord of {chord} mm");
        }
    }
}

/// A thread's crest: a rounded band 0.6 mm wide across `u` (quadratic, three rows) wound two
/// turns of pitch 5 about z at a radius of 45 mm along `v` (cubic), cut off at both ends
/// obliquely as a plane across the thread cuts it (each end runs 45° along the turn while it
/// crosses the band). In (u, v) scaled to millimetres it is about 0.6 by 570 mm, with corners of
/// about 1° and 179°: no box, no four corners, and no room for a point of its own, while its
/// division across has lines inside (it is rounded across). The butterfly's patches seeded its
/// lengthwise cuts at the spacing across: 572 680 triangles at a chord of 0.05 mm, folded over
/// each other, where the trimmed grid takes 4 382 (1 872 at the display tolerance). Planned at
/// both: within a bound of what its sampled boundary needs, and within the tolerance.
#[test]
fn a_threads_crest_cut_off_obliquely_is_not_cut_into_patches() {
    let (radius, pitch, turns, width, rise) = (45.0, 5.0, 2.0, 0.6, 0.25);
    // v along: a cubic through points on the turns (control points on the helix, uniform knots).
    let nv = 129usize;
    let clamped = |p: usize, n: usize| {
        let mut k = vec![0.0; p + 1];
        let inner = n - p - 1;
        k.extend((1..=inner).map(|i| i as f64 / (inner + 1) as f64));
        k.extend(vec![1.0; p + 1]);
        k
    };
    let profile = [(0.0, -0.5 * width), (rise, 0.0), (0.0, 0.5 * width)];
    let mut ctrl = Vec::with_capacity(3 * nv);
    for j in 0..nv {
        let t = j as f64 / (nv - 1) as f64;
        let a = std::f64::consts::TAU * turns * t;
        for &(dr, dz) in &profile {
            let r = radius + dr;
            ctrl.push([r * det::cos(a), r * det::sin(a), pitch * turns * t + dz, 1.0]);
        }
    }
    let eval = EvalSurface::nurbs([2, 3], [vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], clamped(3, nv)], [3, nv], ctrl);
    let face = poles::Face::new(eval, 1e-6);
    // The loop counter-clockwise in (u, v): each end cut across the band over 45° of the turns.
    let cut = 45.0 / (360.0 * turns);
    let (a, b) = (0.02, 0.98);
    let side = |n: usize, from: [f64; 2], to: [f64; 2]| -> Vec<[f64; 2]> {
        (0..n)
            .map(|k| {
                let f = k as f64 / n as f64;
                [from[0] + f * (to[0] - from[0]), from[1] + f * (to[1] - from[1])]
            })
            .collect()
    };
    let mut uvs = side(24, [0.0, a], [1.0, a + cut]);
    uvs.extend(side(320, [1.0, a + cut], [1.0, b]));
    uvs.extend(side(24, [1.0, b], [0.0, b - cut]));
    uvs.extend(side(320, [0.0, b - cut], [0.0, a]));
    let pts = uvs.iter().map(|&[u, v]| face.derivs(u, v).map(crate::vec::k3).expect("evaluates").0).collect();
    let loops = vec![seam::Loop { uv: uvs, pts }];
    let size = 2.0 * radius * 2f64.sqrt();
    for t in [crate::MeshTolerance::chord(0.05), crate::MeshTolerance::display_of(size)] {
        let (chord, turn) = t.rules(size);
        let rules = size::Rules::new(chord, size, turn);
        let face_size = size::face_size(&face, &uv::domain(&face), &rules);
        let (planned, stats) =
            plan_or_fill(0, "spline", &face, &loops, &[], &rules, face_size, 0.0, None, Purpose::Display).expect("plans");
        assert!(stats.lenient.is_empty() && stats.unmeshed.is_empty(), "{t:?}: {stats:?}");
        let Planned::Face(fp) = planned else { panic!("display plan") };
        // Two triangles a boundary node is a fan of the strip; the refinement across it as many
        // again for each line across it asks for (a few here).
        assert!(
            !fp.triangles.is_empty() && fp.triangles.len() <= 20 * fp.fixed.len(),
            "{t:?}: {} triangles on {} boundary nodes",
            fp.triangles.len(),
            fp.fixed.len()
        );
        assert!(stats.over_tolerance.iter().all(|o| o.within), "{t:?}: {:?}", stats.over_tolerance);
        let fixed: Vec<Vec3> = fp.fixed.iter().map(|p| kernel::vec3(*p)).collect();
        let (sag, unmeasured) = sag::worst(&face, &sag::Poles::new(&face, 0.0), &fixed, &fp.uv, &fp.triangles);
        assert!(sag <= chord && unmeasured == 0, "{t:?}: sag {sag} over {chord}, {unmeasured} unmeasured");
    }
}

/// A dense periodic wavy B-spline face (361 x 12 control points, 24 circumferential ripples)
/// trimmed by 12 interior holes plans cleanly at display tolerance with exact boundary coverage
/// and zero refused faces, and `Curve2::evaluator` agrees with `Curve2::eval` on dense pcurves.
#[test]
fn dense_trimmed_periodic_bspline_face_plans_at_display_tolerance() {
    let clamped = |p: usize, n: usize| {
        let mut k = vec![0.0; p + 1];
        let inner = n - p - 1;
        k.extend((1..=inner).map(|i| i as f64 / (inner + 1) as f64));
        k.extend(vec![1.0; p + 1]);
        k
    };
    let (nu, nv) = (361, 12);
    let ku = clamped(3, nu);
    let kv = clamped(3, nv);
    let mut ctrl = Vec::with_capacity(nu * nv);
    for j in 0..nv {
        let s = j as f64 / (nv - 1) as f64;
        for i in 0..nu {
            let t = std::f64::consts::TAU * (i as f64 / (nu - 1) as f64);
            let r = 10.0 + 0.4 * det::sin(24.0 * t + 0.6 * s) + 0.3 * det::sin(3.0 * t + 0.2 * s);
            ctrl.push([r * det::cos(t), r * det::sin(t), 30.0 * s, 1.0]);
        }
    }
    let eval = EvalSurface::nurbs([3, 3], [ku.clone(), kv], [nu, nv], ctrl);
    let face = poles::Face::new(eval, 1e-6);
    let size = 40.0;
    let tol = crate::MeshTolerance::display_of(size);
    let (chord, turn) = tol.rules(size);
    let rules = size::Rules::new(chord, size, turn);
    let face_size = size::face_size(&face, &uv::domain(&face), &rules);
    let sample_uv = |uvs: Vec<[f64; 2]>| {
        let pts = uvs.iter().map(|&[u, v]| face.derivs(u, v).map(crate::vec::k3).expect("evaluates").0).collect();
        seam::Loop { uv: uvs, pts }
    };
    // Outer loop along the parameter box [0, 1] x [0, 1].
    let (bu, bv) = (360usize, 24usize);
    let mut outer = Vec::with_capacity(2 * (bu + bv));
    for i in 0..bu {
        outer.push([i as f64 / bu as f64, 0.0]);
    }
    for j in 0..bv {
        outer.push([1.0, j as f64 / bv as f64]);
    }
    for i in (1..=bu).rev() {
        outer.push([i as f64 / bu as f64, 1.0]);
    }
    for j in (1..=bv).rev() {
        outer.push([0.0, j as f64 / bv as f64]);
    }
    let mut loops = vec![sample_uv(outer)];
    // 12 radial holes evenly spaced around u, clockwise in (u, v).
    for h in 0..12 {
        let cu = (h as f64 + 0.5) / 12.0;
        let cv = if h % 2 == 0 { 0.35 } else { 0.65 };
        let (ru, rv) = (0.022, 0.05);
        let hole: Vec<[f64; 2]> = (0..24)
            .map(|k| {
                let a = -std::f64::consts::TAU * (k as f64 / 24.0);
                [cu + ru * det::cos(a), cv + rv * det::sin(a)]
            })
            .collect();
        loops.push(sample_uv(hole));
    }
    let (planned, stats) = plan_or_fill(0, "spline", &face, &loops, &[], &rules, face_size, 0.0, None, Purpose::Display).expect("plans");
    assert!(stats.lenient.is_empty(), "lenient: {:?}", stats.lenient);
    let Planned::Face(fp) = planned else { panic!("display plan") };
    assert!(!fp.triangles.is_empty());
    let plan = TessPlan { surfaces: vec![face.into_eval()], faces: vec![FacePlan { surface: Some(0), ..fp }], edges: Vec::new(), edge_faces: Vec::new() };
    let (mesh, refused) = plan.evaluate();
    assert!(refused.is_empty(), "refused: {refused:?}");
    assert!(!mesh.triangles.is_empty());

    // Reusable Curve2Eval agrees with Curve2::eval and independent closed-form coordinates on a
    // dense 361-point cubic pcurve (by Marsden's identity, u(t) = t and v(t) = 0.25 + 0.5 * t^2).
    let pts: Vec<[f64; 2]> = (0..nu)
        .map(|i| {
            let (k1, k2, k3) = (ku[i + 1], ku[i + 2], ku[i + 3]);
            let greville = (k1 + k2 + k3) / 3.0;
            let quad = (k1 * k2 + k1 * k3 + k2 * k3) / 3.0;
            [greville, 0.25 + 0.5 * quad]
        })
        .collect();
    let pc = solidcore::eval::Curve2::Spline { knots: ku, points: pts };
    let ev = pc.evaluator().expect("evaluator");
    for k in 0..=20 {
        let t = k as f64 / 20.0;
        let p = ev.eval(t).expect("evaluates");
        assert_eq!(Some(p), pc.eval(t), "t = {t}");
        let expected = [t, 0.25 + 0.5 * t * t];
        assert!(
            (p[0] - expected[0]).abs() < 1e-12 && (p[1] - expected[1]).abs() < 1e-12,
            "t = {t}: got {p:?}, expected {expected:?}"
        );
    }
}


/// A layout that takes its lines from the boundary's nodes reads no division of the face: a
/// quarter of a cylinder wall (radius 3, its axis along u) meshed on a grid lined up with its
/// rims' nodes, on one lined up both ways, and as a blend of four sides, is divided along its
/// axis alone (three lines, so no grid is too large), never round its turn; a flat face along
/// neither.
#[test]
fn a_face_is_divided_only_along_the_directions_its_layout_reads() {
    let cylinder = || EvalSurface::Revolved {
        profile: solidcore::eval::plan::EvalCurve { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[3.0, 0.0, 0.0, 1.0], [3.0, 0.0, 4.0, 1.0]] },
        origin: (Vec3::ZERO).into(),
        axis: (Vec3::Z).into(),
        transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
        swap: false,
    };
    let plane = || EvalSurface::Plane { origin: Vec3::ZERO.into(), du: Vec3::X.into(), dv: Vec3::Y.into() };
    let q = std::f64::consts::FRAC_PI_2;
    let case = |s: EvalSurface, corners: [[f64; 2]; 4], segments: [u32; 2]| {
        let face = poles::Face::new(s, 1e-6);
        // Each side in as many segments as the one across from it.
        let mut uv = Vec::new();
        for ((a, b), n) in corners.iter().zip(corners.iter().cycle().skip(1)).zip(segments.iter().cycle()) {
            for k in 0..*n {
                let f = f64::from(k) / f64::from(*n);
                uv.push([a[0] + f * (b[0] - a[0]), a[1] + f * (b[1] - a[1])]);
            }
        }
        let pts = uv.iter().map(|&[u, v]| face.derivs(u, v).map(crate::vec::k3).expect("evaluates").0).collect();
        let rules = size::Rules::new(0.01, 40.0, None);
        let size = size::face_size(&face, &uv::domain(&face), &rules);
        let before = face.evaluated();
        let (_, stats) = plan_or_fill(0, "quarter", &face, &[seam::Loop { uv, pts }], &[], &rules, size, 0.0, None, Purpose::Display).expect("plans");
        assert!(stats.lenient.is_empty() && stats.over_tolerance.is_empty(), "{stats:?}");
        println!("divided {:?}, {} evaluations", face.divided(), face.evaluated() - before);
        (face.divided(), stats.structured, stats.planar)
    };
    let square = [[0.0, 0.0], [1.0, 0.0], [1.0, q], [0.0, q]];
    let mitred = [[0.0, 0.0], [1.0, 0.3], [1.0, q], [0.0, 1.2]];
    assert_eq!(case(cylinder(), square, [1, 12]), ([1, 0], 1, 0), "lined up with its rims");
    assert_eq!(case(cylinder(), square, [4, 12]), ([1, 0], 1, 0), "lined up both ways");
    assert_eq!(case(cylinder(), mitred, [4, 12]), ([1, 0], 1, 0), "four corners");
    assert_eq!(case(plane(), [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]], [1, 1]), ([0, 0], 0, 1), "flat");
}

/// #20804: `closed_boundary` accepts balanced exterior slits (opposite boundary sides of a thin
/// face snapped onto one polyline with zero triangles on either side) while rejecting missing
/// triangles beside interior slits and unbalanced multi-run boundary sides.
#[test]
fn closed_boundary_allows_exterior_slits_and_rejects_broken_interior_slits() {
    // 1. Exterior slit whisker attached to a closed triangulated quad.
    let uvs = [
        [0.0, 0.0],
        [2.0, 0.0],
        [2.0, 1.0],
        [3.0, 1.0],
        [4.0, 1.0],
        [3.0, 1.0],
        [2.0, 1.0],
        [0.0, 2.0],
    ];
    let fixed: Vec<Vec3> = uvs.iter().map(|q| Vec3::new(q[0], q[1], 0.0)).collect();
    let uvs_range = std::slice::from_ref(&(0..8));
    assert!(
        closed_boundary(uvs_range, &fixed, &uvs, &[[0, 1, 2], [0, 2, 7]]),
        "exterior slit whisker with m=0 beside closed interior triangles should pass"
    );
    // Missing interior triangle beside an exterior slit leaves interior edge (0, 2) with m=1.
    assert!(
        !closed_boundary(uvs_range, &fixed, &uvs, &[[0, 1, 2]]),
        "missing triangle on non-boundary edge must still fail"
    );

    // 2. Purely collapsed thin face: loop runs out along a polyline and back to the start.
    let collapsed = [[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [1.0, 0.0]];
    let collapsed_fixed: Vec<Vec3> = collapsed.iter().map(|q| Vec3::new(q[0], q[1], 0.0)).collect();
    assert!(
        closed_boundary(std::slice::from_ref(&(0..4)), &collapsed_fixed, &collapsed, &[]),
        "purely collapsed exterior slit with zero triangles should pass"
    );

    // 3. Interior slit valid with both sides covered, rejected if adjacent interior triangles drop out.
    let slit_uvs = [
        [0.0, 0.0],
        [2.0, 0.0],
        [2.0, 1.0],
        [2.0, 2.0],
        [2.0, 1.0],
        [2.0, 0.0],
        [4.0, 0.0],
        [4.0, 4.0],
        [0.0, 4.0],
    ];
    let slit_fixed: Vec<Vec3> = slit_uvs.iter().map(|q| Vec3::new(q[0], q[1], 0.0)).collect();
    let slit_range = std::slice::from_ref(&(0..9));
    let full_slit_tris = [
        [0, 1, 2],
        [0, 2, 3],
        [0, 3, 8],
        [3, 7, 8],
        [3, 4, 7],
        [4, 6, 7],
        [1, 6, 4],
    ];
    assert!(
        closed_boundary(slit_range, &slit_fixed, &slit_uvs, &full_slit_tris),
        "interior slit flanked by triangles on both sides should pass"
    );
    // Drop both triangles beside slit segment (2, 3), leaving non-boundary edges with m=1.
    let broken_slit_tris = [[0, 1, 2], [0, 2, 8], [3, 7, 8], [4, 6, 7], [1, 6, 4]];
    assert!(
        !closed_boundary(slit_range, &slit_fixed, &slit_uvs, &broken_slit_tris),
        "broken interior slit with m=1 on non-boundary edges must fail"
    );

    // 4. Unbalanced repeated boundary segment (same direction twice: fwd=2, bwd=0).
    let fig8 = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.0, 0.0], [1.0, 0.0], [0.0, -1.0]];
    let fig8_fixed: Vec<Vec3> = fig8.iter().map(|q| Vec3::new(q[0], q[1], 0.0)).collect();
    assert!(
        !closed_boundary(std::slice::from_ref(&(0..6)), &fig8_fixed, &fig8, &[[0, 1, 2], [0, 5, 1]]),
        "same-direction double boundary traversal must fail"
    );
}

/// #20804: `inverted_exterior_pinch_cycles` catches non-crossing sub-tolerance pinched sub-cycles
/// whose winding opposes their own loop area (outer CCW and inner CW), while ignoring valid
/// figure-8 pinches, zero-area exterior slit whiskers, and slit-connected CW holes (`winding != 0`).
#[test]
fn inverted_pinch_cycles_detects_inside_out_lobe_and_ignores_valid_pinches() {
    let plane = poles::Face::new(EvalSurface::Plane { origin: Vec3::ZERO.into(), du: Vec3::X.into(), dv: Vec3::Y.into() }, 0.0);
    let make_boundary = |uv: &[[f64; 2]]| Boundary {
        loops: vec![seam::Loop {
            uv: uv.to_vec(),
            pts: uv.iter().map(|q| Vec3::new(q[0], q[1], 0.0)).collect(),
        }],
        segments: vec![vec![(0, 0); uv.len()]],
        lines: Vec::new(),
        reach: 0.0,
    };

    // 1. Outer CCW loop (+8) pinched at (2, 2) with an inside-out CW 3-node lobe (-2).
    let ccw_inverted = [[0.0, 0.0], [4.0, 0.0], [2.0, 2.0], [1.0, 3.0], [3.0, 3.0], [2.0, 2.0]];
    let found = inverted_exterior_pinch_cycles(&plane, &make_boundary(&ccw_inverted), 10.0);
    assert_eq!(found.len(), 1, "expected one inverted lobe: {found:?}");
    assert_eq!(found[0].1.len(), 3, "expected 3-node inverted lobe: {found:?}");

    // 2. Valid CCW figure-8 with two CCW lobes (+4 and +4).
    let ccw_fig8 = [[0.0, 0.0], [2.0, 0.0], [1.0, 2.0], [0.0, 0.0], [-2.0, 0.0], [-1.0, -2.0]];
    assert!(
        inverted_exterior_pinch_cycles(&plane, &make_boundary(&ccw_fig8), 10.0).is_empty(),
        "consistent figure-8 lobes must not be flagged"
    );

    // 3. Exterior slit whisker (2-node pinched polyline).
    let whisker = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [2.0, 2.0], [3.0, 2.0], [4.0, 2.0], [3.0, 2.0], [2.0, 2.0], [0.0, 4.0]];
    assert!(
        inverted_exterior_pinch_cycles(&plane, &make_boundary(&whisker), 10.0).is_empty(),
        "2-node exterior slit whisker must not be flagged"
    );

    // 4. Inner CW hole loop (-8) pinched with a CCW 3-node lobe (+2).
    let cw_inverted = [[2.0, 2.0], [3.0, 3.0], [1.0, 3.0], [2.0, 2.0], [4.0, 0.0], [0.0, 0.0]];
    let hole_found = inverted_exterior_pinch_cycles(&plane, &make_boundary(&cw_inverted), 10.0);
    assert_eq!(hole_found.len(), 1, "expected one inverted hole lobe: {hole_found:?}");
    assert_eq!(hole_found[0].1.len(), 3, "expected 3-node inverted hole lobe: {hole_found:?}");

    // 5. Annulus ring connected by an interior slit: outer CCW [-5,-5]..[5,5] + slit to inner
    // CW hole [-2,-2]..[2,2] + slit back must NOT be flagged (winding number wrt outer is 1).
    let annulus = [
        [-5.0, -5.0],
        [5.0, -5.0],
        [5.0, 5.0],
        [2.0, 0.0],
        [2.0, -2.0],
        [-2.0, -2.0],
        [-2.0, 2.0],
        [2.0, 2.0],
        [2.0, 0.0],
        [5.0, 5.0],
        [-5.0, 5.0],
    ];
    assert!(
        inverted_exterior_pinch_cycles(&plane, &make_boundary(&annulus), 10.0).is_empty(),
        "valid slit-connected CW hole inside outer CCW loop must not be flagged"
    );

    // 6. Non-convex polygon whose old closest-ear chord fell outside at winding 0 still gets
    // a strictly interior point.
    let recess = [
        [0.0, 0.0],
        [1.0, -100.0],
        [0.1, -5.0],
        [0.1, 5.0],
        [0.8, 0.0],
        [2.0, 8.0],
        [1.0, 100.0],
    ];
    let pt = interior_point(&recess).expect("non-convex recess must produce an interior witness");
    assert_ne!(winding_number(&recess, pt), 0, "witness {pt:?} fell outside polygon");
}

/// #35050: a long helical pipe (disc of radius 1 swept along a helix of radius 10 and pitch 5,
/// 40 turns) meshed at a fine chord (2.5e-4 mm) must stay closed and hold the body's volume to
/// 1e-3, without depth-first bisection starving the later turns of edge nodes or grid lines.
#[test]
fn issue_35050_forty_turn_helical_pipe_holds_volume_at_fine_chord() {
    use std::collections::{HashMap, HashSet};
    use solidcore_ops::sweep::{Curve, screw_sweep};

    let tangent = Vec3::new(0.0, std::f64::consts::TAU * 10.0, 5.0).normalized().unwrap();
    let circle = Curve::Arc {
        center: [10.0, 0.0, 0.0],
        axis: [tangent.x, tangent.y, tangent.z],
        reference: [1.0, 0.0, 0.0],
        radius: 1.0,
        start: 0.0,
        end: std::f64::consts::TAU,
    };
    for turns in [3.0, 40.0] {
        let pipe = screw_sweep(std::slice::from_ref(&circle), [0.0; 3], [0.0, 0.0, 1.0], 5.0, turns, None, 5e-4).unwrap();
        let exact_vol = pipe.volume(1e-6).unwrap();
        let (rec, _) = pipe.to_record().unwrap();
        let mut lo = [f64::MAX; 3];
        let mut hi = [f64::MIN; 3];
        for v in &rec.vertices {
            for k in 0..3 {
                lo[k] = lo[k].min(v.point[k]);
                hi[k] = hi[k].max(v.point[k]);
            }
        }
        let d = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
        let diag = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(200.0);
        let tol = (diag * 5e-5).clamp(1e-5, 2.5e-4);
        let (p, stats) = plan(&rec, &crate::MeshTolerance::chord(tol), diag).unwrap();
        assert!(stats.unmeshed.is_empty(), "{turns} turns: unmeshed {:?}", stats.unmeshed);
        let (m, refused) = p.evaluate();
        assert!(refused.is_empty(), "{turns} turns: refused {refused:?}");

        let mut id: HashMap<[u64; 3], usize> = HashMap::new();
        let ids: Vec<usize> = m
            .positions
            .iter()
            .map(|q| {
                let n = id.len();
                *id.entry([q.x.to_bits(), q.y.to_bits(), q.z.to_bits()]).or_insert(n)
            })
            .collect();
        let mut uses: HashMap<(usize, usize), usize> = HashMap::new();
        let mut seen: HashSet<[usize; 3]> = HashSet::new();
        let mut degenerate = 0usize;
        let mut vol = 0.0;
        let o = m.positions.first().copied().unwrap_or(solidcore_record::Vec3::ZERO);
        for t in &m.triangles {
            let [a, b, c] = t.map(|i| ids[i as usize]);
            let mut sorted = [a, b, c];
            sorted.sort_unstable();
            if a == b || b == c || a == c || !seen.insert(sorted) {
                degenerate += 1;
                continue;
            }
            for e in [(a, b), (b, c), (c, a)] {
                *uses.entry(e).or_default() += 1;
            }
            let [pa, pb, pc] = t.map(|i| m.positions[i as usize] - o);
            vol += (pa.x * (pb.y * pc.z - pb.z * pc.y) - pa.y * (pb.x * pc.z - pb.z * pc.x) + pa.z * (pb.x * pc.y - pb.y * pc.x)) / 6.0;
        }
        let open = uses.iter().filter(|&(&(i, j), &n)| n != 1 || uses.get(&(j, i)).copied() != Some(1)).count();
        let rel = (vol - exact_vol).abs() / exact_vol;
        assert_eq!((open, degenerate), (0, 0), "{turns} turns: mesh not closed (open={open}, degenerate={degenerate})");
        assert!(rel <= 1e-3, "{turns} turns: mesh volume {vol:.2} vs exact {exact_vol:.2} (rel {rel:.4})");
        for edge in &stats.edges_capped {
            assert!(edge.sag <= 1e-2, "{turns} turns: capped edge {} sag {}", edge.edge, edge.sag);
        }
    }
}

/// The chord index finds every chord near a point, also one too long to file in each cell it
/// crosses: a 10 km chord among 50,000 short ones (so its cells are about 200 m and it would need
/// 100,000 of them, past the 4,096 filed) answers a point 0.5 off its middle with 0.5, as the
/// distance to every chord measured directly does. Filed at 4,096 places only, 12 cells apart,
/// it lay outside the two cells searched around the point, and the gap came back as the reach.
#[test]
fn the_chord_index_finds_a_chord_too_long_to_file_everywhere() {
    let long = edges::Nodes { points: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0e7, 0.0, 0.0)], ..Default::default() };
    let short = edges::Nodes { points: (0..=50_000).map(|i| Vec3::new(f64::from(i) * 1.0e-3, 1.0e6, 0.0)).collect(), ..Default::default() };
    let nodes = [long, short];
    let reach = 1.0;
    let index = ChordIndex::new(&[0, 1], &nodes, reach);
    let direct = |p: Vec3| {
        let mut gap = reach;
        for n in &nodes {
            for w in n.points.windows(2) {
                if let [a, b] = w {
                    let d = *b - *a;
                    let along = (p - *a).dot(d) / d.dot(d);
                    let at = if along <= 0.0 {
                        *a
                    } else if along >= 1.0 {
                        *b
                    } else {
                        *a + d * along
                    };
                    gap = gap.min((at - p).length());
                }
            }
        }
        gap
    };
    for x in [1220.0, 5.0e6, 9.9999e6] {
        let p = Vec3::new(x, 0.5, 0.0);
        let found = index.nearest(&[p], reach, |_| true);
        assert!((found - direct(p)).abs() < 1e-9, "at x = {x}: index {found}, direct {}", direct(p));
        assert!((found - 0.5).abs() < 1e-9, "at x = {x}: {found}");
    }
}

/// Every edge's gap is what measuring each of its nodes against every chord of its faces' other
/// edges gives, to the last bit, though only edges whose boxes come near are measured and only the
/// grid cells that can hold a chord in reach are searched: on bodies with holes, seams, coils and a
/// thread, from the display's own reach (nearly every edge has nothing near) to half the body, and
/// at a reach near the largest number there is.
#[test]
fn edge_gaps_are_those_of_every_chord_measured_directly() {
    use crate::fixtures::{fixture, size_of};
    let to_chord = |p: Vec3, a: Vec3, b: Vec3| {
        let d = b - a;
        let along = (p - a).dot(d);
        if along <= 0.0 {
            (p - a).length()
        } else if along >= d.dot(d) {
            (p - b).length()
        } else {
            (a + d * (along / d.dot(d)) - p).length()
        }
    };
    let (mut near, mut clear) = (0, 0);
    for name in ["box_with_hole", "plate_with_holes_touching_at_points", "plate_990_with_small_hole", "cylinder_with_cross_hole", "disc_with_boss_tangent_inside_its_rim", "smlib_coil_lower_half", "smlib_thread_in_bore", "smlib_thread_run_out", "torus_22_4"] {
        let b = fixture(name);
        let tol = 1e-3 * size_of(name);
        let rules = size::Rules { tol, max_len: f64::INFINITY, turn: None, focus: None };
        let nodes: Vec<edges::Nodes> = (0..b.edges.len()).map(|e| edges::sample_edge(&b, e, &rules, f64::INFINITY).unwrap()).collect();
        for reach in [2.0 * tol, 50.0 * tol, 500.0 * tol, 8e307] {
            let gaps = edge_gaps(&b, &nodes, reach);
            let mut direct = vec![reach; nodes.len()];
            for f in &b.faces {
                let es: Vec<usize> = face_edges(f).map(|oe| oe.edge as usize).collect();
                for &e in es.iter().filter(|&&e| !matches!(b.edges[e].curve, Curve::Line { .. })) {
                    for &k in es.iter().filter(|&&k| k != e && !b.edges[k].vertices.iter().any(|v| b.edges[e].vertices.contains(v))) {
                        for w in nodes[k].points.windows(2) {
                            for &p in &nodes[e].points {
                                direct[e] = direct[e].min(to_chord(p, w[0], w[1]));
                            }
                        }
                    }
                }
            }
            for (e, (g, d)) in gaps.iter().zip(&direct).enumerate() {
                assert_eq!(g.to_bits(), d.to_bits(), "{name}, reach {reach}, edge {e}: {g}, directly {d}");
                if *d < reach {
                    near += 1;
                } else {
                    clear += 1;
                }
            }
        }
    }
    assert!(near > 10 && clear > 10, "both kinds are tried: {near} near, {clear} clear");
}

/// A plate's holes with nothing within the reach of each other give no pair to measure, so the
/// display mesh of a plate with many holes builds no index and searches no cell for them; a reach
/// wider than the space between them gives each hole its neighbours, once per pair.
#[test]
fn holes_out_of_reach_of_each_other_are_not_measured() {
    // 20 x 20 holes of radius 2.5, 11 apart: 6 of plate between neighbours, 10.6 across a diagonal.
    let ring = |cx: f64, cy: f64| -> Vec<Vec3> {
        (0..=24).map(|i| f64::from(i) * std::f64::consts::TAU / 24.0).map(|a| Vec3::new(cx + 2.5 * det::cos(a), cy + 2.5 * det::sin(a), 0.0)).collect()
    };
    let holes: Vec<Vec<Vec3>> = (0..20).flat_map(|i| (0..20).map(move |j| (11.0 * f64::from(i), 11.0 * f64::from(j)))).map(|(x, y)| ring(x, y)).collect();
    let all: Vec<usize> = (0..holes.len()).collect();
    let pairs = |reach: f64| {
        let boxes: Vec<EdgeBox> = holes.iter().map(|h| EdgeBox::new(h, reach)).collect();
        let mut pairs = Vec::new();
        near_edges(&all, &boxes, |_| true, |a, b| pairs.push((a, b)));
        pairs
    };
    assert!(pairs(0.6).is_empty(), "{:?}", pairs(0.6));
    // Boxes, not circles: a diagonal neighbour's box is 6 away in both directions as well.
    let near = pairs(6.5);
    assert_eq!(near.len(), 2 * 20 * 19 + 2 * 19 * 19);
    let once: std::collections::BTreeSet<(usize, usize)> = near.iter().map(|&(a, b)| (a.min(b), a.max(b))).collect();
    assert_eq!(once.len(), near.len(), "each pair once");
}

/// Many short straight edges, all within the reach of each other, beside one round hole: only the
/// hole is paired with them, once each, so the pairs grow with the edges, not with their square
/// (3,600 square holes gave over 100 million pairs of straight edges, 1.6 GB, none of them used).
/// The hole's number puts it first, amid and last in the sweep's order.
#[test]
fn straight_edges_are_not_paired_with_each_other() {
    let square = |x: f64, y: f64| {
        let c = [Vec3::new(x, y, 0.0), Vec3::new(x + 0.02, y, 0.0), Vec3::new(x + 0.02, y + 0.02, 0.0), Vec3::new(x, y + 0.02, 0.0)];
        [vec![c[0], c[1]], vec![c[1], c[2]], vec![c[2], c[3]], vec![c[3], c[0]]]
    };
    let sides: Vec<Vec<Vec3>> = (0..900).flat_map(|i| square(0.08 * f64::from(i % 30), 0.08 * f64::from(i / 30))).collect();
    for at in [-2.0, 1.2, 4.4] {
        let hole: Vec<Vec3> = (0..=24).map(|i| f64::from(i) * std::f64::consts::TAU / 24.0).map(|a| Vec3::new(at + det::cos(a), 1.2 + det::sin(a), 0.0)).collect();
        let boxes: Vec<EdgeBox> = sides.iter().chain([&hole]).map(|e| EdgeBox::new(e, 10.0)).collect();
        let (all, round) = ((0..boxes.len()).collect::<Vec<usize>>(), sides.len());
        let mut met = vec![0; sides.len()];
        near_edges(&all, &boxes, |e| e == round, |a, b| {
            assert!((a == round) != (b == round), "{a} and {b}");
            met[a.min(b)] += 1;
        });
        assert!(met.iter().all(|&n| n == 1), "hole at {at}: every side once");
    }
}

/// However large the reach, a point's search takes in at most four cells along each axis: the reach
/// is no more than one cell. At 8e307 the range was once worked out as a length, overflowed, and
/// ran over every cell there is.
#[test]
fn a_search_takes_in_few_cells_at_any_reach() {
    let line = edges::Nodes { points: vec![Vec3::new(-20.0, 3.0, 0.0), Vec3::new(20.0, 3.0, 0.0)], params: vec![0.0, 1.0], ..edges::Nodes::default() };
    for reach in [1e-6, 0.5, 40.0, 1e100, 1e307, 8e307, 1.7e308, f64::MAX, f64::INFINITY] {
        let index = ChordIndex::new(&[0], std::slice::from_ref(&line), reach);
        for p in [Vec3::ZERO, Vec3::new(-19.0, 2.9, 7.0), Vec3::new(1e6, -1e6, 0.1)] {
            for (from, to) in index.cells_near(p, reach) {
                assert!((0..4).contains(&(to - from)), "reach {reach}, {p:?}: cells {from} to {to}");
            }
        }
        let found = index.nearest(&[Vec3::ZERO], reach, |_| true);
        assert_eq!(found, reach.min(3.0), "reach {reach}");
    }
}

/// Each rule of a stopped chord shows in its excess alone: a chord within every other rule that
/// breaks just one has an excess above 1 from that rule, and below 1 with it left out. Here the
/// direction across the chord (0.75 quarter turn against half a quarter turn: 1.5), the bend past
/// the facet angle (0.3 rad against 0.1: 3), and the turn across the chord past the facet angle
/// (0.3 rad against 0.1: 3), each with every other measure well inside its limit.
#[test]
fn a_stopped_chords_excess_counts_each_rule_on_its_own() {
    use super::edges::{Chord, excess};
    use super::size::Turn;
    let quiet = Chord { length: 0.1, sag: 1e-4, bend: 0.0, across: 0.0, across_sag: 0.0 };
    let angle = Some(Turn { angle: 0.1, floor: 1e-6 });
    let (tol, h) = (0.01, 1.0);
    assert!(excess(angle, tol, h, quiet) < 0.2, "{}", excess(angle, tol, h, quiet));
    let quarter = std::f64::consts::FRAC_PI_2;
    let direction = Chord { across: 0.75 * quarter, ..quiet };
    assert!((excess(None, tol, h, direction) - 1.5).abs() < 1e-6, "{}", excess(None, tol, h, direction));
    let bent = Chord { bend: 0.3, ..quiet };
    assert!((excess(angle, tol, h, bent) - 3.0).abs() < 1e-9, "{}", excess(angle, tol, h, bent));
    assert!(excess(None, tol, h, bent) < 1.0, "without the facet angle the bend is inside its quarter turn");
    let across = Chord { across: 0.3, across_sag: 1e-3, ..quiet };
    assert!((excess(angle, tol, h, across) - 3.0).abs() < 1e-9, "{}", excess(angle, tol, h, across));
    assert!(excess(None, tol, h, across) < 1.0, "without the facet angle the turn is inside half a quarter turn");
}

/// A three-sided patch from the origin (its side at the pole) to the straight side x = 26.9 mm,
/// twisted at the tip, as one open sheet: a quadratic Bézier in u and v. `to_pole`: the same
/// surface with u and v both turned round, so the pole is the end of u, not its start.
fn twisted_tip(to_pole: bool) -> brep::Brep {
    let bezier = || vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let rows = [
        [[0.0; 3]; 3],
        [[13.45, -4.15, -2.2], [13.45, 0.0, 1.63], [13.45, 4.15, 2.2]],
        [[26.9, -8.3, 0.0], [26.9, 0.0, 0.0], [26.9, 8.3, 0.0]],
    ];
    let column = |j: usize| Curve::Spline { knots: bezier(), points: rows.iter().map(|r| r[j]).collect() };
    let side = Curve::Spline { knots: bezier(), points: rows[2].to_vec() };
    let mut points: Vec<Vec<[f64; 3]>> = rows.iter().map(|r| r.to_vec()).collect();
    if to_pole {
        points.reverse();
        points.iter_mut().for_each(|r| r.reverse());
    }
    let at = |u: f64, v: f64| if to_pole { [1.0 - u, 1.0 - v] } else { [u, v] };
    let line = |a: [f64; 2], b: [f64; 2]| brep::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![a, b] };
    // Each edge with its vertices, its direction in the loop and its pcurve.
    let uses = [
        (column(0), [0, 1], true, line(at(0.0, 0.0), at(1.0, 0.0))),
        (side, [1, 2], true, line(at(1.0, 0.0), at(1.0, 1.0))),
        (column(2), [0, 2], false, line(at(0.0, 1.0), at(1.0, 1.0))),
    ];
    let (mut edges, mut lp) = (Vec::new(), Vec::new());
    for (k, (curve, vertices, forward, pcurve)) in uses.into_iter().enumerate() {
        let k = k as u32;
        let used = brep::EdgeUseRef { face: 0, r#loop: 0, position: k, upper: !forward };
        edges.push(brep::Edge { curve, nurbs: None, interval: [0.0, 1.0], vertices, tolerance: 1e-7, uses: vec![used] });
        lp.push(brep::OrientedEdge { edge: k, forward, pcurve: pcurve.into() });
    }
    brep::Brep {
        version: 4,
        tolerance: 1e-6,
        regions: vec![brep::Region { shells: vec![0], void: false }],
        shells: vec![Shell::Faces { faces: vec![brep::OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
        faces: vec![brep::Face {
            surface: brep::Surface::Spline { u_knots: bezier(), v_knots: bezier(), points },
            nurbs: None,
            domain: [[0.0, 1.0]; 2],
            loops: vec![Loop::Edges { edges: lp }],
        }],
        edges,
        vertices: [rows[0][0], rows[2][0], rows[2][2]].map(|point| brep::Vertex { point, tolerance: 1e-7 }).to_vec(),
    }
}

/// A piece of z = xy / 20 over 0 <= x <= 10 from the straight line y = 0 up, on a spline whose u
/// lines bend: y = 2v + g(u), g the cubic with the Bezier coefficients 0, `g1`, `g2`, 0. Its side on
/// y = 0 is straight in space, a line or a spline, and v = -g(u) / 2 in (u, v).
fn ruled_beside_a_line([g1, g2]: [f64; 2], spline: bool) -> brep::Brep {
    // g and u g, both of degree 4.
    let bent = [0.0, 0.75 * g1, 0.5 * (g1 + g2), 0.75 * g2, 0.0];
    let along = [0.0, 0.0, 0.5 * g1, 0.75 * g2, 0.0];
    let column = |k: usize, v: f64| {
        let u = k as f64 / 4.0;
        [10.0 * u, 2.0 * v + bent[k], 0.5 * (2.0 * v * u + along[k])]
    };
    let quartic = || [vec![0.0; 5], vec![1.0; 5]].concat();
    let points: Vec<Vec<[f64; 3]>> = (0..5).map(|k| vec![column(k, -1.0), column(k, 1.0)]).collect();
    let cubic = || vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let straight = |a: [f64; 2], b: [f64; 2]| brep::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![a, b] };
    let corners = [[0.0; 3], [10.0, 0.0, 0.0], [10.0, 2.0, 1.0], [0.0, 2.0, 0.0]];
    let side = |a: usize, b: usize| Curve::Line { start: corners[a], end: corners[b] };
    let low = if spline {
        Curve::Spline { knots: cubic(), points: (0..4).map(|k| [10.0 * k as f64 / 3.0, 0.0, 0.0]).collect() }
    } else {
        side(0, 1)
    };
    let bent = brep::Curve2::Spline { knots: cubic(), points: vec![[0.0, 0.0], [1.0 / 3.0, -0.5 * g1], [2.0 / 3.0, -0.5 * g2], [1.0, 0.0]] };
    let high = Curve::Spline { knots: quartic(), points: (0..5).map(|k| column(k, 1.0)).collect() };
    let sides = [
        (low, bent, [0, 1], true),
        (side(1, 2), straight([1.0, 0.0], [1.0, 1.0]), [1, 2], true),
        (high, straight([0.0, 1.0], [1.0, 1.0]), [3, 2], false),
        (side(0, 3), straight([0.0, 0.0], [0.0, 1.0]), [0, 3], false),
    ];
    let (mut edges, mut lp) = (Vec::new(), Vec::new());
    for (k, (curve, pcurve, vertices, forward)) in sides.into_iter().enumerate() {
        let k = k as u32;
        edges.push(brep::Edge {
            curve,
            nurbs: None,
            interval: [0.0, 1.0],
            vertices,
            tolerance: 1e-7,
            uses: vec![brep::EdgeUseRef { face: 0, r#loop: 0, position: k, upper: !forward }],
        });
        lp.push(brep::OrientedEdge { edge: k, forward, pcurve: pcurve.into() });
    }
    brep::Brep {
        version: 4,
        tolerance: 1e-6,
        regions: vec![brep::Region { shells: vec![0], void: false }],
        shells: vec![Shell::Faces { faces: vec![brep::OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
        faces: vec![brep::Face {
            surface: brep::Surface::Spline { u_knots: quartic(), v_knots: vec![-1.0, -1.0, 1.0, 1.0], points },
            nurbs: None,
            domain: [[0.0, 1.0], [-1.0, 1.0]],
            loops: vec![Loop::Edges { edges: lp }],
        }],
        edges,
        vertices: corners.map(|point| brep::Vertex { point, tolerance: 1e-7 }).to_vec(),
    }
}

/// A face ends at its straight edge though the edge bends in the face's (u, v), as a chamfer's
/// face does where a second chamfer runs it on: joined there by whole straight steps, the face
/// was drawn past the edge. No step leaves the edge by more than 5 microns, or the chord where that
/// is finer, also where the edge bends both ways there: the step across the middle of the S meets
/// it at its own middle. An edge that is straight there too is not divided for it.
#[test]
fn a_face_ends_at_a_straight_edge_that_bends_in_its_parameters() {
    use solidcore_record::Vec3 as P;
    for spline in [false, true] {
        let bows = [0.0, 0.3, -0.02, -0.1, -0.3, -0.9].map(|bow| ([4.0 * bow / 3.0; 2], 60));
        for ([g1, g2], most) in bows.into_iter().chain([([4.0, -4.0], 200), ([-4.0, 4.0], 200)]) {
            let b = ruled_beside_a_line([g1, g2], spline);
            let g = |u: f64| 3.0 * u * (1.0 - u) * (g1 * (1.0 - u) + g2 * u);
            b.validate().unwrap();
            for tol in [0.1, 0.02, 0.001] {
                let what = format!("bends {g1} {g2}, spline {spline}, chord {tol}");
                let (p, stats) = plan(&b, &crate::MeshTolerance::chord(tol), 10.3).unwrap();
                assert!(stats.unmeshed.is_empty() && stats.lenient.is_empty(), "{what}: {stats:?}");
                let (m, refused) = p.evaluate();
                assert!(refused.is_empty(), "{what}: {refused:?}");
                // Between the places a step is looked at, a cubic leaves it by up to 2.7 % more.
                let limit = 1.03 * f64::min(tol, 0.005);
                let past = m.positions.iter().map(|q| -q.y).fold(0.0, f64::max);
                assert!(past <= limit, "{what}: drawn {past} mm past the edge");
                let xs: Vec<f64> = p.edges[0].iter().map(|q| q.x).collect();
                let leaves = xs.windows(2).flat_map(|w| {
                    let [a, b] = [w[0] / 10.0, w[1] / 10.0];
                    (1..40).map(move |k| {
                        let t = f64::from(k) / 40.0;
                        (g(a + (b - a) * t) - g(a) - (g(b) - g(a)) * t).abs()
                    })
                });
                let leaves = leaves.fold(0.0, f64::max);
                assert!(leaves <= limit, "{what}: a step leaves the edge by {leaves} mm");
                assert!(xs.len() <= most, "{what}: {} nodes", xs.len());
                // The surface itself, whatever its parameters: no point of a triangle leaves it by
                // more than the chord, and few triangles do.
                let off = |q: P| (q.z - q.x * q.y / 20.0).abs() / (1.0 + (q.x * q.x + q.y * q.y) / 400.0).sqrt();
                let mean = |t: &[P]| t.iter().fold(P::ZERO, |a, &q| a + q) * (1.0 / t.len() as f64);
                let far = m.triangles.iter().flat_map(|t| {
                    let [a, b, c] = t.map(|i| m.positions[i as usize]);
                    [mean(&[a, b, c]), mean(&[a, b]), mean(&[b, c]), mean(&[c, a])]
                });
                let far = far.map(off).fold(0.0, f64::max);
                assert!(far <= 1.05 * tol, "{what}: {far} mm off the surface");
            }
        }
    }
}

/// A 30 x 30 x 10 block with a notch between a flat wall and a hollow cone wall, the corner between
/// them chamfered by 1 mm, then the flat wall's top edge by 0.3 mm, as SolidCraft builds it. The
/// second chamfer runs the first one's face on, and its top edge, straight in space, bends there in
/// (u, v). The display ends the face at that edge, at the block's top (it stood 0.036 mm above it),
/// and divides it by how far its triangles leave the surface, not by how the parameters slip along
/// it: under 100 triangles, where that took 11 000 at a chord of 0.05 mm and stopped at the most points a
/// face may take at 0.005 mm.
#[test]
fn a_chamfer_face_run_on_to_a_second_chamfer_ends_at_its_edge_with_few_triangles() {
    let b = crate::fixtures::fixture("chamfer_run_on_to_a_second_chamfer");
    let face = b.faces.iter().position(|f| matches!(f.surface, brep::Surface::RationalSpline { .. })).expect("the first chamfer's face");
    for tol in [0.05, 0.02, 0.005] {
        let (p, stats) = plan(&b, &crate::MeshTolerance::chord(tol), 44.0).unwrap();
        assert!(stats.unmeshed.is_empty() && stats.lenient.is_empty() && stats.over_tolerance.is_empty(), "chord {tol}: {stats:?}");
        let (m, refused) = p.evaluate();
        assert!(refused.is_empty(), "chord {tol}: {refused:?}");
        let top = m.positions.iter().map(|q| q.z).fold(f64::NEG_INFINITY, f64::max);
        assert!(top <= 1e-6, "chord {tol}: drawn {top} mm above the top");
        let count = m.tri_face.iter().filter(|&&f| f as usize == face).count();
        assert!(count <= 100, "chord {tol}: {count} triangles");
        let volume = m.triangles.iter().map(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            a.dot(b.cross(c)) / 6.0
        });
        let volume: f64 = volume.sum();
        assert!((volume - 6_897.934_06).abs() <= 250.0 * tol, "chord {tol}: {volume} mm3");
    }
}

/// A small three-sided face of a large body, its edges whole and its inside divided along u by
/// the facet angle, meshes whichever end of u its pole is at. With the pole at the start both
/// sides that leave it were joined to every inner node from the pole itself: the two copies of
/// the pole made the same triangles both ways round, and the face was refused ("triangulation
/// does not follow the boundary") and filled leniently.
#[test]
fn a_face_with_a_pole_meshes_whichever_end_of_u_the_pole_is_at() {
    for to_pole in [false, true] {
        let b = twisted_tip(to_pole);
        b.validate().unwrap();
        let size = 31_000.0;
        let (p, stats) = plan(&b, &crate::MeshTolerance::display_of(size), size).unwrap();
        assert_eq!((stats.lenient, stats.unmeshed), (vec![], vec![]), "to the pole: {to_pole}");
        assert_eq!(stats.structured, 1, "to the pole: {to_pole}");
        // Whole edges: the case is the strips' (a node on them would part the inner nodes).
        assert!(p.edges.iter().all(|e| e.len() == 2), "{:?}", p.edges);
        // In space every edge is a side of one triangle and every other side of two, once each
        // way: the two copies of the pole are one point.
        let (m, refused) = p.evaluate();
        assert!(refused.is_empty(), "{refused:?}");
        let key = |i: u32| {
            let q = m.positions[i as usize];
            [q.x, q.y, q.z].map(|x| (x + 0.0).to_bits())
        };
        let mut sides: HashMap<_, i32> = HashMap::new();
        for t in &m.triangles {
            for e in 0..3 {
                *sides.entry((key(t[e]), key(t[(e + 1) % 3]))).or_default() += 1;
            }
        }
        assert!(sides.values().all(|n| *n == 1), "a side used twice one way, to the pole: {to_pole}");
        let open = sides.keys().filter(|(a, b)| !sides.contains_key(&(*b, *a))).count();
        assert_eq!(open, 3, "to the pole: {to_pole}");
    }
}

/// #33085: the edges of a long thread or coil have thousands of nodes, and their gaps are looked for
/// on the worker pool, a run of an edge's nodes at a time. They are still what measuring every
/// node against every chord gives, to the last bit, on edges long enough to be shared out: one
/// at least on either body, the coil's 0.2 of its size from the circle at its other end.
#[test]
fn edge_gaps_of_long_edges_are_those_of_every_chord() {
    use crate::fixtures::{fixture, size_of};
    for name in ["smlib_coil_lower_half", "smlib_thread_in_bore"] {
        let b = fixture(name);
        let mut tol = 1e-3 * size_of(name);
        let sampled = |tol: f64| -> Vec<edges::Nodes> {
            let rules = size::Rules { tol, max_len: f64::INFINITY, turn: None, focus: None };
            (0..b.edges.len()).map(|e| edges::sample_edge(&b, e, &rules, f64::INFINITY).unwrap()).collect()
        };
        let long = |n: &edges::Nodes| n.points.len() > crate::par::SHARED + 100;
        let reach = 0.25 * size_of(name);
        let (mut nodes, mut gaps) = (Vec::new(), Vec::new());
        for _ in 0..12 {
            nodes = sampled(tol);
            gaps = edge_gaps(&b, &nodes, reach);
            if nodes.iter().zip(&gaps).any(|(n, gap)| long(n) && *gap < reach) {
                break;
            }
            tol *= 0.25;
        }
        // Every pair of chords costs the square of their number: a few long edges are enough, two
        // with a neighbour in reach and one without.
        let of = |near: bool| -> Vec<usize> { (0..gaps.len()).filter(|&e| long(&nodes[e]) && (gaps[e] < reach) == near).collect() };
        let (near, far) = (of(true), of(false));
        assert!(!near.is_empty(), "{name}: no long edge near another");
        for &e in near.iter().take(2).chain(far.first()) {
            let gap = gaps[e];
            let mut direct = reach;
            for f in &b.faces {
                let es: Vec<usize> = face_edges(f).map(|oe| oe.edge as usize).collect();
                if !es.contains(&e) || matches!(b.edges[e].curve, Curve::Line { .. }) {
                    continue;
                }
                for &k in es.iter().filter(|&&k| k != e && !b.edges[k].vertices.iter().any(|v| b.edges[e].vertices.contains(v))) {
                    for w in nodes[k].points.windows(2) {
                        let (a, d) = (w[0], w[1] - w[0]);
                        for &p in &nodes[e].points {
                            let along = (p - a).dot(d);
                            let foot = if along <= 0.0 { p - a } else if along >= d.dot(d) { p - w[1] } else { a + d * (along / d.dot(d)) - p };
                            direct = direct.min(foot.length());
                        }
                    }
                }
            }
            assert_eq!(gap.to_bits(), direct.to_bits(), "{name}, edge {e}: {gap}, directly {direct}");
        }
    }
}
