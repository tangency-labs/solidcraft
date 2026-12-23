#![allow(clippy::unwrap_used, clippy::panic)]
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{FeatureKind, ProfileSel};
use solidcraft_geom::MeshGeom;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use crate::Session;

fn run(session: &mut Session, command: &str, params: Value) -> Value {
    session.execute(command, &params).unwrap_or_else(|error| panic!("{command}: {error}"))
}

#[test]
fn breaking_offset_preserves_downstream_material_history_and_source_independence() {
    for distance in [0.2, 1.4] {
        let (mut session, sketch, radius) = rounded_source();
        let offset = run(&mut session, "sketch.offset", json!({"curves":["l1"],"distance":distance,"side":[0,0]}));
        let association = offset["association"].as_str().unwrap().to_string();
        let curves = session.model.state().sketch(sketch).unwrap().sketch.offset_boundary(&association).unwrap();
        run(&mut session, "sketch.finish", json!({}));
        run(&mut session, "solid.extrude", json!({"sketch":sketch,"profiles":{"offset_boundaries":[association]},"distance":2,"operation":"new"}));
        let before_volume = session.world_state().unwrap().bodies.last().unwrap().mesh().measure().volume.abs();
        run(&mut session, "sketch.edit", json!({"sketch":sketch,"restore_marker":false}));
        let before = session.doc.to_json();
        let history = session.undo.len();
        run(&mut session, "sketch.offset.break", json!({"curve":association}));
        assert_eq!(session.undo.len(), history + 1);
        assert!(session.model.results.iter().all(|result| result.error.is_none()));
        assert!(
            matches!(&session.doc.features.last().unwrap().kind, FeatureKind::Extrude { profiles: ProfileSel::Curves { loops, .. }, .. } if loops == &vec![curves.clone()])
        );
        let frozen = session.doc.to_json();
        assert!((session.world_state().unwrap().bodies.last().unwrap().mesh().measure().volume.abs() - before_volume).abs() < 1e-6);
        run(&mut session, "edit.undo", json!({}));
        assert_eq!(session.doc.to_json(), before);
        run(&mut session, "edit.redo", json!({}));
        assert_eq!(session.doc.to_json(), frozen);
        run(&mut session, "parameters.change", json!({"name":radius,"expression":"2 mm"}));
        assert!(session.model.results.iter().all(|result| result.error.is_none()));
        assert!((session.world_state().unwrap().bodies.last().unwrap().mesh().measure().volume.abs() - before_volume).abs() < 1e-6);
        let reopened = crate::session_new(solidcraft_doc::Document::from_json(&session.doc.to_json()).unwrap());
        assert!(reopened.model.results.iter().all(|result| result.error.is_none()));
        assert!((reopened.world_state().unwrap().bodies.last().unwrap().mesh().measure().volume.abs() - before_volume).abs() < 1e-6);
    }
}

fn rounded_source() -> (Session, u64, String) {
    let mut session = crate::session();
    run(&mut session, "sketch.create", json!({"plane":"XY","name":"Rounded"}));
    let sketch = session.active_sketch.unwrap();
    run(&mut session, "sketch.rectangle.two_point", json!({"p0":[-38,-33],"p1":[38,33]}));
    let fillet = run(&mut session, "sketch.fillet", json!({"points":["l1.start","l1.end","l2.end","l3.end"],"radius":"1 mm"}));
    (session, sketch, fillet["param"].as_str().unwrap().to_string())
}

