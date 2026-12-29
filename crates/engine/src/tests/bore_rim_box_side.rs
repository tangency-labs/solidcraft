//! A box whose side stops a hair inside a bore with chamfered rims, combined with the tube.

use super::*;

/// The area under a circle of radius `r` about the origin from its height at 0 to `y`, on one side.
fn half_disc(y: f64, r: f64) -> f64 {
    let u = (y / r).clamp(-1.0, 1.0);
    0.5 * (y * (r * r - y * y).max(0.0).sqrt() + r * r * u.det_asin())
}

/// The material of a tube (bore `bore`, height `height` down from z = 0, both rims chamfered by
/// `chamfer`) in a box `width` wide, across the bore's axis, that reaches from `near` to `far` off
/// it and from `z[0]` to `z[1]`, inside the tube's outside: the box's section less the bore's,
/// summed over the height by Gauss-Legendre's three points on 4000 slices of each span.
fn material([bore, height, chamfer]: [f64; 3], width: f64, [near, far]: [f64; 2], z: [f64; 2]) -> f64 {
    let section = |z: f64| {
        let depth = (-z).min(z + height);
        let r = bore + (chamfer - depth).max(0.0);
        width * (far - near) - 2.0 * (half_disc(far.min(r), r) - half_disc(near, r))
    };
    let (lo, hi) = (z[0].max(-height), z[1].min(0.0));
    let mut stops = vec![lo];
    stops.extend([-height + chamfer, -chamfer].into_iter().filter(|s| *s > lo && *s < hi));
    stops.push(hi);
    let mut sum = 0.0;
    for span in stops.windows(2) {
        let h = (span[1] - span[0]) / 4000.0;
        for k in 0..4000 {
            let mid = span[0] + (f64::from(k) + 0.5) * h;
            let off = h / 2.0 * 0.6_f64.sqrt();
            sum += h / 18.0 * (5.0 * section(mid - off) + 8.0 * section(mid) + 5.0 * section(mid + off));
        }
    }
    sum
}

/// #37299. The side's plane crosses each rim of the bore twice, 0.005 to 0.01 mm apart. 0.70.0 and 0.71.0
/// kept the two crossings apart and refused the first five: an edge between them shorter than its
/// tolerance, or the intersection loop left open. One vertex holds both, as in 0.69.0, where the
/// combine is refused with two. In the last two they are 0.019 and 0.0135 mm apart, too far for one
/// vertex: 0.69.0 refused those, 0.70.0 not.
#[test]
fn a_box_side_a_hair_inside_a_chamfered_bore_combines() {
    // [outside, bore, height, chamfer], the box's corner and sizes, the axis its side faces along
    type Case = ([f64; 4], [f64; 3], [f64; 3], usize, &'static str);
    let cases: [Case; 7] = [
        (
            [14.597706276681706, 5.839082510672682, 40.0, 0.5],
            [2.1109134063070236, -11.692162804137539, -39.8],
            [3.7281674735527277, 23.989660284890384, 38.3],
            0,
            "cut",
        ),
        ([7.5, 3.0, 20.0, 0.6], [-6.452014344875027, 1.4709222744269468, -21.2], [12.901598091326509, 1.529073699076997, 19.6], 1, "cut"),
        ([6.0, 3.0, 20.0, 0.6], [1.933629653997007, -4.638628738913502, -14.0], [1.0663687592210471, 9.182670184766767, 15.5], 0, "cut"),
        ([5.1, 3.0, 20.0, 0.6], [-3.818019417549073, 1.8661132087460168, -19.76], [7.636038835098146, 1.1338840731570965, 21.26], 1, "cut"),
        ([15.0, 7.5, 40.0, 1.5], [-7.4999995478216555, -12.083162698234007, -41.2], [3.3732151043229717, 24.166325396468014, 38.7], 0, "intersect"),
        ([12.75, 7.5, 27.5, 0.5], [3.682168377252433, -9.599200888631925, -28.7], [3.81782561860719, 19.19840177726385, 28.45], 0, "intersect"),
        ([12.75, 7.5, 27.5, 1.0], [-9.545117728157049, -7.499996938653323, -19.25], [19.090235456314097, 5.635605032746781, 20.75], 1, "intersect"),
    ];
    for (n, ([outside, bore, height, chamfer], corner, size, axis, operation)) in cases.into_iter().enumerate() {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, -height], "radius": outside, "height": height, "axis": [0, 0, 1], "body_name": "Tube"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, -height - 5.0], "radius": bore, "height": height + 10.0, "axis": [0, 0, 1], "operation": "cut", "targets": ["Tube"]}),
        );
        run(&mut s, "solid.chamfer", json!({"edges": [[-bore, 0, -height], [-bore, 0, 0]], "distance": chamfer}));
        run(&mut s, "solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": "Box"}));
        run(&mut s, "solid.combine", json!({"target": "Tube", "tools": ["Box"], "operation": operation}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "case {n}: {:?}", s.model.results);

        let (a, b) = (corner[axis].abs(), (corner[axis] + size[axis]).abs());
        let inside = material([bore, height, chamfer], size[1 - axis], [a.min(b), a.max(b)], [corner[2], corner[2] + size[2]]);
        // Each chamfered rim is a frustum: the bore's circle grown by `chamfer` over `chamfer`.
        let rim = PI * chamfer * (bore * bore + bore * chamfer + chamfer * chamfer / 3.0);
        let tube = PI * outside * outside * height - PI * bore * bore * (height - 2.0 * chamfer) - 2.0 * rim;
        let expected = if operation == "cut" { tube - inside } else { inside };
        let m = run(&mut s, "inspect.measure", json!({}));
        // What the box keeps lies on both sides of the bore, in two pieces.
        assert_eq!(m["body_count"], if operation == "cut" { 1 } else { 2 }, "case {n}: {m}");
        let volume = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(volume, expected) < 1e-7, "case {n}: {volume}, expected {expected}");
        assert!(s.model.state().bodies.iter().all(|b| b.body.validity().is_empty()), "case {n}");
    }
}

