//! Bodies written into the neutral model and read back: valid, of the volume and area their
//! dimensions give, each face and edge against its original one to one, each on the kind of surface
//! or curve it was on, and what the model does not hold named.

use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, PI};
use std::mem::discriminant;

use cad_geom::det::DetMath;
use solidcore_record::brep::blend::{
    BlendDefinition, BlendDefinitionRecord, BlendOffsetRecord, ChamferKindRecord, ChamferRecord, ChamferSizeRecord, NurbsCurveRecord,
    NurbsSurfaceRecord, ParameterMapRecord, ProceduralBlendRecord, RadiusRecord, SupportKindRecord, SupportRecord,
};
use solidcore_record::brep::{Curve, Edge, Frame, Shell, Surface, Vertex};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::neutral::definition::{
    Against, AskedSize, ClaimBasis, Defined, Fullness, Section, Size, SmoothOrder, Stations, SurfaceDefinition,
};
use solidcraft_kernel_api::{DefinitionKind, HandedOver, Item, NeutralBody, NotKept, NotKeptReason, neutral as model};
use solidcraft_kernel_services::brep::eval::{CurveEval, SurfaceEval};
use solidcraft_kernel_services::brep::form;

use super::{from_neutral, to_neutral};
use crate::{Body, BoolOp, boolean, box_solid, cylinder, measure_mass};

/// The product's linear tolerance, mm.
const LINEAR: f64 = 1e-6;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// A volume or area whose boundary is off by the linear tolerance is off by no more than that
/// times the measure of the boundary: `reach`.
fn close(what: &str, got: f64, want: f64, reach: f64) {
    assert!((got - want).abs() <= LINEAR * reach, "{what}: {got} against {want}, {} apart", (got - want).abs());
}

/// `body` through the model and back.
fn crossed(what: &str, body: &Body) -> (NeutralBody, HandedOver<Body>) {
    let given = to_neutral(body).unwrap_or_else(|e| panic!("{what}: written: {e}"));
    owners(what, &given.model);
    let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: read: {e}"));
    (given, back)
}

/// `body` without its wire edges and free vertices, which the kernel cannot measure a body with.
/// They have no area and enclose nothing; [`wires_crossed`] checks them on their own.
fn faces_alone(body: &Body) -> Body {
    let mut b = body.record().clone();
    let loose = |s: &Shell| !matches!(s, Shell::Faces { wires, .. } if wires.is_empty());
    if !b.shells.iter().any(loose) {
        return body.clone();
    }
    for region in &mut b.regions {
        region.shells.retain(|&s| matches!(b.shells[s as usize], Shell::Faces { .. }));
    }
    for shell in &mut b.shells {
        if let Shell::Faces { wires, .. } = shell {
            wires.clear();
        }
    }
    let part = b.canonical().unwrap();
    assert_eq!(part.faces, (0..b.faces.len() as u32).collect::<Vec<_>>(), "the faces keep their places");
    Body::from_record(part.brep).unwrap()
}

/// `body` through the model and back, with everything the module docs promise checked. `volume`
/// and `area` are the ones its dimensions give, where there is a closed form.
fn round_trip(what: &str, body: &Body, volume: Option<f64>, area: Option<f64>) -> (NeutralBody, HandedOver<Body>) {
    let (given, back) = crossed(what, body);
    assert_eq!(body.is_surface(), back.body.is_surface(), "{what}: solid or sheet");
    let (original, read) = (faces_alone(body), faces_alone(&back.body));
    if !body.is_surface() {
        assert!(read.validity().is_empty(), "{what}: {:?}", read.validity());
    }
    let (was, is) = (body.record(), back.body.record());
    for (kind, pairs, n, m) in [("faces", &back.faces, was.faces.len(), is.faces.len()), ("edges", &back.edges, was.edges.len(), is.edges.len())] {
        let (mut from, mut to): (Vec<u64>, Vec<u64>) = pairs.iter().copied().unzip();
        from.sort_unstable();
        to.sort_unstable();
        assert_eq!(from, (0..n as u64).collect::<Vec<_>>(), "{what}: each original of the {kind} once");
        assert_eq!(to, (0..m as u64).collect::<Vec<_>>(), "{what}: each of the {kind} read once");
    }
    assert!(back.made_faces.is_empty() && back.made_edges.is_empty(), "{what}: made {:?} {:?}", back.made_faces, back.made_edges);
    let lost: Vec<Item> = definitions(&given).map(|n| n.item).collect();
    for &(from, to) in &back.faces {
        let (a, b) = (&was.faces[from as usize], &is.faces[to as usize]);
        if lost.contains(&Item::Face(from)) {
            assert!(matches!(b.surface, Surface::Spline { .. } | Surface::RationalSpline { .. }), "{what}: face {from}'s net");
        } else {
            assert_eq!(discriminant(&a.surface), discriminant(&b.surface), "{what}: face {from}: {:?} back as {:?}", a.surface, b.surface);
        }
        // The same piece of it: its area.
        let (x, y) = (original.face_area(from as usize).unwrap().unwrap(), read.face_area(to as usize).unwrap().unwrap());
        close(&format!("{what}: face {from}'s area"), y, x, 1.0 + x);
    }
    for &(from, to) in &back.edges {
        let (a, b) = (&was.edges[from as usize], &is.edges[to as usize]);
        // An edge named for its form's parameters alone is still the curve it was.
        let form = |n: &NotKept| n.item == Item::Edge(from) && n.reason == NotKeptReason::FormParameters;
        assert_eq!(given.not_kept.iter().any(form), a.nurbs.is_some() && !lost.contains(&Item::Edge(from)), "{what}: edge {from}'s form");
        if !lost.contains(&Item::Edge(from)) {
            assert_eq!(discriminant(&a.curve), discriminant(&b.curve), "{what}: edge {from}: {:?} back as {:?}", a.curve, b.curve);
        }
        assert!(b.tolerance >= a.tolerance, "{what}: edge {from} held to {} came back held to {}", a.tolerance, b.tolerance);
    }
    let (a, b) = (measure_mass(&original).unwrap(), measure_mass(&read).unwrap());
    let reach = 1.0 + a.area;
    close(&format!("{what}: area as it was"), b.area, a.area, reach);
    if let Some(want) = area {
        close(&format!("{what}: area"), b.area, want, reach);
    }
    if !body.is_surface() {
        close(&format!("{what}: volume as it was"), b.volume, a.volume, reach);
    }
    if let Some(want) = volume {
        close(&format!("{what}: volume"), b.volume, want, reach);
    }
    (given, back)
}

/// Every reference of `m` names one thing, whose owner is the one that lists it.
fn owners(what: &str, m: &model::Model) {
    let shells: HashMap<_, _> = m.shells.iter().map(|x| (&x.id, x)).collect();
    let faces: HashMap<_, _> = m.faces.iter().map(|x| (&x.id, x)).collect();
    let loops: HashMap<_, _> = m.loops.iter().map(|x| (&x.id, x)).collect();
    let coedges: HashMap<_, _> = m.coedges.iter().map(|x| (&x.id, x)).collect();
    assert_eq!((shells.len(), faces.len()), (m.shells.len(), m.faces.len()), "{what}: ids once");
    let mut seen = 0;
    for r in &m.regions {
        assert!(m.bodies.iter().any(|b| b.id == r.body && b.regions.contains(&r.id)), "{what}: region {}", r.id);
        for s in &r.shells {
            assert_eq!(shells[s].region, r.id, "{what}: shell {s}");
            for f in &shells[s].faces {
                seen += 1;
                assert_eq!(&faces[f].shell, s, "{what}: face {f}");
                for l in super::read::loops_of(faces[f]).0 {
                    assert_eq!(&loops[l].face, f, "{what}: loop {l}");
                    if let model::Boundary::Ring(ring) = &loops[l].boundary {
                        // Each coedge starts where the one before ends.
                        let ends: Vec<_> = ring
                            .iter()
                            .map(|c| {
                                assert_eq!(&coedges[c].owner_loop, l, "{what}: coedge {c}");
                                let e = m.edges.iter().find(|e| e.id == coedges[c].edge).unwrap();
                                if coedges[c].sense == model::Sense::Forward { (&e.start, &e.end) } else { (&e.end, &e.start) }
                            })
                            .collect();
                        for k in 0..ends.len() {
                            assert_eq!(ends[k].1, ends[(k + 1) % ends.len()].0, "{what}: loop {l} at {k}");
                        }
                    }
                }
            }
        }
    }
    assert_eq!(seen, m.faces.len(), "{what}: every face listed");
}

/// What did not cross as what it is: all but the edges named for their form's parameters.
fn definitions(given: &NeutralBody) -> impl Iterator<Item = &NotKept> {
    given.not_kept.iter().filter(|n| n.reason != NotKeptReason::FormParameters)
}

/// The definition the model gives face `f` of the body written.
fn stated(given: &NeutralBody, f: usize) -> &Defined {
    let id = &given.faces.iter().find(|(from, _)| *from == f as u64).expect("a face written").1;
    let surface = &given.model.faces.iter().find(|x| x.id == *id).unwrap().surface;
    match &given.model.surfaces.iter().find(|s| s.id == *surface).unwrap().carrier {
        model::SurfaceCarrier::Defined(d) => d,
        other => panic!("face {f} without a definition: {other:?}"),
    }
}

/// The faces of `body` held by a definition.
fn held(body: &Body) -> Vec<usize> {
    let by = |s: &Surface| matches!(s, Surface::Blend { .. } | Surface::Sweep { .. } | Surface::BallPatch { .. });
    (0..).zip(&body.record().faces).filter(|(_, f)| by(&f.surface)).map(|(i, _)| i).collect()
}

/// `x` and `y` are one number but for the rounding of a frame made square again.
fn same(x: f64, y: f64) -> bool {
    (x - y).abs() <= 1e-14 * (1.0 + x.abs())
}

/// Two supports of one definition, before and after.
fn same_support(what: &str, a: &SupportRecord, b: &SupportRecord) {
    match (a, b) {
        (SupportRecord::Blend(a), SupportRecord::Blend(b)) => {
            assert_eq!(a.net, b.net, "{what}: the round it stands on");
            same_round(what, &a.definition, &b.definition);
        }
        (
            SupportRecord::Nurbs { kind: k0, form: f0, revolution: r0, plane: p0 },
            SupportRecord::Nurbs { kind: k1, form: f1, revolution: r1, plane: p1 },
        ) => {
            assert_eq!(k0, k1, "{what}: a support");
            if f0 != f1 {
                // Longer along straight lines, and the same surface where it was.
                let knots = |n: &NurbsSurfaceRecord| [(n.u_knots[0], n.u_knots[n.u_knots.len() - 1]), (n.v_knots[0], n.v_knots[n.v_knots.len() - 1])];
                for ((was, is), degree) in knots(f0).into_iter().zip(knots(f1)).zip([f0.u_degree, f0.v_degree]) {
                    assert!(is.0 <= was.0 && is.1 >= was.1, "{what}: a support over {is:?} that was over {was:?}");
                    assert!(is == was || degree == 1, "{what}: a support longer along what is no line");
                }
                let [a, b] = [f0, f1].map(|n| {
                    let weight = |i: usize| n.weights.as_ref().map_or(1.0, |w| w[i]);
                    let points: Vec<[f64; 4]> = n.points.iter().enumerate().map(|(i, p)| [p[0], p[1], p[2], weight(i)]).collect();
                    let homogeneous = points.chunks(n.v_count as usize).map(<[_]>::to_vec).collect();
                    SurfaceEval::new(&Surface::RationalSpline { u_knots: n.u_knots.clone(), v_knots: n.v_knots.clone(), homogeneous }).unwrap()
                });
                let [(u0, u1), (w0, w1)] = knots(f0);
                for (i, j) in (0..=8).flat_map(|i| (0..=8).map(move |j| (f64::from(i) / 8.0, f64::from(j) / 8.0))) {
                    let uv = [u0 + (u1 - u0) * i, w0 + (w1 - w0) * j];
                    let (p, q) = (a.point(uv).unwrap(), b.point(uv).unwrap());
                    assert!((p - q).len() <= 1e-12 * (1.0 + p.len()), "{what}: a support at {uv:?}: {p:?} back as {q:?}");
                }
            }
            let turned = r0.iter().chain(r1).flat_map(|r| [r.origin, r.x_axis, r.y_axis, [r.radius, r.semi_angle_deg, 0.0]]).flatten();
            let flat = p0.iter().chain(p1).flat_map(|p| [p.origin, p.x_axis, p.y_axis, [p.uv_scale[0], p.uv_scale[1], 0.0]]).flatten();
            for numbers in [turned.collect::<Vec<_>>(), flat.collect()] {
                let (x, y) = numbers.split_at(numbers.len() / 2);
                assert!(x.iter().zip(y).all(|(x, y)| same(*x, *y)), "{what}: what a support is: {x:?} against {y:?}");
            }
            assert_eq!((r0.is_some(), p0.is_some()), (r1.is_some(), p1.is_some()), "{what}: what a support is");
        }
        _ => panic!("{what}: a support of another kind"),
    }
}

/// A curve came back to the bit, or longer: over more, with no other knots, and the same curve
/// where it was.
fn same_or_longer(what: &str, a: &NurbsCurveRecord, b: &NurbsCurveRecord) {
    if a == b {
        return;
    }
    let ends = |c: &NurbsCurveRecord| [c.knots[0], c.knots[c.knots.len() - 1]];
    let ([a0, a1], [b0, b1]) = (ends(a), ends(b));
    assert!((a.degree, a.knots.len()) == (b.degree, b.knots.len()) && b0 <= a0 && b1 >= a1, "{what}: {:?} back as {:?}", a.knots, b.knots);
    let inner = |c: &NurbsCurveRecord, [lo, hi]: [f64; 2]| c.knots.iter().copied().filter(|t| lo < *t && *t < hi).collect::<Vec<_>>();
    assert_eq!(inner(a, [a0, a1]), inner(b, [b0, b1]), "{what}: its knots");
    let eval = |c: &NurbsCurveRecord| match &c.weights {
        None => Curve::Spline { knots: c.knots.clone(), points: c.points.clone() },
        Some(w) => {
            Curve::RationalSpline { knots: c.knots.clone(), homogeneous: c.points.iter().zip(w).map(|(p, w)| [p[0], p[1], p[2], *w]).collect() }
        }
    };
    let (p, q) = (CurveEval::new(&eval(a)).unwrap(), CurveEval::new(&eval(b)).unwrap());
    for i in 0..=40 {
        let t = a0 + (a1 - a0) * f64::from(i) / 40.0;
        let (p, q) = (p.point(t).unwrap(), q.point(t).unwrap());
        assert!((p - q).len() <= 1e-12 * (1.0 + p.len()), "{what}: at {t}: {p:?} back as {q:?}");
    }
}

/// Two rounds or chamfers by their definitions, before and after.
fn same_round(what: &str, a: &BlendDefinitionRecord, b: &BlendDefinitionRecord) {
    assert_eq!((a.sides, a.order, a.thumbweight, a.chamfer), (b.sides, b.order, b.thumbweight, b.chamfer), "{what}: its section");
    assert_eq!(a.map, b.map, "{what}: its map");
    same_or_longer(&format!("{what}: its spine"), &a.leader, &b.leader);
    let seeds = &b.seeds;
    match (&a.radius, &b.radius) {
        // The kernel works out a round's two sizes, one but for rounding; one crosses.
        (RadiusRecord::Constant { offsets: [a0, a1] }, RadiusRecord::Constant { offsets: [b0, b1] }) => {
            assert!((a0 - b0).abs().max((a1 - b1).abs()) <= (a0 - a1).abs(), "{what}: its sizes");
        }
        // The radius is the curve's x; what else a law's points hold says nothing.
        (RadiusRecord::Law(law), RadiusRecord::Law(b)) => {
            let sizes = |c: &NurbsCurveRecord| NurbsCurveRecord { points: c.points.iter().map(|p| [p[0], 0.0, 0.0]).collect(), ..c.clone() };
            // A knot a rounding from a station is written as the station.
            let near = 4.0 * f64::EPSILON * ends_of(&law.knots).iter().fold(0.0_f64, |m, t| m.max(t.abs()));
            let mut a = law.clone();
            for (t, is) in a.knots.iter_mut().zip(&b.knots) {
                if (*t - is).abs() <= near && seeds[0].knots.contains(is) {
                    *t = *is;
                }
            }
            let a = &a;
            same_or_longer(&format!("{what}: its law"), &sizes(a), &sizes(b));
        }
        (a, b) => assert_eq!(a, b, "{what}: its size"),
    }
    for (a, b) in a.seeds.iter().zip(&b.seeds) {
        let uv = |c: &NurbsCurveRecord| c.points.iter().map(|p| [p[0], p[1]]).collect::<Vec<_>>();
        assert_eq!((a.degree, &a.knots, uv(a), &a.weights), (b.degree, &b.knots, uv(b), &b.weights), "{what}: its feet");
    }
    assert!(a.bound <= b.bound && b.bound <= a.bound + 1e-10, "{what}: its bound");
    for (a, b) in a.supports.iter().zip(&b.supports) {
        same_support(what, a, b);
    }
}

/// Face `f` of the record written came back as it was, definition and net.
fn same_face(what: &str, a: &Surface, b: &Surface) {
    match (a, b) {
        (Surface::Blend { definition: a }, Surface::Blend { definition: b }) => match (a.as_ref(), b.as_ref()) {
            (BlendDefinition::Procedural(a), BlendDefinition::Procedural(b)) => same_round(what, a, b),
            (BlendDefinition::ExactRound(a), BlendDefinition::ExactRound(b)) => {
                assert_eq!((a.class, a.net_kind, a.radius, a.order), (b.class, b.net_kind, b.radius, b.order), "{what}: its class and size");
                assert_eq!((a.inputs, a.chamfer, a.leader_map), (b.inputs, b.chamfer, b.leader_map), "{what}: its inputs");
                assert_eq!(a.leader.is_some(), b.leader.is_some(), "{what}: its spine");
                for (a, b) in a.leader.iter().zip(&b.leader) {
                    same_or_longer(&format!("{what}: its spine"), a, b);
                }
                for (a, b) in a.supports.iter().zip(&b.supports) {
                    same_support(what, a, b);
                }
            }
            (BlendDefinition::Offset(a), BlendDefinition::Offset(b)) => assert_eq!(a, b, "{what}"),
            (a, b) => panic!("{what}: {a:?} back as {b:?}"),
        },
        (Surface::Sweep { definition: a }, Surface::Sweep { definition: b }) => {
            assert_eq!((&a.profile, &a.motion, &a.stations, a.map), (&b.profile, &b.motion, &b.stations, b.map), "{what}: its screw");
            let near = 4.0 * f64::EPSILON * a.stations.iter().fold(0.0_f64, |m, t| m.max(t.abs()));
            assert!(a.half_angles.iter().zip(&b.half_angles).all(|(a, b)| (a - b).abs() <= near), "{what}: its half angles");
        }
        (a, b) => assert_eq!(a, b, "{what}"),
    }
}

/// One net came back to the bit, or as the piece of it its face uses: the assembly cuts one that
/// runs on past its face.
fn same_net(what: &str, a: &Surface, b: &Surface) {
    if a == b {
        return;
    }
    let (a, b) = (SurfaceEval::new(a).unwrap(), SurfaceEval::new(b).unwrap());
    let [(u0, u1), (w0, w1)] = b.domain().range.map(|r| r.unwrap());
    let at = |lo: f64, hi: f64, i: usize| lo + (hi - lo) * i as f64 / 20.0;
    for (i, j) in (0..=20).flat_map(|i| (0..=20).map(move |j| (i, j))) {
        let uv = [at(u0, u1, i), at(w0, w1, j)];
        let (p, q) = (a.point(uv).unwrap(), b.point(uv).unwrap());
        assert!((p - q).len() <= 1e-12 * (1.0 + p.len()), "{what}: its net at {uv:?}: {p:?} back as {q:?}");
    }
}

/// [`round_trip`] of a body whose every definition crosses: none named as lost by either side,
/// each on both sides of the crossing the same, on the same net, in a model without a fault.
fn by_definition(what: &str, body: &Body, volume: Option<f64>, area: Option<f64>) -> (NeutralBody, HandedOver<Body>) {
    let (given, back) = round_trip(what, body, volume, area);
    assert_eq!(definitions(&given).count(), 0, "{what}: written: {:?}", given.not_kept);
    assert!(back.not_kept.is_empty(), "{what}: read: {:?}", back.not_kept);
    let faults = super::rebuild::model_faults(&given.model);
    assert!(faults.is_empty(), "{what}: {faults:?}");
    let held = held(body);
    assert!(!held.is_empty(), "{what}: a face held by its definition");
    for f in held {
        let to = back.faces.iter().find(|(from, _)| *from == f as u64).unwrap().1 as usize;
        let (a, b) = (&body.record().faces[f], &back.body.record().faces[to]);
        same_net(&format!("{what}: face {f}"), a.nurbs.as_ref().unwrap(), b.nurbs.as_ref().unwrap());
        same_face(&format!("{what}: face {f}"), &a.surface, &b.surface);
        stated(&given, f);
    }
    (given, back)
}

/// Every point of the nets of `body`'s faces held by a definition is on the surface `off` gives
/// the distance from.
fn lie_on(what: &str, body: &Body, off: impl Fn(Vec3) -> f64) {
    lie_within(what, body, LINEAR, off);
}

/// [`lie_on`], within `near`.
fn lie_within(what: &str, body: &Body, near: f64, off: impl Fn(Vec3) -> f64) {
    held(body).into_iter().for_each(|f| on_net(what, body, f, near, &off));
}

/// Every point of face `f`'s net is within `near` of the surface `off` gives the distance from,
/// but where `off` gives none: a net runs on past its face, and there past the shape.
fn on_net(what: &str, body: &Body, f: usize, near: f64, off: impl Fn(Vec3) -> f64) {
    let face = &body.record().faces[f];
    let net = face.nurbs.as_deref().unwrap_or(&face.surface);
    let (Surface::Spline { u_knots, v_knots, .. } | Surface::RationalSpline { u_knots, v_knots, .. }) = net else { panic!("a net") };
    let eval = SurfaceEval::new(net).unwrap();
    let at = |k: &[f64], i: usize| k[0] + (k[k.len() - 1] - k[0]) * i as f64 / 40.0;
    let mut met = 0;
    for (i, j) in (0..=40).flat_map(|i| (0..=40).map(move |j| (i, j))) {
        let p = eval.point([at(u_knots, i), at(v_knots, j)]).unwrap();
        let d = off(p);
        if d.is_nan() {
            continue;
        }
        met += 1;
        assert!(d.abs() <= near, "{what}: face {f} at {p:?} is {d} off");
    }
    assert!(met > 41 * 41 / 2, "{what}: face {f}: only {met} points of its net beside the shape");
}

fn cube(half: f64) -> Body {
    box_solid(v(-half, -half, -half), v(half, half, half)).unwrap()
}

fn block() -> Body {
    box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 4.0)).unwrap()
}

fn cone() -> Body {
    let tri = Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(0.0, 3.0)]), holes: Vec::new() };
    crate::revolve(&Plane::XY, &[tri], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap()
}

/// A rectangle 6 wide and 4 high from `x`, with a parabola on top: its area is 24 + 12, evenly
/// about the middle of its width.
fn arched(x: f64) -> Region2 {
    let p = |u: f64, w: f64| Vec2::new(x + u, w);
    let outer = Loop2 {
        segs: vec![
            Seg2::Line { a: p(0.0, 0.0), b: p(6.0, 0.0) },
            Seg2::Line { a: p(6.0, 0.0), b: p(6.0, 4.0) },
            Seg2::Cubic { p0: p(6.0, 4.0), p1: p(4.0, 8.0), p2: p(2.0, 8.0), p3: p(0.0, 4.0) },
            Seg2::Line { a: p(0.0, 4.0), b: p(0.0, 0.0) },
        ],
    };
    Region2 { outer, holes: Vec::new() }
}