#[test]
fn inset_past_corner_radius_creates_a_real_boundary_and_saved_profile_identity() {
    let (mut session, sketch, _) = rounded_source();
    let offset = run(&mut session, "sketch.offset", json!({"curves":["l1"],"distance":1.4,"side":[0,0]}));
    assert_eq!(offset["curves"].as_array().unwrap().len(), 4);
    let state = session.model.state();
    let solved = state.sketch(sketch).unwrap();
    let record = solved.sketch.offsets.last().unwrap();
    let topology = record.topology.as_ref().unwrap();
    let association = topology.id.clone();
    assert_eq!(topology.roles.len(), 8);
    assert_eq!(topology.roles.iter().filter(|role| role.retired).count(), 4);
    assert_eq!(solved.sketch.offset_boundary(&association).unwrap(), record.outputs);
    assert!(topology.roles.iter().filter(|role| role.retired).all(|role| solved.sketch.curve_index(&role.output).is_none()));
    run(&mut session, "sketch.finish", json!({}));
    run(
        &mut session,
        "solid.extrude",
        json!({"sketch":sketch,"profiles":{"offset_boundaries":[association]},"distance":2,"operation":"new","name":"Inner"}),
    );
    let feature = session.doc.features.last().unwrap();
    assert!(matches!(&feature.kind, FeatureKind::Extrude { profiles: ProfileSel::OffsetBoundaries { associations }, .. } if associations.len() == 1));
    let check = |session: &Session| {
        assert!(session.model.results.iter().all(|result| result.error.is_none()));
        let state = session.world_state().unwrap();
        let body = state.bodies.last().unwrap();
        // The exact inward parallel set is a sharp 73.2 by 63.2 rectangle.
        let mesh = body.mesh();
        assert!((mesh.measure().volume.abs() - 73.2 * 63.2 * 2.0).abs() < 1e-6);
        assert!(mesh.contains(Vec3::new(36.5, 31.5, 1.0)));
        assert!(!mesh.contains(Vec3::new(36.7, 31.5, 1.0)));
        assert!(!mesh.contains(Vec3::new(36.5, 31.7, 1.0)));
    };
    check(&session);
    let saved = session.doc.to_json();
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    check(&reopened);
    assert_eq!(reopened.doc.to_json(), saved);
    let undo = session.undo.len();
    let redo = session.redo.len();
    for params in [
        json!({"profiles":{"offset_boundaries":[]}}),
        json!({"profiles":{"offset_boundaries":["missing"]}}),
        json!({"profiles":{"offset_boundaries":[association,association]}}),
        json!({"profiles":[[record.outputs[0],record.outputs[1],record.outputs[2]]]}),
    ] {
        let mut params = params;
        params["sketch"] = json!(sketch);
        params["distance"] = json!(1);
        assert!(session.execute("solid.extrude", &params).is_err());
        assert_eq!(session.doc.to_json(), saved);
        assert_eq!(session.undo.len(), undo);
        assert_eq!(session.redo.len(), redo);
    }
}

/// #10984: a dog bone whose round ends touch at a cusp on each side. Drawn 2 mm outside, the
/// outline meets in each notch outside the bone, where the two ends' copies cross before
/// their ends. One notch ran both copies on to their far crossing instead, a loop into the
/// bone, as both crossings are as far from the notch.
#[test]
fn an_outline_outside_a_dog_bone_meets_outside_both_notches() {
    let mut session = crate::session();
    run(&mut session, "sketch.create", json!({"plane":"XY","name":"Bone"}));
    let sketch = session.active_sketch.unwrap();
    run(&mut session, "sketch.line", json!({"points":[[-10,-10],[10,-10]]}));
    run(&mut session, "sketch.arc.center_point", json!({"center":[20,-10],"start":[10,-10],"end":[20,0]}));
    run(&mut session, "sketch.arc.center_point", json!({"center":[20,10],"start":[20,0],"end":[10,10]}));
    run(&mut session, "sketch.line", json!({"points":[[10,10],[-10,10]]}));
    run(&mut session, "sketch.arc.center_point", json!({"center":[-20,10],"start":[-10,10],"end":[-20,0]}));
    run(&mut session, "sketch.arc.center_point", json!({"center":[-20,-10],"start":[-20,0],"end":[-10,-10]}));
    run(&mut session, "sketch.offset", json!({"curves":["l1"],"distance":2,"side":[0,-40]}));
    let state = session.model.state();
    let sk = &state.sketch(sketch).unwrap().sketch;
    let record = sk.offsets.last().unwrap();
    assert_eq!(record.outputs.len(), 6);
    let mut notches: Vec<f64> = Vec::new();
    for id in &record.outputs {
        let curve = &sk.curves[sk.curve_index(id).unwrap()];
        let (a, b) = match curve.kind {
            solidcraft_sketch::CurveKind::Line { a, b } | solidcraft_sketch::CurveKind::Arc { a, b, .. } => (a, b),
            _ => panic!("{id} is no line or arc"),
        };
        for p in [sk.points[a].pos, sk.points[b].pos] {
            if p.y.abs() < 1e-6 {
                notches.push(p.x);
            }
        }
    }
    notches.sort_by(f64::total_cmp);
    // The copies have radius 12 about centres 20 apart: they cross 12² − 10² = 44, √44 off
    // the notch's line, outside it: x = ±(20 + √44).
    let outside = 20.0 + 44f64.sqrt();
    assert_eq!(notches.len(), 4, "{notches:?}");
    assert!(notches.iter().zip([-outside, -outside, outside, outside]).all(|(x, want)| (x - want).abs() < 1e-6), "{notches:?}");
}