/// Tubes a quarter of a millimetre high and less, joined with and cut by a box whose side stops a hair
/// inside their chamfered bore: 0.72.0 joined both right. The first one's joined wall lies further off the tube's than
/// its own small tolerance, and the kernel reads most of the second one's upper chamfer as not there:
/// neither proves the body wrong.
#[test]
fn a_box_a_hair_inside_the_bore_of_a_tiny_tube_combines() {
    tiny_tube_and_box(
        [0.21601988115589227, 0.1316647713617975, 0.24811493722245348, 0.011988015631998616],
        [0.13163637030105366, -0.2592238573870707, -0.02481149372224535],
        [0.12758748708601705, 0.5184477147741414, 0.2977379246669442],
    );
    tiny_tube_and_box(
        [0.2846618885228835, 0.15777567562474568, 0.1364678557896244, 0.03881039166334037],
        [0.15774341112527096, -0.3415942662274602, -0.01364678557896244],
        [0.18385085510218924, 0.6831885324549204, 0.16376142694754928],
    );
}

/// Joins the tube (`outside` and `bore` radius, height, chamfer) with the box as they are, then joins and
/// cuts the two turned together, and holds each volume against the formula. (The kernel does not cut the
/// first tube unturned, as in 0.72.0.)
fn tiny_tube_and_box([outside, bore, height, chamfer]: [f64; 4], corner: [f64; 3], size: [f64; 3]) {
    let (near, far) = (corner[0], corner[0] + size[0]);
    let rim = PI * chamfer * (bore * bore + bore * chamfer + chamfer * chamfer / 3.0);
    let tube = PI * outside * outside * height - PI * bore * bore * (height - 2.0 * chamfer) - 2.0 * rim;
    // what the two share: the tube's outside past the box's side, less the bore's part there
    let bored = size[1] * size[0] * height - material([bore, height, chamfer], size[1], [near, far], [-height, 0.0]);
    let shared = 2.0 * (half_disc(outside, outside) - half_disc(near, outside)) * height - bored;
    let joined = tube + size[0] * size[1] * size[2] - shared;
    for (operation, turn, expected) in [("join", 0.0, joined), ("join", 16.8248, joined), ("cut", 16.8248, tube - shared)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": outside, "height": height, "axis": [0, 0, 1], "body_name": "Tube"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, -height], "radius": bore, "height": 3.0 * height, "axis": [0, 0, 1], "operation": "cut", "targets": ["Tube"]}),
        );
        run(&mut s, "solid.chamfer", json!({"edges": [[-bore, 0, 0], [-bore, 0, height]], "distance": chamfer}));
        run(&mut s, "solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": "Box"}));
        if turn != 0.0 {
            run(&mut s, "solid.move", json!({"bodies": ["Tube", "Box"], "axis": [1, 0, 0], "angle": turn}));
        }
        run(&mut s, "solid.combine", json!({"target": "Tube", "tools": ["Box"], "operation": operation}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{operation} at {turn}: {:?}", s.model.results);
        let got = volume(&mut s);
        assert!(rel(got, expected) < 3e-6, "{operation} at {turn}: {got}, expected {expected}");
    }
}