/// `arched` turned about an axis 3 beside it: 36 of area carried round at radius 6 (Pappus).
fn turned() -> (Body, f64) {
    let body = crate::revolve(&Plane::XY, &[arched(3.0)], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap();
    (body, 2.0 * PI * 6.0 * 36.0)
}

/// The arch of [`turned`] and its volume, its wall held as a revolution. The kernel's own turning
/// makes a net, so the wall is stated as a revolution of the curve its seam runs on, as another
/// kernel would state it, and read.
fn turned_by_definition() -> (Body, f64) {
    let (body, volume) = turned();
    let mut given = to_neutral(&body).unwrap();
    let wall = given.model.surfaces.iter().position(|s| matches!(s.carrier, model::SurfaceCarrier::Nurbs(_))).expect("the arch's wall");
    let seam = body.record().edges.iter().position(|e| matches!(e.curve, Curve::Spline { .. })).expect("the wall's seam");
    let start = body.record().vertices[body.record().edges[seam].vertices[0] as usize].point;
    given.model.surfaces[wall].carrier = model::SurfaceCarrier::Revolution { profile: format!("k{seam}"), origin: [0.0; 3], axis: [0.0, 1.0, 0.0] };
    let id = given.model.surfaces[wall].id.clone();
    for f in given.model.faces.iter_mut().filter(|f| f.surface == id) {
        // ∂angle × ∂profile is up, out of the body, for a profile that runs inward from radius 9.
        f.sense = if (start[0] * start[0] + start[2] * start[2]).sqrt() > 6.0 { model::Sense::Forward } else { model::Sense::Reversed };
    }
    given.model.coedges.iter_mut().for_each(|c| c.pcurve = None);
    let read = from_neutral(&given).unwrap().body;
    assert!(read.record().faces.iter().any(|f| matches!(f.surface, Surface::PlacedRevolution { .. })), "the record holds the revolution");
    (read, volume)
}

/// A turn of 0.7 about (1, 2, 2)/3 and a move, by columns.
fn motion() -> [[f64; 4]; 4] {
    let (k, (s, c)) = ([1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0], (0.7_f64.det_sin(), 0.7_f64.det_cos()));
    let skew = [[0.0, -k[2], k[1]], [k[2], 0.0, -k[0]], [-k[1], k[0], 0.0]];
    let r = |i: usize, j: usize| (if i == j { c } else { 0.0 }) + s * skew[i][j] + (1.0 - c) * k[i] * k[j];
    let column = |j: usize| [r(0, j), r(1, j), r(2, j), 0.0];
    [column(0), column(1), column(2), [5.0, -3.0, 2.0, 1.0]]
}

#[test]
fn primitives_come_back_as_they_were() {
    let whole = |what: &str, body: &Body, volume: f64, area: f64| {
        let (given, _) = round_trip(what, body, Some(volume), Some(area));
        assert_eq!(definitions(&given).count(), 0, "{what}: {:?}", given.not_kept);
    };
    whole("a box", &box_solid(v(0.0, 0.0, 0.0), v(4.0, 3.0, 2.0)).unwrap(), 24.0, 52.0);
    whole("a cylinder", &cylinder(v(1.0, 2.0, 3.0), v(0.0, 0.0, 1.0), 2.0, 5.0).unwrap(), 20.0 * PI, 28.0 * PI);
    whole("a tilted cylinder", &cylinder(v(0.0, 0.0, 0.0), v(1.0, 1.0, 0.5), 1.5, 4.0).unwrap(), 9.0 * PI, 16.5 * PI);
    whole("a cone", &cone(), 4.0 * PI, PI * 2.0 * 13.0_f64.sqrt() + 4.0 * PI);
    whole("a sphere", &crate::sphere(v(1.0, -1.0, 2.0), 3.0).unwrap(), 36.0 * PI, 36.0 * PI);
    whole("a torus", &crate::torus(v(0.0, 0.0, 0.0), 5.0, 1.0).unwrap(), 10.0 * PI * PI, 20.0 * PI * PI);
}

#[test]
fn a_hole_and_a_dent_come_back_on_their_surfaces() {
    let hole = cylinder(v(5.0, 5.0, -1.0), v(0.0, 0.0, 1.0), 2.0, 6.0).unwrap();
    let drilled = boolean(&block(), &hole, BoolOp::Cut).unwrap().unwrap();
    // Two discs of area off the block's faces, the wall on.
    round_trip("a block with a hole", &drilled, Some(400.0 - 16.0 * PI), Some(360.0 - 8.0 * PI + 16.0 * PI));
    let ball = crate::sphere(v(10.0, 10.0, 4.0), 3.0).unwrap();
    let dented = boolean(&block(), &ball, BoolOp::Cut).unwrap().unwrap();
    // An eighth of the ball: three quarter discs off the faces, an eighth of its skin on.
    round_trip("a block with a dent", &dented, Some(400.0 - 4.5 * PI), Some(360.0 - 0.75 * 9.0 * PI + 4.5 * PI));
}

#[test]
fn voids_and_several_solids_cross() {
    let hollow = boolean(&cube(5.0), &cube(2.0), BoolOp::Cut).unwrap().unwrap();
    let (given, back) = round_trip("a box with a void", &hollow, Some(1000.0 - 64.0), Some(600.0 + 96.0));
    assert_eq!((given.model.bodies.len(), given.model.regions[0].shells.len()), (1, 2), "one solid of an outer shell and a void");
    assert_eq!(back.body.shell_count(), 2);
    let far = box_solid(v(20.0, 0.0, 0.0), v(21.0, 2.0, 3.0)).unwrap();
    let rod = cylinder(v(30.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1.0, 2.0).unwrap();
    let three = crate::ops::join_apart(&[hollow, far, rod]).unwrap().unwrap();
    let (given, back) = round_trip("three solids", &three, Some(936.0 + 6.0 + 2.0 * PI), Some(696.0 + 22.0 + 6.0 * PI));
    assert_eq!(given.model.bodies.len(), 3);
    assert_eq!(back.body.lumps().unwrap().len(), 3);
}

#[test]
fn an_island_in_a_void_stays_material() {
    let hollow = boolean(&cube(5.0), &cube(4.0), BoolOp::Cut).unwrap().unwrap();
    let nested = boolean(&cube(2.0), &hollow, BoolOp::Union).unwrap().unwrap();
    let (_, back) = round_trip("a box in a box's void", &nested, Some(1000.0 - 512.0 + 64.0), Some(600.0 + 384.0 + 96.0));
    let mesh = back.body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
    for (x, material) in [(0.0, true), (3.0, false), (4.5, true), (6.0, false)] {
        assert_eq!(mesh.contains(v(x, 0.1, 0.2)), material, "material at {x}");
    }
}

#[test]
fn a_sheet_stays_a_sheet() {
    let (given, _) = round_trip("a flat sheet", &flat_sheet(), None, Some(100.0));
    assert!(given.model.bodies.iter().all(|b| b.kind == model::BodyKind::Sheet));
}

/// The places and tolerances of [`with_wires`]: the wire on the faces rises 3 from a corner of
/// them; a quarter circle of radius 2 about (20, 0, 0), held to `HELD`, runs on into a line 7
/// long; a point stands alone, held to `POINT_HELD`.
const HELD: f64 = 1e-3;
const POINT_HELD: f64 = 2e-4;
const ALONE: [f64; 3] = [30.0, 1.0, 2.0];

/// `body` with a wire edge on its first face shell, a wire shell of two edges and a free vertex,
/// both in region `region`.
fn with_wires(body: &Body, region: usize) -> Body {
    let mut b = body.record().clone();
    let line = |a: [f64; 3], c: [f64; 3], vertices, tolerance| Edge {
        curve: Curve::Line { start: a, end: c },
        nurbs: None,
        interval: [0.0, 1.0],
        vertices,
        tolerance,
        uses: Vec::new(),
    };
    let (t, corner) = (b.tolerance, b.vertices[0].point);
    let up = [corner[0], corner[1], corner[2] + 3.0];
    let n = b.vertices.len() as u32;
    let places = [(up, t), ([22.0, 0.0, 0.0], HELD), ([20.0, 2.0, 0.0], HELD), ([20.0, 2.0, 7.0], t), (ALONE, POINT_HELD)];
    b.vertices.extend(places.map(|(point, tolerance)| Vertex { point, tolerance }));
    let frame = Frame { origin: [20.0, 0.0, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let (curve, _, form) = form::edge(&Curve::Circle { frame, radius: 2.0 }, [0.0, FRAC_PI_2], std::iter::empty(), t).unwrap();
    let (nurbs, interval) = form.expect("a circle's form");
    let e = b.edges.len() as u32;
    b.edges.push(line(corner, up, [0, n], t));
    b.edges.push(Edge { curve, nurbs: Some(nurbs.into()), interval, vertices: [n + 1, n + 2], tolerance: HELD, uses: Vec::new() });
    b.edges.push(line([20.0, 2.0, 0.0], [20.0, 2.0, 7.0], [n + 2, n + 3], t));
    let Some(Shell::Faces { wires, .. }) = b.shells.first_mut() else { panic!("a shell of faces") };
    wires.push(e);
    let s = b.shells.len() as u32;
    b.shells.push(Shell::Wire { edges: vec![e + 1, e + 2] });
    b.shells.push(Shell::Vertex { vertex: n + 4 });
    b.regions[region].shells.extend([s, s + 1]);
    Body::from_record(b.canonical().unwrap().brep).unwrap()
}

/// `back` holds what [`with_wires`] added to `body`, against its originals.
fn wires_crossed(what: &str, body: &Body, back: &HandedOver<Body>) {
    let (was, is) = (body.record(), back.body.record());
    let [on_faces, arc, line]: [usize; 3] =
        (0..was.edges.len()).filter(|&e| was.edges[e].uses.is_empty()).collect::<Vec<_>>().try_into().expect("three wire edges");
    let to = |e: usize| back.edges.iter().find(|(from, _)| *from == e as u64).expect("the wire edge's own").1 as u32;
    let (on_faces, arc, line) = (to(on_faces), to(arc), to(line));
    let at = |v: u32| is.vertices[v as usize].point;
    let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= LINEAR);

    let embedded: Vec<u32> = is.shells.iter().flat_map(|s| if let Shell::Faces { wires, .. } = s { wires.clone() } else { Vec::new() }).collect();
    assert_eq!(embedded, [on_faces], "{what}: the wire on the faces");
    let [foot, top] = is.edges[on_faces as usize].vertices;
    assert!(is.edges.iter().any(|e| !e.uses.is_empty() && e.vertices.contains(&foot)), "{what}: it ends at a vertex of the faces");
    assert!(near(at(top), [at(foot)[0], at(foot)[1], at(foot)[2] + 3.0]), "{what}: 3 up from it");

    let alone: Vec<&Vec<u32>> = is.shells.iter().filter_map(|s| if let Shell::Wire { edges } = s { Some(edges) } else { None }).collect();
    assert_eq!(alone, [&vec![arc, line]], "{what}: one wire shell");
    let [from, joint] = is.edges[arc as usize].vertices;
    assert!(near(at(from), [22.0, 0.0, 0.0]) && near(at(joint), [20.0, 2.0, 0.0]), "{what}: the arc's ends");
    assert!(matches!(&is.edges[arc as usize].curve, Curve::Circle { radius, .. } if (radius - 2.0).abs() <= LINEAR), "{what}: a circle");
    assert_eq!(is.edges[line as usize].vertices[0], joint, "{what}: the line starts where the arc ends");
    assert!(near(at(is.edges[line as usize].vertices[1]), [20.0, 2.0, 7.0]), "{what}: the line's end");
    assert_eq!(is.edges[arc as usize].tolerance, HELD, "{what}: the arc's tolerance");
    assert!([from, joint].iter().all(|&v| is.vertices[v as usize].tolerance >= HELD), "{what}: its ends'");

    let free: Vec<u32> = is.shells.iter().filter_map(|s| if let Shell::Vertex { vertex } = s { Some(*vertex) } else { None }).collect();
    assert_eq!(free.len(), 1, "{what}: one free vertex");
    assert!(near(at(free[0]), ALONE), "{what}: where it stands");
    assert_eq!(is.vertices[free[0] as usize].tolerance, POINT_HELD, "{what}: its tolerance");
}

fn flat_sheet() -> Body {
    // The block's top moved up by 1: a square of 10.
    let b = block();
    let top = (0..b.face_count()).find(|&f| b.face_centroid(f).unwrap().is_some_and(|(_, c)| c.z > 3.9)).expect("a top face");
    crate::offset_surface(&b, &[top], 1.0, 1e-3).unwrap()
}

#[test]
fn wires_and_a_free_vertex_beside_a_sheet_cross() {
    let body = with_wires(&flat_sheet(), 0);
    let (given, back) = round_trip("a sheet with wires", &body, None, Some(100.0));
    let kinds: Vec<_> = given.model.bodies.iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [model::BodyKind::Sheet, model::BodyKind::Wire, model::BodyKind::General]);
    wires_crossed("a sheet with wires", &body, &back);
}

#[test]
fn wires_and_a_free_vertex_in_a_solid_stay_in_its_region() {
    let body = with_wires(&block(), 1);
    let (given, back) = round_trip("a solid with wires", &body, Some(400.0), Some(360.0));
    assert_eq!(given.model.bodies.len(), 1);
    wires_crossed("a solid with wires", &body, &back);
    // Its outer shell, the wire's and the point's.
    assert_eq!(back.body.record().regions[1].shells.len(), 3);
}

#[test]
fn a_sheet_beside_a_solid_is_not_left_out() {
    let parts = [block(), flat_sheet()].map(|b| {
        let brep = b.record().clone();
        let (faces, edges) = (vec![None; brep.faces.len()], vec![None; brep.edges.len()]);
        super::read::Read { brep, faces, edges }
    });
    let both = Body::from_record(super::read::side_by_side(parts.into()).unwrap().brep).unwrap();
    assert_eq!(both.face_count(), 7);
    let (given, _) = round_trip("a block under a sheet", &both, None, Some(360.0 + 100.0));
    let kinds: Vec<_> = given.model.bodies.iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [model::BodyKind::Solid, model::BodyKind::Sheet]);
}

#[test]
fn wires_that_cannot_be_read_are_refused_by_name() {
    let given = to_neutral(&with_wires(&flat_sheet(), 0)).unwrap();
    let refusal = |what: &str, spoil: &dyn Fn(&mut model::Model), says: &str| {
        let mut bad = given.clone();
        spoil(&mut bad.model);
        let e = from_neutral(&bad).map(|_| ()).expect_err(what).to_string();
        assert!(e.contains(says), "{what}: {e}");
    };
    let faceless = |m: &mut model::Model, kind| {
        m.bodies.retain(|b| b.kind == kind);
        m.faces.clear();
    };
    refusal("edges alone", &|m| faceless(m, model::BodyKind::Wire), "a body of edges or points alone");
    refusal("a point alone", &|m| faceless(m, model::BodyKind::General), "a body of edges or points alone");
    // Its body gone, the region of the wire or of the point is listed by none.
    refusal("a wire in no body", &|m| m.bodies.retain(|b| b.kind != model::BodyKind::Wire), "is in no body");
    refusal("a wire in no body, by its name", &|m| m.bodies.retain(|b| b.kind != model::BodyKind::Wire), "wire edge ");
    refusal("a point in no body", &|m| m.bodies.retain(|b| b.kind != model::BodyKind::General), "free vertex ");
    // The wire shell is the second written, the free vertex's the third.
    let twice = |m: &mut model::Model| {
        let e = m.shells[1].wire_edges[0].clone();
        m.shells[1].wire_edges.push(e);
    };
    refusal("a wire listed twice", &twice, "listed twice");
    let arc_of = |m: &model::Model| {
        let id = &m.shells[1].wire_edges[0];
        m.edges.iter().position(|e| e.id == *id).unwrap()
    };
    let no_interval = |m: &mut model::Model| {
        let e = arc_of(m);
        let model::EdgeCarrier::Bounded { curve, .. } = m.edges[e].carrier.clone() else { panic!("a bounded edge") };
        m.edges[e].carrier = model::EdgeCarrier::Curve(curve);
    };
    refusal("an arc without its parameters", &no_interval, "without its parameters");
    let no_curve = |m: &mut model::Model| {
        let e = arc_of(m);
        m.edges[e].carrier = model::EdgeCarrier::Free;
    };
    refusal("an edge without a curve", &no_curve, "without a curve");
    let far = |m: &mut model::Model| {
        let v = m.edges[arc_of(m)].start.clone();
        m.vertices.iter_mut().find(|x| x.id == v).unwrap().point[0] += 5.0;
    };
    refusal("a vertex far off its edge", &far, "off its end");
    refusal("an empty shell", &|m| m.shells[2].free_vertices.clear(), "has nothing in it");
}

#[test]
fn nurbs_walls_and_their_pcurves_cross() {
    let body = crate::extrude(&Plane::XY, &[arched(0.0)], 0.0, 5.0).unwrap().pop().unwrap();
    let (given, back) = round_trip("an arched wall", &body, Some(36.0 * 5.0), None);
    let wall = given.model.surfaces.iter().find(|s| matches!(s.carrier, model::SurfaceCarrier::Nurbs(_))).expect("a NURBS wall");
    let face = given.model.faces.iter().find(|f| f.surface == wall.id).unwrap();
    let on_wall: Vec<_> = given.model.loops.iter().filter(|l| l.face == face.id).map(|l| &l.id).collect();
    let coedges: Vec<_> = given.model.coedges.iter().filter(|c| on_wall.contains(&&c.owner_loop)).collect();
    assert!(coedges.len() == 4 && coedges.iter().all(|c| matches!(c.pcurve, Some(model::Pcurve::Nurbs(_)))), "{coedges:?}");
    // The net comes back point for point.
    let i = given.faces.iter().find(|(_, id)| *id == face.id).unwrap().0;
    let to = back.faces.iter().find(|(from, _)| *from == i).unwrap().1;
    assert_eq!(body.record().faces[i as usize].surface, back.body.record().faces[to as usize].surface);
}

#[test]
fn revolutions_cross_by_their_profile_where_they_are_placed() {
    let (read, volume) = turned_by_definition();
    let placed = crate::transform_matrix(&read, motion()).unwrap();
    for (what, body) in [("a turned arch", &read), ("a turned arch, moved", &placed)] {
        let (given, _) = round_trip(what, body, Some(volume), None);
        assert_eq!(definitions(&given).count(), 0, "{what}: {:?}", given.not_kept);
        assert!(given.model.surfaces.iter().any(|s| matches!(s.carrier, model::SurfaceCarrier::Revolution { .. })), "{what}: a revolution");
    }
}

#[test]
fn conics_and_splines_where_walls_meet_cross() {
    // A plane across a cylinder at 45 degrees meets it in an ellipse of radii 2 and 2 sqrt 2.
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 2.0, 10.0).unwrap();
    let wedge = Region2 { outer: Loop2::polygon(&[Vec2::new(-5.0, 0.0), Vec2::new(5.0, 10.0), Vec2::new(-5.0, 10.0)]), holes: Vec::new() };
    let side = Plane { origin: v(0.0, -5.0, 0.0), x: v(1.0, 0.0, 0.0), y: v(0.0, 0.0, 1.0) };
    let wedge = crate::extrude(&side, &[wedge], -10.0, 10.0).unwrap().pop().unwrap();
    let cut = boolean(&rod, &wedge, BoolOp::Cut).unwrap().unwrap();
    // The cut's mean height is the plane's on the axis, 5.
    let (given, _) = round_trip("a rod cut aslant", &cut, Some(4.0 * PI * 5.0), Some(4.0 * PI + 4.0 * PI * 5.0 + 4.0 * 2.0_f64.sqrt() * PI));
    let ellipse = given.model.curves.iter().find_map(|c| match c.carrier {
        model::CurveCarrier::Ellipse { major, minor, .. } => Some((major, minor)),
        _ => None,
    });
    let (major, minor) = ellipse.expect("an ellipse");
    close("the ellipse's major radius", major, 2.0 * 2.0_f64.sqrt(), 1.0);
    close("the ellipse's minor radius", minor, 2.0, 1.0);
    assert!(given.model.coedges.iter().any(|c| matches!(c.pcurve, Some(model::Pcurve::Ellipse { .. }))), "its image in the plane");
    let bore = cylinder(v(-5.0, 0.0, 5.0), v(1.0, 0.0, 0.0), 1.0, 10.0).unwrap();
    let crossed = boolean(&rod, &bore, BoolOp::Cut).unwrap().unwrap();
    round_trip("a rod bored across", &crossed, None, None);
}

#[test]
fn a_chamfer_crosses() {
    let cut = crate::chamfer(&block(), &[v(10.0, 5.0, 4.0)], 1.0).unwrap();
    // A triangle of half a square along the edge; its two strips of face for the slope.
    round_trip("a chamfer", &cut, Some(400.0 - 5.0), Some(360.0 - 20.0 - 1.0 + 10.0 * 2.0_f64.sqrt()));
}

/// A rod of radius 5 and height 4, its top rim rounded by 1, and the round's face.
fn rounded_rod() -> (Body, usize) {
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 4.0).unwrap();
    let body = crate::fillet(&rod, &[v(5.0, 0.0, 4.0)], 1.0).unwrap();
    let f = body.record().faces.iter().position(|f| matches!(f.surface, Surface::Blend { .. })).expect("a round held by its definition");
    (body, f)
}

/// How far `p` is from the axis up through the origin.
fn out(p: Vec3) -> f64 {
    p.x.det_hypot(p.y)
}

/// How far `p` is out from the arch's curved wall, y = 4 + x (6 - x) / 3; no number where its foot
/// is past the wall's ends, x = 0 and x = 6.
fn off_arch(p: Vec3) -> f64 {
    // Its foot on the parabola, by Newton from its own x.
    let (y, slope) = (|x: f64| 4.0 + x * (6.0 - x) / 3.0, |x: f64| 2.0 - 2.0 * x / 3.0);
    let mut x = p.x;
    for _ in 0..60 {
        let g = (x - p.x) + (y(x) - p.y) * slope(x);
        x -= g / (1.0 + slope(x) * slope(x) - (y(x) - p.y) * 2.0 / 3.0);
    }
    if !(0.0..=6.0).contains(&x) {
        return f64::NAN;
    }
    (p.x - x).det_hypot(p.y - y(x)).copysign(p.y - y(p.x))
}

fn arch() -> Body {
    crate::extrude(&Plane::XY, &[arched(0.0)], 0.0, 5.0).unwrap().pop().unwrap()
}

#[test]
fn an_offset_crosses_by_its_surface_and_distance() {
    // The arch hollowed 1 thick, open at its top: its inner wall is its outer one, 1 in.
    let hollow = crate::shell(&arch(), &[v(3.0, 3.0, 5.0)], 1.0).unwrap();
    let (given, back) = by_definition("a hollowed arch", &hollow, None, None);
    let SurfaceDefinition::Offset(o) = &stated(&given, held(&hollow)[0]).definition else { panic!("an offset") };
    assert_eq!(o.distance.abs(), 1.0);
    // As near as the kernel's own net of it is, which crossed to the bit.
    let fit = stated(&given, held(&hollow)[0]).claim.bound.unwrap();
    lie_within("a hollowed arch", &back.body, fit, |p| off_arch(p) + 1.0);
}

#[test]
fn a_rims_round_crosses_by_its_definition() {
    let (round, f) = rounded_rod();
    // The corner taken off is a unit square less a quarter disc, turned about the axis: its
    // first moment about the rim is 5/6 - π/4 (Pappus).
    let taken = 2.0 * PI * (5.0 * (1.0 - PI / 4.0) - (5.0 / 6.0 - PI / 4.0));
    let (given, back) = by_definition("a rim's round", &round, Some(100.0 * PI - taken), None);
    lie_on("a rim's round", &back.body, |p| (out(p) - 4.0).det_hypot(p.z - 3.0) - 1.0);
    let SurfaceDefinition::Blend(b) = &stated(&given, f).definition else { panic!("a round") };
    assert_eq!((&b.size, b.section), (&Size::Constant(1.0), Section::Circle));
}

/// How far `p` is, inward, from the envelope of balls of radius 1 + s/10 that touch the block's
/// faces x = 10 and z = 4 at y = s: the least of |p - c(s)|² - r(s)² over s is 0 on it.
fn off_balls(p: Vec3) -> f64 {
    let (k, a, b) = (0.1, p.x - 9.0, p.z - 3.0);
    let (square, half, rest) = (1.0 + k * k, k * (a + b) - p.y - k, a * a + b * b + p.y * p.y - 1.0);
    let s = -half / square;
    (rest - half * half / square) / (2.0 * (1.0 + k * s))
}

/// The block with its edge at x = 10, z = 4 rounded from 1 at y = 0 to 2 at y = 10.
fn varied() -> Body {
    crate::fillet_variable(&block(), v(10.0, 5.0, 4.0), v(10.0, 0.0, 4.0), 1.0, 2.0).unwrap()
}

#[test]
fn a_round_of_varying_radius_crosses_by_its_law() {
    let body = varied();
    let (given, back) = by_definition("a round from 1 to 2", &body, None, None);
    whole_as_stated("a round from 1 to 2", &given);
    lie_on("a round from 1 to 2", &back.body, off_balls);
    let SurfaceDefinition::Blend(b) = &stated(&given, held(&body)[0]).definition else { panic!("a round") };
    let Size::Law(law) = &b.size else { panic!("{:?}", b.size) };
    // The envelope of its balls: a round swept by their great circles is another surface.
    assert_eq!(law.stations, Stations::RollingBall);
    // The radius is the one asked for at the ends of the block's edge, y = 0 and y = 10, by the
    // spine's own parameter there. The spine and the law run on past them, as the net does.
    let spine = &given.model.curves.iter().find(|c| Some(&c.id) == b.spine.as_ref()).unwrap().carrier;
    let [from, to] = ends_of(&spline_of(&given, b.spine.as_ref().unwrap()).knots);
    let radius = Curve::Spline { knots: law.knots.clone(), points: law.values.iter().map(|r| [*r, 0.0, 0.0]).collect() };
    let radius = CurveEval::new(&radius).unwrap();
    assert!(law.weights.is_none(), "{law:?}");
    let (first, last) = (curve_at(spine, from).y, curve_at(spine, to).y);
    for (y, r) in [(0.0, 1.0), (5.0, 1.5), (10.0, 2.0)] {
        let t = from + (to - from) * (y - first) / (last - first);
        let e = curve_at(spine, t);
        assert!((e - v(10.0, y, 4.0)).len() <= 1e-12, "the spine at {t} is {e:?}");
        let got = radius.point(t).unwrap().x;
        assert!((got - r).abs() <= LINEAR, "a radius of {got} at y = {y}, and {r} was asked for");
    }
    let mut other = given.clone();
    for s in &mut other.model.surfaces {
        if let model::SurfaceCarrier::Defined(d) = &mut s.carrier
            && let SurfaceDefinition::Blend(b) = &mut d.definition
            && let Size::Law(law) = &mut b.size
        {
            law.stations = Stations::CrossSection;
        }
    }
    let read = falls_to_its_net("great circles", &other, "great circles");
    let net = |f: &solidcore_record::brep::Face| matches!(f.surface, Surface::Spline { .. } | Surface::RationalSpline { .. });
    on_net("great circles", &read, read.record().faces.iter().position(net).unwrap(), LINEAR, off_balls);
}

/// Where `f` is least between `lo` and `hi`, and what it is there: the best of evenly spaced
/// places, then closed in on.
fn least(f: impl Fn(f64) -> f64, lo: f64, hi: f64) -> (f64, f64) {
    let step = (hi - lo) / 24.0;
    let near = (0..=24).map(|i| lo + step * f64::from(i)).min_by(|a, b| f(*a).total_cmp(&f(*b))).unwrap();
    let (mut a, mut b) = ((near - step).max(lo), (near + step).min(hi));
    for _ in 0..60 {
        let (c, d) = (a + 0.382 * (b - a), b - 0.382 * (b - a));
        if f(c) < f(d) { b = d } else { a = c }
    }
    let at = 0.5 * (a + b);
    (at, f(at))
}

#[test]
fn a_varying_round_has_its_laws_radius_at_the_spines_own_parameter() {
    // The arch's curved upper rim, whose parameter does not run evenly along its length, from 0.3
    // at x = 0 to 0.6 at x = 6.
    let body = crate::fillet_variable(&arch(), v(3.0, 7.0, 5.0), v(0.0, 4.0, 5.0), 0.3, 0.6).unwrap();
    let (given, back) = by_definition("a rim from 0.3 to 0.6", &body, None, None);
    whole_as_stated("a rim from 0.3 to 0.6", &given);
    let stated = stated(&given, held(&body)[0]);
    let SurfaceDefinition::Blend(b) = &stated.definition else { panic!("a round") };
    let Size::Law(law) = &b.size else { panic!("{:?}", b.size) };
    assert!(law.weights.is_none(), "{law:?}");
    let radius = Curve::Spline { knots: law.knots.clone(), points: law.values.iter().map(|r| [*r, 0.0, 0.0]).collect() };
    let radius = CurveEval::new(&radius).unwrap();
    let spine = given.model.curves.iter().find(|c| Some(&c.id) == b.spine.as_ref()).unwrap();
    let ends = match &spine.carrier {
        model::CurveCarrier::Nurbs(n) | model::CurveCarrier::NurbsWeighted(n) => [n.knots[0], n.knots[n.knots.len() - 1]],
        other => panic!("{other:?}"),
    };
    // The ball at t: the law's radius there, in from the wall and down from the top at the rim's
    // point there.
    let ball = |t: f64| {
        let (e, r) = (curve_at(&spine.carrier, t), radius.point(t).unwrap().x);
        assert!(off_arch(e).abs().max((e.z - 5.0).abs()) <= LINEAR || !(0.0..=6.0).contains(&e.x), "the spine at {t} is {e:?}");
        let slope = 2.0 - 2.0 * e.x / 3.0;
        let long = 1.0_f64.det_hypot(slope);
        (v(e.x + r * slope / long, e.y - r / long, e.z - r), r)
    };
    let near = stated.claim.bound.unwrap();
    // The round is the envelope of those balls: the nearest to any point of it just touches it.
    lie_within("a rim from 0.3 to 0.6", &back.body, near, |p| {
        let gap = |t: f64| {
            let (c, r) = ball(t);
            (p - c).len() - r
        };
        let (t, off) = least(gap, ends[0], ends[1]);
        let rim = 1e-6 * (ends[1] - ends[0]);
        // Past the wall's ends the net runs on over the wall carried on, which is no parabola.
        let on_the_wall = (0.0..=6.0).contains(&curve_at(&spine.carrier, t).x);
        if t - ends[0] < rim || ends[1] - t < rim || !on_the_wall { f64::NAN } else { off }
    });
}

#[test]
fn a_radius_is_written_with_its_knots_on_the_stations_they_are_a_rounding_from_and_no_others() {
    let body = crate::fillet_variable(&arch(), v(3.0, 7.0, 5.0), v(0.0, 4.0, 5.0), 0.3, 0.6).unwrap();
    let (d, net) = procedural(&body);
    let RadiusRecord::Law(law) = &d.radius else { panic!("a law") };
    let [first, last] = ends_of(&law.knots);
    let unit = f64::EPSILON * first.abs().max(last.abs());
    // The law goes on past what the round needs, with knots there that say nothing here.
    let stations = &d.seeds[0].knots;
    let [from, to] = ends_of(stations);
    let inner = |t: &f64| first.max(from) + 8.0 * unit < *t && *t < last.min(to) - 8.0 * unit;
    let written = |off: f64| {
        let mut law = law.clone();
        let mut moved = 0;
        for t in law.knots.iter_mut().filter(|t| inner(t)) {
            let near = stations.iter().copied().min_by(|a, b| (a - *t).abs().total_cmp(&(b - *t).abs())).unwrap();
            assert!((near - *t).abs() <= 4.0 * unit, "{t} at {near}");
            (*t, moved) = (near + off, moved + 1);
        }
        assert!(moved > 0, "a knot to move");
        let label = BlendDefinition::Procedural(Box::new(BlendDefinitionRecord { radius: RadiusRecord::Law(law), ..d.clone() }));
        super::rebuild::as_written(&Surface::Blend { definition: Box::new(label) }, &net).unwrap()
    };
    // What the law says at a station is what is written: its knots are stations to the bit.
    for off in [-3.0 * unit, 3.0 * unit] {
        let Surface::Blend { definition } = written(off).unwrap().expect("another law") else { panic!("a round") };
        let BlendDefinition::Procedural(is) = *definition else { panic!("a rolling ball's") };
        let RadiusRecord::Law(is) = &is.radius else { panic!("a law") };
        assert!(is.knots.iter().filter(|t| inner(t)).all(|t| stations.contains(t)), "{:?}", is.knots);
        assert_eq!((&is.points, &is.weights), (&law.points, &law.weights));
    }
    for off in [-6.0 * unit, 6.0 * unit] {
        assert!(written(off).is_err_and(|why| why.contains("its radius has a knot at")), "{off}");
    }
}

#[test]
fn a_curved_rims_round_and_chamfer_cross() {
    // The arch's upper rim, rounded by half a millimetre: a ball of that radius stands half in
    // from the wall and half down from the top.
    let round = crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap();
    let (given, back) = by_definition("an arch's round", &round, None, None);
    // As near as the kernel's own net of it is, which crossed to the bit.
    let fit = |given: &NeutralBody, body: &Body| stated(given, held(body)[0]).claim.bound.unwrap();
    lie_within("an arch's round", &back.body, fit(&given, &round), |p| (off_arch(p) + 0.5).det_hypot(p.z - 4.5) - 0.5);
    let SurfaceDefinition::Blend(b) = &stated(&given, held(&round)[0]).definition else { panic!("a round") };
    assert_eq!((&b.size, b.section), (&Size::Constant(0.5), Section::Circle));
    // Its chamfer runs straight between the points half in and half down.
    let cut = crate::chamfer(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap();
    let (given, back) = by_definition("an arch's chamfer", &cut, None, None);
    lie_within("an arch's chamfer", &back.body, fit(&given, &cut), |p| (off_arch(p) + (p.z - 4.5)) / 2.0_f64.sqrt());
    let SurfaceDefinition::Blend(b) = &stated(&given, held(&cut)[0]).definition else { panic!("a chamfer") };
    let asked = b.asked.expect("what it was asked by");
    assert_eq!((b.section, asked.size), (Section::Chord, AskedSize::Setbacks([0.5; 2])));
    assert!((asked.wedge - FRAC_PI_2).abs() <= 1e-12, "{}", asked.wedge);
}

/// A strip under the parabola y = √3 x (1 - x/10), 5 high: its sides meet at 60 degrees along
/// x = 0.
fn strip() -> Body {
    let s3 = 3.0_f64.sqrt();
    let q = |x: f64, y: f64| Vec2::new(x, y);
    let outer = Loop2 {
        segs: vec![
            Seg2::Line { a: q(0.0, 0.0), b: q(10.0, 0.0) },
            Seg2::Cubic { p0: q(10.0, 0.0), p1: q(20.0 / 3.0, 10.0 * s3 / 3.0), p2: q(10.0 / 3.0, 10.0 * s3 / 3.0), p3: q(0.0, 0.0) },
        ],
    };
    crate::extrude(&Plane::XY, &[Region2 { outer, holes: Vec::new() }], 0.0, 5.0).unwrap().pop().unwrap()
}

#[test]
fn a_chamfer_of_two_sizes_or_an_angle_crosses() {
    let (strip, s3) = (strip(), 3.0_f64.sqrt());
    let wall = |x: f64| s3 * x * (1.0 - x / 10.0);
    // The centre of a chord of offsets [a from the flat side, b from the curved one] stands at
    // height a, b in from the wall; its ends are the feet of the centre on the two sides.
    let ends = |a: f64, b: f64| {
        let steep = |x: f64| s3 * (1.0 - x / 5.0);
        // The wall's point whose inward normal reaches height a at length b.
        let mut x = 1.0;
        for _ in 0..200 {
            let long = 1.0_f64.det_hypot(steep(x));
            x -= 0.5 * (wall(x) - b / long - a) / steep(x);
        }
        let long = 1.0_f64.det_hypot(steep(x));
        ((x + b * steep(x) / long, 0.0), (x, wall(x)))
    };
    // At a wedge w, sizes p and q ask for offsets (q - p cos w)/sin w and (p - q cos w)/sin w.
    let offsets = |p: f64, q: f64| [(q - p / 2.0) / (s3 / 2.0), (p - q / 2.0) / (s3 / 2.0)];
    // Two sizes whose chord leaves the curved side at its foot: 0.7 there by its own angle.
    let angle = 0.7_f64;
    // From the flat side: 1 along it, and the other side cut where the chord at that angle meets it.
    let second = angle.det_sin() / (PI / 3.0 + angle).det_sin();
    for (what, side, first, sizes, asked) in [
        ("half and half", crate::ChamferSide::Distance(0.5), 0.5, [0.5, 0.5], AskedSize::Setbacks([0.5, 0.5])),
        ("by an angle", crate::ChamferSide::Angle(angle), 1.0, [1.0, second], AskedSize::DistanceAngle { distance: 1.0, angle }),
    ] {
        let cut = crate::chamfer_sides(&strip, &[v(0.0, 0.0, 2.5)], first, side, false).unwrap();
        let (given, back) = by_definition(what, &cut, None, None);
        let SurfaceDefinition::Blend(b) = &stated(&given, held(&cut)[0]).definition else { panic!("a chamfer") };
        assert_eq!(b.asked.expect("what it was asked by").size, asked, "{what}");
        let Size::Offsets(got) = b.size else { panic!("{:?}", b.size) };
        // Whichever side is first.
        let (one, two) = (offsets(sizes[0], sizes[1]), offsets(sizes[1], sizes[0]));
        let near = |w: [f64; 2]| (got[0] - w[0]).abs() <= 1e-12 && (got[1] - w[1]).abs() <= 1e-12;
        assert!(near(one) || near(two), "{what}: offsets {got:?}, not {one:?} or {two:?}");
        let flat_first = b.supports[0].stated_kind.as_deref() == Some("plane");
        let ((x0, y0), (x1, y1)) = if flat_first { ends(got[0], got[1]) } else { ends(got[1], got[0]) };
        let long = (x1 - x0).det_hypot(y1 - y0);
        lie_on(what, &back.body, |p| ((p.x - x0) * (y1 - y0) - (p.y - y0) * (x1 - x0)) / long);
    }
}

#[test]
fn a_chamfer_whose_ball_stands_on_a_support_is_read() {
    // Asked for by 1 along the flat side and 2 along the curved one at 60 degrees, its offsets
    // are √3 and exactly 0: the ball's centre is on the curved side, at height √3, and the chord
    // drops straight from there, at x (1 - x/10) = 1. The kernel makes that a plane; here it is
    // stated as the chamfer it is, on a net, in the words of the equal one the kernel does hold.
    let (x, s3) = (5.0 - 15.0_f64.sqrt(), 3.0_f64.sqrt());
    let edge = [v(0.0, 0.0, 2.5)];
    let equal = crate::chamfer_sides(&strip(), &edge, 0.5, crate::ChamferSide::Distance(0.5), false).unwrap();
    let words = to_neutral(&equal).unwrap();
    let mut chamfer = stated(&words, held(&equal)[0]).clone();
    // The faces x is constant on, near x: one for each choice of the first side.
    let upright = |body: &Body| {
        body.record().faces.iter().position(|f| {
            let Surface::Plane { origin, u_axis, v_axis } = &f.surface else { return false };
            u_axis[0].abs().max(v_axis[0].abs()) <= 1e-9 && (origin[0] - x).abs() <= LINEAR
        })
    };
    let (cut, face) = [false, true]
        .into_iter()
        .find_map(|flip| {
            let cut = crate::chamfer_sides(&strip(), &edge, 1.0, crate::ChamferSide::Distance(2.0), flip).unwrap();
            let face = upright(&cut)?;
            Some((cut, face))
        })
        .expect("a chamfer straight up from the flat side");
    let mut given = to_neutral(&cut).unwrap();
    let SurfaceDefinition::Blend(b) = &mut chamfer.definition else { panic!("a chamfer") };
    assert_eq!(b.supports[0].stated_kind.as_deref(), Some("plane"), "the flat side first");
    (b.size, b.asked.as_mut().unwrap().size) = (Size::Offsets([s3, 0.0]), AskedSize::Setbacks([1.0, 2.0]));
    // The curved side's parameter runs from x = 10 to x = 0.
    for (support, at) in b.supports.iter_mut().zip([x, 1.0 - x / 10.0]) {
        let Some(model::Pcurve::Nurbs(foot)) = &mut support.foot else { panic!("{:?}", support.foot) };
        foot.points.iter_mut().for_each(|p| p[0] = at);
    }
    for row in &mut chamfer.net.points {
        let [flat, curved] = row.as_mut_slice() else { panic!("a chord of two points") };
        (*flat, *curved) = ([x, 0.0, flat[2]], [x, s3, curved[2]]);
    }
    chamfer.claim.bound = Some(1e-7);
    let id = given.faces.iter().find(|(f, _)| *f == face as u64).unwrap().1.clone();
    let f = given.model.faces.iter_mut().find(|f| f.id == id).unwrap();
    // The net's normal is up × in, which is -x: out of the body.
    f.sense = model::Sense::Forward;
    f.surface = "chamfer".into();
    given.model.surfaces.push(model::Surface { id: "chamfer".into(), carrier: model::SurfaceCarrier::Defined(Box::new(chamfer)) });
    given.model.surfaces.extend(words.model.surfaces.iter().filter(|s| s.id.starts_with('d')).cloned());
    given.model.curves.extend(words.model.curves.iter().filter(|c| c.id.starts_with('d')).cloned());
    given.model.coedges.iter_mut().for_each(|c| c.pcurve = None);
    let back = from_neutral(&given).unwrap();
    assert!(back.not_kept.is_empty(), "{:?}", back.not_kept);
    let [f] = held(&back.body)[..] else { panic!("one face by its definition") };
    let Surface::Blend { definition } = &back.body.record().faces[f].surface else { panic!("a chamfer") };
    let BlendDefinition::Procedural(d) = definition.as_ref() else { panic!("a rolling chord") };
    let RadiusRecord::Constant { offsets: [flat, curved] } = d.radius else { panic!("{:?}", d.radius) };
    assert!((flat - s3).abs() <= 1e-15 && curved.abs() <= 1e-15, "{flat} and {curved}");
    lie_on("a chamfer on its support", &back.body, |p| p.x - x);
    // Under the parabola from x to 10, 5 high.
    let area = |x: f64| s3 * (x * x / 2.0 - x * x * x / 30.0);
    let mass = measure_mass(&back.body).unwrap();
    close("a chamfer on its support", mass.volume, 5.0 * (area(10.0) - area(x)), 1.0 + mass.area);
}

#[test]
fn a_g2_round_crosses_by_its_order_and_fullness() {
    // At a square corner each section takes the area the ball's circle would: (1 - π/4) r².
    let round = crate::fillet_g2(&block(), &[v(10.0, 5.0, 4.0)], 1.0).unwrap();
    let (given, _) = by_definition("a G2 round", &round, Some(400.0 - 10.0 * (1.0 - PI / 4.0)), None);
    let SurfaceDefinition::Blend(b) = &stated(&given, held(&round)[0]).definition else { panic!("a round") };
    assert_eq!(b.section, Section::Smooth { order: SmoothOrder::G2, fullness: Fullness::EqualArea });
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 4.0).unwrap();
    by_definition("a rim's G2 round", &crate::fillet_g2(&rod, &[v(5.0, 0.0, 4.0)], 1.0).unwrap(), None, None);
}