/// #8107: the same dog bone drawn 2 mm inside. The ends' copies shrink away from each other at
/// each notch and no longer meet; the outline closes round the notch with an arc of the offset
/// distance about the point where the ends touch, inside the bone.
#[test]
fn an_outline_inside_a_dog_bone_rounds_each_notch() {
    use solidcraft_geom::prelude::*;
    let mut session = crate::session();
    run(&mut session, "sketch.create", json!({"plane":"XY","name":"Bone"}));
    let sketch = session.active_sketch.unwrap();
    run(&mut session, "sketch.line", json!({"points":[[-10,-10],[10,-10]]}));
    run(&mut session, "sketch.arc.center_point", json!({"center":[20,-10],"start":[10,-10],"end":[20,0]}));
    run(&mut session, "sketch.arc.center_point", json!({"center":[20,10],"start":[20,0],"end":[10,10]}));
    run(&mut session, "sketch.line", json!({"points":[[10,10],[-10,10]]}));
    run(&mut session, "sketch.arc.center_point", json!({"center":[-20,10],"start":[-10,10],"end":[-20,0]}));
    run(&mut session, "sketch.arc.center_point", json!({"center":[-20,-10],"start":[-20,0],"end":[-10,-10]}));
    run(&mut session, "sketch.offset", json!({"curves":["l1"],"distance":2,"side":[0,0]}));
    let check = |session: &Session| {
        let state = session.model.state();
        let sk = &state.sketch(sketch).unwrap().sketch;
        let record = sk.offsets.last().unwrap();
        assert_eq!(record.outputs.len(), 8, "six copies and a round at each notch");
        let mut ends: Vec<solidcraft_kernel::api::record::Vec2> = Vec::new();
        let mut rounds = Vec::new();
        for id in &record.outputs {
            match sk.curves[sk.curve_index(id).unwrap()].kind {
                solidcraft_sketch::CurveKind::Line { a, b } => ends.extend([sk.points[a].pos, sk.points[b].pos]),
                solidcraft_sketch::CurveKind::Arc { c, a, b } => {
                    let (c, a, b) = (sk.points[c].pos, sk.points[a].pos, sk.points[b].pos);
                    ends.extend([a, b]);
                    if c.y.abs() < 1e-9 {
                        let start = (a - c).angle();
                        let sweep = ((b - c).angle() - start).rem_euclid(std::f64::consts::TAU);
                        let middle = c + solidcraft_kernel::api::record::Vec2::from_angle(start + sweep * 0.5) * c.dist(a);
                        rounds.push((c.x, c.dist(a), c.dist(b), middle));
                    }
                }
                _ => panic!("{id} is no line or arc"),
            }
        }
        // A closed outline: every end is shared by exactly two curves.
        assert!(ends.iter().all(|p| ends.iter().filter(|q| q.dist(*p) < 1e-9).count() == 2), "{ends:?}");
        rounds.sort_by(|x, y| x.0.total_cmp(&y.0));
        assert_eq!(rounds.len(), 2, "{rounds:?}");
        for ((x, ra, rb, middle), notch) in rounds.into_iter().zip([-20.0, 20.0]) {
            assert!((x - notch).abs() < 1e-9 && (ra - 2.0).abs() < 1e-9 && (rb - 2.0).abs() < 1e-9, "{x} {ra} {rb}");
            // Half a circle into the bone, not out into the notch.
            assert!(middle.dist(solidcraft_kernel::api::record::Vec2::new(notch - 2.0f64.copysign(notch), 0.0)) < 1e-9, "{middle:?}");
        }
    };
    check(&session);
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&session.doc.to_json()).unwrap());
    check(&reopened);
}