/// What the first of those tubes, turned, and its box share has all its area: the bore pokes through the
/// box's side by 0.00003 mm and leaves a strip 0.0055 mm wide open in that wall. A look at the answer left
/// the wall in two halves with half that strip, 0.3 percent of the area, on neither; without the look it is whole.
#[test]
fn a_wall_a_bore_just_opens_keeps_its_area_in_an_intersect() {
    let [outside, bore, height, chamfer] = [0.21601988115589227, 0.1316647713617975, 0.24811493722245348, 0.011988015631998616];
    let near = 0.13163637030105366;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": outside, "height": height, "axis": [0, 0, 1], "body_name": "Tube"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, -1], "radius": bore, "height": height + 2.0, "axis": [0, 0, 1], "operation": "cut", "targets": ["Tube"]}),
    );
    run(&mut s, "solid.chamfer", json!({"edges": [[bore, 0, 0], [bore, 0, height]], "distance": chamfer}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [near, -0.2592238573870707, -0.02481149372224535], "length": 0.12758748708601705, "width": 0.5184477147741414, "height": 0.2977379246669442, "body_name": "Box"}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["Tube", "Box"], "axis": [1, 0, 0], "angle": 16.8248}));
    run(&mut s, "solid.combine", json!({"target": "Tube", "tools": ["Box"], "operation": "intersect"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);

    // Of a circle of radius `r` about the axis, past the box's side: its arc, its half chord there and
    // the area between them.
    let arc = |r: f64| 2.0 * r * (near / r).det_acos();
    let half = |r: f64| (r * r - near * near).sqrt();
    let cap = |r: f64| 0.5 * r * arc(r) - near * half(r);
    // The sum of `f` over the chamfer's radii, which are its depths too (45 degrees).
    let over_chamfer = |f: &dyn Fn(f64) -> f64| (0..4000).map(|k| f(bore + (f64::from(k) + 0.5) / 4000.0 * chamfer)).sum::<f64>() / 4000.0 * chamfer;
    let straight = height - 2.0 * chamfer;
    let round = arc(outside) * height + arc(bore) * straight + 2.0 * 2.0_f64.sqrt() * over_chamfer(&arc);
    let ends = 2.0 * (cap(outside) - cap(bore + chamfer));
    let wall = 2.0 * (half(outside) * height - half(bore) * straight - 2.0 * over_chamfer(&half));
    let expected = round + ends + wall;
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let area = m["bodies"][0]["area_mm2"].as_f64().unwrap();
    assert!(rel(area, expected) < 1e-3, "{area}, expected {expected}: {m}");
}

/// An oval bar 0.000003 mm past the top of a grooved block, turned about its axis, intersected with it.
/// Its side crosses edges of the block twice close together. With a vertex for each crossing, and with
/// one for both, the kernel can give a closed body that passes the check and is wrong, such as one of
/// 168.16 mm³, a third too small: the combine is right, or refused with both bodies as they were.
#[test]
fn an_answer_with_two_crossings_close_together_is_held_against_the_two_bodies() {
    let commands = [
        ("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 12, "height": 10, "operation": "new", "body_name": "A"})),
        (
            "sketch.create",
            json!({"plane": {"origin": [32.50724432901501, 17.476028808633764, 10], "x_dir": [0.9563357340528136, -0.29227036075125074, 0], "y_dir": [0, 0, 1]}, "name": "G0"}),
        ),
        ("sketch.line", json!({"points": [[-0.15, -4.8649], [0.15, -4.8649], [1.2634497399741003, 1], [-1.2634497399741003, 1]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "G0", "distance": 24, "operation": "cut", "targets": ["A"]})),
        (
            "solid.cylinder",
            json!({"base": [11.098398897267707, -5.999596562260605, 10.0234], "axis": [-0.008199908105642284, 0.9999663801883837, 0], "radius": 2.142, "height": 24, "operation": "cut", "targets": ["A"]}),
        ),
        (
            "solid.cylinder",
            json!({"base": [21.943797635915022, -5.841522315589799, 10], "axis": [-0.16198313632625191, 0.9867935262991498, 0], "radius": 2.7749, "height": 24, "operation": "cut", "targets": ["A"]}),
        ),
        ("sketch.create", json!({"plane": {"origin": [1.4824, 6, 8.389961110144153], "x_dir": [0, 0, 1], "y_dir": [0, -1, 0]}, "name": "K"})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [1.1369340652112898, 1.002814504961975], "minor_radius": 1.7234, "axes": false})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "K", "distance": 37.7897, "operation": "new", "body_name": "B"})),
    ];
    let mut s = Session::default();
    for (id, params) in &commands {
        run(&mut s, id, params.clone());
    }
    let apart = volume(&mut s);
    let made = s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"}));
    let bodies = s.model.state().bodies.len();
    if made.is_ok() && s.model.results.iter().all(|r| r.error.is_none()) {
        // the bar's section inside the block's, summed along the bar
        assert!(bodies == 1 && rel(volume(&mut s), 245.8805911795312) < 1e-6, "{bodies} bodies, {}", volume(&mut s));
    } else {
        assert_eq!((bodies, volume(&mut s)), (2, apart), "{made:?}");
    }
}