/// `body` with its edge nearest `at` rounded by `radius` with sections of `order`, each as full as
/// the ball's circle. The product asks for no order above G2, so solidcore-ops has a call for
/// such tests.
fn smooth(body: &Body, at: Vec3, radius: f64, order: u32) -> Body {
    let (made, places) = solidcore_ops::Body::from_record(body.record(), true).unwrap();
    let off = |e: usize| made.edge_closest_point(&places, e, [at.x, at.y, at.z]).unwrap().map_or(f64::INFINITY, |c| c.distance);
    let nearest = (0..body.record().edges.len()).min_by(|a, b| off(*a).total_cmp(&off(*b))).unwrap();
    solidcore_ops::blend::fillet_smooth_ordered(&made, &places, &[nearest], radius, order, None).unwrap();
    Body::from_record(made.to_record().unwrap().0).unwrap()
}

#[test]
fn g3_and_g4_rounds_cross_by_their_order() {
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 4.0).unwrap();
    for (order, says) in [(3, SmoothOrder::G3), (4, SmoothOrder::G4)] {
        let what = format!("a round of order {order}");
        // At a square corner each section takes the area the ball's circle would: (1 - π/4) r².
        let round = smooth(&block(), v(10.0, 5.0, 4.0), 1.0, order);
        let (given, _) = by_definition(&what, &round, Some(400.0 - 10.0 * (1.0 - PI / 4.0)), None);
        let SurfaceDefinition::Blend(b) = &stated(&given, held(&round)[0]).definition else { panic!("a round") };
        assert_eq!(b.section, Section::Smooth { order: says, fullness: Fullness::EqualArea }, "{what}");
        by_definition(&format!("a rim's round of order {order}"), &smooth(&rod, v(5.0, 0.0, 4.0), 1.0, order), None, None);
        // A net of this order is not one of another.
        let mut other = given.clone();
        for s in &mut other.model.surfaces {
            if let model::SurfaceCarrier::Defined(d) = &mut s.carrier
                && let SurfaceDefinition::Blend(b) = &mut d.definition
            {
                b.section = Section::Smooth { order: SmoothOrder::G2, fullness: Fullness::EqualArea };
            }
        }
        falls_to_its_net(&what, &other, "not proved");
    }
}

#[test]
fn a_round_of_two_sizes_apart_by_rounding_claims_an_estimate() {
    let (mut d, net) = procedural(&crate::fillet_g2(&block(), &[v(10.0, 5.0, 4.0)], 1.0).unwrap());
    let claim = |d: &BlendDefinitionRecord| {
        let label = Surface::Blend { definition: Box::new(BlendDefinition::Procedural(Box::new(d.clone()))) };
        let (stated, _) = stated_and_read("two sizes", &label, &net);
        let SurfaceDefinition::Blend(b) = &stated.definition else { panic!("a round") };
        assert_eq!(b.size, Size::Constant(1.0));
        stated.claim
    };
    d.radius = RadiusRecord::Constant { offsets: [1.0; 2] };
    let one = claim(&d);
    assert_eq!((one.bound, one.basis), (Some(d.bound), ClaimBasis::Proved));
    d.radius = RadiusRecord::Constant { offsets: [1.0, 1.0 - 2.0 * f64::EPSILON] };
    let two = claim(&d);
    assert!(two.bound.unwrap() > d.bound, "{two:?}");
    assert_eq!(two.basis, ClaimBasis::Estimated);
    // As it is where the round is another's support.
    let mut outer = d.clone();
    outer.radius = RadiusRecord::Constant { offsets: [1.0; 2] };
    outer.supports[0] = SupportRecord::Blend(Box::new(ProceduralBlendRecord { definition: d, net: net_record(&net) }));
    let label = Surface::Blend { definition: Box::new(BlendDefinition::Procedural(Box::new(outer))) };
    let mut made = super::define::Made::default();
    let defined = super::define::defined("d", &label, &net, false, &mut made).unwrap();
    assert_eq!(defined.claim.basis, ClaimBasis::Proved);
    let inner = made.surfaces.iter().find_map(|s| match &s.carrier {
        model::SurfaceCarrier::Defined(d) => Some(d.claim),
        _ => None,
    });
    assert_eq!(inner.expect("the round it stands on").basis, ClaimBasis::Estimated);
}

#[test]
fn a_chamfers_offset_takes_no_sign_from_rounding_in_a_narrow_wedge() {
    let asked = |sizes: [f64; 2], wedge: f64| ChamferRecord { size: ChamferSizeRecord::Distances(sizes), wedge, kind: ChamferKindRecord::Offsets };
    let read = |offsets: [f64; 2], c: ChamferRecord| super::rebuild::by_its_sizes(offsets, Some(&c));
    // 1 and 2 at 60 degrees: offsets of √3 and 0, whichever side of 0 rounding put it.
    let wide = asked([1.0, 2.0], PI / 3.0);
    let s3 = 3.0_f64.sqrt();
    let [a, b] = [1e-17, -1e-17].map(|x| read([s3, x], wide).unwrap());
    assert!(a[1].signum() == b[1].signum() && a[1].abs().max(b[1].abs()) <= 1e-15, "{a:?} {b:?}");
    // Two sizes of 1 in a wedge w ask for offsets of tan(w/2). Their rounding, 128 epsilon over
    // sin w, is a thousandth of them at w = √(256 epsilon 1000) = 7.54e-6.
    let limit = (256.0 * f64::EPSILON * 1000.0).sqrt();
    let above = [(0.5 * 1.01 * limit).det_tan(); 2];
    assert_eq!(read(above, asked([1.0; 2], 1.01 * limit)).unwrap(), above, "just wider");
    let below = [(0.5 * 0.99 * limit).det_tan(); 2];
    let why = read(below, asked([1.0; 2], 0.99 * limit)).unwrap_err();
    assert!(why.contains("too narrow"), "{why}");
    // At 1e-7 the rounding is several times the offsets: one on the other side is not turned over.
    let turned = [-(0.5e-7_f64).det_tan(); 2];
    assert!(read(turned, asked([1.0; 2], 1e-7)).unwrap_err().contains("too narrow"));
    // And as a whole face: a chamfer said to be in such a wedge keeps its net.
    let cut = crate::chamfer(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap();
    for (wedge, says) in [(0.99 * limit, "too narrow"), (1.01 * limit, "not proved")] {
        let mut given = to_neutral(&cut).unwrap();
        for s in &mut given.model.surfaces {
            if let model::SurfaceCarrier::Defined(d) = &mut s.carrier
                && let SurfaceDefinition::Blend(b) = &mut d.definition
            {
                b.size = Size::Offsets([0.5 * (0.5 * wedge).det_tan(); 2]);
                b.asked.as_mut().unwrap().wedge = wedge;
            }
        }
        falls_to_its_net(says, &given, says);
    }
}

#[test]
fn a_ball_patch_crosses_by_its_centre_and_radius() {
    // Three rounds of radius 1 meet on an eighth of a ball about (9, 9, 3).
    let corner = [v(10.0, 5.0, 4.0), v(5.0, 10.0, 4.0), v(10.0, 10.0, 2.0)];
    let body = crate::fillet(&block(), &corner, 1.0).unwrap();
    // Each edge loses (1 - π/4) per millimetre up to the corner's cube, which keeps π/6 of itself.
    let taken = (9.0 + 9.0 + 3.0) * (1.0 - PI / 4.0) + 1.0 - PI / 6.0;
    let (given, back) = by_definition("a rounded corner", &body, Some(400.0 - taken), None);
    let SurfaceDefinition::BallPatch(b) = &stated(&given, held(&body)[0]).definition else { panic!("a ball") };
    close("its radius", b.radius, 1.0, 1.0);
    assert!((Vec3::from(b.centre) - v(9.0, 9.0, 3.0)).len() <= LINEAR, "{:?}", b.centre);
    lie_on("a rounded corner", &back.body, |p| (p - v(9.0, 9.0, 3.0)).len() - 1.0);
}

/// Two turns of a coil of pitch 3 whose section is a unit square from 4 to 5 off the axis.
fn coil() -> Body {
    let q = |x: f64, y: f64| Vec2::new(x, y);
    let square = Region2 { outer: Loop2::polygon(&[q(4.0, -0.5), q(5.0, -0.5), q(5.0, 0.5), q(4.0, 0.5)]), holes: Vec::new() };
    let up = Plane { origin: v(0.0, 0.0, 0.0), x: v(1.0, 0.0, 0.0), y: v(0.0, 0.0, 1.0) };
    crate::sweep_helix(&up, &square, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 3.0, 2.0).unwrap()
}

/// How far `p` is from the skin of [`coil`]: turned and lowered back to its section's plane by
/// its own angle, from the nearest side of the square there.
fn off_coil(p: Vec3) -> f64 {
    let (r, rise) = (out(p), p.z - 3.0 * p.y.det_atan2(p.x) / (2.0 * PI));
    let z = rise - 3.0 * (rise / 3.0).round();
    let side = |x: f64, lo: f64, hi: f64| if (x - lo).abs() < (x - hi).abs() { x - lo } else { x - hi };
    let (a, b) = (side(r, 4.0, 5.0), side(z, -0.5, 0.5));
    if a.abs() < b.abs() { a } else { b }
}

#[test]
fn a_screw_wall_crosses_by_its_profile_and_turns() {
    let body = coil();
    // The square carried round at its middle's radius, 4.5, twice (Pappus).
    let (given, back) = by_definition("a coil", &body, None, None);
    let walls = held(&body);
    let SurfaceDefinition::ScrewWall(w) = &stated(&given, walls[0]).definition else { panic!("a wall") };
    assert_eq!((w.pitch, w.axis, w.radial.is_none()), (3.0, [0.0, 0.0, 1.0], true));
    // The net is the kernel's own fit of the wall, and as far off it as the fit's bound; what
    // crossed is exactly that net and the wall itself.
    let fit = walls.iter().map(|&f| stated(&given, f).claim.bound.unwrap()).fold(0.0, f64::max);
    lie_within("a coil", &back.body, fit, off_coil);
    let volume = measure_mass(&back.body).unwrap().volume;
    assert!((volume - 18.0 * PI).abs() <= fit * measure_mass(&body).unwrap().area, "{volume}");
    by_definition("a thread", &crate::exact::tests::ridge_thread(6.0, 1.0, 3.0), None, None);
}

#[test]
fn a_tapered_screw_wall_crosses_and_the_line_a_flank_was_offset_from_is_named() {
    use solidcore_record::brep::sweep::{NormalOffset, SweepMotion};
    // The coil's square moved out by 0.8 over its two turns.
    let q = |x: f64, y: f64| Vec2::new(x, y);
    let square = Region2 { outer: Loop2::polygon(&[q(4.0, -0.5), q(5.0, -0.5), q(5.0, 0.5), q(4.0, 0.5)]), holes: Vec::new() };
    let up = Plane { origin: v(0.0, 0.0, 0.0), x: v(1.0, 0.0, 0.0), y: v(0.0, 0.0, 1.0) };
    let radial = [(0.0, 0.0), (2.0, 0.8)];
    let body = crate::helix::sweep_helix_radial(&up, &square, Vec3::ZERO, v(0.0, 0.0, 1.0), 3.0, 2.0, &radial, false).unwrap();
    let tapered = |s: &Surface| {
        let Surface::Sweep { definition } = s else { return false };
        let SweepMotion::Screw { law, .. } = &definition.motion;
        law.is_some()
    };
    assert!(body.record().faces.iter().any(|f| tapered(&f.surface)), "a wall by a radial law");
    by_definition("a tapered coil", &body, None, None);

    let coil = coil();
    let face = &coil.record().faces[held(&coil)[0]];
    let Surface::Sweep { definition } = &face.surface else { panic!("a wall") };
    let mut from_line = (**definition).clone();
    from_line.normal_offset = Some(NormalOffset { points: [[4.0, 0.0, 0.0], [5.0, 0.0, 0.0]], parameters: [0.0, 1.0], distance: 0.1 });
    let mut made = super::define::Made::default();
    let label = Surface::Sweep { definition: Box::new(from_line) };
    super::define::defined("d", &label, face.nurbs.as_ref().unwrap(), false, &mut made).unwrap();
    assert!(made.lost.is_some_and(|why| why.contains("offset from")), "the wall crosses and the line is named");
}

#[test]
fn a_screw_wall_is_read_by_a_line_at_the_speed_its_direction_gives() {
    // The square's sides along the axis turn into cylinders of radius 4 and 5, and the two across
    // it into screw walls. The kernel breaks each at the cylinders' seams, every half turn of two.
    let body = coil();
    let mut given = to_neutral(&body).unwrap();
    let on = |r: f64| {
        given
            .model
            .surfaces
            .iter()
            .filter(|s| matches!(&s.carrier, model::SurfaceCarrier::Cylinder { radius, .. } if (radius - r).abs() <= LINEAR))
            .count()
    };
    assert_eq!((held(&body).len(), on(4.0), on(5.0)), (2 * 4, 4, 4), "screw walls and cylinders by the half turn");
    let lost = definitions(&given).count();
    let m = &mut given.model;
    // Each straight profile as a line, over a parameter that goes a quarter as far as it did.
    let mut lines = 0;
    for s in &mut m.surfaces {
        let model::SurfaceCarrier::Defined(d) = &mut s.carrier else { continue };
        let Defined { definition: SurfaceDefinition::ScrewWall(w), map: Some(map), .. } = d.as_mut() else { continue };
        let profile = m.curves.iter_mut().find(|c| c.id == w.profile).expect("its profile");
        let model::CurveCarrier::Nurbs(n) = &profile.carrier else { continue };
        let (&[p, q], 1, &[a, _, _, b]) = (n.points.as_slice(), n.degree, n.knots.as_slice()) else { continue };
        let direction = [0, 1, 2].map(|i| (q[i] - p[i]) / (b - a) * 4.0);
        let origin = [0, 1, 2].map(|i| p[i] - direction[i] * (a / 4.0));
        assert!((Vec3::from(direction).len() - 1.0).abs() > 0.1, "not at length 1: {direction:?}");
        profile.carrier = model::CurveCarrier::Line { origin, direction };
        w.range = w.range.map(|t| t / 4.0);
        map.offset[1] /= 4.0;
        map.scale[1] /= 4.0;
        lines += 1;
    }
    assert_eq!(lines, 2 * 4, "each screw wall's straight profile");
    let back = from_neutral(&given).unwrap();
    assert_eq!((lost, back.not_kept.len()), (0, 0), "each wall by its definition: {:?}", back.not_kept);
    let fit = held(&body).iter().map(|&f| stated(&given, f).claim.bound.unwrap()).fold(0.0, f64::max);
    let mass = measure_mass(&back.body).unwrap();
    assert!((mass.volume - 18.0 * PI).abs() <= fit * mass.area, "{}", mass.volume);
}

#[test]
fn stations_past_an_eighth_of_a_turn_by_rounding_are_read_with_the_difference_in_the_bound() {
    // Two turns of 16 spans from 0 to 4π: spans 11, 12 and 15 come out wider than π/4.
    let stations: Vec<f64> = (0..=16).map(|k| 4.0 * PI * f64::from(k) / 16.0).collect();
    let wide = stations.windows(2).filter(|w| w[1] - w[0] > PI / 4.0).count();
    assert!(wide > 0 && stations.windows(2).any(|w| w[1] - w[0] == 0.785_398_163_397_449_2), "{stations:?}");
    let wall = model::definition::ScrewWall {
        profile: "p".into(),
        range: [0.0, 1.0],
        origin: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        pitch: 3.0,
        radial: None,
        stations,
    };
    assert!(wall.is_a_wall());
    let profile = Curve::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[4.0, 0.0, 0.0], [5.0, 0.0, 0.0]] };
    let map = model::definition::UvMap { offset: [0.0; 2], scale: [1.0; 2], swapped: true };
    let read = super::rebuild::wall(&wall, profile, Some(map), 1.0, 1e-7).unwrap();
    assert!(read.half_angles.iter().all(|h| *h <= PI / 8.0));
    assert_eq!(read.stations, wall.stations, "the stations are as they were");
    let over = wall.stations.windows(2).map(|w| (w[1] - w[0]) / 2.0 - PI / 8.0).fold(0.0, f64::max);
    // A half angle less by that much turns a point 5 off the axis by twice it, or less.
    assert!(read.bound >= 1e-7 + 2.0 * over * 5.0 && read.bound <= 1e-7 + 1e-12, "{}", read.bound);
}

/// A net as a definition keeps one.
fn net_record(net: &Surface) -> NurbsSurfaceRecord {
    let (u_knots, v_knots, points, weights): (_, _, Vec<Vec<[f64; 3]>>, _) = match net {
        Surface::Spline { u_knots, v_knots, points } => (u_knots, v_knots, points.clone(), None),
        Surface::RationalSpline { u_knots, v_knots, homogeneous } => (
            u_knots,
            v_knots,
            homogeneous.iter().map(|r| r.iter().map(|h| [h[0], h[1], h[2]]).collect()).collect(),
            Some(homogeneous.iter().flatten().map(|h| h[3]).collect()),
        ),
        other => panic!("{other:?}"),
    };
    let (nu, nv) = (points.len(), points[0].len());
    NurbsSurfaceRecord {
        u_degree: (u_knots.len() - nu - 1) as u32,
        v_degree: (v_knots.len() - nv - 1) as u32,
        u_count: nu as u32,
        v_count: nv as u32,
        u_knots: u_knots.clone(),
        v_knots: v_knots.clone(),
        points: points.into_iter().flatten().collect(),
        weights,
    }
}

/// The rolling ball's definition and net of `body`'s one face held by one.
fn procedural(body: &Body) -> (BlendDefinitionRecord, Surface) {
    let face = &body.record().faces[held(body)[0]];
    let Surface::Blend { definition } = &face.surface else { panic!("a round") };
    let BlendDefinition::Procedural(d) = definition.as_ref() else { panic!("a rolling ball's") };
    ((**d).clone(), face.nurbs.as_deref().unwrap().clone())
}

/// `label`, a face's definition on `net`, stated in a model and read out of it, no kernel asked
/// whether the net is it.
fn stated_and_read(what: &str, label: &Surface, net: &Surface) -> (Defined, Surface) {
    let mut made = super::define::Made::default();
    let defined = super::define::defined("d", label, net, false, &mut made).unwrap_or_else(|e| panic!("{what}: {e}"));
    let mut given = to_neutral(&block()).unwrap();
    given.model.surfaces.append(&mut made.surfaces);
    given.model.curves.append(&mut made.curves);
    let index = given.model.surfaces.len();
    given.model.surfaces.push(model::Surface { id: "face".into(), carrier: model::SurfaceCarrier::Defined(Box::new(defined.clone())) });
    let faults = super::rebuild::model_faults(&given.model);
    assert!(faults.is_empty(), "{what}: {faults:?}");
    let read = super::rebuild::Recipes::new(&given.model, 1.0).read(index, &defined).label.unwrap_or_else(|e| panic!("{what}: {e}"));
    (defined, read)
}

#[test]
fn a_round_on_a_round_is_stated_and_read_with_the_first_as_its_support() {
    // The first round here varies, and the kernel leaves a round on one of those on its net alone:
    // the record's own is made here, one round standing on another. One the kernel makes is in
    // [`a_round_whose_support_is_a_round_is_proved_and_crosses`].
    let (inner, inner_net) = procedural(&varied());
    let (mut outer, net) = procedural(&crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap());
    let first = ProceduralBlendRecord { definition: inner, net: net_record(&inner_net) };
    outer.supports[0] = SupportRecord::Blend(Box::new(first.clone()));
    let label = Surface::Blend { definition: Box::new(BlendDefinition::Procedural(Box::new(outer))) };
    let (defined, read) = stated_and_read("a round on a round", &label, &net);
    same_face("a round on a round", &label, &read);
    let SurfaceDefinition::Blend(b) = &defined.definition else { panic!("a round") };
    assert_eq!(b.supports[0].stated_kind, None);
    // An offset of a round is stated on the round's definition, its bound to the net moved. The
    // kernel does not read its own record of one, so the reader's proof is what refuses it.
    let label = Surface::Blend {
        definition: Box::new(BlendDefinition::BlendOffset(Box::new(BlendOffsetRecord { blend: first, distance: -0.5, net_bound: 1e-6 }))),
    };
    let (defined, read) = stated_and_read("an offset of a round", &label, &inner_net);
    assert_eq!(defined.claim.against, model::definition::Against::BaseNet);
    let (Surface::Blend { definition: a }, Surface::Blend { definition: b }) = (&label, &read) else { panic!("{read:?}") };
    let (BlendDefinition::BlendOffset(a), BlendDefinition::BlendOffset(b)) = (a.as_ref(), b.as_ref()) else { panic!("{b:?}") };
    assert_eq!((a.distance, a.net_bound, &a.blend.net), (b.distance, b.net_bound, &b.blend.net));
    same_round("an offset of a round", &a.blend.definition, &b.blend.definition);
}

/// A rod of radius 5 and height 4 with a bore of radius 1 across its middle.
fn bored() -> Body {
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 4.0).unwrap();
    boolean(&rod, &cylinder(v(-5.0, 0.0, 2.0), v(1.0, 0.0, 0.0), 1.0, 10.0).unwrap(), BoolOp::Cut).unwrap().unwrap()
}

#[test]
fn rounds_that_run_onto_rounds_cross() {
    let tall = crate::fillet(&block(), &[v(10.0, 10.0, 2.0)], 2.0).unwrap();
    // Its top edge runs straight, round the first round and straight on: cylinders and a torus.
    let (given, back) = round_trip("a round on a round", &crate::fillet(&tall, &[v(10.0, 5.0, 4.0)], 0.5).unwrap(), None, None);
    assert_eq!(definitions(&given).count(), 0, "a round on a round: {:?}", given.not_kept);
    let got = measure_mass(&back.body).unwrap().volume;
    assert!(got < 400.0 - 4.0 * (1.0 - PI / 4.0) * 4.0, "both rounds take material: {got}");
    // With curvature kept, the piece along the straight edge is held by its definition.
    by_definition("a G2 round on a round", &crate::fillet_g2(&tall, &[v(10.0, 5.0, 4.0)], 0.5).unwrap(), None, None);
    // The end of the varying round, an arc of radius 2, itself rounded by 0.4.
    let at = 8.0 + 2.0_f64.sqrt();
    by_definition("a varying round, its end rounded", &crate::fillet(&varied(), &[v(at, 10.0, at - 6.0)], 0.4).unwrap(), None, None);
    // A bore's mouth in a rod, by sizes held along a spine that is neither line nor circle.
    let bored = bored();
    let mouth = [v(24.0_f64.sqrt(), 1.0, 2.0)];
    let round = crate::fillet(&bored, &mouth, 0.25).unwrap();
    let (given, back) = by_definition("a bore's round", &round, None, None);
    // Its ball stands a quarter in from the rod's wall and a quarter out from the bore's: no
    // torus, the bore's axis crossing the rod's, but a pipe about the curve its centre runs on.
    let centre = |turn: f64| {
        let (y, z) = (1.25 * turn.det_cos(), 2.0 + 1.25 * turn.det_sin());
        v((4.75 * 4.75 - y * y).sqrt(), y, z)
    };
    let turn = |p: Vec3| (p.z - 2.0).det_atan2(p.y);
    let fit = |given: &NeutralBody, body: &Body| stated(given, held(body)[0]).claim.bound.unwrap();
    lie_within("a bore's round", &back.body, fit(&given, &round), |p| off_pipe(p, turn(p), centre, 0.25));
    let cut = crate::chamfer(&bored, &mouth, 0.25).unwrap();
    let (given, back) = by_definition("a bore's chamfer", &cut, None, None);
    // Its section at a turn about the bore: a centre as far off both walls, so far that each foot
    // is a quarter along its tangent plane from where the two planes meet. That quarter is the
    // offset times √((1 - q) / (1 + q)), q the cosine between the ways to the feet.
    let feet = |turn: f64| {
        let to_bore = v(0.0, -turn.det_cos(), -turn.det_sin());
        let mut off = 0.25;
        let mut ends = [Vec3::ZERO; 2];
        for _ in 0..60 {
            let (y, z) = ((1.0 + off) * turn.det_cos(), 2.0 + (1.0 + off) * turn.det_sin());
            let c = v(((5.0 - off) * (5.0 - off) - y * y).sqrt(), y, z);
            let to_rod = v(c.x, c.y, 0.0).normalized().unwrap();
            let q = to_rod.dot(to_bore);
            ends = [c + to_rod * off, c + to_bore * off];
            off = 0.25 * ((1.0 + q) / (1.0 - q)).sqrt();
        }
        ends
    };
    lie_within("a bore's chamfer", &back.body, fit(&given, &cut), |p| {
        let off = |t: f64| {
            let [a, b] = feet(t);
            let along = (b - a).normalized().unwrap();
            (p - a - along * (p - a).dot(along)).len()
        };
        least(off, turn(p) - 0.4, turn(p) + 0.4).1
    });
    let SurfaceDefinition::Blend(b) = &stated(&given, held(&cut)[0]).definition else { panic!("a chamfer") };
    assert_eq!(b.size, Size::Setbacks([0.25; 2]), "its feet hold the setbacks along the mouth");
}

/// How far `p` is off the skin of a pipe of radius `r` about the curve `centre`, near its place
/// `at`.
fn off_pipe(p: Vec3, at: f64, centre: impl Fn(f64) -> Vec3, r: f64) -> f64 {
    least(|t| (p - centre(t)).len(), at - 0.4, at + 0.4).1 - r
}

/// A body bored beside its axis, the edge of the bore's mouth picked, and what the bore comes
/// through: its name and the surface.
struct Mouth {
    kind: &'static str,
    carrier: Option<model::SurfaceCarrier>,
    bored: Body,
    pick: Vec3,
    /// The bore's axis runs up z through this place, at this radius.
    axis: [f64; 2],
    bore: f64,
    size: f64,
    /// Where a ball's centre so far in from the surface is over a place (x, y).
    under: fn(f64, f64, f64) -> f64,
}

fn mouths() -> [Mouth; 3] {
    let frame = model::Frame { origin: [0.0; 3], axis: [0.0, 0.0, 1.0], x: [1.0, 0.0, 0.0] };
    let bore = |body: &Body, [x, y]: [f64; 2], r: f64| {
        let tool = cylinder(v(x, y, -10.0), v(0.0, 0.0, 1.0), r, 20.0).unwrap();
        boolean(body, &tool, BoolOp::Cut).unwrap().unwrap()
    };
    [
        // 3 ρ + 2 y = 6 about y, 1.33 out at y = 1.
        Mouth {
            kind: "cone",
            carrier: None,
            bored: bore(&cone(), [0.0, 1.0], 0.3),
            pick: v(0.3, 1.0, (16.0_f64 / 9.0 - 0.09).sqrt()),
            axis: [0.0, 1.0],
            bore: 0.3,
            size: 0.1,
            under: |x, y, r| {
                let out = (6.0 - 2.0 * y - r * 13.0_f64.sqrt()) / 3.0;
                (out * out - x * x).sqrt()
            },
        },
        Mouth {
            kind: "sphere",
            carrier: Some(model::SurfaceCarrier::Sphere { frame, radius: 5.0 }),
            bored: bore(&crate::sphere(v(0.0, 0.0, 0.0), 5.0).unwrap(), [0.0, 2.0], 1.0),
            pick: v(1.0, 2.0, 20.0_f64.sqrt()),
            axis: [0.0, 2.0],
            bore: 1.0,
            size: 0.25,
            under: |x, y, r| ((5.0 - r) * (5.0 - r) - x * x - y * y).sqrt(),
        },
        Mouth {
            kind: "torus",
            carrier: Some(model::SurfaceCarrier::Torus { frame, major: 5.0, minor: 2.0 }),
            bored: bore(&crate::torus(v(0.0, 0.0, 0.0), 5.0, 2.0).unwrap(), [0.0, 5.5], 0.75),
            pick: v(0.75, 5.5, (4.0 - (0.75_f64.det_hypot(5.5) - 5.0) * (0.75_f64.det_hypot(5.5) - 5.0)).sqrt()),
            axis: [0.0, 5.5],
            bore: 0.75,
            size: 0.2,
            under: |x, y, r| {
                let out = x.det_hypot(y) - 5.0;
                ((2.0 - r) * (2.0 - r) - out * out).sqrt()
            },
        },
    ]
}

#[test]
fn rounds_and_chamfers_against_a_cone_a_sphere_and_a_torus_cross() {
    for m in mouths() {
        let (what, on) = (format!("a round against a {}", m.kind), |b: &Defined| {
            let SurfaceDefinition::Blend(b) = &b.definition else { panic!("a round") };
            b.supports.iter().filter_map(|s| s.stated_kind.clone()).collect::<Vec<_>>()
        });
        let round = crate::fillet(&m.bored, &[m.pick], m.size).unwrap();
        let (given, back) = by_definition(&what, &round, None, None);
        let d = stated(&given, held(&round)[0]);
        assert!(on(d).iter().any(|k| k == m.kind), "{what}: {:?}", on(d));
        // The ball stands its radius in from the surface and out from the bore.
        let centre = |t: f64| {
            let r = m.bore + m.size;
            let (x, y) = (m.axis[0] + r * t.det_cos(), m.axis[1] + r * t.det_sin());
            v(x, y, (m.under)(x, y, m.size))
        };
        let turn = |p: Vec3| (p.y - m.axis[1]).det_atan2(p.x - m.axis[0]);
        lie_within(&what, &back.body, d.claim.bound.unwrap(), |p| off_pipe(p, turn(p), centre, m.size));
        // The surface stated as itself, and the bore as its cylinder, whose foot goes once round it
        // from seam to seam.
        let known: Vec<_> = m.carrier.iter().map(|c| (m.kind, c.clone())).collect();
        let (given, [_, curved]) = on_analytic_supports(&given, &known);
        assert!(curved >= 2, "{what}: {curved} curved supports");
        let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(back.not_kept.is_empty(), "{what}, on it as itself: {:?}", back.not_kept);
        assert_eq!(held(&back.body).len(), held(&round).len(), "{what}");
        let what = format!("a chamfer against a {}", m.kind);
        let cut = crate::chamfer(&m.bored, &[m.pick], m.size).unwrap();
        let (given, _) = by_definition(&what, &cut, None, None);
        let d = stated(&given, held(&cut)[0]);
        assert!(on(d).iter().any(|k| k == m.kind), "{what}: {:?}", on(d));
    }
}

/// The arch under a sloping top, z = 4 - 0.2 (x - 3) - 0.1 (y - 4).
fn sloped() -> Body {
    let n = v(0.2, 0.1, 1.0).normalized().unwrap();
    let x = v(1.0, 0.0, -0.2).normalized().unwrap();
    let top = Plane { origin: v(3.0, 4.0, 4.0), x, y: n.cross(x) };
    let q = |x: f64, y: f64| Vec2::new(x, y);
    let sheet = Region2 { outer: Loop2::polygon(&[q(-20.0, -20.0), q(20.0, -20.0), q(20.0, 20.0), q(-20.0, 20.0)]), holes: Vec::new() };
    let over = crate::extrude(&top, &[sheet], 0.0, 10.0).unwrap().pop().unwrap();
    boolean(&arch(), &over, BoolOp::Cut).unwrap().unwrap()
}

/// The place at `x` and `r` off the line a ball of radius 0.5 runs along [`sloped`]'s curved rim,
/// the way to it `f` of the way from the wall's normal to the top's.
fn about_the_rim(x: f64, r: f64, f: f64) -> Vec3 {
    let up = v(0.2, 0.1, 1.0).normalized().unwrap();
    let mut foot = x;
    let mut p = Vec3::ZERO;
    for _ in 0..60 {
        // The ball touches the wall over `foot`: half in from there, and half under the top.
        let wall = v(2.0 * foot / 3.0 - 2.0, 1.0, 0.0).normalized().unwrap();
        let c = v(foot, 4.0 + foot * (6.0 - foot) / 3.0, 0.0) - wall * 0.5;
        let z = 4.0 - (0.5 + (c - v(3.0, 4.0, 0.0)).dot(up)) / up.z;
        p = v(c.x, c.y, z) + (wall * (1.0 - f) + up * f).normalized().unwrap() * r;
        foot += x - p.x;
    }
    p
}