/// A curve drawn from a corner of an offset of lines and arcs gets a point of its own there,
/// coincident with the corner, which stays the offset's alone (#24687).
#[test]
fn drawing_from_an_offset_corner_keeps_the_offset_and_follows_it() {
    let (mut session, sketch, _) = rounded_source();
    let offset = run(&mut session, "sketch.offset", json!({"curves":["l1"],"distance":"3 mm","side":[0,-50]}));
    let first = offset["curves"][0].as_str().unwrap().to_string();
    let param = offset["param"].as_str().unwrap().to_string();
    let corner = |session: &Session| {
        let state = session.model.state();
        let sk = &state.sketch(sketch).unwrap().sketch;
        let (solidcraft_sketch::CurveKind::Line { b, .. } | solidcraft_sketch::CurveKind::Arc { b, .. }) =
            sk.curves[sk.curve_index(&first).unwrap()].kind
        else {
            panic!("a line or an arc")
        };
        (b, sk.points[b].id.clone(), sk.points[b].pos)
    };
    let (_, id, at) = corner(&session);
    let curve_ids = |session: &Session| session.model.state().sketch(sketch).unwrap().sketch.curves.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let before = curve_ids(&session);
    let line = run(&mut session, "sketch.line", json!({"points":[format!("{first}.end"),[60,-60]]}))["curves"][0].as_str().unwrap().to_string();
    // By the point's id, as a centre too, and as a second curve at the same corner.
    run(&mut session, "sketch.circle.center", json!({"center":id,"radius":2}));
    run(&mut session, "sketch.line", json!({"points":[[60,-70],id],"connect":false}));
    // The commands that do not connect the points they add.
    run(&mut session, "sketch.spline.fit_point", json!({"points":[id,[70,-60],[80,-75]]}));
    run(&mut session, "sketch.spline.control_point", json!({"points":[id,[50,-80],[60,-90],[75,-90]]}));
    run(&mut session, "sketch.conic", json!({"start":id,"end":[90,-60],"apex":[70,-40]}));
    run(&mut session, "sketch.arc.tangent", json!({"start":id,"end":[-20,-60]}));
    let other = format!("{}.start", offset["curves"][2].as_str().unwrap());
    run(&mut session, "sketch.blend_curve", json!({"a":id,"b":other}));
    run(&mut session, "sketch.construction_line", json!({"at":id,"through":[100,-90]}));
    run(&mut session, "sketch.construction_line.horizontal", json!({"at":id}));
    let drawn: Vec<String> = curve_ids(&session).into_iter().filter(|id| !before.contains(id)).collect();
    assert!(drawn.len() >= 10 && drawn.contains(&line), "{drawn:?}");
    run(&mut session, "sketch.finish", json!({}));
    run(&mut session, "sketch.edit", json!({"sketch":sketch}));
    run(&mut session, "sketch.line", json!({"points":[[80,80],[90,90]]}));
    let tied = |session: &Session| {
        let (n, _, at) = corner(session);
        let state = session.model.state();
        let sk = &state.sketch(sketch).unwrap().sketch;
        sk.validate_offset_topologies().unwrap();
        // The points coincident with the corner are at it, and every curve drawn there has one.
        let own: Vec<usize> = sk
            .constraints
            .iter()
            .filter_map(|c| match c.kind {
                solidcraft_sketch::ConstraintKind::Coincident { p, q } if p == n => Some(q),
                solidcraft_sketch::ConstraintKind::Coincident { p, q } if q == n => Some(p),
                _ => None,
            })
            .collect();
        for &q in &own {
            assert!(sk.points[q].pos.dist(at) < 1e-7, "{:?} is not at the corner {at:?}", sk.points[q].pos);
        }
        for id in &drawn {
            let curve = &sk.curves[sk.curve_index(id).unwrap()];
            assert!(own.iter().any(|&q| curve.kind.uses(q)), "{id} ({:?}) does not follow the corner", curve.kind);
        }
        assert!(sk.curves.iter().filter(|c| c.kind.uses(n)).all(|c| offset["curves"].as_array().unwrap().iter().any(|id| id == c.id.as_str())));
    };
    tied(&session);
    run(&mut session, "parameters.change", json!({"name":param,"expression":"5 mm"}));
    assert!(corner(&session).2.dist(at) > 1.0, "the offset moved");
    tied(&session);
}