/// #39478. A block's slanted face passes a cylinder's rim at the rim's own start point (3e-8 above it),
/// or 0.0004 and 0.003 mm beside it. Kept short, the run along the rim to that point leaves the first
/// open; kept whole, it can leave the cylinder uncut, and it stops the others. Beside the point 0.76.0
/// builds all but one, so they are built; at the point the combine is right, or refused with both
/// bodies as they were, never the whole cylinder.
///
/// Below z = h + m(x - r), which stays above 0 and reaches the top only at the rim, the cylinder holds
/// pi r² (h - m r).
#[test]
fn a_slanted_face_at_a_rims_start_point_never_leaves_the_cylinder_whole() {
    for (r, h, m) in [(30.0_f64, 70.0_f64, 1.1_f64), (90.0, 130.0, 0.09)] {
        for turned in [false, true] {
            for (lift, beside) in [(3e-8, 0.0), (0.0, 0.0004), (0.0, -0.003)] {
                for (operation, swapped) in [("cut", false), ("intersect", false), ("intersect", true)] {
                    let case = format!("r {r}, turned {turned}, lift {lift:e}, beside {beside}, {operation}, swapped {swapped}");
                    let mut s = Session::default();
                    if turned {
                        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
                        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [r, h]}));
                        run(&mut s, "sketch.finish", json!({}));
                        run(
                            &mut s,
                            "solid.revolve",
                            json!({"sketch": "S", "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "operation": "new", "body_name": "A"}),
                        );
                    } else {
                        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
                        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
                        run(&mut s, "sketch.finish", json!({}));
                        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": h, "operation": "new", "body_name": "A"}));
                    }
                    let angle = beside / r;
                    let (x, y) = (angle.det_cos(), angle.det_sin());
                    let reach = 9.0 * r;
                    let at = |u: f64| h + lift + m * (u - r);
                    let top = at(reach) + 6.0 * r;
                    let plane = json!({"origin": [-3.0 * r * y, 3.0 * r * x, 0], "x_dir": [x, y, 0], "y_dir": [0, 0, 1]});
                    run(&mut s, "sketch.create", json!({"plane": plane, "name": "K"}));
                    run(&mut s, "sketch.line", json!({"points": [[-reach, at(-reach)], [reach, at(reach)], [-reach, top]], "closed": true}));
                    run(&mut s, "sketch.finish", json!({}));
                    run(&mut s, "solid.extrude", json!({"sketch": "K", "distance": 6.0 * r, "operation": "new", "body_name": "B"}));
                    let apart = volume(&mut s);

                    let kept = PI * r * r * (h + lift - m * r);
                    let expected = if operation == "cut" { kept } else { PI * r * r * h - kept };
                    let (target, tool) = if swapped { ("B", "A") } else { ("A", "B") };
                    let made = s.execute("solid.combine", &json!({"target": target, "tools": [tool], "operation": operation}));
                    if made.is_ok() && s.model.results.iter().all(|r| r.error.is_none()) {
                        let got = volume(&mut s);
                        assert!(rel(got, expected) < 1e-6, "{case}: {got}, expected {expected}");
                    } else {
                        let refused_before = lift > 0.0 || (!turned && r > 50.0 && beside < 0.0 && operation == "intersect");
                        assert!(refused_before, "{case}: 0.76.0 builds it: {made:?}");
                        assert_eq!((s.model.state().bodies.len(), volume(&mut s)), (2, apart), "{case}: {made:?}");
                    }
                }
            }
        }
    }
}