#[test]
fn a_round_whose_support_is_a_round_is_proved_and_crosses() {
    // The sloping rim rounded by 0.5, the part cut square across at x = 2, and the cut's edges
    // with the wall, that round and the top rounded by 0.2: the middle one rolls on the first round.
    let rim = crate::fillet(&sloped(), &[v(3.0, 7.0, 3.7)], 0.5).unwrap();
    let away = box_solid(v(-1.0, -1.0, -1.0), v(2.0, 9.0, 9.0)).unwrap();
    let part = boolean(&rim, &away, BoolOp::Cut).unwrap().unwrap();
    let picks = [v(2.0, 20.0 / 3.0, 1.5), about_the_rim(2.0, 0.5, 0.5), v(2.0, 3.0, 4.3)];
    let body = crate::fillet(&part, &picks, 0.2).unwrap();
    let (given, back) = by_definition("a round on a round", &body, None, None);
    let on_a_round = |f: usize| {
        let SurfaceDefinition::Blend(b) = &stated(&given, f).definition else { return false };
        let carrier = |id: &str| &given.model.surfaces.iter().find(|s| s.id == id).unwrap().carrier;
        b.supports.iter().any(|s| matches!(carrier(&s.surface), model::SurfaceCarrier::Defined(_)))
    };
    let outer: Vec<usize> = held(&body).into_iter().filter(|f| on_a_round(*f)).collect();
    let [f] = outer[..] else { panic!("{outer:?} stand on a round, of {:?}", held(&body)) };
    // Its ball's centre is 0.2 in from the cut and 0.3 off the first ball's line.
    let to = back.faces.iter().find(|(from, _)| *from == f as u64).unwrap().1 as usize;
    on_net("a round on a round", &back.body, to, stated(&given, f).claim.bound.unwrap(), |p| {
        let (at, d) = least(|f| (p - about_the_rim(2.2, 0.3, f)).len(), 0.0, 1.0);
        // Past its ends the ball leaves the first round.
        if !(1e-6..=1.0 - 1e-6).contains(&at) { f64::NAN } else { d - 0.2 }
    });
}

/// `c` at `t`, on the model's own parameters.
fn curve_at(c: &model::CurveCarrier, t: f64) -> Vec3 {
    let round = |f: &model::Frame, a: f64, b: f64| {
        let (o, x, axis) = (Vec3::from(f.origin), Vec3::from(f.x), Vec3::from(f.axis));
        o + x * (a * t.det_cos()) + axis.cross(x) * (b * t.det_sin())
    };
    let spline = |n: &model::NurbsCurve, weighted: bool| {
        let curve = match &n.weights {
            None => Curve::Spline { knots: n.knots.clone(), points: n.points.clone() },
            Some(w) => {
                let homogeneous = n.points.iter().zip(w).map(|(p, w)| {
                    let k = if weighted { 1.0 } else { *w };
                    [p[0] * k, p[1] * k, p[2] * k, *w]
                });
                Curve::RationalSpline { knots: n.knots.clone(), homogeneous: homogeneous.collect() }
            }
        };
        CurveEval::new(&curve).unwrap().point(t).unwrap()
    };
    match c {
        model::CurveCarrier::Line { origin, direction } => Vec3::from(*origin) + Vec3::from(*direction) * t,
        model::CurveCarrier::Circle { frame, radius } => round(frame, *radius, *radius),
        model::CurveCarrier::Ellipse { frame, major, minor } => round(frame, *major, *minor),
        model::CurveCarrier::Nurbs(n) => spline(n, false),
        model::CurveCarrier::NurbsWeighted(n) => spline(n, true),
        other => panic!("{other:?}"),
    }
}

/// `c` at `t` on a plane or a net.
fn pcurve_at(c: &model::Pcurve, t: f64) -> [f64; 2] {
    let round = |centre: [f64; 2], x: [f64; 2], a: f64, b: f64, sense: model::Sense| {
        let turn = if sense == model::Sense::Forward { 1.0 } else { -1.0 };
        let (c, s) = (a * t.det_cos(), turn * b * t.det_sin());
        [centre[0] + c * x[0] - s * x[1], centre[1] + c * x[1] + s * x[0]]
    };
    let spline = |n: &model::NurbsPcurve, weighted: bool| {
        let points = n.points.iter().map(|p| [p[0], p[1], 0.0]).collect();
        let flat = model::NurbsCurve { degree: n.degree, knots: n.knots.clone(), points, weights: n.weights.clone(), periodic: false };
        let p = curve_at(&if weighted { model::CurveCarrier::NurbsWeighted(flat) } else { model::CurveCarrier::Nurbs(flat) }, t);
        [p.x, p.y]
    };
    match c {
        model::Pcurve::Circle { centre, x, radius, sense } => round(*centre, *x, *radius, *radius, *sense),
        model::Pcurve::Ellipse { centre, x, major, minor, sense } => round(*centre, *x, *major, *minor, *sense),
        model::Pcurve::Nurbs(n) => spline(n, false),
        model::Pcurve::NurbsWeighted(n) => spline(n, true),
        other => panic!("{other:?}"),
    }
}

/// A net of the model as the record's surface.
fn as_spline(net: &model::NurbsSurface, weighted: bool) -> Surface {
    let rows = net.points.iter().enumerate().map(|(i, row)| {
        row.iter()
            .enumerate()
            .map(|(j, p)| {
                let w = net.weights.as_ref().map_or(1.0, |w| w[i][j]);
                let k = if weighted { 1.0 } else { w };
                [p[0] * k, p[1] * k, p[2] * k, w]
            })
            .collect()
    });
    Surface::RationalSpline { u_knots: net.u_knots.clone(), v_knots: net.v_knots.clone(), homogeneous: rows.collect() }
}

#[test]
fn an_edge_on_a_plain_curve_has_its_interval_and_pcurves_on_that_curves_parameter() {
    // A circle's angle is not the parameter of its net, but at its ends and middles: one paired
    // with the other's interval or pcurve is off the edge between them.
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 4.0).unwrap();
    let corner = [v(10.0, 5.0, 4.0), v(5.0, 10.0, 4.0), v(10.0, 10.0, 2.0)];
    let (mut on_nets, mut checked) = (0, 0);
    for (what, body) in [
        ("a rim's round", rounded_rod().0),
        ("a rim's G2 round", crate::fillet_g2(&rod, &[v(5.0, 0.0, 4.0)], 1.0).unwrap()),
        ("a rim's chamfer", crate::chamfer(&rod, &[v(5.0, 0.0, 4.0)], 1.0).unwrap()),
        ("a rounded corner", crate::fillet(&block(), &corner, 1.0).unwrap()),
        ("an arch's round", crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap()),
        ("a varying round", varied()),
        ("a bored rod", bored()),
        ("a coil", coil()),
    ] {
        let given = to_neutral(&body).unwrap();
        let m = &given.model;
        for (e, edge) in m.edges.iter().enumerate() {
            let model::EdgeCarrier::Bounded { curve, interval } = &edge.carrier else { panic!("{what}: {edge:?}") };
            let curve = &m.curves.iter().find(|c| c.id == *curve).unwrap().carrier;
            assert!(!matches!(curve, model::CurveCarrier::Form(_)), "{what}: edge {e} on a form");
            if !matches!(curve, model::CurveCarrier::Line { .. } | model::CurveCarrier::Circle { .. } | model::CurveCarrier::Ellipse { .. }) {
                continue;
            }
            let of = given.edges.iter().find(|(_, id)| *id == edge.id).unwrap().0;
            on_nets += usize::from(body.record().edges[of as usize].nurbs.is_some());
            let near = LINEAR + edge.tolerance.unwrap_or(0.0);
            let vertex = |id: &str| Vec3::from(m.vertices.iter().find(|x| x.id == id).unwrap().point);
            for (t, id) in interval.iter().zip([&edge.start, &edge.end]) {
                let off = (curve_at(curve, *t) - vertex(id)).len();
                assert!(off <= near, "{what}: edge {e} at {t} is {off} off its vertex");
            }
            for c in m.coedges.iter().filter(|c| c.edge == edge.id) {
                let Some(pcurve) = &c.pcurve else { continue };
                let face = &m.loops.iter().find(|l| l.id == c.owner_loop).unwrap().face;
                let face = m.faces.iter().find(|f| f.id == *face).unwrap();
                let surface = &m.surfaces.iter().find(|s| s.id == face.surface).unwrap().carrier;
                let net = match surface {
                    model::SurfaceCarrier::Plane { .. } => None,
                    model::SurfaceCarrier::Nurbs(n) => Some(as_spline(n, false)),
                    model::SurfaceCarrier::NurbsWeighted(n) => Some(as_spline(n, true)),
                    model::SurfaceCarrier::Defined(d) => Some(as_spline(&d.net, d.weighted)),
                    other => panic!("{what}: a pcurve on {other:?}"),
                };
                let net = net.map(|n| SurfaceEval::new(&n).unwrap());
                let near = near + face.tolerance.unwrap_or(0.0);
                for i in 0..=16 {
                    let t = interval[0] + (interval[1] - interval[0]) * f64::from(i) / 16.0;
                    let uv = pcurve_at(pcurve, t);
                    let on = match (&net, surface) {
                        (Some(net), _) => net.point(uv).unwrap(),
                        (None, model::SurfaceCarrier::Plane { frame }) => {
                            let (o, x, axis) = (Vec3::from(frame.origin), Vec3::from(frame.x), Vec3::from(frame.axis));
                            o + x * uv[0] + axis.cross(x) * uv[1]
                        }
                        _ => panic!("{what}: a pcurve on no net"),
                    };
                    let off = (on - curve_at(curve, t)).len();
                    assert!(off <= near, "{what}: edge {e} in face {} at {t} is {off} off", face.id);
                    checked += 1;
                }
            }
        }
    }
    assert!(on_nets > 0 && checked > 0, "{on_nets} edges held on nets, {checked} places of pcurves");
}

/// `given` with each support that is a net of a plane, a cylinder or a cone stated as that
/// surface, and each of a kind in `known` as the one given there, its foot in the surface's own
/// parameters, as a kernel that holds its supports so writes them; and how many are planes and
/// how many curved.
fn on_analytic_supports(given: &NeutralBody, known: &[(&str, model::SurfaceCarrier)]) -> (NeutralBody, [usize; 2]) {
    let mut out = given.clone();
    let (mut made, mut count) = (Vec::new(), [0; 2]);
    for s in &mut out.model.surfaces {
        let model::SurfaceCarrier::Defined(d) = &mut s.carrier else { continue };
        let SurfaceDefinition::Blend(b) = &mut d.definition else { continue };
        for (i, support) in b.supports.iter_mut().enumerate() {
            let find = |id: &str| given.model.surfaces.iter().find(|x| x.id == id).unwrap().carrier.clone();
            let (net, weighted) = match find(&support.surface) {
                model::SurfaceCarrier::Nurbs(n) => (n, false),
                model::SurfaceCarrier::NurbsWeighted(n) => (n, true),
                other => panic!("{other:?}"),
            };
            let carrier = match (support.stated_kind.as_deref(), &support.stands_for) {
                (Some("plane"), _) => {
                    let (p, u, w) = (Vec3::from(net.points[0][0]), Vec3::from(net.points[1][0]), Vec3::from(net.points[0][1]));
                    let x = (u - p).normalized().unwrap();
                    let axis = x.cross(w - p).normalized().unwrap();
                    model::SurfaceCarrier::Plane {
                        frame: model::Frame { origin: [p.x, p.y, p.z], axis: [axis.x, axis.y, axis.z], x: [x.x, x.y, x.z] },
                    }
                }
                (Some("cylinder" | "cone"), Some(is)) => find(&is.surface),
                (Some(kind), _) => match known.iter().find(|(k, _)| *k == kind) {
                    Some((_, carrier)) => carrier.clone(),
                    None => continue,
                },
                _ => continue,
            };
            let flat = |f: &model::Frame| (Vec3::from(f.origin), Vec3::from(f.x), Vec3::from(f.axis).cross(Vec3::from(f.x)), Vec3::from(f.axis));
            // The net's own surface and the foot on it, evaluated as the record evaluates them.
            let form = as_spline(&net, weighted);
            let form = SurfaceEval::new(&form).unwrap();
            let Some(model::Pcurve::Nurbs(foot)) = &support.foot else { panic!("{:?}", support.foot) };
            let mut last = 0.0;
            // The foot's control points in the surface's parameters. A plane's net has them by a
            // straight map, so that is the foot itself; so is one along or about a cylinder at
            // the angles of its control points, near enough for where a foot starts.
            let points: Vec<[f64; 2]> = foot
                .points
                .iter()
                .map(|uv| {
                    let p = form.point(*uv).unwrap();
                    match &carrier {
                        model::SurfaceCarrier::Plane { frame } => {
                            let (o, x, y, _) = flat(frame);
                            [(p - o).dot(x), (p - o).dot(y)]
                        }
                        model::SurfaceCarrier::Cylinder { frame, .. }
                        | model::SurfaceCarrier::Cone { frame, .. }
                        | model::SurfaceCarrier::Sphere { frame, .. }
                        | model::SurfaceCarrier::Torus { frame, .. } => {
                            let (o, x, y, z) = flat(frame);
                            let (across, up) = ((p - o).dot(x).det_hypot((p - o).dot(y)), (p - o).dot(z));
                            let turn = (p - o).dot(y).det_atan2((p - o).dot(x));
                            last = turn + 2.0 * PI * ((last - turn) / (2.0 * PI)).round();
                            let second = match &carrier {
                                model::SurfaceCarrier::Sphere { .. } => up.det_atan2(across),
                                model::SurfaceCarrier::Torus { major, .. } => up.det_atan2(across - major),
                                _ => up,
                            };
                            [last, second]
                        }
                        other => panic!("{other:?}"),
                    }
                })
                .collect();
            // A net may run the other way than the surface it is, whose normal is out.
            let middle = [&net.u_knots, &net.v_knots].map(|k| 0.5 * (k[0] + k[k.len() - 1]));
            let (p, su, sv) = form.derivs(middle[0], middle[1]).unwrap();
            let inward = match &carrier {
                model::SurfaceCarrier::Plane { .. } => false,
                model::SurfaceCarrier::Cylinder { frame, .. }
                | model::SurfaceCarrier::Cone { frame, .. }
                | model::SurfaceCarrier::Sphere { frame, .. }
                | model::SurfaceCarrier::Torus { frame, .. } => {
                    let (o, _, _, z) = flat(frame);
                    let across = (p - o) - z * (p - o).dot(z);
                    let from = match &carrier {
                        model::SurfaceCarrier::Sphere { .. } => o,
                        model::SurfaceCarrier::Torus { major, .. } => o + across.normalized().unwrap() * *major,
                        _ => p - across,
                    };
                    su.cross(sv).dot(p - from) < 0.0
                }
                other => panic!("{other:?}"),
            };
            let turned = |s: model::Sense| if s == model::Sense::Forward { model::Sense::Reversed } else { model::Sense::Forward };
            count[usize::from(!matches!(carrier, model::SurfaceCarrier::Plane { .. }))] += 1;
            let id = format!("{} analytic {i}", s.id);
            made.push(model::Surface { id: id.clone(), carrier });
            *support = model::definition::Support {
                surface: id,
                side: if inward { support.side.map(turned) } else { support.side },
                foot: Some(model::Pcurve::Nurbs(model::NurbsPcurve { points, ..foot.clone() })),
                stated_kind: None,
                stands_for: None,
            };
        }
    }
    out.model.surfaces.append(&mut made);
    (out, count)
}

#[test]
fn supports_stated_as_the_surfaces_they_are_are_read() {
    let tall = crate::fillet(&block(), &[v(10.0, 10.0, 2.0)], 2.0).unwrap();
    for (what, body, wants) in [
        ("an arch's round", crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap(), 0),
        ("a varying round", varied(), 0),
        ("a G2 round on a round", crate::fillet_g2(&tall, &[v(10.0, 5.0, 4.0)], 0.5).unwrap(), 0),
        ("a bore's round", crate::fillet(&bored(), &[v(24.0_f64.sqrt(), 1.0, 2.0)], 0.25).unwrap(), 1),
    ] {
        let (given, [planes, cylinders]) = on_analytic_supports(&to_neutral(&body).unwrap(), &[]);
        assert!(planes + cylinders > 0 && cylinders >= wants, "{what}: {planes} planes, {cylinders} cylinders");
        let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(back.not_kept.is_empty(), "{what}: {:?}", back.not_kept);
        assert_eq!(held(&back.body).len(), held(&body).len(), "{what}");
    }
}

#[test]
fn the_offset_of_a_round_crosses() {
    let (round, f) = rounded_rod();
    let sheet = crate::offset_surface(&round, &[f], 0.5, 1e-3).unwrap();
    // A quarter circle of radius 1.5 about a point 4 from the axis, turned about it (Pappus).
    let area = 2.0 * PI * 1.5 * (4.0 * FRAC_PI_2 + 1.5);
    let (_, back) = by_definition("an offset round", &sheet, None, Some(area));
    lie_on("an offset round", &back.body, |p| (out(p) - 4.0).det_hypot(p.z - 3.0) - 1.5);
}

/// `given` read: its one face with a definition stands on its net, and is named with a reason
/// that has `says` in it.
fn falls_to_its_net(what: &str, given: &NeutralBody, says: &str) -> Body {
    let back = from_neutral(given).unwrap_or_else(|e| panic!("{what}: {e}"));
    let [lost] = back.not_kept.as_slice() else { panic!("{what}: {:?}", back.not_kept) };
    assert!(matches!(&lost.reason, NotKeptReason::Other(why) if why.contains(says)), "{what}: {lost}");
    let Item::Face(f) = lost.item else { panic!("{what}: {lost}") };
    let to = back.faces.iter().find(|(from, _)| *from == f).unwrap().1 as usize;
    let face = &back.body.record().faces[to];
    assert!(matches!(face.surface, Surface::Spline { .. } | Surface::RationalSpline { .. }) && face.nurbs.is_none(), "{what}: on its net");
    back.body
}

#[test]
fn a_definition_that_is_not_its_nets_costs_the_definition_alone() {
    let (round, _) = rounded_rod();
    let g2 = crate::fillet_g2(&block(), &[v(10.0, 5.0, 4.0)], 1.0).unwrap();
    let arched = crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap();
    let volume = |b: &Body| measure_mass(b).unwrap().volume;
    let check = |what: &str, body: &Body, spoil: &dyn Fn(&mut Defined), says: &str| {
        let mut bad = to_neutral(body).unwrap();
        for s in &mut bad.model.surfaces {
            if let model::SurfaceCarrier::Defined(d) = &mut s.carrier {
                spoil(d);
            }
        }
        let read = falls_to_its_net(what, &bad, says);
        close(what, volume(&read), volume(body), 1.0 + measure_mass(body).unwrap().area);
    };
    fn blend(d: &mut Defined) -> &mut model::definition::Blend {
        let SurfaceDefinition::Blend(b) = &mut d.definition else { panic!("a round") };
        b
    }
    check("another radius", &arched, &|d| blend(d).size = Size::Constant(0.51), "not proved");
    check("the other side", &arched, &|d| blend(d).supports[0].side = Some(model::Sense::Forward), "not proved");
    check("no spine", &arched, &|d| blend(d).spine = None, "no spine");
    check("no map", &arched, &|d| d.map = None, "parameters run");
    check("a spine that is not there", &arched, &|d| blend(d).spine = Some("nowhere".into()), "not there");
    check("a support that is not there", &arched, &|d| blend(d).supports[0].surface = "nowhere".into(), "not there");
    check("made from a missing source", &arched, &|d| d.source = Some("elsewhere".into()), "the source elsewhere");
    let weight = |w| Section::Smooth { order: SmoothOrder::G2, fullness: Fullness::Weight(w) };
    check("a weight of 2", &g2, &|d| blend(d).section = weight(2.0), "weight is 2");
    check("a weight of 1", &g2, &|d| blend(d).section = weight(1.0), "weight is 1");
    check("another fullness", &g2, &|d| blend(d).section = weight(0.5), "not proved");
    check("a size against its class", &round, &|d| blend(d).size = Size::Constant(1.5), "disagree");
    let grown = model::Placement { rows: [[2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0]] };
    check("a recipe scaled", &arched, &|d| d.placement = Some(grown), "scales");
    check("a recipe moved off its net", &arched, &|d| d.placement = Some(shifted(1.0)), "not proved");
    // A wall by another pitch: the kernel would keep the net without a word; the reader says so.
    let mut bad = to_neutral(&coil()).unwrap();
    let walls = held(&coil()).len();
    for s in &mut bad.model.surfaces {
        if let model::SurfaceCarrier::Defined(d) = &mut s.carrier
            && let SurfaceDefinition::ScrewWall(w) = &mut d.definition
        {
            w.pitch = 3.01;
        }
    }
    let back = from_neutral(&bad).unwrap();
    assert_eq!(back.not_kept.iter().filter(|n| n.kind == DefinitionKind::ScrewWall).count(), walls, "{:?}", back.not_kept);
}

#[test]
fn what_is_lost_of_a_face_or_edge_no_original_is_named_for_is_named_by_the_body_read() {
    // A round said to be of 0.51, whose face the giver names no original for.
    let round = to_neutral(&crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap()).unwrap();
    let mut bad = with_one(&round, |d| {
        let SurfaceDefinition::Blend(b) = &mut d.definition else { return false };
        b.size = Size::Constant(0.51);
        true
    });
    let net = |s: &&model::Surface| matches!(s.carrier, model::SurfaceCarrier::Defined(_));
    let id = bad.model.surfaces.iter().find(net).expect("the round's surface").id.clone();
    let face = bad.model.faces.iter().find(|f| f.surface == id).expect("its face").id.clone();
    bad.faces.retain(|(_, name)| *name != face);
    let back = from_neutral(&bad).unwrap();
    let [NotKept { item: Item::MadeFace(f), kind: DefinitionKind::Blend, reason: NotKeptReason::Other(why) }] = back.not_kept.as_slice() else {
        panic!("{:?}", back.not_kept)
    };
    assert!(why.contains("not proved"), "{why}");
    assert_eq!(back.made_faces, [*f], "the one face without an original");
    let read = &back.body.record().faces[*f as usize];
    assert!(matches!(read.surface, Surface::Spline { .. } | Surface::RationalSpline { .. }) && read.nurbs.is_none(), "on its net");
    // The true round, its original as little named, loses nothing.
    let mut good = round.clone();
    good.faces.retain(|(_, name)| *name != face);
    let back = from_neutral(&good).unwrap();
    assert!(back.not_kept.is_empty() && back.made_faces.len() == 1, "{:?}", back.not_kept);

    // An edge on a net of its circle, read on the circle: the net is named as well.
    let rims = on_forms(&cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 2.0, 5.0).unwrap());
    let named = from_neutral(&rims).unwrap();
    let mut bare = rims.clone();
    bare.edges.clear();
    let back = from_neutral(&bare).unwrap();
    let mut made = Vec::new();
    for n in &back.not_kept {
        let Item::MadeEdge(e) = n.item else { panic!("{n}") };
        assert!(back.made_edges.contains(&e), "{n}");
        made.push((n.kind, n.reason.clone()));
    }
    let was: Vec<_> = named.not_kept.iter().map(|n| (n.kind, n.reason.clone())).collect();
    assert!(!was.is_empty() && made == was, "{made:?}, with originals {was:?}");
}

/// A move by `x` along x.
fn shifted(x: f64) -> model::Placement {
    model::Placement { rows: [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] }
}

#[test]
fn definitions_are_read_in_any_unit_and_place() {
    let m = motion();
    let turn = model::Placement { rows: [0, 1, 2].map(|i| [m[0][i], m[1][i], m[2][i], m[3][i]]) };
    let rounded = crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap();
    let hollow = crate::shell(&arch(), &[v(3.0, 3.0, 5.0)], 1.0).unwrap();
    let corner = crate::fillet(&block(), &[v(10.0, 5.0, 4.0), v(5.0, 10.0, 4.0), v(10.0, 10.0, 2.0)], 1.0).unwrap();
    for (what, body) in [("a round", rounded), ("a varying round", varied()), ("an offset", hollow), ("a ball", corner), ("a coil", coil())] {
        let volume = measure_mass(&body).unwrap().volume;
        let given = to_neutral(&body).unwrap();
        // The same numbers in centimetres, the body placed: ten times the size, turned.
        let mut cm = given.clone();
        cm.model.units = model::LengthUnit::Centimetre;
        cm.model.bodies.iter_mut().for_each(|b| b.placement = Some(turn));
        // Every surface with a definition under a placement, on what is stated 7 back from it.
        for (what, given, times) in [
            (format!("{what} in centimetres"), cm, 10.0),
            (
                format!("{what} placed"),
                {
                    let mut g = given;
                    g.model.bodies.iter_mut().for_each(|b| b.placement = Some(turn));
                    g
                },
                1.0,
            ),
        ] {
            let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(back.not_kept.is_empty(), "{what}: {:?}", back.not_kept);
            assert_eq!(held(&back.body).len(), held(&body).len(), "{what}");
            let mass = measure_mass(&back.body).unwrap();
            close(&what, mass.volume, volume * times * times * times, 1.0 + mass.area);
        }
    }
}

#[test]
fn a_recipe_of_another_document_is_read_in_its_unit_and_place() {
    // What the arch's round is made from, moved into a source in centimetres that stands 7 mm
    // back along x, its numbers a tenth of what they were.
    let body = crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap();
    let given = to_neutral(&body).unwrap();
    let mut other = given.clone();
    let theirs = |p: [f64; 3], w: f64| [(p[0] - 7.0 * w) / 10.0, p[1] / 10.0, p[2] / 10.0];
    let mut source =
        model::definition::Source { id: "theirs".into(), units: model::LengthUnit::Centimetre, surfaces: Vec::new(), curves: Vec::new() };
    let made = |id: &str| id.starts_with('d');
    for mut s in other.model.surfaces.extract_if(.., |s| made(&s.id)) {
        match &mut s.carrier {
            model::SurfaceCarrier::Nurbs(n) => n.points.iter_mut().flatten().for_each(|p| *p = theirs(*p, 1.0)),
            model::SurfaceCarrier::NurbsWeighted(n) => {
                let weights = n.weights.clone().unwrap();
                for (p, w) in n.points.iter_mut().flatten().zip(weights.iter().flatten()) {
                    *p = theirs(*p, *w);
                }
            }
            model::SurfaceCarrier::Plane { frame } => frame.origin = theirs(frame.origin, 1.0),
            other => panic!("{other:?}"),
        }
        source.surfaces.push(s);
    }
    for mut c in other.model.curves.extract_if(.., |c| made(&c.id)) {
        let model::CurveCarrier::Nurbs(n) = &mut c.carrier else { panic!("{:?}", c.carrier) };
        n.points.iter_mut().for_each(|p| *p = theirs(*p, 1.0));
        source.curves.push(c);
    }
    for s in &mut other.model.surfaces {
        let model::SurfaceCarrier::Defined(d) = &mut s.carrier else { continue };
        (d.source, d.placement) = (Some("theirs".into()), Some(shifted(7.0)));
        let SurfaceDefinition::Blend(b) = &mut d.definition else { panic!("a round") };
        b.size = Size::Constant(0.05);
        // A plane's parameters are lengths, and its scale to the net's is by them.
        for s in &mut b.supports {
            if let Some(map) = s.stands_for.as_mut().and_then(|s| s.map.as_mut()) {
                map.scale = map.scale.map(|x| x / 10.0);
            }
        }
    }
    other.model.sources.push(source);
    let back = from_neutral(&other).unwrap();
    assert!(back.not_kept.is_empty(), "{:?}", back.not_kept);
    let face = &back.body.record().faces[held(&back.body)[0]];
    let Surface::Blend { definition } = &face.surface else { panic!("a round") };
    let BlendDefinition::Procedural(d) = definition.as_ref() else { panic!("a rolling ball's") };
    let RadiusRecord::Constant { offsets } = d.radius else { panic!("{:?}", d.radius) };
    offsets.iter().for_each(|r| close("its radius", *r, 0.5, 1.0));
    // Said to be in millimetres, it is another round altogether.
    other.model.sources[0].units = model::LengthUnit::Millimetre;
    falls_to_its_net("the wrong unit", &other, "not proved");
}

/// The model of `body` with each edge on a net of its curve on that net: `Form`, as a kernel that
/// holds its edges so writes them.
fn on_forms(body: &Body) -> NeutralBody {
    let mut given = to_neutral(body).unwrap();
    for (e, edge) in body.record().edges.iter().enumerate() {
        let id = &given.edges.iter().find(|(from, _)| *from == e as u64).unwrap().1;
        let at = given.model.edges.iter().position(|x| x.id == *id).unwrap();
        let (model::EdgeCarrier::Bounded { curve: exact, .. } | model::EdgeCarrier::Curve(exact)) = given.model.edges[at].carrier.clone() else {
            panic!("an edge on a curve")
        };
        let (net, interval) = match (edge.nurbs.as_deref(), &edge.curve) {
            (Some(Curve::RationalSpline { knots, homogeneous }), _) => {
                let points = homogeneous.iter().map(|h| [h[0], h[1], h[2]]).collect();
                let weights = Some(homogeneous.iter().map(|h| h[3]).collect());
                let degree = (knots.len() - homogeneous.len() - 1) as u32;
                (model::NurbsCurve { degree, knots: knots.clone(), points, weights, periodic: false }, edge.interval)
            }
            // A line over a parameter of its own.
            (None, Curve::Line { .. }) => {
                let points = edge.vertices.map(|v| body.record().vertices[v as usize].point).to_vec();
                (model::NurbsCurve { degree: 1, knots: vec![3.0, 3.0, 8.0, 8.0], points, weights: None, periodic: false }, [3.0, 8.0])
            }
            other => panic!("{other:?}"),
        };
        let form = model::definition::CurveForm { exact, weighted: net.weights.is_some(), net, within: None };
        let id = format!("form {e}");
        given.model.curves.push(model::Curve { id: id.clone(), carrier: model::CurveCarrier::Form(Box::new(form)) });
        given.model.edges[at].carrier = model::EdgeCarrier::Bounded { curve: id, interval };
    }
    given.model.coedges.iter_mut().for_each(|c| c.pcurve = None);
    given
}

#[test]
fn an_edge_on_a_net_of_a_circle_or_a_line_is_read_on_that_curve() {
    let body = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 2.0, 5.0).unwrap();
    let given = on_forms(&body);
    let circles = |b: &Body| b.record().edges.iter().filter(|e| matches!(e.curve, Curve::Circle { .. })).count();
    let check = |what: &str, given: &NeutralBody, kept: usize| {
        let back = from_neutral(given).unwrap_or_else(|e| panic!("{what}: {e}"));
        close(what, measure_mass(&back.body).unwrap().volume, 20.0 * PI, 1.0 + 28.0 * PI);
        assert!(back.body.validity().is_empty(), "{what}: {:?}", back.body.validity());
        assert_eq!(circles(&back.body), kept, "{what}: circles kept");
        assert_eq!(back.not_kept.len(), body.edge_count(), "{what}: each edge's parameters: {:?}", back.not_kept);
        back
    };
    let back = check("on their nets", &given, 2);
    assert!(back.not_kept.iter().all(|n| n.reason == NotKeptReason::FormParameters), "{:?}", back.not_kept);
    // The circles run the other way than their nets: they are the same circles.
    let circle = |given: &NeutralBody, change: &dyn Fn(&mut model::Frame, &mut f64)| {
        let mut out = given.clone();
        for c in &mut out.model.curves {
            if let model::CurveCarrier::Circle { frame, radius } = &mut c.carrier {
                change(frame, radius);
            }
        }
        out
    };
    let back = check("run the other way", &circle(&given, &|f, _| f.axis = f.axis.map(|x| -x)), 2);
    assert!(back.not_kept.iter().all(|n| n.reason == NotKeptReason::FormParameters), "{:?}", back.not_kept);
    // The net is the curve: a circle it is not costs the circle.
    let back = check("another circle", &circle(&given, &|_, r| *r = 2.1), 0);
    let lost = back.not_kept.iter().filter(|n| matches!(&n.reason, NotKeptReason::Other(why) if why.contains("its net is not"))).count();
    assert_eq!(lost, 2, "{:?}", back.not_kept);
}

#[test]
fn tolerances_cross_and_only_grow() {
    let mut given = to_neutral(&block()).unwrap();
    let (e, vertex) = (given.model.edges[0].id.clone(), given.model.vertices[7].id.clone());
    given.model.edges[0].tolerance = Some(2e-4);
    given.model.vertices[7].tolerance = Some(3e-4);
    let point = given.model.vertices[7].point;
    let back = from_neutral(&given).unwrap();
    let original = given.edges.iter().find(|(_, id)| *id == e).unwrap().0;
    let to = back.edges.iter().find(|(from, _)| *from == original).unwrap().1;
    let record = back.body.record();
    assert_eq!(record.edges[to as usize].tolerance, 2e-4);
    let at = record.vertices.iter().find(|x| x.point == point).unwrap_or_else(|| panic!("vertex {vertex}"));
    assert!(at.tolerance >= 3e-4);
    let again = to_neutral(&back.body).unwrap();
    assert_eq!(again.model.edges[to as usize].tolerance, Some(2e-4), "and out again");
    // A face's is held by its edges, the record having none of a face's own.
    let mut given = to_neutral(&block()).unwrap();
    given.model.faces[0].tolerance = Some(5e-4);
    let back = from_neutral(&given).unwrap();
    assert_eq!(back.body.record().edges.iter().filter(|e| e.tolerance >= 5e-4).count(), 4);
}