/// A 60 x 40 outline with 3 mm corners, the first corner's centre `e` mm off in x and y (its ends
/// exact), in the active sketch, whose number it returns too. The centre moves along the ends'
/// bisector, the only way both ends stay on the arc: inward the corner flattens, outward (e < 0) it
/// bulges.
fn inexact_outline(e: f64) -> (Session, u64) {
    use solidcraft_kernel::api::record::Vec2;
    use std::f64::consts::FRAC_1_SQRT_2;
    let mut session = crate::session();
    run(&mut session, "sketch.create", json!({"plane":"XY","name":"Board"}));
    let sketch = session.active_sketch.unwrap();
    let centre = Vec2::new(57.0 - e, 3.0 + e);
    let middle = centre + Vec2::new(FRAC_1_SQRT_2, -FRAC_1_SQRT_2) * centre.dist(Vec2::new(57.0, 0.0));
    let c = 3.0 * (1.0 - FRAC_1_SQRT_2);
    run(&mut session, "sketch.line", json!({"points":[[3,0],[57,0]],"closed":false}));
    run(&mut session, "sketch.arc.three_point", json!({"start":[57,0],"through":[middle.x,middle.y],"end":[60,3]}));
    run(&mut session, "sketch.line", json!({"points":[[60,3],[60,37]],"closed":false}));
    run(&mut session, "sketch.arc.three_point", json!({"start":[60,37],"through":[60.0 - c,40.0 - c],"end":[57,40]}));
    run(&mut session, "sketch.line", json!({"points":[[57,40],[3,40]],"closed":false}));
    run(&mut session, "sketch.arc.three_point", json!({"start":[3,40],"through":[c,40.0 - c],"end":[0,37]}));
    run(&mut session, "sketch.line", json!({"points":[[0,37],[0,3]],"closed":false}));
    run(&mut session, "sketch.arc.three_point", json!({"start":[0,3],"through":[c,c],"end":[3,0]}));
    {
        let state = session.model.state();
        let sk = &state.sketch(sketch).unwrap().sketch;
        let solidcraft_sketch::CurveKind::Arc { c, .. } = sk.curves[sk.curve_index("a1").unwrap()].kind else { panic!("a1 is an arc") };
        assert!(sk.points[c].pos.dist(centre) < 1e-9, "the corner keeps its error of {e}");
    }
    (session, sketch)
}

/// #37972: joints off by less than a millionth of a radian could refuse the offset, while smaller
/// and larger errors built.
#[test]
fn a_rounded_outline_with_an_inexact_corner_offsets_at_every_error() {
    use std::f64::consts::{FRAC_PI_2, PI};
    for e in [0.0, 1e-8, 5e-7, 1.26e-6, 2.9e-6, 1e-4, -1e-8, -5e-7, -1.26e-6, -2.9e-6, -1e-4] {
        let (mut session, sketch) = inexact_outline(e);
        // Negative distances are inward. 3 mm inward the corners have no radius left: only the exact
        // outline is offset there, to a sharp rectangle, and the others stop at 2.5 mm.
        let inward = if e == 0.0 { -3.0 } else { -2.5 };
        for out in [0.05, 0.3, 3.0, -0.05, -0.3, inward] {
            let what = format!("centre off by {e}, {out} mm out");
            let side = if out > 0.0 { [30, -50] } else { [30, 20] };
            let distance = f64::abs(out);
            let params = json!({"curves":["l1"],"distance":distance,"side":side});
            session.execute("sketch.offset", &params).unwrap_or_else(|error| panic!("{what}: {error}"));
            let state = session.model.state();
            let mut sk = state.sketch(sketch).unwrap().sketch.clone();
            let outputs = sk.offsets.last().unwrap().outputs.clone();
            assert_eq!(outputs.len(), if out == -3.0 { 4 } else { 8 }, "{what}");
            // The straight sides lie `out` outside the source's: x = 0 and 60, y = 0 and 40.
            let mut lines = 0;
            for id in &outputs {
                let solidcraft_sketch::CurveKind::Line { a, b } = sk.curves[sk.curve_index(id).unwrap()].kind else { continue };
                let (a, b) = (sk.points[a].pos, sk.points[b].pos);
                let level = (a.y - b.y).abs() < (a.x - b.x).abs();
                for (at, far) in if level { [(a.y, 40.0), (b.y, 40.0)] } else { [(a.x, 60.0), (b.x, 60.0)] } {
                    assert!((at + out).abs().min((at - far - out).abs()) < 1e-9, "{what}: {id} runs from {a:?} to {b:?}");
                }
                lines += 1;
            }
            assert_eq!(lines, 4, "{what}");
            // A rectangle less its four corners. The error moves one corner by at most sqrt(2) e and
            // its radius by e, less than 2.5 e together, along a quarter circle.
            let r = 3.0 + out;
            let expected = (60.0 + 2.0 * out) * (40.0 + 2.0 * out) - (4.0 - PI) * r * r;
            let tolerance = 2.5 * f64::abs(e) * r * FRAC_PI_2 + 1e-8;
            sk.constraints.clear();
            sk.offsets.clear();
            sk.curves.retain(|curve| outputs.contains(&curve.id));
            let profiles = solidcraft_sketch::find_profiles(&sk);
            assert_eq!(profiles.len(), 1, "{what}");
            assert!((profiles[0].area - expected).abs() < tolerance, "{what}: area {}, not {expected}", profiles[0].area);
        }
        let reopened = crate::session_new(solidcraft_doc::Document::from_json(&session.doc.to_json()).unwrap());
        assert!(reopened.model.results.iter().all(|result| result.error.is_none()), "centre off by {e}");
    }
}

