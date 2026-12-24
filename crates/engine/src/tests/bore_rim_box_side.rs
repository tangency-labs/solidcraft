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

/// #37299. The side's plane crosses each rim of the bore twice, 0.005 to 0.01 mm apart. 0.70.0 kept the two
/// crossings apart at one vertex and refused all five: an edge between them shorter than its
/// tolerance, or the intersection loop left open. One vertex holds both, as in 0.69.0. In the last
/// two they are 0.019 and 0.0135 mm apart, too far for one vertex: 0.69.0 refused those, 0.70.0 not.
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

/// #37299. A box of 12.6 x 2.7 x 37.5 mm whose side stops 0.0000012 mm inside a bore of 5.003 mm, in
/// a design saved by 0.70.0, which kept the two pieces beside the bore joined by the 0.007 mm wide
/// strip between the crossings. It opens as saved; rebuilt, the pieces are apart, as 0.69.0 made them,
/// with the same material.
#[test]
fn a_design_0_70_0_saved_with_the_pieces_joined_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bore-rim-box-side-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let corner = [2.3238208790412536, 2.3238208790412536 + 2.678968536391457];
    let bottom = -37.99944188526888;
    let expected = material([5.002790573655601, 40.0, 1.0005581147311202], 12.590971867271687, corner, [bottom, bottom + 37.49916282790332]);
    let holds = |s: &mut Session, when: &str, bodies: usize| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], bodies, "{when}: {m}");
        let volume = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(volume, expected) < 1e-7, "{when}: {volume}, expected {expected}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    };
    holds(&mut s, "opened as 0.70.0 saved it", 1);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    holds(&mut s, "kept as saved", 1);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", 2);
}