/// The whole model stated in centimetres, its bodies placed and each carrier under a placement:
/// what another writer may give for the same body.
#[test]
fn units_and_placements_are_read() {
    let m = motion();
    let turn = |t: [f64; 3]| model::Placement { rows: [0, 1, 2].map(|i| [m[0][i], m[1][i], m[2][i], t[i]]) };
    let mut given = to_neutral(&cone()).unwrap();
    given.model.units = model::LengthUnit::Centimetre;
    given.model.bodies[0].placement = Some(turn([1.0, 2.0, 3.0]));
    let back = from_neutral(&given).unwrap();
    let mass = measure_mass(&back.body).unwrap();
    close("a cone in centimetres", mass.volume, 4000.0 * PI, 1.0 + mass.area);
    // Its apex, 3 up the y axis.
    let apex = [0, 1, 2].map(|i| 10.0 * (3.0 * m[1][i] + [1.0, 2.0, 3.0][i]));
    let apex = v(apex[0], apex[1], apex[2]);
    assert!(back.body.record().vertices.iter().any(|x| (Vec3::from(x.point) - apex).len() <= LINEAR), "its apex at {apex:?}");

    // Each carrier turned back where it is stated and out again by its placement.
    let body = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 2.0, 5.0).unwrap();
    let mut given = to_neutral(&body).unwrap();
    let shift = model::Placement { rows: [[1.0, 0.0, 0.0, 7.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] };
    for s in &mut given.model.surfaces {
        match &mut s.carrier {
            model::SurfaceCarrier::Plane { frame } | model::SurfaceCarrier::Cylinder { frame, .. } => frame.origin[0] -= 7.0,
            other => panic!("{other:?}"),
        }
    }
    let placed: Vec<_> = given
        .model
        .surfaces
        .iter()
        .map(|s| model::Surface { id: format!("{} placed", s.id), carrier: model::SurfaceCarrier::Placed { basis: s.id.clone(), placement: shift } })
        .collect();
    given.model.surfaces.extend(placed);
    given.model.faces.iter_mut().for_each(|f| f.surface = format!("{} placed", f.surface));
    let back = from_neutral(&given).unwrap();
    close("placed carriers", measure_mass(&back.body).unwrap().volume, 20.0 * PI, 1.0 + 28.0 * PI);
}

/// `m` with each line's direction made `speed` long, given the line's length over its edge, and
/// all that goes by the line's parameter with it: the same lines at the same places.
fn at_speed(m: &mut model::Model, speed: impl Fn(f64) -> f64) {
    let mut lines = 0;
    for edge in &mut m.edges {
        let model::EdgeCarrier::Bounded { curve, interval: [a, b] } = &mut edge.carrier else { continue };
        let on = m.curves.iter_mut().find(|c| c.id == *curve).expect("the edge's curve");
        let model::CurveCarrier::Line { direction, .. } = &mut on.carrier else { continue };
        let s = speed(*b - *a);
        assert!((v(direction[0], direction[1], direction[2]).len() - 1.0).abs() < 1e-12, "written at length 1");
        *direction = direction.map(|x| x * s);
        (*a, *b) = (*a / s, *b / s);
        for coedge in m.coedges.iter_mut().filter(|c| c.edge == edge.id) {
            match &mut coedge.pcurve {
                Some(model::Pcurve::Line { direction, .. }) => *direction = direction.map(|x| x * s),
                Some(model::Pcurve::Nurbs(n)) => n.knots.iter_mut().for_each(|t| *t /= s),
                None => {}
                Some(other) => panic!("{other:?} over a line"),
            }
        }
        lines += 1;
    }
    assert!(lines > 0, "it has straight edges");
}

/// A line's direction carries its speed: another writer may run every straight edge from 0 to 1.
#[test]
fn a_line_is_read_at_the_speed_its_direction_gives() {
    let rod = cylinder(v(1.0, 2.0, 3.0), v(1.0, 1.0, 0.5), 2.0, 5.0).unwrap();
    for (what, body, volume, area) in [("a block", block(), 400.0, 360.0), ("a cylinder", rod, 20.0 * PI, 28.0 * PI)] {
        let written = to_neutral(&body).unwrap();
        // The square of the last two is not finite or nothing.
        let speeds: [(&str, fn(f64) -> f64); 5] =
            [("its edge's length", |length| length), ("a thousandth", |_| 0.001), ("250", |_| 250.0), ("1e200", |_| 1e200), ("1e-200", |_| 1e-200)];
        for (speed, of) in speeds {
            for (unit, mm) in [(model::LengthUnit::Millimetre, 1.0), (model::LengthUnit::Centimetre, 10.0)] {
                let what = format!("{what} in {unit:?}, its lines at {speed}");
                let mut given = written.clone();
                given.model.units = unit;
                at_speed(&mut given.model, of);
                // Half of the lines behind a placement, which turns the direction and keeps its length.
                let m = motion();
                let there = model::Placement { rows: [0, 1, 2].map(|i| [m[0][i], m[1][i], m[2][i], 0.0]) };
                let mut placed = Vec::new();
                for c in given.model.curves.iter_mut().step_by(2) {
                    let model::CurveCarrier::Line { origin, direction } = &mut c.carrier else { continue };
                    let back = |p: [f64; 3]| [0, 1, 2].map(|j| p[0] * m[j][0] + p[1] * m[j][1] + p[2] * m[j][2]);
                    (*origin, *direction) = (back(*origin), back(*direction));
                    let id = c.id.clone();
                    c.id = format!("{id} turned back");
                    placed.push(model::Curve { carrier: model::CurveCarrier::Placed { basis: c.id.clone(), placement: there }, id });
                }
                given.model.curves.extend(placed);
                let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(back.body.validity().is_empty(), "{what}: {:?}", back.body.validity());
                assert_eq!(back.edges.len(), body.record().edges.len(), "{what}: each edge read");
                let mass = measure_mass(&back.body).unwrap();
                let (volume, area) = (volume * mm * mm * mm, area * mm * mm);
                close(&format!("{what}: volume"), mass.volume, volume, 1.0 + area);
                close(&format!("{what}: area"), mass.area, area, 1.0 + area);
            }
        }
    }
}

/// The straight wire edges of [`with_wires`] by their vertices alone: a line's speed says nothing.
#[test]
fn a_wire_on_a_line_without_its_parameters_lies_between_its_vertices() {
    let body = with_wires(&flat_sheet(), 0);
    let written = to_neutral(&body).unwrap();
    for by in [1.0, 250.0, 1e200, 1e-200] {
        let what = format!("wires on lines at {by}");
        let mut given = written.clone();
        let m = &mut given.model;
        let wires: Vec<_> = m.shells.iter().flat_map(|s| s.wire_edges.clone()).collect();
        let mut lines = 0;
        for edge in m.edges.iter_mut().filter(|e| wires.contains(&e.id)) {
            let model::EdgeCarrier::Bounded { curve, .. } = &edge.carrier else { panic!("a bounded edge") };
            let curve = curve.clone();
            let on = m.curves.iter_mut().find(|c| c.id == curve).expect("the edge's curve");
            let model::CurveCarrier::Line { direction, .. } = &mut on.carrier else { continue };
            *direction = direction.map(|x| x * by);
            edge.carrier = model::EdgeCarrier::Curve(curve);
            lines += 1;
        }
        assert_eq!(lines, 2, "{what}: the one on the faces and the one after the arc");
        let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
        wires_crossed(&what, &body, &back);
    }
}

/// A line whose ends or parameter leave the finite numbers is refused, on faces and as a wire.
#[test]
fn a_line_that_is_not_finite_is_refused_by_name() {
    let written = to_neutral(&with_wires(&flat_sheet(), 0)).unwrap();
    let wires: Vec<_> = written.model.shells.iter().flat_map(|s| s.wire_edges.clone()).collect();
    for wire in [false, true] {
        for (what, speed, interval) in [("ends beyond every number", 1e308, None), ("a parameter that hardly runs", 1.0, Some([0.0, 1e-310]))] {
            let mut given = written.clone();
            let m = &mut given.model;
            let (edge, line) = m
                .edges
                .iter_mut()
                .filter(|e| wires.contains(&e.id) == wire)
                .find_map(|e| {
                    let model::EdgeCarrier::Bounded { curve, .. } = &e.carrier else { return None };
                    let line = m.curves.iter().position(|c| c.id == *curve && matches!(c.carrier, model::CurveCarrier::Line { .. }))?;
                    Some((e, line))
                })
                .expect("a straight edge");
            let model::EdgeCarrier::Bounded { interval: on, .. } = &mut edge.carrier else { panic!("a bounded edge") };
            *on = interval.unwrap_or(*on);
            let model::CurveCarrier::Line { direction, .. } = &mut m.curves[line].carrier else { panic!("a line") };
            *direction = direction.map(|x| x * speed);
            let id = edge.id.clone();
            let e = from_neutral(&given).map(|_| ()).expect_err(what).to_string();
            assert!(e.contains(&id) && e.contains("which is not finite"), "{what}, a wire: {wire}: {e}");
        }
    }
}

/// The axes of a frame and the axis of a revolution give a direction alone, and an extrusion's
/// vector runs its surface no further than its face: none of them at length 1 is the same body.
#[test]
fn axes_are_read_at_any_length() {
    let (ring, ring_volume) = turned_by_definition();
    let sphere = crate::sphere(v(1.0, -1.0, 2.0), 3.0).unwrap();
    let torus = crate::torus(v(0.0, 0.0, 0.0), 5.0, 1.0).unwrap();
    let rod = cylinder(v(1.0, 2.0, 3.0), v(1.0, 1.0, 0.5), 2.0, 5.0).unwrap();
    let bodies = [
        ("a block", block(), 400.0),
        ("a cylinder", rod, 20.0 * PI),
        ("a cone", cone(), 4.0 * PI),
        ("a sphere", sphere, 36.0 * PI),
        ("a torus", torus, 10.0 * PI * PI),
        ("an arch turned", ring, ring_volume),
    ];
    let mut met = [0; 3];
    for (what, body, volume) in bodies {
        for by in [0.01, 40.0] {
            let what = format!("{what}, its axes {by} long");
            let mut given = to_neutral(&body).unwrap();
            let long = |d: &mut [f64; 3]| *d = d.map(|x| x * by);
            for s in &mut given.model.surfaces {
                use model::SurfaceCarrier as On;
                match &mut s.carrier {
                    On::Plane { frame }
                    | On::Cylinder { frame, .. }
                    | On::Cone { frame, .. }
                    | On::Sphere { frame, .. }
                    | On::Torus { frame, .. } => {
                        long(&mut frame.axis);
                        long(&mut frame.x);
                        met[0] += 1;
                    }
                    On::Revolution { axis, .. } => {
                        long(axis);
                        met[1] += 1;
                    }
                    _ => {}
                }
            }
            for c in &mut given.model.curves {
                if let model::CurveCarrier::Circle { frame, .. } | model::CurveCarrier::Ellipse { frame, .. } = &mut c.carrier {
                    long(&mut frame.axis);
                    long(&mut frame.x);
                    met[2] += 1;
                }
            }
            let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(back.body.validity().is_empty(), "{what}: {:?}", back.body.validity());
            let mass = measure_mass(&back.body).unwrap();
            close(&what, mass.volume, volume, 1.0 + mass.area);
        }
    }
    assert!(met.iter().all(|n| *n > 0), "surfaces, revolutions and curves: {met:?}");
}

/// Bodies as scx writes them (`scx/`, made by scx from the dimensions below): another kernel's use
/// of the model, not solidcore's own.
#[test]
fn bodies_scx_wrote_are_read() {
    let slant = 13.0_f64.sqrt();
    let bodies = [
        ("a block 10 by 8 by 4", include_str!("scx/block.json"), 320.0, 304.0, [6, 12]),
        ("the block with a hole of radius 2", include_str!("scx/drilled.json"), 320.0 - 16.0 * PI, 304.0 + 8.0 * PI, [7, 15]),
        ("a cylinder of radius 2, 5 high", include_str!("scx/cylinder.json"), 20.0 * PI, 28.0 * PI, [3, 3]),
        ("a cone of radius 2, 3 high", include_str!("scx/cone.json"), 4.0 * PI, PI * (4.0 + 2.0 * slant), [2, 2]),
    ];
    for (what, text, volume, area, count) in bodies {
        let model = model::json::read(text).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let faces: Vec<_> = (0_u64..).zip(&model.faces).map(|(i, f)| (i, f.id.clone())).collect();
        let edges: Vec<_> = (0_u64..).zip(&model.edges).map(|(i, e)| (i, e.id.clone())).collect();
        assert_eq!([faces.len(), edges.len()], count, "{what}: written");
        let given = NeutralBody { model, faces, edges, not_kept: Vec::new() };
        let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(back.body.validity().is_empty(), "{what}: {:?}", back.body.validity());
        assert_eq!([back.faces.len(), back.edges.len()], count, "{what}: each face and edge read");
        assert!(back.made_faces.is_empty() && back.made_edges.is_empty(), "{what}: made {:?} {:?}", back.made_faces, back.made_edges);
        assert!(back.not_kept.is_empty(), "{what}: {:?}", back.not_kept);
        let mass = measure_mass(&back.body).unwrap();
        close(&format!("{what}: volume"), mass.volume, volume, 1.0 + area);
        close(&format!("{what}: area"), mass.area, area, 1.0 + area);
    }
}

/// The spline of a helix of `turns` turns, of radius 5 and pitch 1.5, from height `z` at angle 0:
/// a cubic through its points and slopes, its parameter the angle.
fn helix(turns: u32, z: f64) -> model::NurbsCurve {
    let spans = 160 * turns;
    let step = f64::from(turns) * 2.0 * PI / f64::from(spans);
    let (mut knots, mut points) = (vec![0.0; 4], Vec::new());
    for i in 0..=spans {
        let angle = f64::from(i) * step;
        let (sin, cos) = angle.det_sin_cos();
        let rise = 1.5 / (2.0 * PI);
        let (at, slope) = ([5.0 * cos, 5.0 * sin, z + rise * angle], [-5.0 * sin, 5.0 * cos, rise]);
        let along = |by: f64| std::array::from_fn(|k| at[k] + by * slope[k]);
        match i {
            0 => points.extend([at, along(step / 3.0)]),
            i if i == spans => points.extend([along(-step / 3.0), at]),
            _ => {
                points.extend([along(-step / 3.0), along(step / 3.0)]);
                knots.extend([angle; 2]);
            }
        }
    }
    knots.extend([f64::from(spans) * step; 4]);
    model::NurbsCurve { degree: 3, knots, points, weights: None, periodic: false }
}

/// A band 0.5 high that winds eight times round a cylinder of radius 5, between two helices, with
/// no flat curves given. Each helix takes over 2048 control points there, where a file's edge is
/// cut in two.
#[test]
fn an_edge_that_winds_many_times_round_its_face_is_read_in_one_piece() {
    let mut given = to_neutral(&flat_sheet()).unwrap();
    let m = &mut given.model;
    let (low, high) = (helix(8, 0.0), helix(8, 0.5));
    let run = [0.0, *low.knots.last().unwrap()];
    let corners = [[5.0, 0.0, 0.0], [5.0, 0.0, 12.0], [5.0, 0.0, 12.5], [5.0, 0.0, 0.5]];
    m.surfaces[0].carrier =
        model::SurfaceCarrier::Cylinder { frame: model::Frame { origin: [0.0; 3], axis: [0.0, 0.0, 1.0], x: [1.0, 0.0, 0.0] }, radius: 5.0 };
    m.faces[0].sense = model::Sense::Forward;
    let model::Boundary::Ring(ring) = m.loops[0].boundary.clone() else { panic!("four edges") };
    assert_eq!((m.faces.len(), ring.len(), m.edges.len()), (1, 4, 4));
    for (k, id) in ring.iter().enumerate() {
        let coedge = m.coedges.iter_mut().find(|c| c.id == *id).unwrap();
        // Up one helix, up a line, down the other helix and down a line.
        coedge.pcurve = None;
        coedge.sense = if k < 2 { model::Sense::Forward } else { model::Sense::Reversed };
        let mut ends = [corners[k], corners[(k + 1) % 4]];
        if k >= 2 {
            ends.reverse();
        }
        let edge = m.edges.iter_mut().find(|e| e.id == coedge.edge).unwrap();
        (edge.start, edge.end) = (format!("corner {:?}", ends[0]), format!("corner {:?}", ends[1]));
        let model::EdgeCarrier::Bounded { curve, interval } = &mut edge.carrier else { panic!("a bounded edge") };
        let on = m.curves.iter_mut().find(|c| c.id == *curve).unwrap();
        (on.carrier, *interval) = match k {
            0 => (model::CurveCarrier::Nurbs(low.clone()), run),
            2 => (model::CurveCarrier::Nurbs(high.clone()), run),
            _ => (model::CurveCarrier::Line { origin: ends[0], direction: [0.0, 0.0, 1.0] }, [0.0, 0.5]),
        };
    }
    m.vertices = corners.map(|point| model::Vertex { id: format!("corner {point:?}"), point, tolerance: None }).to_vec();
    let back = from_neutral(&given).unwrap();
    assert_eq!([back.faces.len(), back.edges.len(), back.body.record().edges.len()], [1, 4, 4]);
    assert!(back.split_edges().is_empty() && back.made_edges.is_empty(), "{:?} {:?}", back.split_edges(), back.made_edges);
    // On the cylinder unrolled it is a parallelogram: 0.5 high all along 16π times 5.
    let area = 40.0 * PI;
    close("the band's area", measure_mass(&back.body).unwrap().area, area, 1.0 + area);
}

#[test]
fn an_extrusion_is_read_and_its_spline_named() {
    let ellipse =
        |body: &Body| body.record().edges.iter().position(|e| matches!(e.curve, Curve::Ellipse { .. } | Curve::Circle { .. })).expect("a rim");
    for (what, body, volume, named) in [
        ("a cylinder", cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 2.0, 5.0).unwrap(), 20.0 * PI, false),
        ("an arch", crate::extrude(&Plane::XY, &[arched(0.0)], 0.0, 5.0).unwrap().pop().unwrap(), 180.0, true),
    ] {
        let mut given = to_neutral(&body).unwrap();
        let wall = given
            .model
            .surfaces
            .iter()
            .position(|s| matches!(s.carrier, model::SurfaceCarrier::Nurbs(_) | model::SurfaceCarrier::Cylinder { .. }))
            .expect("a curved wall");
        // Its profile: the curve of the wall's own edge at the bottom, run as it is.
        let profile = if named {
            let e = body.record().edges.iter().position(|e| matches!(e.curve, Curve::Spline { .. })).expect("the arch's edge");
            format!("k{e}")
        } else {
            format!("k{}", ellipse(&body))
        };
        given.model.surfaces[wall].carrier = model::SurfaceCarrier::Extrusion { profile, vector: [0.0, 0.0, 2.5] };
        let id = given.model.surfaces[wall].id.clone();
        for f in given.model.faces.iter_mut().filter(|f| f.surface == id) {
            // The wall's normal as an extrusion's, ∂profile × up: outward for a profile that runs
            // counter-clockwise from above, as both do.
            f.sense = model::Sense::Forward;
        }
        given.model.coedges.iter_mut().for_each(|c| c.pcurve = None);
        let back = from_neutral(&given).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(back.body.validity().is_empty(), "{what}: {:?}", back.body.validity());
        close(what, measure_mass(&back.body).unwrap().volume, volume, 1000.0);
        let kinds: Vec<_> = back.not_kept.iter().map(|n| n.kind).collect();
        assert_eq!(kinds, if named { vec![DefinitionKind::Extrusion] } else { vec![] }, "{what}");
    }
}

#[test]
fn a_loop_or_a_face_listed_many_times_is_walked_once() {
    let given = to_neutral(&block()).unwrap();
    let uses = given.model.coedges.len();
    let walked = |bad: &NeutralBody| {
        super::cover::looks::taken();
        let e = from_neutral(bad).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains("is listed twice"), "{e}");
        super::cover::looks::taken()
    };
    let mut loops = given.clone();
    let of = loops.model.faces[0].id.clone();
    let l = loops.model.loops.iter().find(|l| l.face == of).unwrap().id.clone();
    loops.model.faces[0].loops = model::FaceLoops::Unspecified(vec![l; 1000]);
    let mut faces = given.clone();
    faces.model.shells[0].faces.extend(vec![of; 1000]);
    for bad in [loops, faces] {
        let n = walked(&bad);
        assert!(n > 0 && n <= uses, "{n} uses of an edge walked, and the block has {uses}");
    }
}

#[test]
fn an_original_edge_of_no_length_is_named_as_not_kept() {
    // A block with an edge from a corner to itself put in where two edges of a face meet: with no curve,
    // and on a curve that is that corner.
    for on_a_point in [false, true] {
        let mut given = to_neutral(&block()).unwrap();
        let m = &mut given.model;
        let l = m.loops[0].id.clone();
        let model::Boundary::Ring(ring) = &mut m.loops[0].boundary else { panic!("a ring") };
        let first = m.coedges.iter().find(|c| c.id == ring[0]).unwrap();
        let edge = m.edges.iter().find(|e| e.id == first.edge).unwrap();
        // Where the ring's first edge starts, as the ring runs it.
        let corner = if first.sense == model::Sense::Forward { edge.start.clone() } else { edge.end.clone() };
        ring.insert(0, "short use".into());
        let at = m.vertices.iter().find(|x| x.id == corner).unwrap().point;
        let carrier = if on_a_point { model::EdgeCarrier::Curve("a point".into()) } else { model::EdgeCarrier::Free };
        if on_a_point {
            m.curves.push(model::Curve { id: "a point".into(), carrier: model::CurveCarrier::Degenerate { point: at } });
        }
        m.edges.push(model::Edge { id: "short".into(), carrier, start: corner.clone(), end: corner, tolerance: None });
        m.coedges.push(model::Coedge { id: "short use".into(), owner_loop: l, edge: "short".into(), sense: model::Sense::Forward, pcurve: None });
        given.edges.push((99, "short".into()));
        let back = from_neutral(&given).unwrap();
        assert_eq!((back.edges.len(), back.body.edge_count()), (12, 12), "the block's own");
        assert!(back.edges.iter().all(|(from, _)| *from != 99));
        let [NotKept { item: Item::Edge(99), kind: DefinitionKind::Point, .. }] = back.not_kept.as_slice() else { panic!("{:?}", back.not_kept) };
        close("a block", measure_mass(&back.body).unwrap().volume, 400.0, 1.0);
    }
}

/// How far the upper wall of [`ledged`] stands out over the lower one at its middle, mm.
const LEDGE: f64 = 1e-3;

/// A block of 10 by 10 by 4 whose wall at y = 10 is flat up to z = 2 and an arc over the same 10
/// above that, standing out by [`LEDGE`]: the ledge between them is a face of two edges.
fn ledged() -> Body {
    let q = |x: f64, y: f64| Vec2::new(x, y);
    // An arc over a chord of 10 with that height.
    let radius = (25.0 + LEDGE * LEDGE) / (2.0 * LEDGE);
    let half = 5.0_f64.det_atan2(radius - LEDGE);
    let arc = Seg2::Arc { center: q(5.0, 10.0 - (radius - LEDGE)), radius, start: FRAC_PI_2 - half, sweep: 2.0 * half };
    let line = |a, b| Seg2::Line { a, b };
    let outer = Loop2 { segs: vec![line(q(0.0, 0.0), q(10.0, 0.0)), line(q(10.0, 0.0), q(10.0, 10.0)), arc, line(q(0.0, 10.0), q(0.0, 0.0))] };
    let upper = crate::extrude(&Plane::XY, &[Region2 { outer, holes: Vec::new() }], 2.0, 4.0).unwrap().pop().unwrap();
    let lower = box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 2.0)).unwrap();
    boolean(&lower, &upper, BoolOp::Union).unwrap().unwrap()
}

#[test]
fn a_face_left_out_within_the_tolerance_is_named_as_not_kept() {
    let body = ledged();
    let uses = |f: usize| -> Vec<u64> {
        match body.record().faces[f].loops.as_slice() {
            [solidcore_record::brep::Loop::Edges { edges }] => edges.iter().map(|u| u64::from(u.edge)).collect(),
            _ => Vec::new(),
        }
    };
    let two: Vec<usize> = (0..body.face_count()).filter(|&f| uses(f).len() == 2).collect();
    let [ledge] = two[..] else { panic!("one ledge: {two:?}") };
    let mut given = to_neutral(&body).unwrap();
    // As written its ledge is a face like any other.
    assert_eq!(from_neutral(&given).unwrap().faces.len(), body.face_count());

    given.model.tolerance = Some(2.0 * LEDGE);
    let back = from_neutral(&given).unwrap();
    let gone = |pairs: &[(u64, u64)], n: usize| (0..n as u64).filter(|i| pairs.iter().all(|(from, _)| from != i)).collect::<Vec<_>>();
    let (faces, edges) = (gone(&back.faces, body.face_count()), gone(&back.edges, body.edge_count()));
    assert_eq!(faces, [ledge as u64], "the ledge alone has no face");
    assert!(edges.len() == 1 && uses(ledge).contains(&edges[0]), "its two edges are one: {edges:?}");
    let whole: Vec<Item> = back.not_kept.iter().filter(|n| n.kind == DefinitionKind::Whole).map(|n| n.item).collect();
    assert_eq!(whole, [Item::Face(faces[0]), Item::Edge(edges[0])], "{:?}", back.not_kept);

    given.faces.retain(|(id, _)| *id != faces[0]);
    let e = from_neutral(&given).map(|_| ()).expect_err("a face left out that has no name").to_string();
    assert!(e.contains("bounds nothing at the tolerance"), "{e}");
}

#[test]
fn a_wire_from_a_corner_two_sheets_have_at_one_place_ends_on_its_own_sheet() {
    // Two squares of 10 that touch in a corner alone, each with a corner of its own there, and a
    // wire up from the second's, then from the first's.
    let sheets = [0.0, 10.0].map(|by| {
        let turn = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [by, by, 0.0, 1.0]];
        let brep = crate::transform_matrix(&flat_sheet(), turn).unwrap().record().clone();
        let (faces, edges) = (vec![None; brep.faces.len()], vec![None; brep.edges.len()]);
        super::read::Read { brep, faces, edges }
    });
    let mut both = super::read::side_by_side(sheets.into()).unwrap().brep;
    let points: Vec<_> = both.vertices.iter().map(|x| x.point).collect();
    let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= LINEAR);
    let pairs: Vec<_> =
        (0..points.len()).flat_map(|i| (i + 1..points.len()).map(move |j| (i, j))).filter(|&(i, j)| near(points[i], points[j])).collect();
    let [(i, j)] = pairs[..] else { panic!("one corner of each at one place: {points:?}") };
    // To the last bit, which the move left them short of.
    both.vertices[j].point = points[i];
    let corners = [i as u32, j as u32];
    let on = |b: &solidcore_record::brep::Brep, f: u32, at: u32| {
        b.faces[f as usize].loops.iter().any(|l| match l {
            solidcore_record::brep::Loop::Edges { edges } => edges.iter().any(|u| b.edges[u.edge as usize].vertices.contains(&at)),
            solidcore_record::brep::Loop::Vertex { vertex } => *vertex == at,
        })
    };
    for corner in corners {
        let mut b = both.clone();
        let (t, foot) = (b.tolerance, b.vertices[corner as usize].point);
        let top = [foot[0], foot[1], foot[2] + 3.0];
        let (n, e) = (b.vertices.len() as u32, b.edges.len() as u32);
        b.vertices.push(Vertex { point: top, tolerance: t });
        let curve = Curve::Line { start: foot, end: top };
        b.edges.push(Edge { curve, nurbs: None, interval: [0.0, 1.0], vertices: [corner, n], tolerance: t, uses: Vec::new() });
        let own = (0..b.faces.len() as u32).find(|&f| on(&b, f, corner)).expect("the corner's sheet");
        for shell in &mut b.shells {
            if let Shell::Faces { faces, wires, .. } = shell
                && faces.iter().any(|f| f.face == own)
            {
                wires.push(e);
            }
        }
        let part = b.canonical().unwrap();
        let own = part.faces.iter().position(|&f| f == own).expect("the sheet") as u64;
        let (_, back) = crossed("two sheets and a wire", &Body::from_record(part.brep).unwrap());
        assert_eq!((back.faces.len(), back.edges.len()), (2, 9));
        let is = back.body.record();
        let own = back.faces.iter().find(|(from, _)| *from == own).expect("the sheet read").1 as u32;
        let wire = is.edges.iter().find(|e| e.uses.is_empty()).expect("the wire read");
        let foot = wire.vertices.into_iter().find(|&x| (is.vertices[x as usize].point[2] - foot[2]).abs() <= LINEAR).expect("its foot");
        let ends_on: Vec<u32> = (0..is.faces.len() as u32).filter(|&f| on(is, f, foot)).collect();
        assert_eq!(ends_on, [own], "on the sheet whose corner it was, and not the other");
    }
}

#[test]
fn a_definition_is_written_again_as_it_was() {
    // The round between two planes is a cylinder, and crosses as that: there is no definition to keep.
    let flat = to_neutral(&crate::fillet(&block(), &[v(10.0, 5.0, 4.0)], 1.0).unwrap()).unwrap();
    let round = |s: &&model::Surface| matches!(&s.carrier, model::SurfaceCarrier::Cylinder { radius, .. } if (radius - 1.0).abs() <= LINEAR);
    assert_eq!((flat.model.surfaces.iter().filter(round).count(), definitions(&flat).count()), (1, 0), "{:?}", flat.not_kept);
    // Along an arch it is held by its definition. Its net's bound is kept from the first time, and
    // the proof's pieces are needed again.
    let round = crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap();
    let first = to_neutral(&round).unwrap();
    assert!(first.model.surfaces.iter().any(|s| matches!(s.carrier, model::SurfaceCarrier::Defined(_))), "a round by its definition");
    assert_eq!(to_neutral(&round).unwrap(), first);
    assert!(from_neutral(&first).unwrap().not_kept.iter().all(|n| n.kind != DefinitionKind::Blend));
}

#[test]
fn what_cannot_be_read_is_refused_by_name() {
    let given = to_neutral(&block()).unwrap();
    let refusal = |what: &str, spoil: &dyn Fn(&mut model::Model), says: &str| {
        let mut bad = given.clone();
        spoil(&mut bad.model);
        let e = from_neutral(&bad).map(|_| ()).expect_err(what).to_string();
        assert!(e.contains(says), "{what}: {e}");
    };
    refusal("a wire body with faces", &|m| m.bodies[0].kind = model::BodyKind::Wire, "of a wire body has faces");
    refusal("a wire edge on a face", &|m| m.shells[0].wire_edges.push("e0".into()), "it bounds a face (wire edge e0)");
    refusal("a free vertex on a face", &|m| m.shells[0].free_vertices.push("v0".into()), "the free vertex v0 bounds an edge or a face");
    refusal("a kind of its own", &|m| m.surfaces[0].carrier = model::SurfaceCarrier::Other { kind: "helicoid".into() }, "a helicoid");
    refusal("a missing surface", &|m| m.faces[0].surface = "nowhere".into(), "no surface nowhere");
    refusal("two faces of one name", &|m| m.faces[1].id = m.faces[0].id.clone(), "are named f0");
    refusal("another's loop", &|m| m.loops[0].face = "f3".into(), "belongs to f3");
    refusal("a face listed twice", &|m| m.shells[0].faces.push("f0".into()), "listed twice");
    refusal("a face no shell lists", &|m| drop(m.shells[0].faces.pop()), "is listed by no shell");
    refusal("a number that is none", &|m| m.vertices[0].point[1] = f64::NAN, "not finite");
    refusal("no unit", &|m| m.units = model::LengthUnit::Other { name: "none".into(), millimetres: 0.0 }, "unit");
    refusal("no body", &|m| m.bodies.clear(), "face f0 is in no body");
    let grown = model::Placement { rows: [[2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0]] };
    refusal("a placement that scales", &|m| m.bodies[0].placement = Some(grown), "not a rotation");
    refusal(
        "a placement of itself",
        &|m| {
            let id = m.surfaces[0].id.clone();
            let still = model::Placement { rows: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] };
            m.surfaces[0].carrier = model::SurfaceCarrier::Placed { basis: id, placement: still };
        },
        "placements",
    );
    let mut unused = given.clone();
    let mut edge = unused.model.edges[0].clone();
    edge.id = "loose".into();
    unused.model.edges.push(edge);
    unused.edges.push((99, "loose".into()));
    let e = from_neutral(&unused).map(|_| ()).expect_err("an edge nothing uses").to_string();
    assert!(e.contains("edge loose is in no body"), "{e}");
    let mut twice = given.clone();
    twice.faces[1].1 = twice.faces[0].1.clone();
    assert!(from_neutral(&twice).is_err(), "two originals of one face");
}

#[test]
fn a_seam_the_reading_makes_is_listed_as_made() {
    // A whole sphere bounded by nothing: the record needs a seam, which is no edge of the model's.
    let mut given = to_neutral(&crate::sphere(v(0.0, 0.0, 0.0), 3.0).unwrap()).unwrap();
    given.model.faces[0].loops = model::FaceLoops::Unspecified(Vec::new());
    given.edges.clear();
    let back = from_neutral(&given).unwrap();
    close("a sphere", measure_mass(&back.body).unwrap().volume, 36.0 * PI, 1.0 + 36.0 * PI);
    assert_eq!((back.faces.len(), back.edges.len()), (1, 0));
    assert_eq!(back.made_edges.len(), back.body.edge_count());
    assert!(!back.made_edges.is_empty());
}