/// #37972: at 0.05 mm the exact offset takes the inexact outline, at 0.3 mm and more the ordinary
/// one does. A line drawn from a corner of the ordinary one shares the corner's point, so it stays
/// ordinary at every distance, and the line follows it.
#[test]
fn a_line_from_a_corner_of_an_inexact_outlines_offset_follows_every_distance() {
    let (mut session, sketch) = inexact_outline(1.26e-6);
    let offset = run(&mut session, "sketch.offset", json!({"curves":["l1"],"distance":"0.3 mm","side":[30,-50]}));
    let param = offset["param"].as_str().unwrap().to_string();
    // The offset's curve below the source's y = 0, from x = 3 to 57.
    let below = |session: &Session, out: f64| {
        let state = session.model.state();
        let sk = &state.sketch(sketch).unwrap().sketch;
        let ends = |id: &String| match sk.curves[sk.curve_index(id).unwrap()].kind {
            solidcraft_sketch::CurveKind::Line { a, b } => Some((sk.points[a].pos, sk.points[b].pos)),
            _ => None,
        };
        let found = sk.offsets[0].outputs.iter().find(|id| ends(id).is_some_and(|(a, b)| (a.y + out).abs() < 1e-9 && (b.y + out).abs() < 1e-9));
        let id = found.unwrap_or_else(|| panic!("no side {out} mm below the outline")).clone();
        let (a, b) = ends(&id).unwrap();
        (id, if a.x > b.x { ("start", a) } else { ("end", b) })
    };
    let (side, (end, _)) = below(&session, 0.3);
    let line = run(&mut session, "sketch.line", json!({"points":[format!("{side}.{end}"),[70,-60]]}))["curves"][0].as_str().unwrap().to_string();
    for out in [0.05, 3.0, 0.3, 0.05] {
        session
            .execute("parameters.change", &json!({"name":param,"expression":format!("{out} mm")}))
            .unwrap_or_else(|error| panic!("{out} mm: {error}"));
        let (id, (_, corner)) = below(&session, out);
        assert_eq!(id, side, "{out} mm");
        let state = session.model.state();
        let sk = &state.sketch(sketch).unwrap().sketch;
        sk.validate_offset_topologies().unwrap();
        let solidcraft_sketch::CurveKind::Line { a, .. } = sk.curves[sk.curve_index(&line).unwrap()].kind else { panic!("a line") };
        assert!(sk.points[a].pos.dist(corner) < 1e-7, "{out} mm: the line starts at {:?}, not {corner:?}", sk.points[a].pos);
    }
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&session.doc.to_json()).unwrap());
    assert!(reopened.model.results.iter().all(|result| result.error.is_none()));
}