#[cfg(feature = "backend-loopback")]
#[test]
fn the_seam_gives_and_takes_a_held_body() {
    use solidcraft_kernel_api::HeldKernel;
    let kernel = crate::loopback::LoopbackKernel;
    let body = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 2.0, 5.0).unwrap();
    let held = kernel.import(&solidcraft_kernel_api::Exported { record: body.record().clone(), history: None }).unwrap().unwrap();
    let given = held.body.to_neutral().expect("the kernel writes the model").unwrap();
    let back = kernel.from_neutral(&given).expect("the kernel reads the model").unwrap();
    assert_eq!(back.body.counts(), Some((3, 3)));
    assert_eq!((back.faces.len(), back.edges.len()), (3, 3));
    assert!(back.not_kept.is_empty());
}

/// `given` with `change` made to the first of its surfaces it says it changed.
fn with_one(given: &NeutralBody, mut change: impl FnMut(&mut Defined) -> bool) -> NeutralBody {
    let mut out = given.clone();
    let changed = out.model.surfaces.iter_mut().any(|s| match &mut s.carrier {
        model::SurfaceCarrier::Defined(d) => change(d),
        _ => false,
    });
    assert!(changed, "a definition to change");
    out
}

fn a_wall(d: &mut Defined) -> Option<&mut model::definition::ScrewWall> {
    if let SurfaceDefinition::ScrewWall(w) = &mut d.definition { Some(w) } else { None }
}

#[test]
fn a_bump_in_a_walls_profile_between_its_quarters_costs_the_wall() {
    let given = to_neutral(&coil()).unwrap();
    let mut id = String::new();
    let mut bad = with_one(&given, |d| a_wall(d).map(|w| id.clone_from(&w.profile)).is_some());
    let curve = bad.model.curves.iter_mut().find(|c| c.id == id).unwrap();
    // The side of the square, a straight line, with its points at 0.05, 0.1 and 0.2 of the way
    // put in and the middle one pushed 0.01 to the side: at every quarter it is what it was.
    let (model::CurveCarrier::Nurbs(n) | model::CurveCarrier::NurbsWeighted(n)) = &mut curve.carrier else { panic!("a spline") };
    assert_eq!((n.degree, n.points.len()), (1, 2), "a straight side");
    let (from, to) = (Vec3::from(n.points[0]), Vec3::from(n.points[1]));
    let (a, b) = (n.knots[0], n.knots[3]);
    let aside = (to - from).cross(v(0.0, 1.0, 0.0)).normalized().unwrap() * 0.01;
    let at = [0.0, 0.05, 0.1, 0.2, 1.0];
    n.points = at.iter().map(|f| (from + (to - from) * *f) + if *f == 0.1 { aside } else { Vec3::ZERO }).map(|p| [p.x, p.y, p.z]).collect();
    n.knots = [0.0].iter().chain(&at).chain(&[1.0]).map(|f| a + (b - a) * f).collect();
    n.weights = n.weights.as_ref().map(|_| vec![1.0; 5]);
    falls_to_its_net("a bump in the profile", &bad, "off the wall");
}

#[test]
fn a_peak_in_a_walls_taper_between_its_quarters_costs_the_wall() {
    let given = to_neutral(&coil()).unwrap();
    let bad = with_one(&given, |d| {
        let Some(w) = a_wall(d) else { return false };
        // Out by 0.01 and back again between a quarter and half of the second span.
        let (from, wide) = (w.stations[1], w.stations[2] - w.stations[1]);
        let angles = [0.3, 0.375, 0.45].map(|f| from + f * wide).to_vec();
        w.radial = Some(model::definition::RadialLaw { direction: [1.0, 0.0, 0.0], angles, offsets: vec![0.0, 0.01, 0.0] });
        true
    });
    falls_to_its_net("a peak in the taper", &bad, "off the wall");
}

#[test]
fn a_wall_is_bounded_over_the_whole_of_its_net() {
    // A flank of the coil by its dimensions: what the kernel's fit is off it, by a fine look,
    // is no more than the bound found, which is not much more than that.
    let body = coil();
    let f = held(&body)[0];
    let face = &body.record().faces[f];
    let (Surface::Sweep { definition }, Some(net)) = (&face.surface, face.nurbs.as_deref()) else { panic!("a wall") };
    let bound = super::prove::off_wall(definition, net).unwrap();
    on_net("a coil", &body, f, bound, off_coil);
    assert!(bound <= 1.05 * definition.bound, "{bound} against the kernel's own {}", definition.bound);
    // The same net under another pitch is off by the rise's difference at its far end.
    let mut steeper = (**definition).clone();
    let solidcore_record::brep::sweep::SweepMotion::Screw { pitch, .. } = &mut steeper.motion;
    *pitch += 0.01;
    let end = steeper.stations.iter().fold(0.0_f64, |m, t| m.max(t.abs()));
    let off = super::prove::off_wall(&steeper, net).unwrap();
    assert!((off - 0.01 * end / (2.0 * PI)).abs() <= 2.0 * bound, "{off}");
}

#[test]
fn half_angles_a_rounding_off_half_the_widths_are_counted_in_the_walls_bound() {
    let body = coil();
    let face = &body.record().faces[held(&body)[0]];
    let (Surface::Sweep { definition }, Some(net)) = (&face.surface, face.nurbs.as_deref()) else { panic!("a wall") };
    let bound = |d: &solidcore_record::brep::sweep::SweepDefinition| {
        let label = Surface::Sweep { definition: Box::new(d.clone()) };
        super::define::defined("d", &label, net, false, &mut super::define::Made::default()).unwrap().claim
    };
    // Half the widths, then off by two roundings of the largest station, and still under the kernel's limit.
    let by = 2.0 * f64::EPSILON * definition.stations.iter().fold(0.0_f64, |m, t| m.max(t.abs()));
    let mut off = (**definition).clone();
    off.bound = 5e-3;
    off.half_angles = off.stations.windows(2).map(|w| (0.5 * (w[1] - w[0])).min(PI / 8.0)).collect();
    let whole = bound(&off);
    assert_eq!(whole.basis, ClaimBasis::Proved);
    assert!(whole.bound.is_some_and(|b| (5e-3..=5e-3 + 1e-13).contains(&b)), "{whole:?}");
    off.half_angles.iter_mut().for_each(|h| *h -= by);
    let claim = bound(&off);
    // At a span's end the point 4 from the axis, the nearest there is, goes by the chord of it.
    let chord = 2.0 * 4.0 * (0.5 * by).det_sin();
    let added = claim.bound.unwrap() - whole.bound.unwrap();
    assert!(added >= chord && added <= 10.0 * chord, "{added} for a chord of {chord}");
}

#[test]
fn a_wall_past_the_range_of_its_profile_is_not_taken() {
    let given = to_neutral(&coil()).unwrap();
    let bad = with_one(&given, |d| {
        let Some(w) = a_wall(d) else { return false };
        w.range[1] -= 0.1 * (w.range[1] - w.range[0]);
        true
    });
    falls_to_its_net("a wall wider than its profile", &bad, "past the");
}

#[test]
fn a_ball_that_is_not_its_nets_is_lost_by_name_and_does_not_come_back() {
    let corner = [v(10.0, 5.0, 4.0), v(5.0, 10.0, 4.0), v(10.0, 10.0, 2.0)];
    let body = crate::fillet(&block(), &corner, 1.0).unwrap();
    let given = to_neutral(&body).unwrap();
    let face = &body.record().faces[held(&body)[0]];
    let Surface::BallPatch { center, radius } = face.surface else { panic!("a ball") };
    let SurfaceDefinition::BallPatch(_) = stated(&given, held(&body)[0]).definition else { panic!("a ball") };
    for (what, center, radius) in [("another centre", [center[0] + 0.1, center[1], center[2]], radius), ("twice the radius", center, 2.0 * radius)] {
        let bad = with_one(&given, |d| {
            let SurfaceDefinition::BallPatch(b) = &mut d.definition else { return false };
            (b.centre, b.radius) = (center, radius);
            true
        });
        let read = falls_to_its_net(what, &bad, "ball it states");
        assert!(held(&read).is_empty(), "{what}");
        let again = to_neutral(&read).unwrap();
        assert!(!again.model.surfaces.iter().any(|s| matches!(s.carrier, model::SurfaceCarrier::Defined(_))), "{what}: written again");
        // Nor is it written from a record that has it so.
        let label = Surface::BallPatch { center, radius };
        let why = super::define::defined("d", &label, face.nurbs.as_ref().unwrap(), false, &mut super::define::Made::default()).unwrap_err();
        assert!(why.contains("ball"), "{what}: {why}");
    }
}

#[test]
fn a_ball_is_stated_with_the_rounding_of_its_net() {
    let corner = [v(10.0, 5.0, 4.0), v(5.0, 10.0, 4.0), v(10.0, 10.0, 2.0)];
    let body = crate::fillet(&block(), &corner, 1.0).unwrap();
    let given = to_neutral(&body).unwrap();
    // A bound of some rounding, not of nothing.
    let claim = stated(&given, held(&body)[0]).claim;
    assert!(claim.bound.is_some_and(|b| b > 0.0 && b <= 1e-9), "{claim:?}");
}

/// `profile`, a straight side of two points, with a bump in the middle of it: 0.02 mm to the side
/// of the line and back, over `gap` of its range either way.
fn spiked(knots: &[f64], [from, to]: [Vec3; 2], gap: f64) -> (Vec<f64>, Vec<[f64; 3]>) {
    let (a, b) = (knots[0], knots[knots.len() - 1]);
    let aside = (to - from).cross(v(0.0, 1.0, 0.0)).normalized().unwrap() * 0.02;
    let at = [0.0, 0.5 - gap, 0.5, 0.5 + gap, 1.0];
    let points = at.iter().map(|f| (from + (to - from) * *f) + if *f == 0.5 { aside } else { Vec3::ZERO }).map(|p| [p.x, p.y, p.z]).collect();
    let knots: Vec<f64> = [0.0].iter().chain(&at).chain(&[1.0]).map(|f| a + (b - a) * f).collect();
    assert!(knots[1..6].windows(2).all(|w| w[0] < w[1]), "each a knot of its own: {knots:?}");
    (knots, points)
}

/// Two breaks of a definition nearer than their places in the net are known.
const TOO_CLOSE: &str = "too close together to be told apart";

#[test]
fn a_bump_in_a_walls_profile_as_narrow_as_rounding_costs_the_wall() {
    let body = coil();
    let given = to_neutral(&body).unwrap();
    let face = &body.record().faces[held(&body)[0]];
    let (Surface::Sweep { definition }, Some(net)) = (&face.surface, face.nurbs.as_deref()) else { panic!("a wall") };
    // The place of a break is known less well the farther the parameter's origin is.
    for (origin, gap) in [(0.0, 2.0_f64.det_powi(-45)), (64.0, 2.0_f64.det_powi(-40))] {
        let mut d = (**definition).clone();
        let Curve::Spline { knots, points } = &mut d.profile else { panic!("a plain side") };
        assert_eq!(points.len(), 2, "a straight side");
        knots.iter_mut().for_each(|t| *t += origin);
        d.map.a[0] += origin;
        assert!(super::prove::off_wall(&d, net).is_ok(), "the side as it was, from {origin}");
        let Curve::Spline { knots, points } = &mut d.profile else { panic!("a plain side") };
        (*knots, *points) = spiked(knots, [Vec3::from(points[0]), Vec3::from(points[1])], gap);
        let said = super::prove::off_wall(&d, net).unwrap_err();
        assert!(said.contains(TOO_CLOSE), "from {origin}: {said}");

        let mut id = String::new();
        let mut bad = with_one(&given, |d| {
            let Some(w) = a_wall(d) else { return false };
            id.clone_from(&w.profile);
            w.range = w.range.map(|t| t + origin);
            d.map.as_mut().expect("a map").offset[1] += origin;
            true
        });
        let curve = bad.model.curves.iter_mut().find(|c| c.id == id).unwrap();
        let (model::CurveCarrier::Nurbs(n) | model::CurveCarrier::NurbsWeighted(n)) = &mut curve.carrier else { panic!("a spline") };
        n.knots.iter_mut().for_each(|t| *t += origin);
        (n.knots, n.points) = spiked(&n.knots, [Vec3::from(n.points[0]), Vec3::from(n.points[1])], gap);
        n.weights = n.weights.as_ref().map(|_| vec![1.0; 5]);
        falls_to_its_net("a bump as narrow as rounding", &bad, TOO_CLOSE);
    }
}

#[test]
fn a_peak_in_a_walls_taper_as_narrow_as_rounding_costs_the_wall() {
    let body = coil();
    let face = &body.record().faces[held(&body)[0]];
    let (Surface::Sweep { definition }, Some(net)) = (&face.surface, face.nurbs.as_deref()) else { panic!("a wall") };
    let peak = |stations: &[f64]| {
        let top = stations[1] + 0.375 * (stations[2] - stations[1]);
        vec![top - 2.0_f64.det_powi(-45), top, top + 2.0_f64.det_powi(-45)]
    };
    let mut d = (**definition).clone();
    let angles = peak(&d.stations);
    let solidcore_record::brep::sweep::SweepMotion::Screw { law, .. } = &mut d.motion;
    *law = Some(solidcore_record::brep::sweep::RadialLaw { direction: [1.0, 0.0, 0.0], angles, offsets: vec![0.0, 0.02, 0.0] });
    let said = super::prove::off_wall(&d, net).unwrap_err();
    assert!(said.contains(TOO_CLOSE), "{said}");
    let bad = with_one(&to_neutral(&body).unwrap(), |d| {
        let Some(w) = a_wall(d) else { return false };
        w.radial = Some(model::definition::RadialLaw { direction: [1.0, 0.0, 0.0], angles: peak(&w.stations), offsets: vec![0.0, 0.02, 0.0] });
        true
    });
    falls_to_its_net("a peak as narrow as rounding", &bad, TOO_CLOSE);
}

#[test]
fn angles_of_a_taper_that_come_to_one_place_are_not_one() {
    // A peak of 0.02 over three angles next to one another, on a net whose own parameter starts
    // 4096 away: all three are at one number of it.
    let body = coil();
    let face = &body.record().faces[held(&body)[0]];
    let (Surface::Sweep { definition }, Some(net)) = (&face.surface, face.nurbs.as_deref()) else { panic!("a wall") };
    let (mut d, mut net, by) = ((**definition).clone(), net.clone(), 4096.0);
    let (Surface::Spline { u_knots, v_knots, .. } | Surface::RationalSpline { u_knots, v_knots, .. }) = &mut net else { panic!("a net") };
    (if d.map.swapped { u_knots } else { v_knots }).iter_mut().for_each(|t| *t += by);
    d.map.a[1] -= d.map.b[1] * by;
    assert!(super::prove::off_wall(&d, &net).is_ok(), "the wall as it was");
    let first = d.stations[1] + 0.375 * (d.stations[2] - d.stations[1]);
    let angles = vec![first, first.next_up(), first.next_up().next_up()];
    let places: Vec<f64> = angles.iter().map(|x| (x - d.map.a[1]) / d.map.b[1]).collect();
    assert!(places.windows(2).all(|w| w[0] == w[1]), "{places:?}");
    let solidcore_record::brep::sweep::SweepMotion::Screw { law, .. } = &mut d.motion;
    *law = Some(solidcore_record::brep::sweep::RadialLaw { direction: [1.0, 0.0, 0.0], angles, offsets: vec![0.0, 0.02, 0.0] });
    let said = super::prove::off_wall(&d, &net);
    assert!(said.as_ref().is_err_and(|why| why.contains(TOO_CLOSE)), "{said:?}");
}

#[test]
fn a_net_that_runs_back_along_its_circle_or_line_is_not_taken_for_it() {
    // A circle by the half angle's sine S and cosine W, squares of one another: each quadratic by
    // its Bernstein coefficients, S starting back by `d` and W from as little.
    let unit = Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let circle = Curve::Circle { frame: unit.clone(), radius: 10.0 };
    let net = |w: [f64; 3], s: [f64; 3]| {
        let choose = |n: usize, k: usize| (0..k).fold(1.0, |c, i| c * (n - i) as f64 / (i + 1) as f64);
        let times = |a: [f64; 3], b: [f64; 3], k: usize| {
            (k.saturating_sub(2)..=k.min(2)).map(|i| choose(2, i) * choose(2, k - i) / choose(4, k) * a[i] * b[k - i]).sum::<f64>()
        };
        let homogeneous: Vec<[f64; 4]> =
            (0..=4).map(|k| [10.0 * (times(w, w, k) - times(s, s, k)), 20.0 * times(w, s, k), 0.0, times(w, w, k) + times(s, s, k)]).collect();
        assert!(homogeneous.iter().all(|h| h[3] > 0.0), "{homogeneous:?}");
        Curve::RationalSpline { knots: [[0.0; 5], [1.0; 5]].concat(), homogeneous }
    };
    let d = 2.0_f64.det_powi(-12);
    let (w, s) = ([d, d, 1.0], [0.0, -d, 0.5]);
    let at = |c: [f64; 3], t: f64| c[0] * (1.0 - t) * (1.0 - t) + 2.0 * c[1] * t * (1.0 - t) + c[2] * t * t;
    let back = 10.0 * 2.0 * at(s, 2.0 * d).det_atan2(at(w, 2.0 * d));
    assert!((-0.0098..=-0.0097).contains(&back), "{back} mm at 2d");
    assert_eq!(super::prove::off_curve(&circle, &net(w, s)), None);
    assert!(super::prove::off_curve(&circle, &net([0.5, 0.5, 1.0], [0.0, 0.1, 0.5])).unwrap() <= 1e-11, "one that runs forward");

    // Along a line, its second point a rounding behind its first.
    let line = Curve::Line { start: [0.0; 3], end: [10.0, 0.0, 0.0] };
    let run = |second: f64| {
        let points = [5.0, second, 8.0, 10.0].map(|x| [x, 0.0, 0.0]).to_vec();
        super::prove::off_curve(&line, &Curve::Spline { knots: [[0.0; 4], [1.0; 4]].concat(), points })
    };
    assert_eq!(run(5.0 - 2e-13), None);
    assert!(run(5.5).unwrap() <= 1e-11);

    // Once round by its quarters, and twice.
    let round = |turns: usize| {
        let c = 0.5_f64.sqrt();
        let corners = [[1.0, 0.0, 1.0], [c, c, c], [0.0, 1.0, 1.0], [-c, c, c], [-1.0, 0.0, 1.0], [-c, -c, c], [0.0, -1.0, 1.0], [c, -c, c]];
        let homogeneous: Vec<_> = (0..=8 * turns).map(|i| corners[i % 8]).map(|h| [10.0 * h[0], 10.0 * h[1], 0.0, h[2]]).collect();
        let mut knots = vec![0.0; 3];
        (1..=4 * turns).for_each(|i| knots.extend([i as f64; 2]));
        knots.push((4 * turns) as f64);
        Curve::RationalSpline { knots, homogeneous }
    };
    assert!(super::prove::off_curve(&circle, &round(1)).unwrap() <= 1e-11);
    assert_eq!(super::prove::off_curve(&circle, &round(2)), None, "its turns are not told apart by an edge's ends");
}

/// `t(t − 1/4)(t − 1/2)(t − 3/4)(t − 1)`, 0 at every quarter, by its Bernstein coefficients.
fn between_quarters() -> [f64; 6] {
    let powers = [0.0, 3.0 / 32.0, -25.0 / 32.0, 35.0 / 16.0, -2.5, 1.0];
    let choose = |n: usize, k: usize| (0..k).fold(1.0, |c, i| c * (n - i) as f64 / (i + 1) as f64);
    std::array::from_fn(|j| (0..=j).map(|i| choose(j, i) / choose(5, i) * powers[i]).sum())
}

#[test]
fn an_edge_whose_net_leaves_its_line_between_the_quarters_stays_on_its_net() {
    let body = block();
    let mut given = on_forms(&body);
    // One edge's net leaves its line by up to 1.05e-5, along one of the two planes it is on.
    let form = given.model.curves.iter_mut().find_map(|c| if let model::CurveCarrier::Form(f) = &mut c.carrier { Some(f) } else { None });
    let form = form.expect("an edge on a net");
    let (from, to) = (Vec3::from(form.net.points[0]), Vec3::from(form.net.points[1]));
    let along = (to - from).normalized().unwrap();
    let aside = [Vec3::X, Vec3::Y, Vec3::Z].into_iter().find(|a| a.dot(along).abs() < 0.5).unwrap();
    let bend = |k: f64| -> Vec<[f64; 3]> {
        let points = between_quarters().into_iter().enumerate().map(|(i, q)| from + (to - from) * (i as f64 / 5.0) + aside * (k * q));
        points.map(|p| [p.x, p.y, p.z]).collect()
    };
    form.net.degree = 5;
    form.net.knots = [[3.0; 6], [8.0; 6]].concat();
    form.net.points = bend(3e-3);
    let back = from_neutral(&given).unwrap();
    let lost: Vec<_> = back.not_kept.iter().filter(|n| n.reason != NotKeptReason::FormParameters).collect();
    let [lost] = lost[..] else { panic!("{:?}", back.not_kept) };
    assert_eq!(lost.kind, DefinitionKind::Line);
    assert!(matches!(&lost.reason, NotKeptReason::Other(why) if why.contains("its net is not")), "{lost}");

    let line = Curve::Line { start: [from.x, from.y, from.z], end: [to.x, to.y, to.z] };
    let off = |points: Vec<[f64; 3]>| super::prove::off_curve(&line, &Curve::Spline { knots: [[0.0; 6], [1.0; 6]].concat(), points });
    // Its largest is 0.0035 K; the coefficients' is 13 K/320, less than the line is long.
    for k in [1e-3, 1.0, 50.0] {
        let off = off(bend(k)).unwrap();
        assert!(off >= 0.0035 * k && off <= 0.05 * k, "{k}: {off}");
    }
    assert!(off(bend(0.0)).unwrap() <= 1e-11);
    // With its second and third from the end changed about, the points turn back and the net does
    // not. Its places are 0, 1, 3, 2, 4 and 5 fifths, so its rate has the coefficients 1, 2, -1, 2
    // and 1, which add up to 1 + 4 u - 20 u² with u = t (1 - t). That is 1 at the ends and falls
    // no lower than 3/4, where u is at its largest, 1/4.
    let mut close_by = bend(0.0);
    close_by.swap(2, 3);
    assert!(off(close_by).unwrap() <= 1e-11, "it slows and goes on");
    // With the second and the last but one changed about it does: 4, -2, 1, -2 and 4 are
    // (2 * 4 - 8 * 2 + 6 * 1) / 16 = -1/8 half way.
    let mut back_and_on = bend(0.0);
    back_and_on.swap(1, 4);
    assert_eq!(off(back_and_on), None);
}

/// How far a straight net through these places of a line 4 long is from it.
fn off_a_line(knots: &[f64], x: &[f64]) -> Option<f64> {
    let line = Curve::Line { start: [0.0; 3], end: [4.0, 0.0, 0.0] };
    super::prove::off_curve(&line, &Curve::Spline { knots: knots.to_vec(), points: x.iter().map(|x| [*x, 0.0, 0.0]).collect() })
}

#[test]
fn a_net_is_followed_over_a_piece_as_short_as_rounding() {
    // Its second piece, between two numbers next to one another, is as much a piece as the rest.
    let least = 2.0_f64.det_powi(-53);
    let (a, b) = (0.5 + least, 0.5 + 2.0 * least);
    let knots = [0.0, 0.0, a, b, b + 2.0_f64.det_powi(-20), 1.0, 1.0];
    assert!(a.next_up() == b && 0.5 * (a + b) == b, "its middle rounds onto the next piece");
    assert_eq!(off_a_line(&knots, &[0.0, 2.0, 1.0, 3.0, 4.0]), None, "from 2 back to 1");
    assert!(off_a_line(&knots, &[0.0, 1.0, 2.0, 3.0, 4.0]).unwrap() <= 1e-11, "forward all the way");
}

#[test]
fn a_net_is_followed_from_one_piece_to_the_next() {
    // Two pieces that each run forward, the second from 1 where the first ends at 2; and from 2.
    let broken = [0.0, 0.0, 0.5, 0.5, 1.0, 1.0];
    assert_eq!(off_a_line(&broken, &[0.0, 2.0, 1.0, 4.0]), None, "a jump back");
    assert!(off_a_line(&broken, &[0.0, 2.0, 2.0, 4.0]).unwrap() <= 1e-11, "no jump");
}

#[test]
fn a_net_is_taken_for_a_circle_over_the_whole_of_it_and_one_way() {
    let frame = Frame { origin: [1.0, 2.0, 3.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let circle = Curve::Circle { frame: frame.clone(), radius: 2.0 };
    let (_, _, form) = form::edge(&circle, [0.0, 2.0 * PI], std::iter::empty(), 1e-6).unwrap();
    let (net, _) = form.expect("a circle's form");
    let off = |c: &Curve, n: &Curve| super::prove::off_curve(c, n);
    assert!(off(&circle, &net).unwrap() <= 1e-11);
    // One a hundredth larger, one raised by as much and one run the other way.
    let at = |origin: [f64; 3], y: f64, radius| Curve::Circle { frame: Frame { origin, y_axis: [0.0, y, 0.0], ..frame }, radius };
    let larger = off(&at(frame.origin, 1.0, 2.01), &net).unwrap();
    assert!((0.01..=0.03).contains(&larger), "{larger}");
    let raised = off(&at([1.0, 2.0, 3.01], 1.0, 2.0), &net).unwrap();
    assert!((0.01..=0.0101).contains(&raised), "{raised}");
    assert_eq!(off(&at(frame.origin, -1.0, 2.0), &net), None);
}

/// Every definition of `given` with its bound said to be `bound`.
fn claiming(given: &NeutralBody, bound: f64) -> NeutralBody {
    let mut out = given.clone();
    for s in &mut out.model.surfaces {
        if let model::SurfaceCarrier::Defined(d) = &mut s.carrier {
            d.claim.bound = Some(bound);
        }
    }
    out
}

/// `given` with its bodies placed by [`motion`].
fn placed(given: &NeutralBody) -> NeutralBody {
    let m = motion();
    let turn = model::Placement { rows: [0, 1, 2].map(|i| [m[0][i], m[1][i], m[2][i], m[3][i]]) };
    let mut out = given.clone();
    out.model.bodies.iter_mut().for_each(|b| b.placement = Some(turn));
    out
}

#[test]
fn a_bound_said_to_be_wide_does_not_widen_what_is_taken() {
    // A round of 0.5 said to be one of 0.51, its feet 0.01 off, within 0.1.
    let arched = to_neutral(&crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap()).unwrap();
    let another = with_one(&claiming(&arched, 0.1), |d| {
        let SurfaceDefinition::Blend(b) = &mut d.definition else { return false };
        b.size = Size::Constant(0.51);
        true
    });
    falls_to_its_net("a round of another radius", &another, "not proved");
    falls_to_its_net("a round of another radius, placed", &placed(&another), "not proved");
    // As it is where the design it is read into builds without proving.
    crate::rigor::with_rigor(crate::rigor::Rigor::Fast, || falls_to_its_net("a round of another radius, unproved", &another, "not proved"));
    // The true one is what it was, however wide its bound is said to be.
    let back = from_neutral(&claiming(&arched, 0.1)).unwrap();
    assert!(back.not_kept.is_empty(), "{:?}", back.not_kept);
}

#[test]
fn a_bound_said_to_be_wide_does_not_widen_what_is_taken_for_a_wall() {
    let coil = to_neutral(&coil()).unwrap();
    let steeper = with_one(&claiming(&coil, 1.0), |d| {
        let Some(w) = a_wall(d) else { return false };
        w.pitch += 0.01;
        true
    });
    falls_to_its_net("a wall of another pitch", &steeper, "off the wall");
    falls_to_its_net("a wall of another pitch, placed", &placed(&steeper), "off the wall");
}

#[test]
fn a_bound_said_to_be_wide_does_not_widen_what_is_taken_for_an_offset() {
    // An offset whose base stands 0.01 off the one its net was made from.
    let hollow = to_neutral(&crate::shell(&arch(), &[v(3.0, 3.0, 5.0)], 1.0).unwrap()).unwrap();
    let mut base = String::new();
    let mut displaced = with_one(&claiming(&hollow, 0.1), |d| {
        let SurfaceDefinition::Offset(o) = &d.definition else { return false };
        base.clone_from(&o.base);
        true
    });
    moved_net(&mut displaced, &base, 0.01);
    falls_to_its_net("an offset of a base elsewhere", &displaced, "its net");
    falls_to_its_net("an offset of a base elsewhere, placed", &placed(&displaced), "its net");
}

/// The net of the surface `id` of `given`, moved by `by` each way.
fn moved_net(given: &mut NeutralBody, id: &str, by: f64) {
    let (net, weighted) = match &mut given.model.surfaces.iter_mut().find(|s| s.id == id).unwrap().carrier {
        model::SurfaceCarrier::Nurbs(n) => (n, false),
        model::SurfaceCarrier::NurbsWeighted(n) => (n, true),
        model::SurfaceCarrier::Defined(d) => (&mut d.net, d.weighted),
        other => panic!("{other:?}"),
    };
    let weights = net.weights.clone();
    for (i, row) in net.points.iter_mut().enumerate() {
        for (j, p) in row.iter_mut().enumerate() {
            let w = weights.as_ref().filter(|_| weighted).map_or(1.0, |w| w[i][j]);
            *p = p.map(|x| x + by * w);
        }
    }
}

#[test]
fn the_offset_of_a_round_by_its_definition_is_not_taken_whatever_its_bound_is_to() {
    // The kernel takes no offset of a round by its definition, true or not, so one proved to a
    // displaced net cannot come in as the offset of the exact round: here the face's round is
    // said to be an offset of itself, the base's own net 0.01 away.
    let given = to_neutral(&crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap()).unwrap();
    let mut base = None;
    let mut bad = with_one(&given, |d| {
        base = Some(d.clone());
        d.definition = SurfaceDefinition::Offset(model::definition::Offset { base: "the round".into(), distance: 0.01 });
        (d.claim.bound, d.claim.against) = (Some(0.1), model::definition::Against::BaseNet);
        true
    });
    bad.model.surfaces.push(model::Surface { id: "the round".into(), carrier: model::SurfaceCarrier::Defined(Box::new(base.unwrap())) });
    falls_to_its_net("an offset of a round", &bad, "not proved");
    moved_net(&mut bad, "the round", 0.01);
    let back = from_neutral(&bad).unwrap();
    assert_eq!(back.not_kept.iter().map(|n| n.kind).collect::<Vec<_>>(), [DefinitionKind::BlendOffset]);
    assert!(held(&back.body).is_empty());
}

/// A round on two others, and the id of the one of them no face is on.
fn on_a_round() -> (NeutralBody, String) {
    let rim = crate::fillet(&sloped(), &[v(3.0, 7.0, 3.7)], 0.5).unwrap();
    let away = box_solid(v(-1.0, -1.0, -1.0), v(2.0, 9.0, 9.0)).unwrap();
    let part = boolean(&rim, &away, BoolOp::Cut).unwrap().unwrap();
    let picks = [v(2.0, 20.0 / 3.0, 1.5), about_the_rim(2.0, 0.5, 0.5), v(2.0, 3.0, 4.3)];
    let given = to_neutral(&crate::fillet(&part, &picks, 0.2).unwrap()).unwrap();
    // The round the middle one stands on, by its own surface of the model: no face is on it.
    let on_faces: Vec<&String> = given.model.faces.iter().map(|f| &f.surface).collect();
    let under = |s: &&model::Surface| matches!(s.carrier, model::SurfaceCarrier::Defined(_)) && !on_faces.contains(&&s.id);
    let inner = given.model.surfaces.iter().find(under).expect("a round another stands on").id.clone();
    (given, inner)
}

#[test]
fn a_round_another_stands_on_is_stated_as_an_estimate() {
    let (given, inner) = on_a_round();
    let model::SurfaceCarrier::Defined(d) = &given.model.surfaces.iter().find(|s| s.id == inner).unwrap().carrier else { panic!("a definition") };
    assert_eq!(d.claim.basis, ClaimBasis::Estimated, "nothing says its net was proved");
}

#[test]
fn a_round_on_a_round_that_is_not_its_nets_is_lost_with_it_by_name() {
    let (given, inner) = on_a_round();
    // Its definition stays and its net goes 0.01 away: the outer proof reads the definition alone.
    let mut elsewhere = given.clone();
    moved_net(&mut elsewhere, &inner, 0.01);
    falls_to_its_net("on a round that is not its net", &elsewhere, "the round it is made from is lost");
    let mut spineless = given.clone();
    for s in spineless.model.surfaces.iter_mut().filter(|s| s.id == inner) {
        let model::SurfaceCarrier::Defined(d) = &mut s.carrier else { continue };
        let SurfaceDefinition::Blend(b) = &mut d.definition else { panic!("a round") };
        b.spine = None;
    }
    falls_to_its_net("on a round without a spine", &spineless, "the round it is made from is lost: it has no spine");
}

#[test]
fn a_foot_off_its_support_costs_the_definition() {
    let given = to_neutral(&crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap()).unwrap();
    let off = with_one(&given, |d| {
        let SurfaceDefinition::Blend(b) = &mut d.definition else { return false };
        let Some(model::Pcurve::Nurbs(foot)) = &mut b.supports[0].foot else { panic!("a foot") };
        foot.points.iter_mut().for_each(|p| *p = p.map(|x| x + 1e6));
        true
    });
    falls_to_its_net("a foot off its support", &off, "the support is there for");
}

/// `given` with each foot of its one round as `to` makes it of its support's place and itself.
fn with_feet(given: &NeutralBody, to: impl Fn(usize, &model::Pcurve) -> Option<model::Pcurve>) -> NeutralBody {
    with_one(given, |d| {
        let SurfaceDefinition::Blend(b) = &mut d.definition else { return false };
        for (i, s) in b.supports.iter_mut().enumerate() {
            let foot = s.foot.take().expect("a foot");
            s.foot = to(i, &foot);
        }
        true
    })
}

/// `foot` through `n` places even over its own knots, straight from each to the next, moved by `by`.
fn even(foot: &model::Pcurve, n: usize, by: [f64; 2]) -> model::Pcurve {
    let model::Pcurve::Nurbs(own) = foot else { panic!("{foot:?}") };
    let [a, b] = ends_of(&own.knots);
    let at: Vec<f64> = (0..n).map(|i| if i + 1 == n { b } else { a + (b - a) * i as f64 / (n - 1) as f64 }).collect();
    let points = at.iter().map(|t| pcurve_at(foot, *t)).map(|p| [p[0] + by[0], p[1] + by[1]]).collect();
    model::Pcurve::Nurbs(model::NurbsPcurve { degree: 1, knots: [&[a], at.as_slice(), &[b]].concat(), points, weights: None })
}

#[test]
fn a_round_is_read_by_its_feet_whatever_they_are_stated_by() {
    // Feet on rows of knots of their own, one a line, one or both not stated: the net and its supports
    // say the rest, and the round is the one its own feet give.
    let bore = crate::fillet(&bored(), &[v(24.0_f64.sqrt(), 1.0, 2.0)], 0.25).unwrap();
    let bore = to_neutral(&bore).unwrap();
    for (what, given, straight) in [
        ("an arch's round", to_neutral(&crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap()).unwrap(), false),
        ("a varying round", to_neutral(&varied()).unwrap(), true),
        ("a G2 round", to_neutral(&crate::fillet_g2(&block(), &[v(10.0, 5.0, 4.0)], 1.0).unwrap()).unwrap(), true),
        ("a round on a bore", on_analytic_supports(&bore, &[]).0, false),
        ("a round on a bore's net", bore, false),
    ] {
        let of = |given: &NeutralBody, how: &str| {
            let back = from_neutral(given).unwrap_or_else(|e| panic!("{what}, {how}: {e}"));
            assert!(back.not_kept.is_empty(), "{what}, {how}: {:?}", back.not_kept);
            let (d, net) = procedural(&back.body);
            (d, net, measure_mass(&back.body).unwrap())
        };
        let (own, own_net, was) = of(&given, "its own feet");
        let line = |f: &model::Pcurve| {
            let model::Pcurve::Nurbs(n) = f else { panic!("{f:?}") };
            let [a, b] = ends_of(&n.knots);
            let (p, q) = (pcurve_at(f, a), pcurve_at(f, b));
            let direction = [0, 1].map(|i| (q[i] - p[i]) / (b - a));
            model::Pcurve::Line { origin: [0, 1].map(|i| p[i] - a * direction[i]), direction }
        };
        let mut ways = vec![
            ("feet on other knots", with_feet(&given, |i, f| Some(even(f, [38, 53][i], [0.0; 2])))),
            ("feet a little off", with_feet(&given, |i, f| Some(even(f, [38, 53][i], [1e-3, -1e-3])))),
            ("the second foot alone", with_feet(&given, |i, f| (i == 1).then(|| f.clone()))),
            ("no feet", with_feet(&given, |_, _| None)),
        ];
        if straight {
            ways.push(("a line", with_feet(&given, |i, f| Some(if i == 0 { line(f) } else { f.clone() }))));
        }
        for (how, stated) in ways {
            let (d, net, is) = of(&stated, how);
            assert_eq!(net, own_net, "{what}, {how}");
            // An analytic support's form reaches about its foot: as far, but for where it is.
            if what != "a round on a bore" {
                assert_eq!(BlendDefinitionRecord { seeds: own.seeds.clone(), ..d }, own, "{what}, {how}: the same but for where a solve starts");
            } else {
                assert_eq!(
                    (&d.radius, &d.leader, d.sides, d.map, d.order),
                    (&own.radius, &own.leader, own.sides, own.map, own.order),
                    "{what}, {how}"
                );
            }
            close(what, is.volume, was.volume, 1.0 + was.area);
        }
    }
}

/// `given` with the net of its one round over `to` of the section, 0 at the first foot and 1 at the
/// second: the same polynomials.
fn over_the_section(given: &NeutralBody, to: [f64; 2]) -> NeutralBody {
    with_one(given, |d| {
        let map = d.map.expect("a map");
        let [a, b] = to.map(|v| (v - map.offset[1]) / map.scale[1]);
        let to = [a.min(b), a.max(b)];
        let net = &mut d.net;
        let at = |net: &model::NurbsSurface, i: usize, j: usize| {
            let (p, w) = (net.points[i][j], net.weights.as_ref().map_or(1.0, |w| w[i][j]));
            let by = if d.weighted { 1.0 } else { w };
            [p[0] * by, p[1] * by, p[2] * by, w]
        };
        let (nu, nv) = (net.points.len(), net.points[0].len());
        let rows: Vec<Vec<[f64; 4]>> = if map.swapped {
            (0..nv).map(|j| (0..nu).map(|i| at(net, i, j)).collect()).collect()
        } else {
            (0..nu).map(|i| (0..nv).map(|j| at(net, i, j)).collect()).collect()
        };
        let (knots, degree) = if map.swapped { (&mut net.u_knots, net.u_degree) } else { (&mut net.v_knots, net.v_degree) };
        let cut: Vec<_> = rows.iter().map(|row| cut_to(knots, degree, row, to)).collect();
        *knots = cut[0].0.clone();
        for (along, (_, row)) in cut.iter().enumerate() {
            for (across, h) in row.iter().enumerate() {
                let (i, j) = if map.swapped { (across, along) } else { (along, across) };
                let by = if d.weighted { 1.0 } else { h[3] };
                net.points[i][j] = [h[0] / by, h[1] / by, h[2] / by];
                if let Some(w) = &mut net.weights {
                    w[i][j] = h[3];
                }
            }
        }
        true
    })
}

/// Where the round `d` starts to solve on support `i` at `t` of its spine.
fn starts_at(d: &BlendDefinitionRecord, i: usize, t: f64) -> Vec3 {
    let SupportRecord::Nurbs { form, .. } = &d.supports[i] else { panic!("a net") };
    let seed = &d.seeds[i];
    assert!(seed.weights.is_none());
    let foot = model::NurbsPcurve {
        degree: seed.degree,
        knots: seed.knots.clone(),
        points: seed.points.iter().map(|p| [p[0], p[1]]).collect(),
        weights: None,
    };
    SurfaceEval::new(&super::rebuild::spline(form)).unwrap().point(pcurve_at(&model::Pcurve::Nurbs(foot), t)).unwrap()
}

#[test]
fn a_foot_not_stated_is_taken_where_the_map_has_it_not_at_the_nets_edge() {
    let given = to_neutral(&varied()).unwrap();
    let (own, _) = procedural(&from_neutral(&given).unwrap().body);
    let ends = ends_of(&own.seeds[0].knots);
    let footless = |to: [f64; 2]| with_feet(&over_the_section(&given, to), |_, _| None);

    // A net a tenth of the section longer at each foot. Its edges are 0.15 mm and more off them.
    let past = from_neutral(&footless([-0.1, 1.1])).unwrap();
    assert!(past.not_kept.is_empty(), "{:?}", past.not_kept);
    let (read, _) = procedural(&past.body);
    for i in 0..2 {
        for t in ends {
            let (is, was) = (starts_at(&read, i, t), starts_at(&own, i, t));
            assert!(is.dist(was) < 1e-2, "support {i} at {t}: {is:?} for {was:?}");
        }
    }

    // One that ends a tenth of the section short of either foot, or of both, says nothing of where
    // that foot is. Only the definition is read: the round's edges are not on such a net.
    let label = |given: &NeutralBody| {
        let recipes = super::rebuild::Recipes::new(&given.model, 1.0);
        let mut held = given.model.surfaces.iter().enumerate().filter_map(|(i, s)| match &s.carrier {
            model::SurfaceCarrier::Defined(d) => Some(recipes.read(i, d).label),
            _ => None,
        });
        held.next().expect("a definition")
    };
    for to in [[0.1, 1.0], [0.0, 0.9], [0.1, 0.9]] {
        let why = label(&footless(to)).err().unwrap_or_else(|| panic!("read over {to:?}"));
        assert!(why.contains("where its section meets a support") && why.contains("its net does not either"), "{to:?}: {why}");
        // With its feet stated, what is read does not hang on the net's edges.
        assert!(label(&over_the_section(&given, to)).is_ok(), "{to:?}");
    }
}

#[test]
fn a_foot_on_another_branch_of_the_round_costs_the_definition() {
    // The plane square to the rim's edge meets the bore twice. The foot is stated half a turn round it,
    // as near the bore as its own: on its own row of knots, where the kernel starts from it, and on
    // another, where the net says that it is not there.
    let body = crate::fillet(&bored(), &[v(24.0_f64.sqrt(), 1.0, 2.0)], 0.25).unwrap();
    let (given, [_, curved]) = on_analytic_supports(&to_neutral(&body).unwrap(), &[]);
    assert!(curved > 0, "the bore as a cylinder");
    let on_bore = |b: &model::definition::Blend, i: usize| {
        let s = given.model.surfaces.iter().find(|s| s.id == b.supports[i].surface).unwrap();
        matches!(s.carrier, model::SurfaceCarrier::Cylinder { .. })
    };
    let (b, _) = over_the_net(&given);
    let bore = (0..2).find(|i| on_bore(b, *i)).expect("a bore");
    let half = |f: &model::Pcurve| {
        let model::Pcurve::Nurbs(n) = f else { panic!("{f:?}") };
        model::Pcurve::Nurbs(model::NurbsPcurve { points: n.points.iter().map(|p| [p[0] + PI, p[1]]).collect(), ..n.clone() })
    };
    let own = with_feet(&given, |i, f| Some(if i == bore { half(f) } else { f.clone() }));
    falls_to_its_net("the foot half a turn on", &own, "");
    let other = with_feet(&given, |i, f| Some(if i == bore { even(&half(f), 41, [0.0; 2]) } else { f.clone() }));
    falls_to_its_net("the foot half a turn on, on other knots", &other, "on another branch");
}

#[test]
fn a_chamfers_numbers_without_end_are_not_taken() {
    let size = |sizes: [f64; 2], wedge: f64| ChamferRecord { size: ChamferSizeRecord::Distances(sizes), wedge, kind: ChamferKindRecord::Offsets };
    let read = |offsets: [f64; 2], c: ChamferRecord| super::rebuild::by_its_sizes(offsets, Some(&c));
    for (offsets, c) in [
        ([1.0, 1.0], size([f64::INFINITY, 1.0], 1.0)),
        ([1.0, 1.0], size([1e308, 1e308], 1e-3)),
        ([1.0, 1.0], size([1.0, 1.0], 0.0)),
        ([f64::INFINITY, 1.0], size([1.0, 1.0], 1.0)),
        ([f64::NAN, 1.0], size([1.0, 1.0], 1.0)),
    ] {
        assert!(read(offsets, c).is_err(), "{offsets:?} {c:?}");
    }
}

#[test]
fn a_definitions_numbers_are_counted_before_they_are_copied() {
    // Each array is under what a record may hold, and what names them is over it.
    let many = 2_100_000;
    let read = |given: &NeutralBody| {
        let recipes = super::rebuild::Recipes::new(&given.model, 1.0);
        let mut held = given.model.surfaces.iter().enumerate().filter_map(|(i, s)| match &s.carrier {
            model::SurfaceCarrier::Defined(d) => Some(recipes.read(i, d).label),
            _ => None,
        });
        held.find_map(|l| l.err())
    };
    let wall = with_one(&to_neutral(&coil()).unwrap(), |d| {
        let Some(w) = a_wall(d) else { return false };
        let angles = (0..many).map(|i| f64::from(i) * 1e-6).collect();
        w.radial = Some(model::definition::RadialLaw { direction: [1.0, 0.0, 0.0], angles, offsets: vec![0.0; many as usize] });
        true
    });
    assert!(read(&wall).is_some_and(|why| why.contains("more numbers")), "a taper");
    let round = with_one(&to_neutral(&crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap()).unwrap(), |d| {
        let SurfaceDefinition::Blend(b) = &mut d.definition else { return false };
        let Some(model::Pcurve::Nurbs(foot)) = &mut b.supports[0].foot else { panic!("a foot") };
        foot.points = vec![foot.points[0]; many as usize];
        foot.knots = (0..=many + 1).map(|i| f64::from(i.clamp(1, many) - 1) / f64::from(many - 1)).collect();
        foot.degree = 1;
        true
    });
    assert!(read(&round).is_some_and(|why| why.contains("more numbers")), "a foot");
}

/// The round `given` states, and the range of its spine its net runs over by the map.
fn over_the_net(given: &NeutralBody) -> (&model::definition::Blend, [f64; 2]) {
    let d = given.model.surfaces.iter().find_map(|s| match &s.carrier {
        model::SurfaceCarrier::Defined(d) if matches!(d.definition, SurfaceDefinition::Blend(_)) => Some(d),
        _ => None,
    });
    let d = d.expect("a round");
    let SurfaceDefinition::Blend(b) = &d.definition else { panic!("a round") };
    let map = d.map.as_ref().expect("a map");
    let knots = if map.swapped { &d.net.v_knots } else { &d.net.u_knots };
    let at = [knots[0], knots[knots.len() - 1]].map(|x| map.offset[0] + map.scale[0] * x);
    (b, [at[0].min(at[1]), at[0].max(at[1])])
}

fn ends_of(knots: &[f64]) -> [f64; 2] {
    [knots[0], knots[knots.len() - 1]]
}

/// A model's curve that is a spline.
fn spline_of<'a>(given: &'a NeutralBody, id: &str) -> &'a model::NurbsCurve {
    match &given.model.curves.iter().find(|c| c.id == id).unwrap().carrier {
        model::CurveCarrier::Nurbs(n) | model::CurveCarrier::NurbsWeighted(n) => n,
        other => panic!("{other:?}"),
    }
}

/// A model's surface that is a net.
fn net_of<'a>(given: &'a NeutralBody, id: &str) -> &'a model::NurbsSurface {
    match &given.model.surfaces.iter().find(|s| s.id == id).unwrap().carrier {
        model::SurfaceCarrier::Nurbs(n) | model::SurfaceCarrier::NurbsWeighted(n) => n,
        other => panic!("{other:?}"),
    }
}

/// The spine, the law and each support's net of the round `given` states are there for the whole
/// of its net, by the model's numbers alone.
fn whole_as_stated(what: &str, given: &NeutralBody) {
    let (b, at) = over_the_net(given);
    let reaches = |of: [f64; 2], at: [f64; 2], near: f64| of[0] <= at[0] + near && of[1] >= at[1] - near;
    let spine = ends_of(&spline_of(given, b.spine.as_ref().unwrap()).knots);
    assert!(reaches(spine, at, 1e-9 * (spine[1] - spine[0])), "{what}: the spine over {spine:?} for {at:?}");
    let Size::Law(law) = &b.size else { panic!("{what}: {:?}", b.size) };
    let of = ends_of(&law.knots);
    assert!(reaches(of, at, 1e-9 * (of[1] - of[0])), "{what}: the radius over {of:?} for {at:?}");
    for s in &b.supports {
        let net = net_of(given, &s.surface);
        let foot = s.foot.as_ref().unwrap();
        for i in 0..=200 {
            let uv = pcurve_at(foot, at[0] + (at[1] - at[0]) * f64::from(i) / 200.0);
            for (x, knots) in uv.into_iter().zip([&net.u_knots, &net.v_knots]) {
                let of = ends_of(knots);
                // These supports' parameters are lengths of 1 mm and more.
                assert!(reaches(of, [x, x], 1e-8), "{what}: a support over {of:?} met at {x}");
            }
        }
    }
}

/// The control points of a spline of one piece over `[a, b]` of it alone.
fn cut_to<const D: usize>(knots: &[f64], degree: u32, points: &[[f64; D]], to: [f64; 2]) -> (Vec<f64>, Vec<[f64; D]>) {
    let p = degree as usize;
    assert_eq!(points.len(), p + 1, "one piece");
    (to.iter().flat_map(|t| vec![*t; p + 1]).collect(), super::prove::piece(knots, p, points, p, to).unwrap())
}

#[test]
fn a_round_stated_short_of_its_net_is_lost_by_name() {
    let given = to_neutral(&varied()).unwrap();
    let (b, at) = over_the_net(&given);
    let (spine, foot) = (b.spine.clone().unwrap(), b.supports.iter().position(|s| s.stated_kind.as_deref() == Some("plane")).unwrap());
    // A hundredth of the edge off the start: 0.1 mm of 10.
    let part = [at[0] + 0.01 * (at[1] - at[0]), at[1]];

    let mut short = given.clone();
    for c in short.model.curves.iter_mut().filter(|c| c.id == spine) {
        let (model::CurveCarrier::Nurbs(n) | model::CurveCarrier::NurbsWeighted(n)) = &mut c.carrier else { panic!("a spline") };
        assert!(n.weights.is_none());
        (n.knots, n.points) = cut_to(&n.knots, n.degree, &n.points, part);
    }
    falls_to_its_net("a short spine", &short, "the spine is stated over");

    let short = with_one(&given, |d| {
        let SurfaceDefinition::Blend(b) = &mut d.definition else { return false };
        let Size::Law(law) = &mut b.size else { return false };
        let values: Vec<[f64; 1]> = law.values.iter().map(|x| [*x]).collect();
        let (knots, values) = cut_to(&law.knots, law.degree, &values, part);
        (law.knots, law.values) = (knots, values.into_iter().map(|x| x[0]).collect());
        true
    });
    falls_to_its_net("a short law", &short, "its radius is stated over");

    // The plane's net cut to where the edge is, y from 0 to 10, as solidcore's own record has it.
    let (b, _) = over_the_net(&given);
    let (id, path) = (b.supports[foot].surface.clone(), b.supports[foot].foot.clone().unwrap());
    let [start, end] = at.map(|t| pcurve_at(&path, t));
    let along_v = (end[1] - start[1]).abs() > (end[0] - start[0]).abs();
    let mut short = given.clone();
    for s in short.model.surfaces.iter_mut().filter(|s| s.id == id) {
        let model::SurfaceCarrier::Nurbs(n) = &mut s.carrier else { panic!("a plain net") };
        let i = usize::from(along_v);
        let (a, b) = (start[i].min(end[i]), start[i].max(end[i]));
        let to = [a + 0.01 * (b - a), b + 0.01 * (b - a)];
        if along_v {
            let rows: Vec<_> = n.points.iter().map(|row| cut_to(&n.v_knots, n.v_degree, row, to)).collect();
            n.v_knots = rows[0].0.clone();
            n.points = rows.into_iter().map(|r| r.1).collect();
        } else {
            let columns: Vec<_> =
                (0..n.points[0].len()).map(|j| cut_to(&n.u_knots, n.u_degree, &n.points.iter().map(|row| row[j]).collect::<Vec<_>>(), to)).collect();
            n.u_knots = columns[0].0.clone();
            n.points = (0..n.points.len()).map(|i| columns.iter().map(|c| c.1[i]).collect()).collect();
        }
    }
    falls_to_its_net("a short support", &short, "the support is there for");
}

/// `body` with the definition of its one round changed.
fn redefined(body: &Body, change: impl FnOnce(&mut BlendDefinitionRecord)) -> Body {
    let mut record = body.record().clone();
    let Surface::Blend { definition } = &mut record.faces[held(body)[0]].surface else { panic!("a round") };
    let BlendDefinition::Procedural(d) = definition.as_mut() else { panic!("a rolling ball's") };
    change(d);
    Body::from_record(record).unwrap()
}

#[test]
fn a_round_whose_law_would_reach_nothing_over_its_net_is_not_stated() {
    // The net of the round from 1 to 2 starts before the edge, where its law starts, for its end
    // leans. A law, or a law's weight, from 0.004 at 0 to 2 at 1 is 0 at -0.004/1.996.
    let (whole, plain) = (to_neutral(&varied()).unwrap(), measure_mass(&varied()).unwrap());
    let (_, at) = over_the_net(&whole);
    assert!(at[0] < -0.004 / 1.996, "{at:?}");
    let before = |values: [f64; 2], weights: Option<[f64; 2]>| {
        redefined(&varied(), |d| {
            let RadiusRecord::Law(law) = &mut d.radius else { panic!("a law") };
            assert_eq!(law.points.len(), 2, "{law:?}");
            let w = weights.unwrap_or([1.0; 2]);
            law.points = values.iter().zip(w).map(|(r, w)| [r * w, 0.0, 0.0]).collect();
            law.weights = weights.map(|w| w.to_vec());
        })
    };
    for (what, body, says) in [
        ("a radius of 0", before([0.004, 2.0], None), "its radius is not seen to stay over 0"),
        ("a weight of 0", before([1.0, 2.0], Some([0.004, 2.0])), "its radius is not seen to keep its weights over 0"),
    ] {
        let given = to_neutral(&body).unwrap();
        let lost: Vec<&NotKept> = definitions(&given).collect();
        let [lost] = lost.as_slice() else { panic!("{what}: {lost:?}") };
        assert_eq!(lost.item, Item::Face(held(&body)[0] as u64), "{what}");
        assert!(matches!(&lost.reason, NotKeptReason::Other(why) if why.contains(says)), "{what}: {lost}");
        // The net still builds the face.
        let back = from_neutral(&given).unwrap();
        close(what, measure_mass(&back.body).unwrap().volume, plain.volume, 1.0 + plain.area);
    }
}

#[test]
fn a_round_over_the_start_of_a_closed_spine_crosses_as_it_is() {
    // The rim's round once round the rod, with its spine made to start part of the way round.
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 4.0).unwrap();
    let plain = crate::fillet_g2(&rod, &[v(5.0, 0.0, 4.0)], 1.0).unwrap();
    let body = redefined(&plain, |d| {
        let c = d.leader.clone();
        let (p, points) = (c.degree as usize, c.points.iter().enumerate());
        let own: Vec<[f64; 4]> = points.map(|(i, p)| [p[0], p[1], p[2], c.weights.as_ref().map_or(1.0, |w| w[i])]).collect();
        let mut cuts = c.knots.clone();
        cuts.dedup();
        let [lo, hi] = ends_of(&cuts);
        let start = cuts[cuts.len() / 2];
        assert!(lo < start && start < hi, "{cuts:?}");
        // Its pieces from `start` on, then those before it a turn later, each on its own knots.
        let (before, after): (Vec<_>, Vec<_>) = cuts.windows(2).partition(|q| q[0] < start);
        let turned = after.into_iter().map(|q| (q, 0.0)).chain(before.into_iter().map(|q| (q, hi - lo)));
        let (mut knots, mut turned_points) = (vec![0.0; p + 1], Vec::new());
        for (q, later) in turned {
            let piece = super::prove::span_on(&c.knots, p, own.len(), [q[0], q[1]]);
            let piece = super::prove::piece(&c.knots, p, &own, piece.unwrap(), [q[0], q[1]]).unwrap();
            turned_points.extend(piece.into_iter().skip(usize::from(!turned_points.is_empty())));
            knots.extend(vec![q[1] + later - start; p]);
        }
        knots.push(knots[knots.len() - 1]);
        d.leader.knots = knots;
        d.leader.weights = c.weights.is_some().then(|| turned_points.iter().map(|h| h[3]).collect());
        d.leader.points = turned_points.iter().map(|h| [h[0], h[1], h[2]]).collect();
        d.map.a[0] -= start;
        d.seeds.iter_mut().flat_map(|s| &mut s.knots).for_each(|t| *t -= start);
    });
    let (d, _) = procedural(&body);
    let given = to_neutral(&body).unwrap();
    assert_eq!(definitions(&given).count(), 0, "{:?}", given.not_kept);
    let (b, at) = over_the_net(&given);
    let spine = spline_of(&given, b.spine.as_ref().unwrap());
    let of = ends_of(&spine.knots);
    assert!(at[0] < of[0] - 0.1 * (of[1] - of[0]), "it starts before its spine: {at:?} of {of:?}");
    assert_eq!((&spine.knots, &spine.points), (&d.leader.knots, &d.leader.points), "its spine as it was");
    let back = from_neutral(&given).unwrap();
    assert!(back.not_kept.is_empty(), "{:?}", back.not_kept);
    // The same body as with the spine started where the round does.
    let (was, is) = (measure_mass(&plain).unwrap(), measure_mass(&back.body).unwrap());
    close("over the start", is.volume, was.volume, 1.0 + was.area);
    written_again("over the start", &given, &back);
}

/// The definitions a model states on its surfaces.
fn all_stated(m: &NeutralBody) -> Vec<&Defined> {
    m.model.surfaces.iter().filter_map(|s| if let model::SurfaceCarrier::Defined(d) = &s.carrier { Some(d.as_ref()) } else { None }).collect()
}

/// What was read written again: each the same round, of one size where it was stated with one, and
/// none lost. What `given` claims of it was its sender's; what is claimed now is of the net read,
/// proved within the bound the body itself holds it to.
fn written_again(what: &str, given: &NeutralBody, back: &HandedOver<Body>) {
    assert!(back.not_kept.is_empty(), "{what}: read: {:?}", back.not_kept);
    let again = to_neutral(&back.body).unwrap();
    assert_eq!(definitions(&again).count(), 0, "{what}: written again: {:?}", again.not_kept);
    let held = held(&back.body);
    assert_eq!(all_stated(given).len(), held.len(), "{what}: its definitions");
    for f in held {
        let from = back.faces.iter().find(|(_, to)| *to as usize == f).unwrap().0;
        let id = &given.faces.iter().find(|(f, _)| *f == from).unwrap().1;
        let surface = &given.model.faces.iter().find(|f| f.id == *id).unwrap().surface;
        let model::SurfaceCarrier::Defined(was) = &given.model.surfaces.iter().find(|s| s.id == *surface).unwrap().carrier else {
            panic!("{what}: a face with a definition it was not sent with")
        };
        let is = stated(&again, f);
        let (SurfaceDefinition::Blend(a), SurfaceDefinition::Blend(b)) = (&was.definition, &is.definition) else { panic!("{what}: a round") };
        assert_eq!(a.section, b.section, "{what}: its section");
        let Surface::Blend { definition } = &back.body.record().faces[f].surface else { panic!("{what}: a round") };
        let BlendDefinition::Procedural(d) = definition.as_ref() else { panic!("{what}: a rolling ball's") };
        match (&a.size, &b.size, &d.radius) {
            (Size::Constant(r), Size::Constant(s), RadiusRecord::Constant { offsets }) => {
                assert!(r == s && offsets == &[*r; 2], "{what}: a round of {r} is one of {s}, on {offsets:?}");
            }
            (Size::Law(r), Size::Law(s), RadiusRecord::Law(on)) => {
                assert!(r.knots == s.knots && r.values == s.values && on.knots == r.knots, "{what}: its law, {r:?} and then {s:?}");
            }
            sizes => panic!("{what}: {sizes:?}"),
        }
        assert_eq!(
            is.claim,
            model::definition::Claim { bound: Some(d.bound), basis: ClaimBasis::Proved, against: Against::Definition, aim: None },
            "{what}"
        );
        // Within what it was sent with, and the rounding of the motion taken in.
        let sent = was.claim.bound.unwrap();
        assert!((sent..=sent + 1e-10).contains(&d.bound), "{what}: within {sent} and then {}", d.bound);
    }
}

#[test]
fn an_estimate_is_proved_anew_as_one_size_and_not_for_having_one() {
    // The kernel's two sizes of this round are apart by rounding, and it is stated with one.
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 4.0).unwrap();
    let plain = crate::fillet_g2(&rod, &[v(5.0, 0.0, 4.0)], 1.0).unwrap();
    let apart = [1.0, 1.0 - 2.0 * f64::EPSILON];
    let body = redefined(&plain, |d| d.radius = RadiusRecord::Constant { offsets: apart });
    let (was, _) = procedural(&body);
    let given = to_neutral(&body).unwrap();
    let sent = all_stated(&given)[0].claim;
    assert!(sent.basis == ClaimBasis::Estimated && sent.bound.unwrap() > was.bound, "{sent:?} for {}", was.bound);
    let back = from_neutral(&given).unwrap();
    written_again("two sizes as one", &given, &back);
    let (read, net) = procedural(&back.body);
    assert_eq!(
        (read.radius.clone(), Some(read.bound)),
        (RadiusRecord::Constant { offsets: [1.0; 2] }, sent.bound),
        "of one size, within what was sent"
    );
    // The sender's own word is as it was.
    assert_eq!(all_stated(&given)[0].claim, sent);
    // Of one size, but built with nothing proved: an estimate still.
    let label = Surface::Blend { definition: Box::new(BlendDefinition::Procedural(Box::new(read.clone()))) };
    let unproved = super::define::defined("d", &label, &net, true, &mut super::define::Made::default()).unwrap().claim;
    assert_eq!((unproved.basis, unproved.bound), (ClaimBasis::Estimated, Some(read.bound)));
    // And its two sizes put apart again are one again, by estimate.
    let again = redefined(&back.body, |d| d.radius = RadiusRecord::Constant { offsets: apart });
    let claim = all_stated(&to_neutral(&again).unwrap())[0].claim;
    assert!(claim.basis == ClaimBasis::Estimated && claim.bound.unwrap() > read.bound, "{claim:?}");
}

/// A rod of radius 5 along Z, 10 long, cut flat at x = 3, its edge at (3, 4) rounded from 0.5 to 1:
/// one support is the plane and the other the rod's own side, a rational net met along a line of
/// its generators. `swapped`: the rod's side by its other parameter first.
fn cut_rod(swapped: bool) -> Body {
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 10.0).unwrap();
    let cut = boolean(&rod, &box_solid(v(3.0, -9.0, -1.0), v(9.0, 9.0, 11.0)).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let body = crate::fillet_variable(&cut, v(3.0, 4.0, 5.0), v(3.0, 4.0, 0.0), 0.5, 1.0).unwrap();
    if !swapped {
        return body;
    }
    redefined(&body, |d| {
        for ((s, foot), side) in d.supports.iter_mut().zip(&mut d.seeds).zip(&mut d.sides) {
            let SupportRecord::Nurbs { form: n, .. } = s else { panic!("a net") };
            if n.weights.is_none() {
                continue;
            }
            let (nu, nv) = (n.u_count as usize, n.v_count as usize);
            let order: Vec<usize> = (0..nv).flat_map(|j| (0..nu).map(move |i| i * nv + j)).collect();
            n.points = order.iter().map(|i| n.points[*i]).collect();
            n.weights = n.weights.as_ref().map(|w| order.iter().map(|i| w[*i]).collect());
            std::mem::swap(&mut n.u_knots, &mut n.v_knots);
            std::mem::swap(&mut n.u_degree, &mut n.v_degree);
            std::mem::swap(&mut n.u_count, &mut n.v_count);
            foot.points.iter_mut().for_each(|p| p.swap(0, 1));
            // Its normal is turned over with them.
            *side = -*side;
        }
    })
}

#[test]
fn a_round_on_a_rods_side_crosses_with_the_side_longer_along_its_generators() {
    let mut along = Vec::new();
    for swapped in [false, true] {
        let what = if swapped { "a cut rod, its side the other way about" } else { "a cut rod" };
        let body = cut_rod(swapped);
        let (d, _) = procedural(&body);
        let side = d.supports.iter().position(|s| matches!(s, SupportRecord::Nurbs { form, .. } if form.weights.is_some())).expect("the rod's side");
        let SupportRecord::Nurbs { form, .. } = &d.supports[side] else { panic!("a net") };
        let given = to_neutral(&body).unwrap();
        assert_eq!(definitions(&given).count(), 0, "{what}: {:?}", given.not_kept);
        whole_as_stated(what, &given);
        // It was short along the one direction of degree 1, and is longer there and nowhere else.
        let id = over_the_net(&given).0.supports[side].surface.clone();
        let net = net_of(&given, &id);
        let longer = [net.u_knots != form.u_knots, net.v_knots != form.v_knots];
        assert_ne!(longer[0], longer[1], "{what}: one direction");
        assert_eq!(if longer[0] { form.u_degree } else { form.v_degree }, 1, "{what}: a generator");
        assert!(net.weights.is_some(), "{what}: a rational net");
        along.push(longer);

        // The strict read of what was written, as it is and placed.
        let volume = measure_mass(&body).unwrap();
        for (what, given) in [(what.to_owned(), given.clone()), (format!("{what}, placed"), placed(&given))] {
            let back = from_neutral(&given).unwrap();
            written_again(&what, &given, &back);
            close(&what, measure_mass(&back.body).unwrap().volume, volume.volume, 1.0 + volume.area);
            let (read, _) = procedural(&back.body);
            assert!(read.bound >= d.bound && read.bound <= d.bound + 1e-10, "{what}: within {} of {}", read.bound, d.bound);
        }
        // With the side as the record has it, not made longer, the same reader refuses it.
        let mut short = given.clone();
        for s in short.model.surfaces.iter_mut().filter(|s| s.id == id) {
            let (model::SurfaceCarrier::Nurbs(n) | model::SurfaceCarrier::NurbsWeighted(n)) = &mut s.carrier else { panic!("a net") };
            (n.u_knots, n.v_knots) = (form.u_knots.clone(), form.v_knots.clone());
            n.points = form.points.chunks(form.v_count as usize).map(<[_]>::to_vec).collect();
        }
        falls_to_its_net(what, &short, "the support is there for");
    }
    assert_ne!(along[0], along[1], "both orders of the parameters");
}

#[test]
fn a_closed_spine_short_by_less_than_the_readers_room_is_gone_round_and_not_made_longer() {
    // The rim's round once round the rod, its net starting 5e-10 of the spine before it: over what
    // the writer leaves as it is and under what the reader does by the parameter alone.
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 4.0).unwrap();
    let (mut d, net) = procedural(&crate::fillet_g2(&rod, &[v(5.0, 0.0, 4.0)], 1.0).unwrap());
    let own = d.leader.clone();
    let [from, to] = ends_of(&own.knots);
    let before = 5e-10 * (to - from);
    d.map.a[0] -= before;
    d.seeds.iter_mut().flat_map(|s| &mut s.knots).for_each(|t| *t -= before);
    let net = net_record(&net);
    assert_eq!(super::cover::round(&mut d, &net, super::cover::Short::Lengthened), Ok(false));
    assert_eq!(d.leader, own, "written as it is");
    assert_eq!(super::cover::round(&mut d, &net, super::cover::Short::Refused), Ok(true));
    let [start, end] = ends_of(&d.leader.knots);
    assert!((start - (2.0 * from - to)).abs() <= 1e-9 && end == to, "read a turn before it: {start} to {end}");
}

/// A piece of the ball of radius 1 about `centre`, an eighth of a turn up from its middle and a
/// quarter round: `uneven` to the power of its place along each direction is on each weight, which
/// moves the parameter and no point of the surface.
fn ball_piece(centre: Vec3, uneven: f64) -> Surface {
    let half = PI / 8.0;
    // An arc of half angle `half` and the quarter round, by their places and weights.
    let up = [[1.0, 0.0, 1.0], [half.det_cos(), half.det_sin(), half.det_cos()], [(2.0 * half).det_cos(), (2.0 * half).det_sin(), 1.0]];
    let c = 0.5_f64.sqrt();
    let round = [[1.0, 0.0, 1.0], [c, c, c], [0.0, 1.0, 1.0]];
    let point = |i: usize, j: usize| {
        let ([r, z, w], [x, y, q]) = (up[i], round[j]);
        let (w, by) = (w * q, uneven.det_powi((i + j) as i32));
        [r * x + centre.x * w, r * y + centre.y * w, z * q + centre.z * w, w].map(|x| x * by)
    };
    let knots = [[0.0; 3], [1.0; 3]].concat();
    Surface::RationalSpline { u_knots: knots.clone(), v_knots: knots, homogeneous: (0..3).map(|i| (0..3).map(|j| point(i, j)).collect()).collect() }
}

#[test]
fn a_balls_net_is_taken_within_the_readers_tolerance_of_it() {
    let given = |centre: Vec3, uneven: f64| {
        let net = ball_piece(centre, uneven);
        let mut record = super::loose::nothing(1e-6).brep;
        record.faces.push(solidcore_record::brep::Face { surface: net, nurbs: None, domain: [[0.0, 1.0]; 2], loops: Vec::new() });
        let ball = Surface::BallPatch { center: [centre.x, centre.y, centre.z], radius: 1.0 };
        let said = super::rebuild::give(&mut record, 0, ball, false).unwrap();
        assert_eq!(matches!(record.faces[0].surface, Surface::BallPatch { .. }), said.is_ok(), "{said:?}");
        (said, super::prove::off_ball(&ball_piece(centre, uneven), [centre.x, centre.y, centre.z], 1.0))
    };
    // About the origin and 10 m from it: proved within a rounding there.
    let (said, near) = given(v(0.0, 0.0, 0.0), 1.0);
    assert_eq!(said, Ok(()));
    let (said, far) = given(v(6e3, -8e3, 0.0), 1.0);
    assert_eq!(said, Ok(()));
    assert!(near.unwrap() <= 1e-10 && far.unwrap() > near.unwrap() && far.unwrap() <= 1e-6, "{near:?}, {far:?}");
    // The kernel's certificate is by the largest weight: over weights from 1 to 10^12 it says
    // nothing of a place of the least.
    let (said, off) = given(v(0.0, 0.0, 0.0), 1e3);
    assert!(off.unwrap() > super::rebuild::RECEIVED, "{off:?}");
    let said = said.unwrap_err();
    assert!(said.contains("the ball it states, and"), "{said}");
    // Nor is it written as one no reader takes.
    let label = Surface::BallPatch { center: [0.0; 3], radius: 1.0 };
    let written = super::define::defined("d", &label, &ball_piece(v(0.0, 0.0, 0.0), 1e3), false, &mut super::define::Made::default());
    assert!(written.is_err_and(|why| why.contains("the ball it states, and")), "written");
}

/// A spine round the unit square, 4 long, its corners at whole parameters, with a radius law on it
/// and two free nets, 10 by 10, met at their middles.
fn round_a_square(law: NurbsCurveRecord) -> BlendDefinitionRecord {
    let corners = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]];
    let spine = NurbsCurveRecord { points_3d: true, dim: 3, points: corners.to_vec(), ..law.clone() };
    let spine = NurbsCurveRecord { knots: [0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0].to_vec(), ..spine };
    let foot = NurbsCurveRecord { dim: 2, points_3d: false, points: vec![[5.0, 5.0, 0.0]; 5], ..spine.clone() };
    let flat = NurbsSurfaceRecord {
        u_degree: 1,
        v_degree: 1,
        u_count: 2,
        v_count: 2,
        u_knots: vec![0.0, 0.0, 10.0, 10.0],
        v_knots: vec![0.0, 0.0, 10.0, 10.0],
        points: vec![[0.0, 0.0, 0.0], [0.0, 10.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0]],
        weights: None,
    };
    let support = SupportRecord::Nurbs { kind: SupportKindRecord::Free, form: flat, revolution: None, plane: None };
    BlendDefinitionRecord {
        supports: [support.clone(), support],
        sides: [1.0; 2],
        radius: RadiusRecord::Law(law),
        order: 1,
        thumbweight: 0.0,
        leader: spine,
        seeds: [foot.clone(), foot],
        bound: 1e-6,
        map: ParameterMapRecord { a: [0.0; 2], b: [1.0; 2], swapped: false },
        chamfer: None,
    }
}

/// A radius that goes from 1 to 1.2 and back, twice, over `knots`.
fn falling_and_rising(knots: [f64; 7]) -> NurbsCurveRecord {
    let points = [1.0, 1.2, 1.0, 1.2, 1.0].map(|r| [r, 0.0, 0.0]).to_vec();
    NurbsCurveRecord { dim: 2, points_3d: false, degree: 1, knots: knots.to_vec(), points, weights: None }
}

/// A net that runs from `start` to 4 of its spine.
fn over(start: f64) -> NurbsSurfaceRecord {
    let ends = vec![start, start, 4.0, 4.0];
    net_record(&Surface::Spline { u_knots: ends, v_knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![vec![[0.0; 3]; 2]; 2] })
}

#[test]
fn a_closed_spine_and_its_law_are_gone_round_by_one_decision() {
    use super::cover::{Short, round};
    // Its net starts 5e-10 before the spine's start: 5e-10 mm of it, which is within the 1e-9 the
    // reader lets stand and past the 1e-10 the writer does.
    let before = 5e-10;
    let square = round_a_square(falling_and_rising([0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0]));
    let net = over(-before);
    // As written: nothing is made longer, neither the spine nor its law.
    let mut written = square.clone();
    assert_eq!(round(&mut written, &net, Short::Lengthened), Ok(false));
    assert_eq!(written, square, "written as it is");
    // As read: both on the leg before the start, by which they come to it.
    let mut read = square.clone();
    assert_eq!(round(&mut read, &net, Short::Refused), Ok(true));
    let at = |c: &NurbsCurveRecord| {
        let k = super::prove::span_on(&c.knots, 1, c.points.len(), [-before, 0.0]).unwrap();
        super::prove::piece(&c.knots, 1, &c.points, k, [-before; 2]).unwrap()[0]
    };
    let p = at(&read.leader);
    assert!(p[0].abs() <= 1e-15 && (p[1] - before).abs() <= 1e-15, "down the last side to the corner, and not on along the first: {p:?}");
    let RadiusRecord::Law(read) = &read.radius else { panic!("a law") };
    let r = at(read)[0];
    assert!((r - (1.0 + 0.2 * before)).abs() <= 1e-15, "falling to 1, and not rising to it: {r}");
}

#[test]
fn a_law_that_closes_over_another_range_than_its_spine_is_not_carried_on() {
    // It says nothing of where it is before the spine's start.
    use super::cover::{Short, round};
    let other = round_a_square(falling_and_rising([0.0, 0.0, 1.0, 2.0, 3.0, 5.0, 5.0]));
    for short in [Short::Lengthened, Short::Refused] {
        let said = round(&mut other.clone(), &over(-5e-10), short);
        assert!(said.as_ref().is_err_and(|why| why.contains("its radius closes over")), "{short:?}: {said:?}");
    }
}

#[test]
fn a_law_that_does_not_close_is_not_carried_on_where_its_spine_goes_round() {
    use super::cover::{Short, round};
    let open = |knots: [f64; 7]| {
        let mut law = falling_and_rising(knots);
        law.points[4][0] = 1.1;
        round_a_square(law)
    };
    // The spine turns back to its last side; the radius, 1 at its start and 1.1 at its end, is
    // stated for neither.
    for short in [Short::Lengthened, Short::Refused] {
        let said = round(&mut open([0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0]), &over(-5e-10), short);
        assert!(said.as_ref().is_err_and(|why| why.contains("does not close")), "{short:?}: {said:?}");
        // Stated as far as the net goes, it is as it says.
        let mut far = open([-0.5, -0.5, 1.0, 2.0, 3.0, 4.0, 4.0]);
        let law = far.radius.clone();
        assert!(round(&mut far, &over(-5e-10), short).is_ok(), "{short:?}");
        assert_eq!(far.radius, law);
    }
}

/// `d` with its spine's parameter `by` more, where a rounding of it has more places.
fn further_along(d: &BlendDefinitionRecord, by: f64) -> BlendDefinitionRecord {
    let mut d = d.clone();
    let [a, b] = &mut d.seeds;
    for c in [&mut d.leader, a, b] {
        c.knots.iter_mut().for_each(|t| *t += by);
    }
    d.map.a[0] += by;
    d
}

/// `net` with the parameter along its spine the other way about.
fn turned_about(net: &NurbsSurfaceRecord, swapped: bool) -> NurbsSurfaceRecord {
    let mut net = net.clone();
    let knots = if swapped { &mut net.v_knots } else { &mut net.u_knots };
    let sum = knots[0] + knots[knots.len() - 1];
    knots.iter_mut().for_each(|k| *k = sum - *k);
    knots.reverse();
    let row = net.v_count as usize;
    fn turn<T: Clone>(all: &mut Vec<T>, row: usize, swapped: bool) {
        *all = if swapped {
            all.chunks(row).flat_map(|r| r.iter().rev().cloned()).collect()
        } else {
            all.chunks(row).rev().flatten().cloned().collect()
        };
    }
    turn(&mut net.points, row, swapped);
    if let Some(w) = &mut net.weights {
        turn(w, row, swapped);
    }
    net
}

#[test]
fn feet_are_followed_over_all_of_the_net_and_past_the_stations() {
    // A rod's rim, whose stations go all round. Its net is taken to run past them by a rounding, which
    // is all the kernel proves a net over: at the one end, at the other, and at both; and from either.
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 4.0).unwrap();
    let (d, net) = procedural(&crate::fillet_g2(&rod, &[v(5.0, 0.0, 4.0)], 1.0).unwrap());
    let (d, net) = (further_along(&d, 64.0), net_record(&net));
    let about = turned_about(&net, d.map.swapped);
    let [from, to] = ends_of(if d.map.swapped { &net.v_knots } else { &net.u_knots });
    let stations = ends_of(&d.seeds[0].knots);
    let short = 2.0 * f64::EPSILON * stations[0].abs().max(stations[1].abs());
    for (before, after) in [(0.0, 0.0), (short, 0.0), (0.0, short), (short, short)] {
        for turned in [false, true] {
            let what = format!("{before} before, {after} after, turned: {turned}");
            let ends = [stations[0] - before, stations[1] + after];
            let [first, last] = if turned { [ends[1], ends[0]] } else { ends };
            let mut d = d.clone();
            let slope = (last - first) / (to - from);
            (d.map.a[0], d.map.b[0]) = (first - slope * from, slope);
            let at = [from, to].map(|t| d.map.a[0] + d.map.b[0] * t);
            let at = [at[0].min(at[1]), at[0].max(at[1])];
            assert!((at[0] < stations[0] || before == 0.0) && (at[1] > stations[1] || after == 0.0), "{what}: {at:?}");
            let net = if turned { &about } else { &net };
            let parts = super::cover::followed(&d, net).unwrap().unwrap_or_else(|why| panic!("{what}: {why}"));
            assert_eq!([parts[0][0], parts[parts.len() - 1][1]], at, "{what}: from end to end");
            assert!(parts.windows(2).all(|p| p[0][1] == p[1][0]), "{what}: nothing left out");
        }
    }
    // The one foot's stations short of the other's are not one row of them.
    for i in 0..2 {
        let mut one = d.clone();
        let (n, k) = (one.seeds[i].knots.len(), one.seeds[i].degree as usize + 1);
        one.seeds[i].knots[..k].fill(stations[0] + short);
        one.seeds[1 - i].knots[n - k..].fill(stations[1] - short);
        assert!(super::cover::followed(&one, &net).unwrap().is_err(), "the feet on support {i} start later");
    }
}

#[test]
fn a_spine_that_turns_past_its_stations_under_the_net_is_not_followed() {
    // The round of a block's straight edge. Its net is taken to run past the one end of its stations by
    // 5e-10 of them, and the spine to turn off square 2e-10 past it: a knot under the net and at no
    // station, on whose far side the spine is another piece than the one between the stations.
    let (d, net) = procedural(&crate::fillet_g2(&block(), &[v(10.0, 5.0, 4.0)], 1.0).unwrap());
    let (d, net) = (further_along(&d, 16.0), net_record(&net));
    let [from, to] = ends_of(if d.map.swapped { &net.v_knots } else { &net.u_knots });
    let at = |c: &NurbsCurveRecord, t: f64| {
        assert!(c.weights.is_none());
        let k = super::prove::span_on(&c.knots, c.degree as usize, c.points.len(), [t, t]).unwrap();
        super::prove::piece(&c.knots, c.degree as usize, &c.points, k, [t, t]).unwrap()[0]
    };
    // The spine goes on past the block. The stations here are the two ends of the round's own net, where
    // its supports end too.
    let [first, last] = [from, to].map(|k| d.map.a[0] + d.map.b[0] * k);
    assert!(first < last);
    let seeds = d.seeds.clone().map(|c| {
        let points = vec![at(&c, first), at(&c, last)];
        NurbsCurveRecord { degree: 1, knots: vec![first, first, last, last], points, ..c }
    });
    let on = |t: f64| at(&d.leader, t);
    assert!(16.0 <= first && last < 32.0, "one size of rounding: {first} to {last}");
    let off = |t: f64| on(t).map(|x| x + 1.0);
    let turns = |far: f64, near: f64| {
        [
            ([first - far, last], [first - far, first - near, last], [off(first), on(first), on(last)], first - near),
            ([first, last + far], [first, last + near, last + far], [on(first), on(last), off(last)], last + near),
        ]
    };
    // By that much, and by the rounding a net can run past its stations and be proved.
    let long = turns(5e-10 * (last - first), 2e-10 * (last - first)).map(|x| (x, false));
    let least = turns(32.0 * f64::EPSILON, 16.0 * f64::EPSILON).map(|x| (x, true));
    for ((at, knots, points, turn), proved) in long.into_iter().chain(least) {
        let mut d = d.clone();
        let slope = (at[1] - at[0]) / (to - from);
        (d.map.a[0], d.map.b[0]) = (at[0] - slope * from, slope);
        let straight = |knots: Vec<f64>, points: Vec<[f64; 3]>| NurbsCurveRecord { degree: 1, knots, points, ..d.leader.clone() };
        let plain = straight(vec![at[0], at[0], at[1], at[1]], vec![on(first), on(last)]);
        let turned = straight(vec![at[0], at[0], knots[1], at[1], at[1]], points.to_vec());
        (d.leader, d.seeds) = (plain, seeds.clone());
        assert_eq!(super::cover::followed(&d, &net).unwrap().is_ok(), proved, "straight on");
        d.leader = turned;
        let said = super::cover::followed(&d, &net).unwrap();
        assert!(said.as_ref().is_err_and(|why| why.contains(&format!("its spine has a knot at {turn}, "))), "{said:?}");
    }
}

#[test]
fn each_piece_of_the_proof_has_to_be_of_the_one_section_followed() {
    use super::cover::followed_by;
    // The arch's upper rim: the proof halves a span of it, so solves sections inside it anew.
    let (d, net) = procedural(&crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap());
    let net = net_record(&net);
    let mut finer = None;
    let as_it_is = followed_by(&d, &net, |proof| finer = proof.iter().position(|span| span.pieces.len() > 1)).unwrap();
    assert!(as_it_is.is_ok(), "{as_it_is:?}");
    let finer = finer.expect("a span the proof halves");
    // A box of an eighth of 1e-10 about where the proof has the feet of its second piece, and one as
    // wide 1e-10 beside it, nearer than two solved feet are told apart: the first has the section
    // followed in it, the second not, though both may each have one solution.
    let d10 = 1e-10;
    let boxed = |by: f64| {
        followed_by(&d, &net, |proof| {
            let piece = &mut proof[finer].pieces[1];
            piece.one = vec![piece.middle.1.map(|on| on.map(|x| [x + by - d10 / 8.0, x + by + d10 / 8.0]))];
        })
        .unwrap()
    };
    assert!(boxed(0.0).is_ok(), "{:?}", boxed(0.0));
    for by in [-d10, d10] {
        let said = boxed(by);
        assert!(said.as_ref().is_err_and(|why| why.contains("not seen to be of one section")), "{by}: {said:?}");
    }
    // Where the proof says nothing of a piece, or of a span, there is nothing to go by.
    let bare = followed_by(&d, &net, |proof| proof[finer].pieces[1].one.clear()).unwrap();
    assert!(bare.as_ref().is_err_and(|why| why.contains("not seen to be of one section")), "{bare:?}");
    let none = followed_by(&d, &net, |proof| proof[finer].ends[1] += 1.0).unwrap();
    assert!(none.as_ref().is_err_and(|why| why.contains("no pieces to go by")), "{none:?}");
}

#[test]
fn a_round_whose_feet_take_too_long_to_follow_is_kept_by_its_net() {
    let (body, _, _) = on_a_patch(SupportKindRecord::Free, 1.5, true);
    assert_eq!(definitions(&to_neutral(&body).unwrap()).count(), 0);
    let given = super::cover::halvings::within(0, || to_neutral(&body)).unwrap();
    let lost: Vec<&NotKept> = definitions(&given).collect();
    assert!(
        matches!(lost.as_slice(), [NotKept { reason: NotKeptReason::Other(why), .. }] if why.contains("not seen to stay on its supports")),
        "{lost:?}"
    );
    let back = from_neutral(&given).unwrap();
    assert!(held(&back.body).is_empty(), "by its net");
    let (is, was) = (measure_mass(&back.body).unwrap(), measure_mass(&body).unwrap());
    close("on its net", is.volume, was.volume, 1.0 + was.area);
}

/// The round of the arch's top edge, with its flat support put on a patch of its own: `u` runs
/// out across the edge where the round's foot bends the most between two of its stations, and the
/// patch ends `share` of the way from those two out to where the foot goes. `chords`: the foot is
/// stated straight from each station to the next.
fn on_a_patch(kind: SupportKindRecord, share: f64, chords: bool) -> (Body, BlendDefinitionRecord, Surface) {
    let body = crate::fillet(&arch(), &[v(3.0, 7.0, 5.0)], 0.5).unwrap();
    let (mut d, net) = procedural(&body);
    let flat = d.supports.iter().position(|s| matches!(s, SupportRecord::Nurbs { kind: SupportKindRecord::Plane, .. })).expect("the top");
    let SupportRecord::Nurbs { form, .. } = &d.supports[flat] else { panic!("a net") };
    assert_eq!((form.u_degree, form.v_degree, form.points.len(), &form.weights), (1, 1, 4, &None), "a plane by its corners");
    let ([u0, u1], [v0, v1]) = (ends_of(&form.u_knots), ends_of(&form.v_knots));
    let corner = |i: usize| Vec3::from(form.points[i]);
    let (du, dv) = ((corner(2) - corner(0)) * (1.0 / (u1 - u0)), (corner(1) - corner(0)) * (1.0 / (v1 - v0)));
    let origin = corner(0) - du * u0 - dv * v0;
    let foot = d.seeds[flat].clone();
    assert!(foot.weights.is_none(), "{foot:?}");
    let mut stations = foot.knots.clone();
    stations.dedup();
    let p = foot.degree as usize;
    let on = |t: f64| {
        let k = super::prove::span_on(&foot.knots, p, foot.points.len(), [t, t]).unwrap();
        let [u, v, _] = super::prove::piece(&foot.knots, p, &foot.points, k, [t, t]).unwrap()[0];
        origin + du * u + dv * v
    };
    // The span that bends the most, and the way out across its chord.
    let bend = |w: &[f64]| {
        let (a, b, m) = (on(w[0]), on(w[1]), on(0.5 * (w[0] + w[1])));
        let across = v(0.0, 0.0, 1.0).cross(b - a).normalized().unwrap();
        let out = if across.dot(m - a) < 0.0 { across * -1.0 } else { across };
        (out.dot(m - a), out, out.dot(a))
    };
    let (sag, out, level) = stations.windows(2).map(bend).max_by(|x, y| x.0.total_cmp(&y.0)).unwrap();
    assert!(sag > 1e-3, "{sag} mm over {} spans", stations.len() - 1);
    assert!(stations.iter().all(|t| out.dot(on(*t)) <= level + 1e-9), "no station is farther out");
    // A patch of 1 mm to the parameter, facing as the plane did.
    let side = du.cross(dv).normalized().unwrap().cross(out);
    let (top, height) = (level + share * sag, corner(0).z);
    let at = |a: f64, b: f64| out * a + side * b + v(0.0, 0.0, height);
    let ([a0, a1], [b0, b1]) = ([top - 20.0, top], [-20.0, 20.0]);
    let form = NurbsSurfaceRecord {
        u_degree: 1,
        v_degree: 1,
        u_count: 2,
        v_count: 2,
        u_knots: vec![a0, a0, a1, a1],
        v_knots: vec![b0, b0, b1, b1],
        points: [at(a0, b0), at(a0, b1), at(a1, b0), at(a1, b1)].map(|p| [p.x, p.y, p.z]).to_vec(),
        weights: None,
    };
    d.supports[flat] = SupportRecord::Nurbs { kind, form, revolution: None, plane: None };
    let stated = |x: Vec3| [out.dot(x), side.dot(x), 0.0];
    d.seeds[flat] = if chords {
        let ends = [stations[0], stations[stations.len() - 1]];
        let knots = [&ends[..1], &stations, &ends[1..]].concat();
        NurbsCurveRecord { degree: 1, knots, points: stations.iter().map(|t| stated(on(*t))).collect(), ..foot }
    } else {
        let points = foot.points.iter().map(|q| stated(origin + du * q[0] + dv * q[1])).collect();
        NurbsCurveRecord { points, ..foot }
    };
    let put = redefined(&body, |to| *to = d.clone());
    (put, d, net)
}

#[test]
fn a_foot_that_leaves_its_support_between_two_sections_costs_the_round() {
    // As a reader is handed it: the definition beside its bare net.
    let taken = |d: &BlendDefinitionRecord, net: &Surface| {
        let mut record = super::loose::nothing(1e-6).brep;
        let NurbsSurfaceRecord { u_knots, v_knots, .. } = net_record(net);
        let domain = [ends_of(&u_knots), ends_of(&v_knots)];
        record.faces.push(solidcore_record::brep::Face { surface: net.clone(), nurbs: None, domain, loops: Vec::new() });
        let label = Surface::Blend { definition: Box::new(BlendDefinition::Procedural(Box::new(d.clone()))) };
        super::rebuild::give(&mut record, 0, label, false).unwrap()
    };
    // A free patch that ends half way from the stations to the foot between them. The feet stated
    // are on it, and those solved at the stations; the kernel takes the definition, for it carries
    // the patch on.
    let (body, d, net) = on_a_patch(SupportKindRecord::Free, 0.5, true);
    let given = to_neutral(&body).unwrap();
    let lost: Vec<&NotKept> = definitions(&given).collect();
    assert!(
        matches!(lost.as_slice(), [NotKept { reason: NotKeptReason::Other(why), .. }] if why.contains("not seen to stay on its supports")),
        "written: {lost:?}"
    );
    let said = taken(&d, &net);
    assert!(said.as_ref().is_err_and(|why| why.contains("not seen to stay on its supports")), "read: {said:?}");
    // The net builds the face.
    let (is, was) = (measure_mass(&from_neutral(&given).unwrap().body).unwrap(), measure_mass(&body).unwrap());
    close("on its net", is.volume, was.volume, 1.0 + was.area);

    // The same patch as far as the foot goes, and a plane that ends as the first did, with the
    // foot stated where it is: the writer makes it longer.
    for (what, kind, share, chords) in
        [("a patch as wide as the foot", SupportKindRecord::Free, 1.5, true), ("a plane", SupportKindRecord::Plane, 0.5, false)]
    {
        let (body, d, net) = on_a_patch(kind, share, chords);
        let given = to_neutral(&body).unwrap();
        assert_eq!(definitions(&given).count(), 0, "{what}: {:?}", given.not_kept);
        let back = from_neutral(&given).unwrap();
        written_again(what, &given, &back);
        if kind == SupportKindRecord::Free {
            assert_eq!(taken(&d, &net), Ok(()), "{what}");
        }
    }
}

/// A pipe of radius 5 along 10 and, turned by 60 degrees, 10 more, its walls nets that meet in the mitre, as scx
/// lofts it along a rail: the two seams are halves of one spline with the corner in its middle.
fn bent_pipe() -> NeutralBody {
    use model::{Boundary, Coedge, CurveCarrier, EdgeCarrier, FaceLoops, NurbsCurve, NurbsSurface, Pcurve, Sense, SurfaceCarrier};
    let (sin, cos) = (PI / 3.0).det_sin_cos();
    // The middle of each ring, and the way out across it.
    let rings = [
        ([0.0, 0.0, 0.0], [5.0, 0.0, 0.0]),
        ([0.0, 10.0, 0.0], [5.0, -5.0 * (PI / 6.0).det_tan(), 0.0]),
        ([10.0 * sin, 10.0 + 10.0 * cos, 0.0], [5.0 * cos, -5.0 * sin, 0.0]),
    ];
    let half = 0.5_f64.sqrt();
    let square = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [1.0, -1.0], [0.0, -1.0], [-1.0, -1.0], [-1.0, 0.0], [-1.0, 1.0], [0.0, 1.0]];
    let weights: Vec<f64> = (0..9).map(|k| if k % 2 == 1 { half } else { 1.0 }).collect();
    let round = vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0];
    let ring = |r: usize| -> Vec<[f64; 3]> {
        let (middle, out) = rings[r];
        square.iter().map(|[x, z]| [middle[0] + out[0] * x, middle[1] + out[1] * x, 5.0 * z]).collect()
    };
    let nets = [ring(0), ring(1), ring(2)];
    let mut m = to_neutral(&cube(1.0)).unwrap().model;
    let curve = |id: &str, net| model::Curve { id: id.into(), carrier: CurveCarrier::Nurbs(net) };
    m.curves = (0..3)
        .map(|r| {
            let net = NurbsCurve { degree: 2, knots: round.clone(), points: nets[r].clone(), weights: Some(weights.clone()), periodic: false };
            curve(&format!("ring{r}"), net)
        })
        .collect();
    let along = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0].map(|k: f64| {
        let (r, part) = if k < 3.0 { (0, k / 3.0) } else { (1, k / 3.0 - 1.0) };
        std::array::from_fn(|c| nets[r][0][c] + (nets[r + 1][0][c] - nets[r][0][c]) * part)
    });
    let knots = [vec![0.0; 4], vec![0.5; 3], vec![1.0; 4]].concat();
    m.curves.push(curve("seam", NurbsCurve { degree: 3, knots, points: along.to_vec(), weights: None, periodic: false }));
    m.vertices = (0..3).map(|r| model::Vertex { id: format!("v{r}"), point: nets[r][0], tolerance: None }).collect();
    let edge = |id: String, curve: String, interval, start: usize, end: usize| model::Edge {
        id,
        carrier: EdgeCarrier::Bounded { curve, interval },
        start: format!("v{start}"),
        end: format!("v{end}"),
        tolerance: None,
    };
    m.edges = (0..3).map(|r| edge(format!("ring{r}"), format!("ring{r}"), [0.0, 1.0], r, r)).collect();
    m.edges.extend((0..2).map(|w| edge(format!("seam{w}"), "seam".into(), [0.5 * w as f64, 0.5 * (w + 1) as f64], w, w + 1)));
    (m.surfaces, m.faces, m.loops, m.coedges) = Default::default();
    let mut face = |surface: SurfaceCarrier, uses: Vec<(String, Sense, Option<Pcurve>)>| {
        let (f, l) = (format!("f{}", m.faces.len()), format!("l{}", m.faces.len()));
        m.surfaces.push(model::Surface { id: f.clone(), carrier: surface });
        let first = m.coedges.len();
        m.coedges.extend(uses.into_iter().enumerate().map(|(k, (edge, sense, pcurve))| Coedge {
            id: format!("c{}", first + k),
            owner_loop: l.clone(),
            edge,
            sense,
            pcurve,
        }));
        let ring = m.coedges[first..].iter().map(|c| c.id.clone()).collect();
        m.loops.push(model::Loop { id: l.clone(), face: f.clone(), boundary: Boundary::Ring(ring) });
        let (shell, loops) = (m.shells[0].id.clone(), FaceLoops::Classified { outer: l, inner: Vec::new() });
        m.faces.push(model::Face { id: f.clone(), shell, surface: f, sense: Sense::Forward, loops, tolerance: None });
    };
    let on = |origin: [f64; 2], direction: [f64; 2]| Some(Pcurve::Line { origin, direction });
    for w in 0..2 {
        let (from, to) = (0.5 * w as f64, 0.5 * (w + 1) as f64);
        let wall = NurbsSurface {
            u_degree: 2,
            v_degree: 1,
            u_knots: round.clone(),
            v_knots: vec![from, from, to, to],
            points: nets[w].iter().zip(&nets[w + 1]).map(|(a, b)| vec![*a, *b]).collect(),
            weights: Some(weights.iter().map(|w| vec![*w; 2]).collect()),
            u_periodic: false,
            v_periodic: false,
        };
        let uses = vec![
            (format!("ring{w}"), Sense::Forward, on([0.0, from], [1.0, 0.0])),
            (format!("seam{w}"), Sense::Forward, on([1.0, 0.0], [0.0, 1.0])),
            (format!("ring{}", w + 1), Sense::Reversed, on([0.0, to], [1.0, 0.0])),
            (format!("seam{w}"), Sense::Reversed, on([0.0, 0.0], [0.0, 1.0])),
        ];
        face(SurfaceCarrier::Nurbs(wall), uses);
    }
    let cap = |origin, axis| SurfaceCarrier::Plane { frame: model::Frame { origin, axis, x: [0.0, 0.0, 1.0] } };
    face(cap(rings[0].0, [0.0, -1.0, 0.0]), vec![("ring0".into(), Sense::Reversed, None)]);
    face(cap(rings[2].0, [sin, cos, 0.0]), vec![("ring2".into(), Sense::Forward, None)]);
    m.shells[0].faces = m.faces.iter().map(|f| f.id.clone()).collect();
    let named = |ids: Vec<String>| (0..).zip(ids).collect();
    let (faces, edges) = (m.faces.iter().map(|f| f.id.clone()).collect(), m.edges.iter().map(|e| e.id.clone()).collect());
    NeutralBody { faces: named(faces), edges: named(edges), model: m, not_kept: Vec::new() }
}

/// A seam on half of a curve with a corner in its middle is that edge when it is read: the corner is at its end.
#[test]
fn a_seam_that_ends_at_its_curves_corner_is_the_same_edge_when_read() {
    let back = from_neutral(&bent_pipe()).unwrap();
    let mut read: Vec<u64> = back.edges.iter().map(|(from, _)| *from).collect();
    read.sort_unstable();
    assert_eq!(read, [0, 1, 2, 3, 4], "{:?}", back.not_kept);
    assert!(back.body.validity().is_empty(), "{:?}", back.body.validity());
    // Cut at the mitre and turned, the pipe is one cylinder along its middle.
    let (area, volume) = (2.0 * PI * 5.0 * 20.0 + 50.0 * PI, 25.0 * PI * 20.0);
    let mass = measure_mass(&back.body).unwrap();
    close("the pipe's area", mass.area, area, 1.0 + area);
    close("the pipe's volume", mass.volume, volume, 1.0 + area);
}
