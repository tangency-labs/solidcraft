use crate::{Document, ModelBody, ModelState, PlaneRef};
use cad_geom::det::DetMath;
use cad_values::{Plane, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{LinkGeom, LinkKind, LinkSource, Sketch};
use std::collections::BTreeMap;
use std::sync::Arc;

#[test]
fn tilted_spline_projection_keeps_one_exact_curve() {
    use cad_values::{Seg2, Vec2};
    use solidcraft_sketch::{CurveKind, LinkGeom, Nurbs};

    let from = Plane::XY.offset(9.);
    let to = Plane::new(Vec3::new(-2., 3., 1.), Vec3::new(0.8, 0., 0.6), Vec3::Y).unwrap();
    for (control, periodic, rational) in [(false, false, false), (false, true, false), (true, false, false), (true, false, true), (true, true, false)]
    {
        let mut sketch = Sketch::default();
        let mut points: Vec<Vec2> = [[0., 0.], [5., 18.], [25., -5.], [40., 9.], [50., 1.]].into_iter().map(|[x, y]| Vec2::new(x, y)).collect();
        if periodic && !control {
            points.push(points[0]);
        }
        let pts = points.iter().map(|p| sketch.add_point(*p, None).unwrap()).collect();
        let nurbs = rational.then(|| Nurbs { knots: vec![0., 0., 0., 0., 0.3, 1., 1., 1., 1.], weights: vec![1., 0.8, 1.4, 0.9, 1.] });
        let fit_spans = (!control).then(|| solidcraft_sketch::fit_beziers_mode(&points, periodic).unwrap());
        let chords: Vec<_> = points.windows(2).map(|p| p[0].dist(p[1]).max(1e-9)).collect();
        let total: f64 = chords.iter().sum();
        let expected: Vec<Vec2> = (0..=128)
            .map(|i| {
                let t = f64::from(i) / 128.;
                if let Some(spans) = &fit_spans {
                    // Compact knots follow source chord parameter, while the open sketch's
                    // public t advances uniformly per span. Compare the same geometric point.
                    let mut u = t * total;
                    let mut span = 0;
                    while span + 1 < spans.len() && u > chords[span] {
                        u -= chords[span];
                        span += 1;
                    }
                    let [p0, p1, p2, p3] = spans[span];
                    Seg2::Cubic { p0, p1, p2, p3 }.point_at((u / chords[span]).clamp(0., 1.))
                } else {
                    solidcraft_sketch::spline_point_mode(&points, control, 3, periodic, nurbs.as_ref(), t)
                }
            })
            .map(|p| to.to_local(from.to_world(p)))
            .collect();
        sketch.add_curve(CurveKind::Spline { pts, control, degree: 3, periodic, nurbs, handles: Vec::new() }, Some("source")).unwrap();
        let report = solidcraft_sketch::solve(&mut sketch);
        let mut state = ModelState::default();
        state.sketches.push(Arc::new(crate::eval::SolvedSketch {
            guessed_side_names: false,
            feature: 1,
            name: "Source".into(),
            plane: from,
            sketch,
            report,
            profiles: Vec::new(),
            profiles_3d: Vec::new(),
            ends: Default::default(),
        }));
        let resolved = crate::project::resolve(
            &Document::default(),
            &BTreeMap::new(),
            &state,
            &to,
            LinkKind::Project,
            &LinkSource::SketchCurve { sketch: 1, curve: "source".into() },
        )
        .unwrap();
        assert!(matches!(resolved.geom.as_slice(), [LinkGeom::Spline { .. }]), "projected spline must stay one spline: {:?}", resolved.geom);
        let mut projected = Sketch::default();
        let link = projected.add_link(LinkKind::Project, resolved.source, &resolved.geom).unwrap();
        let ci = projected.link_curves(&link)[0];
        assert!(projected.reverse_spline(ci).is_err(), "linked curves follow their source");
        projected.break_link(&link).unwrap();
        let directions: &[bool] = if control && periodic { &[false] } else { &[false, true, false] };
        for &reversed in directions {
            if reversed {
                projected.reverse_spline(ci).unwrap();
            }
            let CurveKind::Spline { pts, control: projected_control, degree, periodic, nurbs, .. } = &projected.curves[ci].kind else {
                panic!("projection is not a spline")
            };
            let points: Vec<Vec2> = pts.iter().map(|p| projected.point(*p).unwrap()).collect();
            for (i, expected) in expected.iter().enumerate() {
                let t = i as f64 / 128.;
                let actual = solidcraft_sketch::spline_point_mode(
                    &points,
                    *projected_control,
                    *degree,
                    *periodic,
                    nurbs.as_ref(),
                    if reversed { 1. - t } else { t },
                );
                assert!(
                    actual.dist(*expected) < 1e-8,
                    "control={control}, periodic={periodic}, rational={rational}, reversed={reversed}, t={t}, actual={actual:?}, expected={expected:?}"
                );
            }
            if reversed {
                projected.reverse_spline(ci).unwrap();
            }
        }
    }
}

#[test]
fn edge_on_closed_control_spline_projects_to_its_true_extent() {
    use solidcraft_sketch::{CurveKind, LinkGeom};

    let from = Plane::XY;
    let to = Plane::XZ;
    let mut sketch = Sketch::default();
    let points: Vec<Vec2> =
        [[20., 0.], [14., 9.], [-3., 12.], [-20., 0.], [-14., -9.], [3., -12.]].into_iter().map(|[x, y]| Vec2::new(x, y)).collect();
    let pts = points.iter().map(|p| sketch.add_point(*p, None).unwrap()).collect();
    let ci = sketch
        .add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: true, nurbs: None, handles: Vec::new() }, Some("source"))
        .unwrap();
    let poly = sketch.polyline(ci);
    let min_x = poly.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let max_x = poly.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
    let report = solidcraft_sketch::solve(&mut sketch);
    let mut state = ModelState::default();
    state.sketches.push(Arc::new(crate::eval::SolvedSketch {
        feature: 1,
        name: "Source".into(),
        plane: from,
        sketch,
        report,
        profiles: Vec::new(),
        profiles_3d: Vec::new(),
        ends: Default::default(),
        guessed_side_names: false,
    }));
    let resolved = crate::project::resolve(
        &Document::default(),
        &BTreeMap::new(),
        &state,
        &to,
        LinkKind::Project,
        &LinkSource::SketchCurve { sketch: 1, curve: "source".into() },
    )
    .unwrap();
    let [LinkGeom::Line(a, b)] = resolved.geom.as_slice() else {
        panic!("edge-on closed control spline should project to one line: {:?}", resolved.geom);
    };
    assert!(a.y.abs() < 1e-9 && b.y.abs() < 1e-9, "line lies on z = 0: {a:?} -> {b:?}");
    let lo = a.x.min(b.x);
    let hi = a.x.max(b.x);
    assert!((lo - min_x).abs() < 1e-2 && (hi - max_x).abs() < 1e-2, "extent [{lo}, {hi}] should match curve [{min_x}, {max_x}]");
    assert!(lo > -19.5 && hi < 19.5, "true curve extent stays strictly inside control polygon [-20, 20]: [{lo}, {hi}]");
}

#[test]
fn projecting_a_fit_spline_keeps_edited_tangent_handles_on_parallel_and_tilted_planes() {
    use solidcraft_sketch::{CurveKind, LinkGeom};

    let from = Plane::XY.offset(9.);
    let tilted = Plane::new(Vec3::new(-2., 3., 1.), Vec3::new(0.8, 0., 0.6), Vec3::Y).unwrap();
    for periodic in [false, true] {
        let mut sketch = Sketch::default();
        let mut points = vec![Vec2::new(0., 0.), Vec2::new(8., 13.), Vec2::new(20., -2.)];
        if periodic {
            points.push(points[0]);
        }
        let pts = points.iter().map(|p| sketch.add_point(*p, None).unwrap()).collect();
        let curve = sketch
            .add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic, nurbs: None, handles: Vec::new() }, Some("source"))
            .unwrap();
        sketch.add_spline_handles(curve).unwrap();
        let CurveKind::Spline { handles, .. } = &sketch.curves[curve].kind else { panic!("not a spline") };
        let handle = handles[1];
        sketch.points[handle].pos += Vec2::new(3., -2.);
        for reversed in [false, true] {
            let mut source = sketch.clone();
            if reversed {
                source.reverse_spline(curve).unwrap();
            }
            let report = solidcraft_sketch::solve(&mut source);
            let CurveKind::Spline { pts, handles, .. } = &source.curves[curve].kind else { panic!("not a spline") };
            let points: Vec<_> = pts.iter().map(|p| source.point(*p).unwrap()).collect();
            let handles: Vec<_> = handles.iter().map(|p| source.point(*p).unwrap()).collect();
            let expected = solidcraft_sketch::fit_beziers_with_handles(&points, &handles, periodic).unwrap();
            let mut state = ModelState::default();
            state.sketches.push(Arc::new(crate::eval::SolvedSketch {
                guessed_side_names: false,
                feature: 1,
                name: "Source".into(),
                plane: from,
                sketch: source,
                report,
                profiles: Vec::new(),
                profiles_3d: Vec::new(),
                ends: Default::default(),
            }));
            for to in [Plane::XY, tilted] {
                let resolved = crate::project::resolve(
                    &Document::default(),
                    &BTreeMap::new(),
                    &state,
                    &to,
                    LinkKind::Project,
                    &LinkSource::SketchCurve { sketch: 1, curve: "source".into() },
                )
                .unwrap();
                assert_eq!(resolved.geom.len(), expected.len(), "one exact curve per handled span");
                for (actual, span) in resolved.geom.iter().zip(&expected) {
                    let LinkGeom::Spline { pts, control: true, degree: 3, .. } = actual else { panic!("not an exact cubic: {actual:?}") };
                    assert_eq!(pts.len(), 4);
                    for (actual, point) in pts.iter().zip(span) {
                        let expected = to.to_local(from.to_world(*point));
                        assert!(actual.dist(expected) < 1e-10, "periodic={periodic}, reversed={reversed}: {actual:?} != {expected:?}");
                    }
                }
            }
        }
    }
}

fn named_box(name: &str, width: f64, height: f64) -> ModelBody {
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(width, width, height)).unwrap();
    let mut names = vec!["unrelated".to_string(); body.faces(0.01).unwrap().len()];
    let top = body.faces(0.01).unwrap().into_iter().find(|face| face.plane_normal.is_some_and(|normal| normal.z > 0.99)).unwrap().index;
    names[top] = "shared:top".into();
    let mut result = ModelBody::new(name.into(), body, 1);
    result.names = crate::naming::NameCell::known(Arc::new(names));
    result
}

/// `error` fails a sketch for one projection, the one kept by `name`, without printing the name.
fn lost_one(error: &crate::DocError, name: &str) -> bool {
    matches!(error, crate::DocError::LostProjections { links, .. } if links.len() == 1 && links[0].name == name) && !error.to_string().contains(name)
}

/// Five faces projected from `Source`, which goes: the sketch fails once, naming every projection
/// by its source and curves and counting them, never by the faces' persistent names. Each link is
/// marked lost and keeps its curves, and the message reads back as the sketch's.
#[test]
fn a_sketch_whose_projected_faces_are_gone_names_each_projection_as_the_user_sees_it() {
    let doc = Document::default();
    let mut initial = ModelState::default();
    initial.bodies.push(named_box("Source", 20., 10.));
    let plane = Plane::XY.offset(20.);
    let source = LinkSource::Face { body: "Source".into(), at: Vec3::new(1., 1., 10.) };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &initial, &plane, LinkKind::Project, &source).unwrap();
    let mut sketch = Sketch::default();
    for _ in 0..5 {
        sketch.add_link(LinkKind::Project, source.clone(), &resolved.geom).unwrap();
    }
    for link in &mut sketch.links {
        link.face_name = Some("shared:top".into());
    }
    let saved = sketch.clone();
    let error = crate::project::refresh_links(&doc, &BTreeMap::new(), &ModelState::default(), &plane, &mut sketch).unwrap_err().in_feature("Outline");
    let crate::DocError::LostProjections { links, .. } = &error else { panic!("{error}") };
    let ids: Vec<&str> = links.iter().map(|l| l.link.as_str()).collect();
    assert_eq!(ids, saved.links.iter().map(|l| l.id.as_str()).collect::<Vec<_>>());
    let first = &links[0];
    assert_eq!(first.what, "projected face of Source");
    assert_eq!(first.curves, saved.link_curves(&first.link).iter().map(|&c| saved.curves[c].id.clone()).collect::<Vec<_>>());
    assert_eq!(first.curves.len(), 4, "the face's four edges");
    assert!(sketch.links.iter().all(|l| !l.lost), "the failing refresh marks nothing in the sketch it was given");
    assert_eq!(sketch.curves, saved.curves);
    let text = error.to_string();
    assert!(!text.contains("shared:top"), "{text}");
    assert!(text.starts_with("Outline: 5 projected references are lost: projected face of Source (curves l1, l2, l3, l4), "), "{text}");
    assert!(text.ends_with(" and 2 more; delete each projection or project it again"), "{text}");
    let read = crate::lost_projection_parts(&text).unwrap();
    assert_eq!((read.feature, read.count, read.more), ("Outline", 5, 2));
    assert!(read.listed.starts_with("projected face of Source (curves l1, l2, l3, l4)") && !read.listed.ends_with("more"), "{}", read.listed);
    assert_eq!(crate::reselect_parts(&text), None);

    let one = crate::DocError::LostProjections { feature: String::new(), links: vec![first.clone()] }.in_feature("Outline").to_string();
    assert_eq!(one, "Outline: projected face of Source (curves l1, l2, l3, l4) is lost; delete the projection or project it again");
    let listed = "projected face of Source (curves l1, l2, l3, l4)";
    assert_eq!(crate::lost_projection_parts(&one), Some(crate::LostProjectionsText { feature: "Outline", count: 1, listed, more: 0 }));
    // Read back by its own wording: a sketch name holding ": " or a projection's kind, and the
    // error of a feature built from the sketch, which puts its own words in front.
    for feature in [
        "Base: top",
        "sketch `Base: top` failed: Base: top",
        "Base: projected top",
        "Sketch3: included rim",
        "sketch `projected outline` failed: projected outline",
    ] {
        let renamed = error.clone().to_string().replacen("Outline", feature, 1);
        let read = crate::lost_projection_parts(&renamed).unwrap();
        assert_eq!((read.feature, read.count, read.more), (feature, 5, 2), "{renamed}");
        let one = one.replacen("Outline", feature, 1);
        assert_eq!(crate::lost_projection_parts(&one), Some(crate::LostProjectionsText { feature, count: 1, listed, more: 0 }), "{one}");
    }
}

/// A projection the design was saved with as lost already keeps the outline it was saved with, and
/// says so: the features after the sketch were built from it, and all failed when the design was
/// opened (#11675, #11645, #11781). Found again, it follows its face and is lost no more; one that
/// is lost only now still fails the sketch.
#[test]
fn a_projection_saved_as_lost_keeps_its_outline() {
    let doc = Document::default();
    let mut initial = ModelState::default();
    initial.bodies.push(named_box("Source", 20., 10.));
    let plane = Plane::XY.offset(20.);
    let source = LinkSource::Face { body: "Source".into(), at: Vec3::new(1., 1., 10.) };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &initial, &plane, LinkKind::Project, &source).unwrap();
    let mut sketch = Sketch::default();
    for _ in 0..2 {
        sketch.add_link(LinkKind::Project, source.clone(), &resolved.geom).unwrap();
    }
    for link in &mut sketch.links {
        link.face_name = Some("shared:top".into());
        link.lost = true;
    }
    let saved = sketch.clone();
    let gone = ModelState::default();

    let warnings = crate::project::refresh_links(&doc, &BTreeMap::new(), &gone, &plane, &mut sketch).unwrap();
    assert_eq!(sketch, saved, "still lost, with the same geometry");
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert_eq!(warnings[0], "projected face of Source (curves l1, l2, l3, l4) was lost already when the design was saved; last geometry retained");

    // Its face is there again.
    let mut found = saved.clone();
    let warnings = crate::project::refresh_links(&doc, &BTreeMap::new(), &initial, &plane, &mut found).unwrap();
    assert!(warnings.is_empty() && found.links.iter().all(|l| !l.lost), "{warnings:?}");
    assert_eq!(found.curves, saved.curves);

    // Only the second one was lost when it was saved.
    let mut one = saved.clone();
    one.links[0].lost = false;
    let error = crate::project::refresh_links(&doc, &BTreeMap::new(), &gone, &plane, &mut one).unwrap_err();
    assert!(lost_one(&error, "shared:top"), "{error}");
}

/// The face of a projection saved as lost is found again with another outline: a feature whose
/// profile is picked by the saved curves keeps them, as they would be gone (#9011). A sketch no
/// feature picks curves of follows the face, and so does a projection that wasn't saved as lost.
#[test]
fn a_projection_saved_as_lost_keeps_the_curves_a_profile_is_picked_by() {
    let plane = Plane::XY.offset(20.);
    let source = LinkSource::Face { body: "Source".into(), at: Vec3::new(1., 1., 10.) };
    let mut square = ModelState::default();
    square.bodies.push(named_box("Source", 20., 10.));
    let body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 9., 10.).unwrap();
    let faces = body.faces(0.01).unwrap();
    let mut names = vec!["unrelated".to_string(); faces.len()];
    names[faces.iter().find(|face| face.plane_normal.is_some_and(|normal| normal.z > 0.99)).unwrap().index] = "shared:top".into();
    let mut round_body = ModelBody::new("Source".into(), body, 1);
    round_body.names = crate::naming::NameCell::known(Arc::new(names));
    let mut round = ModelState::default();
    round.bodies.push(round_body);

    let outline = crate::project::resolve(&Document::default(), &BTreeMap::new(), &square, &plane, LinkKind::Project, &source).unwrap();
    let mut saved = Sketch::default();
    saved.add_link(LinkKind::Project, source, &outline.geom).unwrap();
    saved.links[0].face_name = Some("shared:top".into());
    saved.links[0].lost = true;
    let mut doc = Document::default();
    let on = PlaneRef::Custom { plane };
    let id = doc.add_feature(crate::FeatureKind::Sketch { plane: on, sketch: saved.clone() }, Some("Outline")).unwrap();
    let refresh = |doc: &Document, lost: bool| {
        let mut sketch = saved.clone();
        sketch.links[0].lost = lost;
        let placed = crate::project::Placed { component: 0, raw: &round };
        let warnings =
            crate::project::refresh_sketch_links(doc, &BTreeMap::new(), placed, &round, &plane, &mut sketch, None, None, Some(id)).unwrap();
        (sketch, warnings)
    };
    let (followed, _) = refresh(&doc, true);
    assert!(!followed.links[0].lost);
    assert_eq!(followed.curves.len(), 1, "the circle");

    let curves: Vec<&str> = saved.curves.iter().map(|curve| curve.id.as_str()).collect();
    let sided: Vec<_> = curves.iter().map(|curve| serde_json::json!({"curve": curve, "side": "left"})).collect();
    let by_curves = serde_json::json!({"type": "curves", "loops": [curves]});
    let picks = [
        by_curves.clone(),
        serde_json::json!({"type": "sided_curves", "loops": [sided]}),
        serde_json::json!({"type": "whole_boundaries", "profiles": [{"outer": curves, "holes": []}]}),
        serde_json::json!({"type": "whole_boundaries", "profiles": [{"outer": ["drawn"], "holes": [curves]}]}),
        serde_json::json!({"type": "mixed", "picks": [{"type": "indices", "indices": [0]}, by_curves]}),
    ];
    let extruded = |profiles: &serde_json::Value| {
        let mut doc = doc.clone();
        let extrude = serde_json::json!({"type": "extrude", "sketch": id, "profiles": profiles, "extent": {"distance": "5"}});
        doc.add_feature(serde_json::from_value(extrude).unwrap(), None).unwrap();
        doc
    };
    for pick in &picks {
        let doc = extruded(pick);
        let (kept, warnings) = refresh(&doc, true);
        assert_eq!(kept, saved, "{pick}");
        let [warning] = &warnings[..] else { panic!("{pick}: {warnings:?}") };
        assert!(warning.contains("was lost when the design was saved and has another shape now"), "{warning}");
        assert_eq!(refresh(&doc, false).0.curves, followed.curves, "{pick}");
    }
    // A profile picked by its place names no curve, so the sketch follows the face.
    let by_place = extruded(&serde_json::json!({"type": "indices", "indices": [0]}));
    assert_eq!(refresh(&by_place, true).0.curves, followed.curves);
}

/// A projected corner is found by its place, and lies a hair away once the design is opened. Held
/// on the outline of a projection that was saved as lost, it stays on that outline (#11675); held
/// on nothing, or on an outline that is found, it follows its corner.
#[test]
fn a_projected_corner_stays_on_the_outline_saved_as_lost() {
    let doc = Document::default();
    let plane = Plane::XY.offset(20.);
    let with_box = |width: f64, top: bool| {
        let mut body = named_box("Source", width, 10.);
        if !top {
            body.names = crate::naming::NameCell::known(Arc::new(vec!["unrelated".to_string(); 6]));
        }
        let mut state = ModelState::default();
        state.bodies.push(body);
        state
    };
    let square = with_box(20., true);
    let face = LinkSource::Face { body: "Source".into(), at: Vec3::new(1., 1., 10.) };
    let corner = LinkSource::Vertex { body: "Source".into(), at: Vec3::new(20., 20., 10.) };
    let read = |source: &LinkSource| crate::project::resolve(&doc, &BTreeMap::new(), &square, &plane, LinkKind::Project, source).unwrap().geom;
    let mut sketch = Sketch::default();
    sketch.add_link(LinkKind::Project, face.clone(), &read(&face)).unwrap();
    sketch.add_link(LinkKind::Project, corner.clone(), &read(&corner)).unwrap();
    sketch.links[0].face_name = Some("shared:top".into());
    let place = |sketch: &Sketch| sketch.points.iter().rposition(|point| point.link.as_deref() == Some(sketch.links[1].id.as_str())).unwrap();
    let p = place(&sketch);
    let on = sketch.points[p].pos;
    let q = sketch.points.iter().position(|point| point.pos == on).unwrap();
    assert_ne!(p, q);

    let refreshed = |lost: bool, held: bool, top: bool| {
        let mut sketch = sketch.clone();
        sketch.links[0].lost = lost;
        if held {
            sketch.add_constraint(solidcraft_sketch::ConstraintKind::Coincident { p, q }, None).unwrap();
        }
        let warnings = crate::project::refresh_links(&doc, &BTreeMap::new(), &with_box(20.0002, top), &plane, &mut sketch).unwrap();
        (sketch.points[place(&sketch)].pos, sketch.points[q].pos, warnings)
    };
    let (kept, outline, warnings) = refreshed(true, true, false);
    assert_eq!((kept, outline), (on, on));
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings[1].contains("is kept where it was saved"), "{warnings:?}");
    let moved = |pos: cad_values::Vec2| (pos.dist(on) - 0.0002 * std::f64::consts::SQRT_2).abs() < 1e-9;
    let (free, outline, _) = refreshed(true, false, false);
    assert!(moved(free) && outline == on, "{free:?} {outline:?}");
    let (both, outline, _) = refreshed(true, true, true);
    assert!(moved(both) && moved(outline), "{both:?} {outline:?}");
}

/// A face projected by a name worked out from geometry when it was saved (an Align that kept no
/// history guessed it, #20308) finds nothing once the same face has its exact name (#22919). The
/// face under the saved point projects to exactly the curves the link holds, so it is that face:
/// the link keeps its curves and says it was found again. A face that changed shape under the
/// point, a name whose root no face has, and a name saved before format 14, are still lost.
#[test]
fn a_projection_saved_by_a_guessed_name_is_found_again_where_its_face_is_unchanged() {
    let doc = Document::default();
    let mut initial = ModelState::default();
    initial.bodies.push(named_box("Source", 20., 10.));
    let plane = Plane::XY.offset(20.);
    let source = LinkSource::Face { body: "Source".into(), at: Vec3::new(1., 1., 10.) };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &initial, &plane, LinkKind::Project, &source).unwrap();
    let mut sketch = Sketch::default();
    sketch.add_link(LinkKind::Project, source, &resolved.geom).unwrap();
    // The top face's name told apart by a move no face has: its root, `shared:top`, is there.
    let guessed = "shared:top@F9.1";
    sketch.links[0].face_name = Some(guessed.into());
    let saved = sketch.clone();

    let warnings = crate::project::refresh_links(&doc, &BTreeMap::new(), &initial, &plane, &mut sketch).unwrap();
    assert!(warnings.iter().any(|w| w.contains("has a new name; it was found again at its saved point")), "{warnings:?}");
    assert!(!sketch.links[0].lost);
    assert_eq!(sketch.curves, saved.curves, "the same curves, ids and all");
    assert!(sketch.points.iter().zip(&saved.points).all(|(a, b)| a.id == b.id && a.pos.dist(b.pos) < 1e-9));

    // Sketch26/27 in #22919 kept names qualified by several successive moves. All
    // qualifiers belong to the guessed name: retaining one must not hide the root.
    for guessed in ["shared:top@F90.1@F174.1", "shared:top@F90.1@F97.1@F174.1"] {
        let mut sketch = saved.clone();
        sketch.links[0].face_name = Some(guessed.into());
        let warnings = crate::project::refresh_links(&doc, &BTreeMap::new(), &initial, &plane, &mut sketch).unwrap();
        assert!(warnings.iter().any(|w| w.contains("has a new name; it was found again at its saved point")), "{guessed}: {warnings:?}");
        assert!(!sketch.links[0].lost, "{guessed}");
        assert_eq!(sketch.curves, saved.curves, "{guessed}: the profile's curve ids stay unchanged");
        assert_eq!(sketch.points.len(), saved.points.len(), "{guessed}");
        assert!(sketch.points.iter().zip(&saved.points).all(|(a, b)| a.id == b.id && a.pos.dist(b.pos) < 1e-9), "{guessed}");
    }

    // The top face under the point is 30 mm wide now: not the face the link holds.
    let mut grown = ModelState::default();
    grown.bodies.push(named_box("Source", 30., 10.));
    let mut sketch = saved.clone();
    let error = crate::project::refresh_links(&doc, &BTreeMap::new(), &grown, &plane, &mut sketch).unwrap_err();
    assert!(lost_one(&error, guessed), "{error}");

    // A name whose root no face has (its sketch curve deleted and drawn again) is lost.
    let mut sketch = saved.clone();
    sketch.links[0].face_name = Some("F7:side:l47@F9.1".into());
    let error = crate::project::refresh_links(&doc, &BTreeMap::new(), &initial, &plane, &mut sketch).unwrap_err();
    assert!(lost_one(&error, "F7:side:l47@F9.1"), "{error}");

    let legacy = format!("{}{guessed}", crate::naming::LEGACY_MARK);
    let mut sketch = saved.clone();
    sketch.links[0].face_name = Some(legacy.clone());
    let error = crate::project::refresh_links(&doc, &BTreeMap::new(), &initial, &plane, &mut sketch).unwrap_err();
    assert!(lost_one(&error, &legacy), "{error}");
}

/// A projection's label names its kind and lists its curves, four of them and then "…", or its
/// points when it gives no curve; a link of each kind lost by name is named by its kind.
#[test]
fn a_lost_projection_is_labelled_by_its_kind_and_its_curves_or_points() {
    let lost = |curves: &[&str], points: &[&str]| crate::LostProjection {
        link: "j1".into(),
        what: "projected face of Source".into(),
        curves: curves.iter().map(|c| c.to_string()).collect(),
        points: points.iter().map(|p| p.to_string()).collect(),
        name: "shared:top".into(),
        from: Vec::new(),
    };
    assert_eq!(lost(&["l1", "l2", "l3", "l4", "a1", "a2"], &["p1"]).label(), "projected face of Source (curves l1, l2, l3, l4, …)");
    assert_eq!(lost(&["l1", "l2", "l3", "l4"], &[]).label(), "projected face of Source (curves l1, l2, l3, l4)");
    assert_eq!(lost(&["l1"], &["p1", "p2"]).label(), "projected face of Source (curve l1)");
    assert_eq!(lost(&[], &["p1"]).label(), "projected face of Source (point p1)");
    assert_eq!(lost(&[], &["p1", "p2"]).label(), "projected face of Source (points p1, p2)");
    assert_eq!(lost(&[], &[]).label(), "projected face of Source");

    let doc = Document::default();
    let mut initial = ModelState::default();
    initial.bodies.push(named_box("Source", 20., 10.));
    let plane = Plane::XY.offset(20.);
    let source = LinkSource::Face { body: "Source".into(), at: Vec3::new(1., 1., 10.) };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &initial, &plane, LinkKind::Project, &source).unwrap();
    for (kind, what) in [
        (LinkKind::Project, "projected face of Source"),
        (LinkKind::Intersect, "intersected face of Source"),
        (LinkKind::Include, "included face of Source"),
    ] {
        let mut sketch = Sketch::default();
        sketch.add_link(kind, source.clone(), &resolved.geom).unwrap();
        sketch.links[0].face_name = Some("shared:top".into());
        let error = crate::project::refresh_links(&doc, &BTreeMap::new(), &ModelState::default(), &plane, &mut sketch).unwrap_err();
        let crate::DocError::LostProjections { links, .. } = &error else { panic!("{kind:?}: {error}") };
        assert_eq!(links.iter().map(|l| l.what.as_str()).collect::<Vec<_>>(), [what], "{kind:?}");
        let text = error.in_feature("Outline").to_string();
        assert_eq!(crate::lost_projection_parts(&text).map(|t| (t.feature, t.count)), Some(("Outline", 1)), "{text}");
    }
}

/// A lost projection names the features that made its face, edge or vertex, in timeline order and
/// each once, so the user knows which edit to look at (#5048); a feature no longer in the design
/// is left out, and the message still reads back.
#[test]
fn a_lost_projection_names_the_features_that_made_it() {
    let lost = |curves: &[&str], points: &[&str], from: &[&str]| crate::LostProjection {
        link: "j1".into(),
        what: "projected vertex of Body1".into(),
        curves: curves.iter().map(|c| c.to_string()).collect(),
        points: points.iter().map(|p| p.to_string()).collect(),
        name: String::new(),
        from: from.iter().map(|f| f.to_string()).collect(),
    };
    let made = ["Extrude5", "Mirror2", "Revolve2"];
    assert_eq!(lost(&[], &["p1"], &made).label(), "projected vertex of Body1 (point p1; made by Extrude5, Mirror2, Revolve2)");
    assert_eq!(lost(&["l1", "l2"], &[], &made[..1]).label(), "projected vertex of Body1 (curves l1, l2; made by Extrude5)");
    assert_eq!(lost(&[], &[], &made[..1]).label(), "projected vertex of Body1 (made by Extrude5)");

    let mut doc = Document::default();
    let ids: Vec<u64> = made
        .iter()
        .map(|name| {
            doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::default() }, Some(name))
                .unwrap()
        })
        .collect();
    let [a, b, c] = ids[..] else { panic!("{ids:?}") };
    let mut initial = ModelState::default();
    initial.bodies.push(named_box("Source", 20., 10.));
    let plane = Plane::XY.offset(20.);
    let source = LinkSource::Face { body: "Source".into(), at: Vec3::new(1., 1., 10.) };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &initial, &plane, LinkKind::Project, &source).unwrap();
    let mut sketch = Sketch::default();
    sketch.add_link(LinkKind::Project, source, &resolved.geom).unwrap();
    // Text order b, c, a, a again and a feature that is gone: timeline order, each once.
    sketch.links[0].face_name = Some(format!("F{b}:blend(F{c}:side:l1|F{a}:top)@F{a}.2#[F999:top]"));
    let error = crate::project::refresh_links(&doc, &BTreeMap::new(), &ModelState::default(), &plane, &mut sketch).unwrap_err();
    let crate::DocError::LostProjections { links, .. } = &error else { panic!("{error}") };
    assert_eq!(links[0].from, made);
    let text = error.in_feature("Outline").to_string();
    let listed = "projected face of Source (curves l1, l2, l3, l4; made by Extrude5, Mirror2, Revolve2)";
    assert_eq!(text, format!("Outline: {listed} is lost; delete the projection or project it again"));
    assert_eq!(crate::lost_projection_parts(&text), Some(crate::LostProjectionsText { feature: "Outline", count: 1, listed, more: 0 }));
}

#[test]
fn named_manual_projection_keeps_its_body_and_face_at_shared_boundaries() {
    let doc = Document::default();
    let mut initial = ModelState::default();
    initial.bodies.extend([named_box("Source", 20., 10.), named_box("Control", 5., 10.)]);
    let plane = Plane::XY.offset(20.);
    let source = LinkSource::Face { body: "Source".into(), at: Vec3::new(1., 1., 10.) };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &initial, &plane, LinkKind::Project, &source).unwrap();
    let mut sketch = Sketch::default();
    let link = sketch.add_link(LinkKind::Project, source, &resolved.geom).unwrap();
    sketch.links[0].face_name = Some("shared:top".into());
    sketch.links[0].source = LinkSource::Face { body: "Source".into(), at: Vec3::new(0., 0., 10.) };
    let mut current = ModelState::default();
    current.bodies.extend([named_box("Source", 20., 20.), named_box("Control", 5., 10.)]);
    assert!(crate::project::refresh_links(&doc, &BTreeMap::new(), &current, &plane, &mut sketch).unwrap().is_empty());
    assert!(!sketch.links[0].lost);
    assert!(sketch.points.iter().any(|point| point.pos.x > 19.));
    assert!(sketch.points.iter().any(|point| point.pos.y > 19.));
    assert!(matches!(&sketch.links[0].source,LinkSource::Face{body,at} if body=="Source" && (at.z-20.).abs()<1e-6));
    // The closest named point can sit on the wall/top seam: retain its actual
    // face index rather than re-picking the adjacent vertical wall.
    let index = crate::naming::face_on_body(current.body("Source").unwrap(), "shared:top", Vec3::new(0., 0., 10.)).unwrap().0;
    assert!(current.body("Source").unwrap().body.faces(0.01).unwrap()[index].plane_normal.unwrap().z > 0.99);
    let saved = sketch.clone();
    let mut missing = ModelState::default();
    missing.bodies.push(named_box("Control", 5., 10.));
    // Its body gone, the named face finds nothing: the sketch fails, naming the projection.
    let error = crate::project::refresh_links(&doc, &BTreeMap::new(), &missing, &plane, &mut sketch).unwrap_err();
    assert!(lost_one(&error, "shared:top"), "{error}");
    assert_eq!(sketch.curves, saved.curves);
    assert_eq!(sketch.points, saved.points);
    assert_eq!(sketch.links[0].id, link);
    assert!(matches!(&sketch.links[0].source,LinkSource::Face{body,..} if body=="Source"));
}

/// A view edge belongs to a drawing view's sketch. A model sketch holding one (a hand-edited
/// design) loses that link with the reason and keeps its last geometry.
#[test]
fn a_model_sketch_loses_a_view_edge_link_and_keeps_its_line() {
    let doc = Document::default();
    let mut state = ModelState::default();
    state.bodies.push(named_box("Body1", 20., 10.));
    let source = LinkSource::ViewEdge { body: "Body1".into(), origin_feature: 1, name: "F1:e#1".into(), path: Vec::new() };
    let refused = crate::project::resolve(&doc, &BTreeMap::new(), &state, &Plane::XY, LinkKind::Project, &source).unwrap_err();
    assert!(matches!(&refused, crate::DocError::Invalid(why) if why == "a view edge is projected only in its drawing view's sketch"), "{refused}");
    let mut sketch = Sketch::default();
    sketch.add_link(LinkKind::Project, source, &[LinkGeom::Line(Vec2::new(0., 0.), Vec2::new(20., 0.))]).unwrap();
    let saved = sketch.clone();
    let warnings = crate::project::refresh_links(&doc, &BTreeMap::new(), &state, &Plane::XY, &mut sketch).unwrap();
    assert!(warnings.iter().any(|w| w.contains("a view edge is projected only in its drawing view's sketch")), "{warnings:?}");
    assert!(sketch.links[0].lost);
    assert_eq!((&sketch.points, &sketch.curves), (&saved.points, &saved.curves));
}

#[test]
fn numbered_manual_projection_rebuilds_from_the_whole_planar_face() {
    let mut doc = Document::default();
    doc.set_param("size", "5", Some("mm"), None).unwrap();
    let kind = serde_json::from_value(serde_json::json!({
        "type": "box", "corner": [0, 0, 0], "length": "size", "width": "size", "height": "10"
    }))
    .unwrap();
    let feature = doc.add_feature(kind, None).unwrap();
    doc.feature_mut(feature).unwrap().body_names = vec!["Source".into()];
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let plane = Plane::XY.offset(20.);
    let source = LinkSource::Face { body: "Source".into(), at: Vec3::new(2., 2., 10.) };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &model.state(), &plane, LinkKind::Project, &source).unwrap();
    let mut sketch = Sketch::default();
    let link = sketch.add_link(LinkKind::Project, source, &resolved.geom).unwrap();
    let numbered = format!("F{feature}:+z#1");
    sketch.links[0].face_name = Some(numbered.clone());

    doc.set_param("size", "20", Some("mm"), None).unwrap();
    model.evaluate(&doc);
    assert!(crate::project::refresh_links(&doc, &BTreeMap::new(), &model.state(), &plane, &mut sketch).unwrap().is_empty());
    assert!(!sketch.links[0].lost);
    assert_eq!(sketch.links[0].face_name.as_deref(), Some(numbered.as_str()));
    assert_eq!(sketch.link_curves(&link).len(), 4);
    assert!(sketch.points.iter().any(|point| point.pos.x > 19. && point.pos.y > 19.));

    let saved = model.saved(&doc).unwrap();
    let reopened = crate::format::read(&doc.to_json()).unwrap();
    let cached = crate::Model::adopt(&reopened, &saved).unwrap();
    let state = cached.state();
    assert!(state.body("Source").unwrap().names.origin.is_none());
    assert_eq!(state.body("Source").unwrap().names.cached_construction, Some(feature));
    assert!(crate::project::refresh_links(&reopened, &BTreeMap::new(), &state, &plane, &mut sketch).unwrap().is_empty());
    assert!(!sketch.links[0].lost);
}

#[test]
fn numbered_round_face_projection_recovers_the_whole_face() {
    let doc = Document {
        features: serde_json::from_value(serde_json::json!([
            {
                "id": 1, "name": "Sketch1", "type": "sketch", "plane": {"name": "XY", "type": "origin"},
                "sketch": {
                    "points": [{"fixed": true, "id": "origin", "pos": [0., 0.]}, {"fixed": false, "id": "c1.center", "pos": [0., 0.]}],
                    "curves": [{"c": 1, "construction": false, "id": "c1", "r": 20., "type": "circle"}],
                    "constraints": [{"id": "k1", "p": 0, "q": 1, "type": "coincident"}],
                    "counters": {"k": 1, "l": 0, "p": 1}
                }
            },
            {
                "id": 2, "name": "Extrude1", "type": "extrude", "body_names": ["Body1"],
                "extent": {"convention": "total_distance", "direction": "positive", "distance": "10"},
                "operation": "new_body", "profiles": {"loops": [["c1"]], "type": "curves"}, "sketch": 1
            },
            {
                "id": 3, "name": "Sketch2", "type": "sketch", "plane": {"name": "YZ", "type": "origin"},
                "sketch": {
                    "points": [
                        {"fixed": true, "id": "origin", "pos": [0., 0.]},
                        {"fixed": false, "id": "p1", "pos": [-20., 0.]},
                        {"fixed": false, "id": "p2", "pos": [20., 0.]},
                        {"fixed": false, "id": "p3", "pos": [-20., 10.]},
                        {"fixed": false, "id": "p4", "pos": [20., 10.]}
                    ],
                    "curves": [
                        {"a": 1, "b": 2, "construction": false, "id": "l1", "link": "j1", "type": "line"},
                        {"a": 3, "b": 4, "construction": false, "id": "l2", "link": "j1", "type": "line"}
                    ],
                    "constraints": [],
                    "counters": {"k": 0, "l": 2, "p": 4},
                    "links": [{
                        "face_name": "F2:side:c1#1", "id": "j1", "kind": "project",
                        "source": {"at": [-19.87, -2.3, 6.], "body": "Body1", "type": "face"}
                    }]
                }
            }
        ]))
        .unwrap(),
        ..Document::default()
    };
    let doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let body = state.body("Body1").unwrap();
    assert!(crate::naming::face_names(body).iter().any(|name| name == "F2:side:c1"));
    let result = model.result(3).unwrap();
    assert!(result.error.is_none(), "{result:?}");
    let projected = &state.sketch(3).expect("the saved projection should rebuild").sketch;
    assert_eq!(projected.links[0].face_name.as_deref(), Some("F2:side:c1#1"));
    // The round wall seen across its axis: its two rims and its two silhouettes (#21295).
    assert_eq!(projected.link_curves("j1").len(), 4);

    // The numbered reference must evaluate the same way as the whole face's existing name.
    let mut exact_doc = doc.clone();
    exact_doc.sketch_mut(3).unwrap().links[0].face_name = Some("F2:side:c1".into());
    let mut exact_model = crate::Model::new();
    exact_model.evaluate(&exact_doc);
    let exact_state = exact_model.state();
    let exact = &exact_state.sketch(3).unwrap().sketch;
    assert_eq!(result.warning, exact_model.result(3).unwrap().warning);
    assert_eq!(projected.links[0].lost, exact.links[0].lost);
    assert_eq!(projected.curves, exact.curves);
    assert_eq!(projected.points, exact.points);

    let saved = model.saved(&doc).expect("the healthy projection should save its model cache");
    let mut reopened = crate::format::read(&doc.to_json()).unwrap();
    let mut reopened_model = crate::Model::adopt(&reopened, &saved).unwrap();
    assert!(reopened_model.state().body("Body1").unwrap().names.origin.is_none());
    assert_eq!(reopened_model.state().body("Body1").unwrap().names.cached_construction, Some(2));
    let crate::FeatureKind::Sketch { plane, .. } = &mut reopened.feature_mut(3).unwrap().kind else { panic!("projection sketch") };
    *plane = crate::PlaneRef::Custom { plane: Plane::YZ.offset(0.1) };
    reopened_model.evaluate(&reopened);
    assert!(reopened_model.result(3).unwrap().error.is_none(), "{:?}", reopened_model.result(3));
    let pick = Vec3::new(-19.87, -2.3, 6.);
    assert!(crate::naming::face_on_body(body, "F2:side:c1#1", pick).is_none(), "ordinary lookup stays strict");
    let mut split = body.clone();
    let mut names = crate::naming::face_names(body).as_ref().clone();
    *names.iter_mut().find(|name| name.as_str() != "F2:side:c1").unwrap() = "F2:side:c1#2#[wall]".into();
    let origin = split.names.origin.clone();
    split.names = crate::naming::NameCell::known(Arc::new(names));
    split.names.origin = origin;
    assert!(crate::naming::face_on_body(&split, "F2:side:c1#1", pick).is_none());
    assert!(crate::name_lookup::locate_projected_face(&split, "F2:side:c1#1", pick).is_none(), "another piece still exists");

    let mut outside = doc.sketch(3).unwrap().clone();
    outside.links[0].source = LinkSource::Face { body: "Body1".into(), at: Vec3::new(-19.87, -2.3, 12.) };
    let error = crate::project::refresh_links(&doc, &BTreeMap::new(), &state, &Plane::YZ, &mut outside).unwrap_err();
    assert!(lost_one(&error, "F2:side:c1#1"), "{error}");
}

#[test]
fn numbered_projection_refuses_modified_or_moved_cached_sources() {
    for (kind, pick) in [
        (serde_json::json!({"type": "shell", "body": "Source", "faces": [[10, 10, 10]], "thickness": "1"}), Vec3::new(0., 5., 5.)),
        (serde_json::json!({"type": "move", "bodies": ["Source"], "translate": ["1", "0", "0"]}), Vec3::new(1., 5., 5.)),
    ] {
        let mut doc = Document::default();
        let source = doc
            .add_feature(
                serde_json::from_value(serde_json::json!({
                    "type": "box", "corner": [0, 0, 0], "length": "20", "width": "20", "height": "10"
                }))
                .unwrap(),
                None,
            )
            .unwrap();
        doc.feature_mut(source).unwrap().body_names = vec!["Source".into()];
        doc.add_feature(serde_json::from_value(kind).unwrap(), None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|result| result.error.is_none()));
        let saved = model.saved(&doc).unwrap();
        let reopened = crate::format::read(&doc.to_json()).unwrap();
        let cached = crate::Model::adopt(&reopened, &saved).unwrap();
        let state = cached.state();
        let body = state.body("Source").unwrap();
        let whole = format!("F{source}:-x");
        let numbered = format!("{whole}#1");
        assert!(crate::naming::face_on_body(body, &whole, pick).is_some());
        assert!(crate::naming::face_on_body(body, &numbered, pick).is_none());
        assert!(body.names.origin.is_none());
        assert_eq!(body.names.cached_construction, None);
        assert!(crate::name_lookup::locate_projected_face(body, &numbered, pick).is_none());
    }
}

#[test]
fn numbered_projection_refuses_a_pick_inside_a_hole_in_the_named_face() {
    let mut doc = Document::default();
    let mut sketch = Sketch::new();
    sketch.add_circle(Vec2::ZERO, 10., Some(0), Some("c1")).unwrap();
    sketch.add_circle(Vec2::ZERO, 2., Some(0), Some("c2")).unwrap();
    let profile = doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    let kind = serde_json::from_value(serde_json::json!({
        "type": "extrude", "sketch": profile, "profiles": {"type": "curves", "loops": [["c1"]]}, "extent": {"distance": "5"}
    }))
    .unwrap();
    let feature = doc.add_feature(kind, None).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let body = state.body("Body1").unwrap();
    let whole = format!("F{feature}:top");
    let top = crate::naming::face_names(body).iter().position(|name| name == &whole).unwrap();
    let numbered = format!("{whole}#1");

    let pick = |x| crate::name_lookup::locate_projected_face(body, &numbered, Vec3::new(x, 0., 5.));
    assert_eq!(pick(5.).map(|(index, _)| index), Some(top));
    assert!(pick(0.).is_none(), "the pick is on the plane but inside the hole");
}

/// A tangent plane on a cylinder saved by 0.30.1, whose kernel split the round side into numbered
/// pieces, names it `F2:side:c1#2`; the side is one face now (#13252). The plane, and the sketch
/// on it, are found again when the cylinder is still the body its feature made; a piece that
/// another face of the surface could be (a split side) or a pick off the face is not.
#[test]
fn a_tangent_plane_on_a_numbered_piece_of_a_round_face_is_found_again() {
    let doc = |name: &str, at: [f64; 3]| Document {
        features: serde_json::from_value(serde_json::json!([
            {
                "id": 1, "name": "Sketch1", "type": "sketch", "plane": {"name": "XY", "type": "origin"},
                "sketch": {
                    "points": [{"fixed": true, "id": "origin", "pos": [0., 0.]}, {"fixed": false, "id": "c1.center", "pos": [0., 0.]}],
                    "curves": [{"c": 1, "construction": false, "id": "c1", "r": 10., "type": "circle"}],
                    "constraints": [{"id": "k1", "p": 0, "q": 1, "type": "coincident"}],
                    "counters": {"k": 1, "l": 0, "p": 1}
                }
            },
            {
                "id": 2, "name": "Extrude1", "type": "extrude", "body_names": ["Body1"],
                "extent": {"convention": "total_distance", "direction": "positive", "distance": "20"},
                "operation": "new_body", "profiles": {"loops": [["c1"]], "type": "curves"}, "sketch": 1
            },
            {
                "id": 3, "name": "Plane1", "type": "construction_plane", "suppressed": false,
                "plane": {"type": "tangent", "at": at, "face": {"type": "face", "at": at, "name": name}}
            },
            {
                "id": 4, "name": "Sketch2", "type": "sketch", "plane": {"feature": 3, "type": "construction"},
                "sketch": {"points": [{"fixed": true, "id": "origin", "pos": [0., 0.]}], "curves": [], "constraints": [], "counters": {}}
            }
        ]))
        .unwrap(),
        ..Document::default()
    };
    let run = |doc: Document| {
        let doc = crate::format::read(&doc.to_json()).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        model
    };
    let whole = run(doc("F2:side:c1", [10., 0., 10.]));
    assert!(whole.result(3).unwrap().error.is_none(), "{:?}", whole.result(3));
    for piece in ["F2:side:c1#1", "F2:side:c1#2"] {
        let model = run(doc(piece, [10., 0., 10.]));
        assert!(model.result(3).unwrap().error.is_none(), "{piece}: {:?}", model.result(3));
        assert!(model.result(4).unwrap().error.is_none(), "{piece}: {:?}", model.result(4));
    }
    // A pick that is not on the face is still lost.
    let off = run(doc("F2:side:c1#2", [10., 0., 30.]));
    assert!(off.result(3).unwrap().error.is_some());
}

/// An edge picked when its side face was split in two keeps the piece in its name
/// (`F2:side:l1#[F2:start]`); once the side is one face again the edge is still found (#11731).
#[test]
fn an_edge_named_by_a_piece_of_a_face_that_is_whole_again_is_found() {
    let doc = Document {
        features: serde_json::from_value(serde_json::json!([
            {
                "id": 1, "name": "Sketch1", "type": "sketch", "plane": {"name": "XY", "type": "origin"},
                "sketch": {
                    "points": [
                        {"fixed": true, "id": "origin", "pos": [0., 0.]},
                        {"fixed": false, "id": "p1", "pos": [0., 0.]},
                        {"fixed": false, "id": "p2", "pos": [10., 0.]},
                        {"fixed": false, "id": "p3", "pos": [10., 16.1]},
                        {"fixed": false, "id": "p4", "pos": [0., 16.1]}
                    ],
                    "curves": [
                        {"a": 1, "b": 2, "construction": false, "id": "l1", "type": "line"},
                        {"a": 2, "b": 3, "construction": false, "id": "l2", "type": "line"},
                        {"a": 3, "b": 4, "construction": false, "id": "l3", "type": "line"},
                        {"a": 4, "b": 1, "construction": false, "id": "l4", "type": "line"}
                    ],
                    "constraints": [],
                    "counters": {"k": 0, "l": 4, "p": 4}
                }
            },
            {
                "id": 2, "name": "Extrude1", "type": "extrude", "body_names": ["Body1"],
                "extent": {"convention": "total_distance", "direction": "positive", "distance": "5"},
                "operation": "new_body", "profiles": {"loops": [["l1", "l2", "l3", "l4"]], "type": "curves"}, "sketch": 1
            }
        ]))
        .unwrap(),
        ..Document::default()
    };
    let doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let body = state.body("Body1").unwrap();
    // The side along x = 0 meets the start cap in the edge under the pick.
    let near = Vec3::new(0., 8.05, 0.);
    let names = crate::naming::edge_names(body);
    let whole = names.iter().find(|n| n.contains("F2:start") && n.contains("F2:side:l4")).expect("the side's edge on the start cap");
    let piece = whole.replace("F2:side:l4", "F2:side:l4#[F2:start]");
    let hit = crate::name_lookup::locate_edge(body, &piece, near).unwrap_or_else(|e| panic!("{piece}: {e}"));
    assert!(hit.on_point, "the edge under the saved pick");
    assert_eq!(hit.point, near);
    assert_eq!(names.get(hit.edge), Some(whole));
    // A piece told apart by a face the side never touches (the opposite side) is still refused.
    let gone = whole.replace("F2:side:l4", "F2:side:l4#[F2:side:l2]");
    assert!(crate::name_lookup::locate_edge(body, &gone, near).is_err(), "{gone}");
}

/// #19455: a chamfer saved by 0.44 on the top edge of a joined wall, between two patterned
/// spheres, stored the edge with the spheres' faces in its qualifiers (`F2:face:6`, `F3:face:7`).
/// A sphere's face used to be named by its index. It still does not tell its neighbours apart, so
/// that piece of the wall is named without a qualifier now. The saved pick still lies on that one
/// edge, so the chamfer finds it and builds as a chamfer picked there today does.
#[test]
fn an_edge_saved_with_faces_named_by_index_in_its_qualifiers_is_found_at_its_pick() {
    const SAVED: &str = "F5:side:l1#[F2:face:6,F3:face:7]|F5:top#[F2:face:6,F3:face:7]";
    let pick = Vec3::new(20., 8., 8.);
    let design = |spheres: bool, chamfer: Option<&str>| {
        let mut features = serde_json::json!([
            {"id": 1, "name": "Base", "type": "box", "body_names": ["Body1"], "corner": [0, 0, 0], "length": "40", "width": "20", "height": "5", "operation": "new_body"},
            {"id": 2, "name": "Ball", "type": "sphere", "center": [10, 10, 5], "radius": "4", "operation": "join"},
            {"id": 3, "name": "Pat", "type": "pattern", "features": [2], "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": "2", "spacing1": "20"}},
            {
                "id": 4, "name": "W", "type": "sketch",
                "plane": {"type": "offset", "base": {"name": "XY", "type": "origin"}, "distance": "5"},
                "sketch": {
                    "points": [
                        {"fixed": true, "id": "origin", "pos": [0., 0.]},
                        {"fixed": false, "id": "p1", "pos": [0., 8.]},
                        {"fixed": false, "id": "p2", "pos": [40., 8.]},
                        {"fixed": false, "id": "p3", "pos": [40., 12.]},
                        {"fixed": false, "id": "p4", "pos": [0., 12.]}
                    ],
                    "curves": [
                        {"a": 1, "b": 2, "construction": false, "id": "l1", "type": "line"},
                        {"a": 2, "b": 3, "construction": false, "id": "l2", "type": "line"},
                        {"a": 3, "b": 4, "construction": false, "id": "l3", "type": "line"},
                        {"a": 4, "b": 1, "construction": false, "id": "l4", "type": "line"}
                    ],
                    "constraints": [],
                    "counters": {"k": 0, "l": 4, "p": 4}
                }
            },
            {
                "id": 5, "name": "Wall", "type": "extrude", "sketch": 4, "operation": "join", "profiles": {"type": "all"},
                "extent": {"convention": "total_distance", "direction": "positive", "distance": "3"}
            }
        ]);
        if let Some(list) = features.as_array_mut().filter(|_| !spheres) {
            list.retain(|f| f["id"] != 2 && f["id"] != 3);
        }
        if let (Some(name), Some(list)) = (chamfer, features.as_array_mut()) {
            list.push(serde_json::json!({
                "id": 6, "name": "Ch", "type": "chamfer", "distance": "0.5", "edges": [[pick.x, pick.y, pick.z]],
                "edge_names": [name], "edge_refs": [{"dir": [1., 0., 0.], "min": [0., 0., 0.], "max": [40., 20., 9.]}]
            }));
        }
        let doc = Document { features: serde_json::from_value(features).unwrap(), ..Document::default() };
        let doc = crate::format::read(&doc.to_json()).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        model
    };
    let wall = design(true, None);
    assert!(wall.result(5).unwrap().error.is_none(), "{:?}", wall.result(5));
    let state = wall.state();
    let before = state.body("Body1").unwrap();
    // The wall's top edge between the spheres, as 0.44 named it: the pick lies on it.
    let hit = crate::name_lookup::locate_edge(before, SAVED, pick).unwrap_or_else(|e| panic!("{SAVED}: {e}"));
    assert!(hit.on_point, "the edge under the saved pick");
    assert_eq!(hit.point, pick);
    let reach = (before.body.size() * 2e-3).max(1e-3);
    let through = solidcraft_kernel::edge_distance(&before.body, hit.edge, pick).unwrap();
    assert!(through.is_some_and(|d| d <= reach), "the found edge runs through the pick: {through:?}");
    // Naming the sphere and its copy must leave the wall's side and top unqualified here.
    let names = crate::naming::edge_names(before);
    assert_eq!(names.get(hit.edge).map(String::as_str), Some("F5:side:l1|F5:top"), "{names:?}");
    // The same name at a point on no edge (the middle of the wall's side) finds nothing.
    assert!(crate::name_lookup::locate_edge(before, SAVED, Vec3::new(20., 8., 6.5)).is_err());
    // Without the spheres the side is whole, beside no face named by its index: the piece the name
    // told apart is gone, and the name finds nothing (#11731).
    let plain = design(false, None);
    let state_plain = plain.state();
    let whole = state_plain.body("Body1").unwrap();
    assert!(crate::name_lookup::locate_edge(whole, SAVED, pick).is_err(), "{:?}", crate::naming::edge_names(whole));

    let saved = design(true, Some(SAVED));
    assert!(saved.result(6).unwrap().error.is_none(), "{:?}", saved.result(6));
    // A chamfer on one open edge whose ends meet an untouched face (a sphere's) adds its face,
    // replaces the edge with two plus one across each end, and splits each end's vertex in two.
    let state = saved.state();
    let after = state.body("Body1").unwrap();
    let (rb, ra) = (before.body.try_record().unwrap(), after.body.try_record().unwrap());
    assert_eq!(
        (ra.faces.len(), ra.edges.len(), ra.vertices.len()),
        (rb.faces.len() + 1, rb.edges.len() + 3, rb.vertices.len() + 2),
        "faces, edges and vertices"
    );
    // The chamfer is the one a pick there makes today, with no saved name.
    let picked = design(true, Some(""));
    assert!(picked.result(6).unwrap().error.is_none(), "{:?}", picked.result(6));
    let state_picked = picked.state();
    let today = state_picked.body("Body1").unwrap();
    assert_eq!(crate::naming::face_names(after), crate::naming::face_names(today));
}

/// #45384: a round that also takes the corner at its end has two faces of one name, so each is told
/// apart by the faces around it. 0.78.0 left such a corner out in some designs, and saved the edges
/// beside the round without that. The edge here lies between two later rounds that run along the
/// first one, and one of the two runs beside a piece of a chamfer that a notch had split before. The
/// saved names still find that edge and the later round, and a fillet on the edge is the one a pick
/// there makes today, also once the edge has moved away from its pick.
#[test]
fn an_edge_saved_before_a_round_took_its_corner_too_is_found() {
    const PIECE: &str = "#[F3:blend(F1:+y|F1:-x),F4:-x]";
    const CORNERED: &str = "#[F1:-x,F1:-z,F2:blend(F1:+y|F1:-z),F3:blend(F1:+y|F1:-x)]";
    // A blend's name has its edge's sides in the order of their text: as feature 8 the round is the
    // second of them, as feature 14 it is the first.
    for [round, beside, last] in [[8, 9, 10], [14, 15, 16]] {
        let sorted = |mut parts: [String; 2]| {
            parts.sort();
            parts.join("|")
        };
        let face = |chamfer: &str, corner: &str| {
            format!("F{beside}:blend({})", sorted([chamfer.to_string(), format!("F{round}:blend(F1:-x|F1:-z){corner}")]))
        };
        let names = |piece: &str, corner: &str| {
            let faces = [face(&format!("F2:blend(F1:+y|F1:-z){piece}"), corner), face("F3:blend(F1:+y|F1:-x)", corner)];
            (faces[0].clone(), sorted(faces))
        };
        let ((saved_face, saved), (face_now, now)) = (names(PIECE, ""), names(PIECE, CORNERED));
        let blend = |id: u64, kind: &str, (size, value): (&str, &str), picks: &[(&str, [f64; 3])]| {
            let (names, edges): (Vec<_>, Vec<_>) = picks.iter().copied().unzip();
            let refs = vec![serde_json::json!({"dir": [0., 0., 0.], "min": [0., 0., 0.], "max": [40., 40., 40.]}); picks.len()];
            let mut f = serde_json::json!({"id": id, "name": format!("B{id}"), "type": kind, "edges": edges, "edge_names": names, "edge_refs": refs});
            f[size] = value.into();
            f
        };
        // The middle of the short edge of the 2 mm round's corner, and the middle of each edge where that
        // round's far end meets the two chamfers there.
        let (corner, far, near) = (0.585_786_437_626_904_9, 1.234_633_135_269_820_3, 0.152_240_934_977_426_52);
        let design = |ending: Option<(&str, Vec3)>| {
            let mut features = vec![
                serde_json::json!({"id": 1, "name": "Block", "type": "box", "body_names": ["Body1"], "corner": [0, 0, 0], "length": "40", "width": "40", "height": "40", "operation": "new_body"}),
                blend(2, "chamfer", ("distance", "10"), &[("", [20., 40., 0.])]),
                blend(3, "chamfer", ("distance", "10"), &[("", [0., 40., 20.])]),
                serde_json::json!({"id": 4, "name": "Notch", "type": "box", "corner": [15, 25, -1], "length": "5", "width": "16", "height": "13", "operation": "cut"}),
                blend(5, "chamfer", ("distance", "10"), &[("", [20., 0., 40.])]),
                blend(6, "chamfer", ("distance", "10"), &[("", [0., 20., 40.])]),
                blend(7, "fillet", ("radius", "2"), &[("", [20., 0., 0.])]),
                blend(round, "fillet", ("radius", "2"), &[("", [0., 0., 20.]), ("", [0., corner, corner]), ("", [0., 20., 0.])]),
                blend(
                    beside,
                    "fillet",
                    ("radius", "1"),
                    &[("", [8., 30., 0.]), ("", [far, 30. + near, near]), ("", [near, 30. + near, far]), ("", [0., 30., 20.])],
                ),
            ];
            features.extend(ending.map(|(name, p)| blend(last, "fillet", ("radius", "0.5"), &[(name, [p.x, p.y, p.z])])));
            let doc = Document { features: serde_json::from_value(features.into()).unwrap(), ..Document::default() };
            let doc = crate::format::read(&doc.to_json()).unwrap();
            let mut model = crate::Model::new();
            model.evaluate(&doc);
            for f in &doc.features {
                let result = model.result(f.id).unwrap();
                assert!(result.error.is_none(), "{ending:?}: {result:?}");
            }
            model
        };
        let before = design(None);
        let state = before.state();
        let body = state.body("Body1").unwrap();
        let (faces, edges) = (crate::naming::face_names(body), crate::naming::edge_names(body));
        let edge = edges.iter().position(|n| *n == now).unwrap_or_else(|| panic!("{now} is none of {edges:#?}"));
        let pick = solidcraft_kernel::edge_middle(&body.body, edge).unwrap().unwrap();
        // A body asked alone doesn't have the name, so a copy of it with the round whole is asked too.
        assert!(crate::name_lookup::locate_edge(body, &saved, pick).is_err(), "{saved}");
        let found =
            |name: &str, near: Vec3| crate::split_since::edge(state.bodies.iter().enumerate(), name, near).map(|(_, hit)| (hit.edge, hit.on_point));
        let away = pick + Vec3::new(3., 3., 3.);
        assert_eq!((found(&saved, pick), found(&saved, away)), (Some((edge, true)), Some((edge, false))), "{saved}");
        // The chamfer's piece across the notch is not beside that edge: named with it, nothing is found.
        assert_eq!(found(&names("#[F1:+x,F4:+x]", "").1, pick), None);
        // A face picked there, as Offset Surface saves it, is found as well.
        let hit = crate::name_lookup::locate_face(&state, &saved_face, pick).unwrap_or_else(|| panic!("{saved_face}"));
        assert_eq!((&faces[hit.face], hit.on_point), (&face_now, true));

        let made = |ending| crate::naming::face_names(design(Some(ending)).state().body("Body1").unwrap());
        let picked = made(("", pick));
        assert!(picked.iter().any(|n| n.starts_with(&format!("F{last}:blend("))), "the fillet is there");
        assert_eq!((made((&saved, pick)), made((&saved, away))), (picked.clone(), picked));
    }
}

/// #45384: a chamfer in two pieces, with a later round along each. A round's name saved while the
/// chamfer was whole fits both, so it stays lost, also where its pick lies on one of them, and a
/// fillet on its edge asks for the edge again. With the round along one piece alone it is that one.
/// A body on which the chamfer is whole has the very name, and is found before.
#[test]
fn a_round_saved_beside_a_whole_chamfer_is_not_one_of_two_beside_its_pieces() {
    const FACE: &str = "F12:blend(F10:blend(F2:+z|F2:-y)|F2:+z)";
    let edge = format!("{FACE}|F2:+z");
    let design = |notch: bool, along: &[[f64; 3]], last: Option<Vec3>| {
        let blend = |id: u64, kind: &str, size: &str, value: &str, names: &[&str], edges: &[[f64; 3]]| {
            let refs = vec![serde_json::json!({"dir": [0., 0., 0.], "min": [0., 0., 0.], "max": [40., 40., 40.]}); edges.len()];
            let mut f = serde_json::json!({"id": id, "name": format!("B{id}"), "type": kind, "edges": edges, "edge_names": names, "edge_refs": refs});
            f[size] = value.into();
            f
        };
        let mut features = vec![
            serde_json::json!({"id": 2, "name": "Block", "type": "box", "body_names": ["Body1"], "corner": [0, 0, 0], "length": "40", "width": "40", "height": "40", "operation": "new_body"}),
            blend(10, "chamfer", "distance", "10", &[""], &[[20., 0., 40.]]),
        ];
        if notch {
            features.push(serde_json::json!({"id": 11, "name": "Notch", "type": "box", "corner": [18, -1, 25], "length": "4", "width": "16", "height": "16", "operation": "cut"}));
        }
        features.push(blend(12, "fillet", "radius", "1", &vec![""; along.len()], along));
        features.extend(last.map(|p| blend(13, "fillet", "radius", "0.2", &[&edge], &[[p.x, p.y, p.z]])));
        let doc = Document { features: serde_json::from_value(features.into()).unwrap(), ..Document::default() };
        let doc = crate::format::read(&doc.to_json()).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let error = doc.features.iter().find_map(|f| model.result(f.id).unwrap().error.as_ref().map(|e| (f.id, e.to_string())));
        (model, error)
    };
    let (left, right) = ([9., 10., 40.], [31., 10., 40.]);
    let body = |notch: bool, along: &[[f64; 3]]| {
        let (model, error) = design(notch, along, None);
        assert_eq!(error, None);
        model.state().body("Body1").unwrap().clone()
    };
    let (both, one, whole) = (body(true, &[left, right]), body(true, &[right]), body(false, &[[20., 10., 40.]]));
    // The middle of the edge between the right round and the top.
    let rounds: Vec<usize> =
        crate::naming::edge_names(&both).iter().enumerate().filter(|(_, n)| n.starts_with("F12:") && n.ends_with("|F2:+z")).map(|(i, _)| i).collect();
    let picks: Vec<Vec3> = rounds.iter().map(|&i| solidcraft_kernel::edge_middle(&both.body, i).unwrap().unwrap()).collect();
    assert_eq!(picks.len(), 2, "{:#?}", crate::naming::edge_names(&both));
    let pick = picks.into_iter().max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();

    let of = |bodies: &[&ModelBody]| {
        let mut state = ModelState::default();
        state.bodies = bodies.iter().map(|b| (*b).clone()).collect();
        let face = crate::name_lookup::locate_face(&state, FACE, pick).map(|hit| hit.body);
        (face, crate::split_since::edge(state.bodies.iter().enumerate(), &edge, pick).map(|(body, _)| body))
    };
    assert_eq!(of(&[&both]), (None, None), "it fits a round on each piece");
    assert_eq!(of(&[&both, &one]), (None, None), "a name that fits two on one body is none of them");
    assert_eq!(of(&[&one]), (Some(0), Some(0)));
    assert_eq!(of(&[&one, &one]), (None, None), "two copies in one place");
    assert_eq!(of(&[&one, &whole]).0, Some(1), "the copy that has the name");
    let asked = |b: &ModelBody| crate::name_lookup::locate_edge(b, &edge, pick).is_ok();
    assert_eq!([&both, &one, &whole].map(asked), [false, false, true], "asked body by body, the copy alone has it");

    // A fillet that names no body finds it among several the same way.
    let fillet: crate::Feature = serde_json::from_value(serde_json::json!({
        "id": 13, "name": "B13", "type": "fillet", "radius": "0.2", "edges": [[pick.x, pick.y, pick.z]], "edge_names": [&edge],
        "edge_refs": [{"dir": [0., 0., 0.], "min": [0., 0., 0.], "max": [40., 40., 40.]}],
    }))
    .unwrap();
    let kept = |bodies: [&ModelBody; 2]| {
        let mut state = ModelState::default();
        state.bodies = bodies.map(ModelBody::clone).into_iter().collect();
        crate::lost_blend_picks(&Document::default(), &state, &fillet).is_ok_and(|lost| lost.is_empty())
    };
    let other = body(true, &[left]);
    assert_eq!([kept([&other, &one]), kept([&other, &whole]), kept([&one, &both])], [true, true, false]);

    let (_, error) = design(true, &[left, right], Some(pick));
    let (id, message) = error.expect("the edge is lost");
    assert!(id == 13 && message.contains("no longer exists as it was picked; reselect it"), "{id}: {message}");
}

#[test]
fn a_face_saved_with_a_neighbour_since_named_by_index_is_found_at_its_pick() {
    // #20027: a sweep along a plate's top edges round a rounded corner. History names the faces
    // past the bend by index (#18481); 0.44 named them from geometry, and the bend's top as the
    // piece of the sweep's top between its two sides. A hole saved there by 0.44 keeps that name.
    const SAVED: &str = "F4:side:l3#[F4:side:l2,F4:side:l4]";
    let pick = Vec3::new(99.1, 58.75, 14.);
    let design = |hole: bool| {
        let mut features = serde_json::json!([
            {"id": 1, "name": "plate", "type": "box", "body_names": ["plate"], "corner": [0, 0, 0], "length": "100", "width": "60", "height": "10", "operation": "new_body"},
            {
                "id": 2, "name": "corner", "type": "fillet", "radius": "3", "tangent_chain": false, "edges": [[100., 60., 5.]],
                "edge_names": ["F1:+x|F1:+y"], "edge_refs": [{"dir": [0., 0., 1.], "min": [0., 0., 0.], "max": [100., 60., 10.]}]
            },
            {
                "id": 3, "name": "profile", "type": "sketch", "plane": {"name": "YZ", "type": "origin"},
                "sketch": {
                    "points": [
                        {"fixed": true, "id": "origin", "pos": [0., 0.]},
                        {"fixed": false, "id": "p1", "pos": [58., 10.]},
                        {"fixed": false, "id": "p2", "pos": [60., 10.]},
                        {"fixed": false, "id": "p3", "pos": [60., 14.]},
                        {"fixed": false, "id": "p4", "pos": [58., 14.]}
                    ],
                    "curves": [
                        {"a": 1, "b": 2, "construction": false, "id": "l1", "type": "line"},
                        {"a": 2, "b": 3, "construction": false, "id": "l2", "type": "line"},
                        {"a": 3, "b": 4, "construction": false, "id": "l3", "type": "line"},
                        {"a": 4, "b": 1, "construction": false, "id": "l4", "type": "line"}
                    ],
                    "constraints": [],
                    "counters": {"l": 4}
                }
            },
            {
                "id": 4, "name": "sweep", "type": "sweep", "body_names": ["swept"], "operation": "new_body", "sketch": 3, "profiles": {"type": "all"},
                "path": [], "path_sketch": 0, "path_body": "plate", "path_edges": [[50., 60., 10.], [99.12132, 59.12132, 10.], [100., 30., 10.]]
            }
        ]);
        if let Some(list) = features.as_array_mut().filter(|_| hole) {
            list.push(serde_json::json!({
                "id": 5, "name": "pin-hole", "type": "hole", "depth": "1", "diameter": "0.5", "direction": [0., 0., -1.],
                "face_names": [SAVED], "hole": {"type": "simple"}, "position": [pick.x, pick.y, pick.z]
            }));
        }
        let doc = Document { features: serde_json::from_value(features).unwrap(), ..Document::default() };
        let doc = crate::format::read(&doc.to_json()).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        model
    };
    let swept = design(false);
    assert!(swept.result(4).unwrap().error.is_none(), "{:?}", swept.result(4));
    let state = swept.state();
    let body = state.body("swept").unwrap();
    let names = crate::naming::names(body);
    let hit = crate::name_lookup::locate_face(&state, SAVED, pick).unwrap_or_else(|| panic!("{SAVED}: {:?}", names.faces));
    assert!(hit.on_point, "the face under the saved pick");
    assert_eq!(names.faces.get(hit.face).map(String::as_str), Some("F4:side:l3"), "{:?}", names.faces);
    // The same name at a point on another piece of the sweep's top (the first leg's) finds nothing.
    assert!(crate::name_lookup::locate_face(&state, SAVED, Vec3::new(50., 59., 14.)).is_none(), "{:?}", names.faces);

    let saved = design(true);
    assert!(saved.result(5).unwrap().error.is_none(), "{:?}", saved.result(5));
}

/// #18459: an edge picked on the start cap of a one-sided extrude is still found once an edit
/// makes the extrude symmetric, on the cap at the end where the start cap lay, facing the same
/// way: the low cap of an extrude that went along the sketch normal, the high cap of one that went
/// against it. A symmetric extrude that does not know the way it went finds no `start` edge.
#[test]
fn an_edge_on_the_start_cap_is_found_when_the_extrude_becomes_symmetric() {
    let evaluate = |doc: &Document| {
        let mut model = crate::Model::new();
        model.evaluate(doc);
        model
    };
    let one_sided = |direction: &str| {
        let doc = Document {
            features: serde_json::from_value(serde_json::json!([
                {
                    "id": 1, "name": "Sketch1", "type": "sketch", "plane": {"name": "XY", "type": "origin"},
                    "sketch": {
                        "points": [
                            {"fixed": true, "id": "origin", "pos": [0., 0.]},
                            {"fixed": false, "id": "p1", "pos": [0., 0.]},
                            {"fixed": false, "id": "p2", "pos": [10., 0.]},
                            {"fixed": false, "id": "p3", "pos": [10., 16.1]},
                            {"fixed": false, "id": "p4", "pos": [0., 16.1]}
                        ],
                        "curves": [
                            {"a": 1, "b": 2, "construction": false, "id": "l1", "type": "line"},
                            {"a": 2, "b": 3, "construction": false, "id": "l2", "type": "line"},
                            {"a": 3, "b": 4, "construction": false, "id": "l3", "type": "line"},
                            {"a": 4, "b": 1, "construction": false, "id": "l4", "type": "line"}
                        ],
                        "constraints": [],
                        "counters": {"k": 0, "l": 4, "p": 4}
                    }
                },
                {
                    "id": 2, "name": "Extrude1", "type": "extrude", "body_names": ["Body1"],
                    "extent": {"convention": "total_distance", "direction": direction, "distance": "6"},
                    "operation": "new_body", "profiles": {"loops": [["l1", "l2", "l3", "l4"]], "type": "curves"}, "sketch": 1
                }
            ]))
            .unwrap(),
            ..Document::default()
        };
        crate::format::read(&doc.to_json()).unwrap()
    };
    // The start cap lies on the sketch plane, where the edge was picked.
    let near = Vec3::new(0., 8.05, 0.);
    for (direction, way, high) in [("positive", crate::Direction::Positive, false), ("negative", crate::Direction::Negative, true)] {
        let doc = one_sided(direction);
        let model = evaluate(&doc);
        let state = model.state();
        let names = crate::naming::edge_names(state.body("Body1").unwrap());
        let picked = names.iter().find(|n| n.contains("F2:start") && n.contains("F2:side:l4")).expect("the side's edge on the start cap").clone();
        // The edit makes it symmetric and records the way it went.
        let old = doc.feature(2).unwrap().clone();
        let mut new = old.clone();
        if let crate::FeatureKind::Extrude { extent, .. } = &mut new.kind {
            extent.direction = crate::Direction::Symmetric;
        }
        crate::keep_one_sided_direction(&model, &old, &mut new);
        let crate::FeatureKind::Extrude { extent, .. } = &new.kind else { panic!("an extrude") };
        assert_eq!(extent.one_sided_direction, Some(way), "{direction}");
        let mut symmetric = doc.clone();
        *symmetric.feature_mut(2).unwrap() = new.clone();
        let model = evaluate(&symmetric);
        let state = model.state();
        let hit = crate::name_lookup::locate_edge(state.body("Body1").unwrap(), &picked, near).unwrap_or_else(|e| panic!("{picked}: {e}"));
        assert_eq!(hit.point.z > 0.0, high, "{direction}: the edge on the cap facing the way the start cap did: {:?}", hit.point);
        // Without the record no cap answers to `start`.
        if let crate::FeatureKind::Extrude { extent, .. } = &mut symmetric.feature_mut(2).unwrap().kind {
            extent.one_sided_direction = None;
        }
        let model = evaluate(&symmetric);
        let state = model.state();
        assert!(crate::name_lookup::locate_edge(state.body("Body1").unwrap(), &picked, near).is_err(), "{direction}: {picked}");
    }
}

/// #22522: a projected edge keeps its curve where a later edit makes a cut touch the round side
/// it lies on. The block's round side is highest at y = 28.5; the slope cut's corner is moved
/// from beyond it to exactly that height, so the tool touches the side along one line and the
/// kernel leaves a vertex there: the edge between the round side and the slope becomes two. The
/// saved name then found neither piece, the sketch failed with "projected edge … is lost", and
/// everything built on it failed too. The two pieces are still that one edge, so the sketch keeps
/// its curve, with its id and its points, however the edge is seen: as an arc, a spline or a line.
#[test]
fn a_projected_edge_keeps_its_curve_where_a_cut_put_a_vertex_on_it() {
    let (radius, half, top, low, rise) = (105., 33., 28.5, 0.5, 1.467_417_819_925_146_2);
    let centre = Vec2::new(0., top - radius);
    let corner = centre.y + f64::sqrt(radius * radius - half * half);
    let point = |id: &str, x: f64, y: f64| serde_json::json!({"fixed": false, "id": id, "pos": [x, y]});
    let line = |id: &str, a: usize, b: usize| serde_json::json!({"a": a, "b": b, "construction": false, "id": id, "type": "line"});
    let extrude = |id: u64, name: &str, sketch: u64, curves: &[&str], extent: serde_json::Value, operation: &str, body: &str| {
        serde_json::json!({
            "id": id, "name": name, "type": "extrude", "body_names": [body], "extent": extent, "operation": operation,
            "profiles": {"loops": [curves], "type": "curves"}, "sketch": sketch
        })
    };
    let block = |end: f64| {
        let doc = Document {
            features: serde_json::from_value(serde_json::json!([
                {
                    "id": 1, "name": "Plan", "type": "sketch", "plane": {"name": "XY", "type": "origin"},
                    "sketch": {
                        "points": [
                            {"fixed": true, "id": "origin", "pos": [0., 0.]},
                            point("p1", -half, corner), point("p2", -half, 0.), point("p3", half, 0.), point("p4", half, corner),
                            point("p5", centre.x, centre.y)
                        ],
                        "curves": [
                            line("l1", 1, 2), line("l2", 2, 3), line("l3", 3, 4),
                            {"a": 4, "b": 1, "c": 5, "construction": false, "id": "a1", "type": "arc"}
                        ],
                        "constraints": [], "counters": {"a": 1, "k": 0, "l": 3, "p": 5}
                    }
                },
                extrude(2, "Block", 1, &["l1", "l2", "l3", "a1"], serde_json::json!({"convention": "total_distance", "direction": "positive", "distance": "60"}), "new_body", "Body1"),
                {
                    "id": 3, "name": "Side", "type": "sketch", "plane": {"name": "YZ", "type": "origin"},
                    "sketch": {
                        "points": [
                            {"fixed": true, "id": "origin", "pos": [0., 0.]},
                            point("p1", low, 0.), point("p2", end, rise * (end - low) / (top - low)), point("p3", end, 0.)
                        ],
                        "curves": [line("l1", 1, 2), line("l2", 2, 3), line("l3", 3, 1)],
                        "constraints": [], "counters": {"k": 0, "l": 3, "p": 3}
                    }
                },
                extrude(4, "Slope", 3, &["l1", "l2", "l3"], serde_json::json!({"distance": "0", "convention": "total_distance", "direction": "symmetric", "through_all": true}), "cut", "Body1"),
            ]))
            .unwrap(),
            ..Document::default()
        };
        crate::format::read(&doc.to_json()).unwrap()
    };
    let evaluate = |doc: &Document| {
        let mut model = crate::Model::new();
        model.evaluate(doc);
        model
    };
    // The edge between the round side and the slope, clear of its middle where the cut will touch.
    let x = 10.;
    let y = centre.y + f64::sqrt(radius * radius - x * x);
    let pick = Vec3::new(x, y, rise * (y - low) / (top - low));
    let whole = block(top + 5.);
    let state = evaluate(&whole).state();
    // On the ground plane the edge is an arc of the round side, from the front a slanted circle's
    // arc (a weighted spline), and from the side a line it folds back over.
    let mut saved = Vec::new();
    for plane in [Plane::XY, Plane::XZ, Plane::YZ] {
        let source = LinkSource::Edge { body: "Body1".into(), at: pick };
        let resolved = crate::project::resolve(&whole, &BTreeMap::new(), &state, &plane, LinkKind::Project, &source).unwrap();
        let name = crate::project::resolved_edge_name(&state, &resolved).unwrap();
        assert!(!name.contains('~'), "the edge is whole: {name}");
        let mut sketch = Sketch::default();
        let link = sketch.add_link(LinkKind::Project, resolved.source.clone(), &resolved.geom).unwrap();
        sketch.links.iter_mut().find(|l| l.id == link).unwrap().edge_name = Some(name.clone());
        saved.push((plane, sketch, link, name));
    }
    let kinds: Vec<_> = saved.iter().map(|(_, sketch, link, _)| sketch.curve_link_geom(sketch.link_curves(link)[0]).unwrap()).collect();
    assert!(matches!(kinds[..], [LinkGeom::Arc { .. }, LinkGeom::Spline { .. }, LinkGeom::Line(..)]), "{kinds:?}");

    // The edit: the slope's corner moves onto the round side's highest line.
    let touching = block(top);
    let state = evaluate(&touching).state();
    let points = |g: &LinkGeom| match g {
        LinkGeom::Line(a, b) => vec![*a, *b],
        LinkGeom::Arc { c, a, b } => vec![*c, *a, *b],
        LinkGeom::Spline { pts, nurbs, .. } => {
            let weights = nurbs.iter().flat_map(|n| &n.weights).map(|w| Vec2::new(*w, 0.));
            pts.iter().copied().chain(weights).collect()
        }
        other => panic!("{other:?}"),
    };
    for ((plane, before, link, name), was) in saved.iter().zip(&kinds) {
        let split = crate::naming::edge_names(state.body("Body1").unwrap()).iter().filter(|n| n.starts_with(&format!("{name}~"))).count();
        assert_eq!(split, 2, "the cut put a vertex on the edge");
        let mut after = before.clone();
        let placed = crate::project::Placed { component: 0, raw: &state };
        let warnings = crate::project::refresh_sketch_links(&touching, &BTreeMap::new(), placed, &state, plane, &mut after, None, None, None)
            .expect("the edge is found");
        assert_eq!(warnings, Vec::<String>::new(), "nothing about the curve changed: {was:?}");
        let now = after.link(link).unwrap();
        assert!(!now.lost && now.edge_name.as_deref() == Some(name.as_str()), "the whole edge's name is kept");
        let curves = |sketch: &Sketch| sketch.link_curves(link).iter().map(|i| sketch.curves[*i].id.clone()).collect::<Vec<_>>();
        assert_eq!(curves(&after), curves(before), "the curve keeps its id");
        let is = after.curve_link_geom(after.link_curves(link)[0]).unwrap();
        assert_eq!(std::mem::discriminant(&is), std::mem::discriminant(was), "{was:?} -> {is:?}");
        let (is, was) = (points(&is), points(was));
        // The pieces end within the body's tolerance of the vertex, so the whole does as well.
        assert!(is.len() == was.len() && is.iter().zip(&was).all(|(p, q)| p.dist(*q) < 1e-5), "{was:?} -> {is:?}");
    }
}

/// #44698: a 30 × 20 slab 3 high, its sides tapered by `T`, with a block of the same outline 21 high
/// joined on top. At `T` = 0 each side of the block is in one plane with the slab's side under it,
/// so the join makes one face of the two, named after the slab's (feature 2), and each upright
/// corner is one edge 24 long. A sketch projects the front left corner edge picked on the block's
/// part (`[0, 0, 12]`), the front face picked on the block's part too (`[15, 0, 12]`), and the back
/// left corner edge picked on the slab's part (`[0, 20, 1.5]`). Another sketch is placed on the
/// front face at `[15, 0, 12]`.
///
/// At `T` = 1° the slab's sides lean out and the block's stay upright: each side and each corner
/// is two again. The names find the slab's pieces, and the links and the sketch plane keep them:
/// the front left edge link keeps the slab's corner, from `z` = 0 to 3. The picks on the block's
/// part lie on the block's pieces now, which no name of the slab's finds: its corner edge from
/// `z` = 3 to 24 at `x` = `y` = 0, between its sides drawn by the lines `l1` and `l4`, and its
/// front side, drawn by `l1` (feature 4). Each of those references says so. The pick on the slab's
/// part still lies on the slab's piece: that one says nothing. With the block moved off the picks
/// as well, by less than a pick reaches, no piece holds them, and nothing is said.
#[test]
fn a_reference_picked_on_a_join_an_edit_parts_again_says_where_its_pick_lies() {
    let point = |id: &str, x: f64, y: f64| serde_json::json!({"fixed": false, "id": id, "pos": [x, y]});
    let line = |id: &str, a: usize, b: usize| serde_json::json!({"a": a, "b": b, "construction": false, "id": id, "type": "line"});
    let outline = |id: u64, name: &str, plane: serde_json::Value| {
        serde_json::json!({
            "id": id, "name": name, "type": "sketch", "plane": plane,
            "sketch": {
                "points": [
                    {"fixed": true, "id": "origin", "pos": [0., 0.]},
                    point("p1", 0., 0.), point("p2", 30., 0.), point("p3", 30., 20.), point("p4", 0., 20.)
                ],
                "curves": [line("l1", 1, 2), line("l2", 2, 3), line("l3", 3, 4), line("l4", 4, 1)],
                "constraints": [], "counters": {"k": 0, "l": 4, "p": 4}
            }
        })
    };
    let raised = serde_json::json!({"type": "custom", "plane": {"origin": [0., 0., 3.], "x_dir": [1., 0., 0.], "y_dir": [0., 1., 0.]}});
    let doc = Document {
        features: serde_json::from_value(serde_json::json!([
            outline(1, "Base", serde_json::json!({"name": "XY", "type": "origin"})),
            {
                "id": 2, "name": "Slab", "type": "extrude", "body_names": ["Body1"], "operation": "new_body", "sketch": 1,
                "extent": {"convention": "total_distance", "direction": "positive", "distance": "3", "taper": "T"},
                "profiles": {"type": "all"}
            },
            outline(3, "Up", raised),
            {
                "id": 4, "name": "Block", "type": "extrude", "operation": "join", "sketch": 3,
                "extent": {"convention": "total_distance", "direction": "positive", "distance": "21"},
                "profiles": {"type": "all"}
            },
        ]))
        .unwrap(),
        params: vec![crate::Param { name: "T".into(), expr: "0 deg".into(), unit: "deg".into(), comment: String::new(), model: false }],
        ..Document::default()
    };
    let mut doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let body = state.body("Body1").unwrap();

    // The sketch beside the front face, and its links as Project makes them.
    let side = Plane::new(Vec3::new(0., -5., 0.), Vec3::X, Vec3::Z).unwrap();
    let (on_block, on_slab, front) = (Vec3::new(0., 0., 12.), Vec3::new(0., 20., 1.5), Vec3::new(15., 0., 12.));
    let mut sketch = Sketch::default();
    let mut links = Vec::new();
    for source in [
        LinkSource::Edge { body: "Body1".into(), at: on_block },
        LinkSource::Edge { body: "Body1".into(), at: on_slab },
        LinkSource::Face { body: "Body1".into(), at: front },
    ] {
        let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &state, &side, LinkKind::Project, &source).unwrap();
        let edge_name = crate::project::resolved_edge_name(&state, &resolved);
        let face_name = match (&resolved.source, resolved.face_index) {
            (LinkSource::Face { at, .. }, Some(index)) => body.picked_face_name(index, *at),
            (LinkSource::Face { at, .. }, None) => crate::naming::face_name_at_body(body, *at),
            _ => None,
        };
        let link = sketch.add_link(LinkKind::Project, resolved.source.clone(), &resolved.geom).unwrap();
        sketch.set_link_curve_edges(&link, &resolved.geom, &resolved.edge_names);
        let held = sketch.links.iter_mut().find(|l| l.id == link).unwrap();
        held.edge_name = edge_name;
        held.face_name = face_name;
        links.push(link);
    }
    let names: Vec<_> = sketch.links.iter().map(|l| (l.edge_name.clone(), l.face_name.clone())).collect();
    assert_eq!(
        names,
        [
            (Some("F2:side:l1|F2:side:l4".to_string()), None),
            (Some("F2:side:l3|F2:side:l4".to_string()), None),
            (None, Some("F2:side:l1".to_string()))
        ],
        "the join names each side after the slab's"
    );
    let beside = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Custom { plane: side }, sketch }, Some("Beside")).unwrap();

    // The sketch on the front face, as Create Sketch puts it there.
    let index = body.body.face_at_point(front).unwrap().unwrap();
    let picked = body.body.face_plane(index).or_else(|| body.body.planar_face(index)).unwrap();
    let anchor = doc.capture_face_anchor_at((&*state, front), body, index, &picked, &[], 0, &[]).unwrap();
    let plane =
        PlaneRef::Face { plane: picked, at: front, name: body.picked_face_name(index, front), anchor: Some(Box::new(anchor)), centred: false };
    let on_face = doc.add_feature(crate::FeatureKind::Sketch { plane, sketch: Sketch::default() }, Some("OnFace")).unwrap();

    model.evaluate(&doc);
    for id in [beside, on_face] {
        let result = model.result(id).unwrap();
        assert!(result.error.is_none() && result.warning.is_none(), "{result:?}");
    }

    doc.set_param("T", "1 deg", None, None).unwrap();
    model.evaluate(&doc);
    let said = |id: u64| {
        let result = model.result(id).unwrap();
        assert!(result.error.is_none(), "{result:?}");
        result.warning.clone().unwrap_or_default()
    };
    let beside_said = said(beside);
    let edge = "projected edge `F2:side:l1|F2:side:l4` is no longer where it was picked: the point lies on edge \
                `F4:side:l1|F4:side:l4` now; pick that edge again if it is the one meant";
    let face = "projected face `F2:side:l1` is no longer where it was picked: the point lies on face `F4:side:l1` now; \
                pick that face again if it is the one meant";
    assert!(beside_said.contains(edge) && beside_said.contains(face), "{beside_said}");
    assert!(!beside_said.contains("F2:side:l3|F2:side:l4"), "the pick on the slab's part is still on its piece: {beside_said}");
    let on_face_said = said(on_face);
    assert!(
        on_face_said.contains(
            "face `F2:side:l1` is no longer where it was picked: the point lies on face `F4:side:l1` now; pick that face again if it is the one meant"
        ),
        "{on_face_said}"
    );

    // The name still decides: the edge link keeps the slab's corner, 3 high.
    let state = model.state();
    let solved = state.sketches.iter().find(|s| s.feature == beside).unwrap();
    let curves = solved.sketch.link_curves(&links[0]);
    let [curve] = curves.as_slice() else { panic!("{curves:?}") };
    let Some(LinkGeom::Line(a, b)) = solved.sketch.curve_link_geom(*curve) else { panic!("not a line") };
    let (low, high) = (a.y.min(b.y), a.y.max(b.y));
    assert!(low.abs() < 1e-6 && (high - 3.).abs() < 1e-6, "{a:?} {b:?}");

    // The block moved by 0.01 along x and along y as well (its sketch's plane): its corner is then
    // 0.01 × √2 ≈ 0.014 from the pick, nearer than a pick reaches (2e-3 of the body's box diagonal,
    // about 0.087) but off the point, and its front side is 0.01 off it. Nothing holds the pick
    // any more, as when the block's piece leans off it: nothing is said.
    let Some(crate::FeatureKind::Sketch { plane: PlaneRef::Custom { plane }, .. }) = doc.feature_mut(3).map(|f| &mut f.kind) else {
        panic!("the block's sketch")
    };
    *plane = Plane::new(Vec3::new(0.01, 0.01, 3.), Vec3::X, Vec3::Y).unwrap();
    model.evaluate(&doc);
    for id in [beside, on_face] {
        let result = model.result(id).unwrap();
        let told = result.warning.clone().unwrap_or_default();
        assert!(result.error.is_none() && !told.contains("is no longer where it was picked"), "{result:?}");
    }
}

/// #22522: the pieces of a split edge are read as one curve only where they are one: end to end
/// on the same line, circle or spline, in whatever order and direction the body lists them.
#[test]
fn the_pieces_of_a_split_edge_join_only_into_the_curve_they_lie_on() {
    use crate::project::joined_pieces;
    let v = Vec2::new;
    let on = |degrees: f64| v(1., 2.) + v(degrees.to_radians().det_cos(), degrees.to_radians().det_sin()) * 40.;
    let arc = |from: f64, to: f64| LinkGeom::Arc { c: v(1., 2.), a: on(from), b: on(to) };
    let line = |a: f64, b: f64| LinkGeom::Line(v(a, 2. * a), v(b, 2. * b));
    let same = |got: Option<LinkGeom>, want: LinkGeom| match (got, want) {
        (Some(LinkGeom::Line(a, b)), LinkGeom::Line(p, q)) => a.dist(p) < 1e-9 && b.dist(q) < 1e-9,
        (Some(LinkGeom::Arc { c, a, b }), LinkGeom::Arc { c: o, a: p, b: q }) => c.dist(o) < 1e-9 && a.dist(p) < 1e-9 && b.dist(q) < 1e-9,
        (Some(LinkGeom::Circle(c, r)), LinkGeom::Circle(o, q)) => c.dist(o) < 1e-9 && (r - q).abs() < 1e-9,
        _ => false,
    };
    // Arcs in any order, also past half a turn and through the angle where the turn starts again.
    assert!(same(joined_pieces(&[arc(170., 200.), arc(20., 90.), arc(90., 170.)]), arc(20., 200.)));
    assert!(same(joined_pieces(&[arc(10., 250.), arc(300., 10.), arc(250., 280.)]), arc(300., 280.)));
    assert!(same(joined_pieces(&[arc(10., 250.), arc(250., 10.)]), LinkGeom::Circle(v(1., 2.), 40.)), "a closed chain is the circle");
    // A line's pieces run whichever way; the line keeps the first one's direction.
    assert!(same(joined_pieces(&[line(3., 5.), line(3., -4.), line(9., 5.)]), line(-4., 9.)));
    // An arc seen edge on folds back over its own end.
    assert!(same(joined_pieces(&[line(0., 5.), line(5., 2.)]), line(0., 5.)));
    // Not one curve: a gap, another circle, a bend, a parallel line, and unlike kinds.
    assert_eq!(joined_pieces(&[arc(20., 90.), arc(91., 170.)]), None);
    assert_eq!(joined_pieces(&[line(0., 5.), line(5.1, 9.)]), None);
    assert_eq!(joined_pieces(&[arc(20., 90.), LinkGeom::Arc { c: v(1., 2.01), a: on(90.), b: on(170.) }]), None);
    assert_eq!(joined_pieces(&[line(0., 5.), LinkGeom::Line(v(5., 10.), v(9., 18.1))]), None);
    assert_eq!(joined_pieces(&[line(0., 5.), LinkGeom::Line(v(5., 10.01), v(9., 18.01))]), None);
    assert_eq!(joined_pieces(&[line(0., 5.), arc(20., 90.)]), None);
    assert_eq!(joined_pieces(&[]), None);
    // A spline cut in three at its knots comes back on the control points it had; without its
    // middle it does not.
    let knots = vec![0., 0., 0., 0., 0.4, 0.7, 1., 1., 1., 1.];
    let whole = solidcraft_kernel::projection::PlanarSpline {
        degree: 3,
        knots: knots.clone(),
        points: vec![v(0., 0.), v(5., 18.), v(25., -5.), v(40., 9.), v(45., 20.), v(50., 1.)],
        weights: vec![1., 0.8, 1.4, 0.9, 1.1, 1.],
    };
    let piece = |s: &solidcraft_kernel::projection::PlanarSpline| LinkGeom::Spline {
        pts: s.points.clone(),
        control: true,
        degree: 3,
        periodic: false,
        nurbs: Some(solidcraft_sketch::Nurbs { knots: s.knots.clone(), weights: s.weights.clone() }),
    };
    let nurbs = solidcraft_sketch::Nurbs { knots, weights: whole.weights.clone() };
    let at = |t: f64| solidcraft_sketch::spline_point_mode(&whole.points, true, 3, false, Some(&nurbs), t);
    let cut = solidcraft_kernel::projection::split_spline_at(&whole, &[at(0.4), at(0.7)], 1e-3).unwrap().unwrap();
    let [first, middle, last] = cut.iter().map(piece).collect::<Vec<_>>().try_into().unwrap();
    let Some(LinkGeom::Spline { pts, degree: 3, nurbs: Some(joined), .. }) = joined_pieces(&[last.clone(), first.clone(), middle]) else {
        panic!("one spline")
    };
    assert_eq!(pts.len(), whole.points.len(), "no joint is left: {pts:?}");
    for i in 0..=64 {
        let t = f64::from(i) / 64.;
        let p = solidcraft_sketch::spline_point_mode(&pts, true, 3, false, Some(&joined), t);
        assert!(p.dist(at(t)) < 1e-7, "t = {t}: {p:?} against {:?}", at(t));
    }
    assert_eq!(joined_pieces(&[first, last]), None);
}

/// #36831 review: a piece of a split arc can be shorter than the gap its ends are compared within
/// (0.014 µm here, against 0.02 µm). Its start then lies on its own end too, and the half circle it
/// belongs to was read as closed, a whole circle in the sketch. The pieces are one arc in any order,
/// the short one first, last or between the others, and one circle only where they go all round. Two
/// short pieces side by side (5 nm each on a circle of radius 100) lie on each other's ends as well.
#[test]
fn a_short_piece_never_closes_the_open_arc_it_belongs_to() {
    use crate::project::joined_pieces;
    let on = |degrees: f64| Vec2::new(degrees.to_radians().det_cos(), degrees.to_radians().det_sin()) * 40.;
    let c = Vec2::new(0., 0.);
    let arc = |from: f64, to: f64| LinkGeom::Arc { c, a: on(from), b: on(to) };
    let short = 0.00002;
    assert!(on(0.).dist(on(short)) < 2e-5, "within the gap");
    for (pieces, from, to) in [
        ([arc(0., short), arc(short, 90.), arc(90., 180.)], 0., 180.),
        ([arc(0., 90.), arc(90., 180. - short), arc(180. - short, 180.)], 0., 180.),
        ([arc(0., 90.), arc(90., 90. + short), arc(90. + short, 180.)], 0., 180.),
    ] {
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let shuffled = order.map(|i| pieces[i].clone());
            let Some(LinkGeom::Arc { a, b, .. }) = joined_pieces(&shuffled) else {
                panic!("{order:?} of {pieces:?}: {:?}", joined_pieces(&shuffled))
            };
            assert!(a.dist(on(from)) < 1e-9 && b.dist(on(to)) < 1e-9, "{order:?} of {pieces:?}: {a:?} to {b:?}");
        }
    }
    let round = joined_pieces(&[arc(10., 10. + short), arc(10. + short, 10.)]);
    assert!(matches!(round, Some(LinkGeom::Circle(_, r)) if (r - 40.).abs() < 1e-9), "{round:?}");
    let wide = |radians: f64| Vec2::new(radians.det_cos(), radians.det_sin()) * 100.;
    let cuts = [0., 5e-8, 1e-7, std::f64::consts::PI].map(wide);
    let pieces = [0, 1, 2].map(|i| LinkGeom::Arc { c, a: cuts[i], b: cuts[i + 1] });
    for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        let joined = joined_pieces(&order.map(|i| pieces[i].clone()));
        let half = matches!(joined, Some(LinkGeom::Arc { a, b, .. }) if a.dist(cuts[0]) < 1e-9 && b.dist(cuts[3]) < 1e-9);
        assert!(half, "two short pieces first, {order:?}: {joined:?}");
    }
    // with the other half they go all round
    let whole = [pieces[2].clone(), LinkGeom::Arc { c, a: cuts[3], b: cuts[0] }, pieces[1].clone(), pieces[0].clone()];
    let round = joined_pieces(&whole);
    assert!(matches!(round, Some(LinkGeom::Circle(_, r)) if (r - 100.).abs() < 1e-9), "{round:?}");
}

/// #36831 review: two splines that only meet at the vertex, at a corner, are not the pieces of one.
/// Joined end to end they make a valid curve with the corner in it, which the sketch would have
/// taken for the lost edge. A circle's arc seen at a slant and cut at its quarter is one: as a
/// quadratic it has a knot of its own there with a copy for each degree, as a corner would, and
/// yet runs straight on.
#[test]
fn splines_that_meet_at_a_corner_are_not_the_pieces_of_one_edge() {
    use crate::project::joined_pieces;
    let spline = |degree: u8, points: &[[f64; 2]], weights: &[f64]| LinkGeom::Spline {
        pts: points.iter().map(|&[x, y]| Vec2::new(x, y)).collect(),
        control: true,
        degree,
        periodic: false,
        nurbs: Some(solidcraft_sketch::Nurbs {
            knots: [0., 1.].iter().flat_map(|&t| std::iter::repeat_n(t, usize::from(degree) + 1)).collect(),
            weights: weights.to_vec(),
        }),
    };
    let first = spline(3, &[[0., 0.], [1., 1.], [2., 1.], [3., 0.]], &[]);
    let turned = spline(3, &[[3., 0.], [3., 1.], [4., 2.], [5., 2.]], &[]);
    assert_eq!(joined_pieces(&[first.clone(), turned.clone()]), None, "a corner of 135°");
    assert_eq!(joined_pieces(&[turned, first.clone()]), None, "in either order");
    assert_eq!(joined_pieces(&[first, spline(3, &[[3., 0.], [2., 1.], [1., 3.], [0., 4.]], &[])]), None, "straight back");
    // A corner of 90° whose legs are shorter than the gap between two pieces, the next ones along one line.
    let fine = [spline(3, &[[-1., -1.], [-0.5, 0.], [-1e-6, 1e-6], [0., 0.]], &[]), spline(3, &[[0., 0.], [1e-6, 1e-6], [0.5, 0.], [1., -1.]], &[])];
    assert_eq!(joined_pieces(&fine), None, "a corner in the last micrometre");
    // Two quarters of the ellipse 40 by 20, from its right end over its top to its left end.
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let quarters =
        [spline(2, &[[40., 0.], [40., 20.], [0., 20.]], &[1., half, 1.]), spline(2, &[[0., 20.], [-40., 20.], [-40., 0.]], &[1., half, 1.])];
    let Some(LinkGeom::Spline { pts, degree: 2, nurbs: Some(nurbs), .. }) = joined_pieces(&quarters) else { panic!("one half of the ellipse") };
    for i in 0..=64 {
        let p = solidcraft_sketch::spline_point_mode(&pts, true, 2, false, Some(&nurbs), f64::from(i) / 64.);
        let (x, y) = (p.x / 40., p.y / 20.);
        assert!((x * x + y * y - 1.).abs() < 1e-9 && y > -1e-9, "{p:?} is off the ellipse");
    }
}

/// #13464: a mesh's flat patch outline drops a corner part way along a side, even when single
/// precision has moved it off the line (as an STL's corners are), and when the loop starts there.
#[test]
fn a_mesh_outline_drops_a_rounded_corner_part_way_along_a_side() {
    let single = |x: f64| f64::from(x as f32);
    // a, c and d make a triangle; b lies on its side a–c up to single-precision rounding.
    let a = Vec3::new(0.0, 0.0, 0.0);
    let b = Vec3::new(single(0.3), single(0.33), 0.0);
    let c = Vec3::new(1.0, single(1.1), 0.0);
    let d = Vec3::new(0.0, 2.0, 0.0);
    let off = (b - a).cross(c - a).len() / (c - a).len();
    assert!(off > 0.0 && off < 1e-7, "b is off the line only by rounding: {off}");
    // b first, so the outline's loop starts at it.
    let mesh =
        solidcraft_geom::Mesh { positions: vec![b, c, d, a], triangles: vec![[0, 1, 2], [0, 2, 3]], tri_face: vec![0, 0], ..Default::default() };
    let loops = crate::project3d::flat_outline(&mesh, Vec3::new(0.3, 0.8, 0.0));
    assert_eq!(loops.len(), 1, "{loops:?}");
    let corners = loops.first().unwrap();
    assert_eq!(corners.len(), 4, "three corners and the first again: {corners:?}");
    assert!(!corners.iter().any(|p| p.dist(b) < 1e-12), "the corner on the side is gone: {corners:?}");
    for p in [a, c, d] {
        assert!(corners.iter().any(|q| q.dist(p) < 1e-12), "{p:?} is a corner: {corners:?}");
    }
}

/// #13464: far from the origin, a small flat patch keeps its corners. A tolerance that grew with
/// the distance from the origin alone took every corner of a 1 × 1 square at x = 1 000 000 for one
/// on a straight side, and the face projected to nothing.
#[test]
fn a_small_mesh_patch_far_from_the_origin_keeps_its_corners() {
    let x = 1_000_000.0;
    let corners = [Vec3::new(x, 0.0, 0.0), Vec3::new(x + 1.0, 0.0, 0.0), Vec3::new(x + 1.0, 1.0, 0.0), Vec3::new(x, 1.0, 0.0)];
    let mesh =
        solidcraft_geom::Mesh { positions: corners.to_vec(), triangles: vec![[0, 1, 2], [0, 2, 3]], tri_face: vec![0, 0], ..Default::default() };
    let loops = crate::project3d::flat_outline(&mesh, Vec3::new(x + 0.5, 0.5, 0.0));
    assert_eq!(loops.len(), 1, "{loops:?}");
    assert_eq!(loops.first().map(Vec::len), Some(5), "four corners and the first again: {loops:?}");
}

/// A ring about Z from z = 0 to 10.1, its bore of radius 100 and its rim of radius 110, and the
/// sheet y = 60 across it. The sheet meets the bore where x² + 60² = 100², in the two upright
/// lines at x = ±80. It meets the ring's top in two lines along X instead.
fn ring_and_sheet() -> ModelState {
    use solidcraft_kernel::{BoolOp, boolean, cylinder, extrude_sheet};
    let disc = cylinder(Vec3::ZERO, Vec3::Z, 110., 10.1).unwrap();
    let bore = cylinder(Vec3::new(0., 0., -1.), Vec3::Z, 100., 13.).unwrap();
    let across = cad_values::Seg2::Line { a: Vec2::new(-150., 60.), b: Vec2::new(150., 60.) };
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Ring".into(), boolean(&disc, &bore, BoolOp::Cut).unwrap().unwrap(), 1));
    state.bodies.push(ModelBody::new("Sheet".into(), extrude_sheet(&Plane::XY, &[vec![across]], -5., 15.).unwrap(), 2));
    state
}

/// The lines where the face picked at `at` on `body` meets the sheet of [`ring_and_sheet`], each its
/// two ends, read from its exact curve and equal to the points drawn for it.
fn meets_sheet(state: &ModelState, body: &str, at: Vec3) -> crate::Result<Vec<[Vec3; 2]>> {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let face = LinkSource::Face { body: body.into(), at };
    let source = LinkSource::Intersection { a: Box::new(face), b: Box::new(LinkSource::Body { body: "Sheet".into() }) };
    let found = crate::project::resolve(&Document::default(), &BTreeMap::new(), state, &Plane::XY, LinkKind::Include, &source)?;
    assert_eq!(found.wires.len(), found.exact.len());
    let line = |(drawn, exact): (&Vec<Vec3>, &Vec<solidcraft_sketch::WireCurve>)| {
        let ([from, to], [piece]) = (drawn.as_slice(), exact.as_slice()) else { panic!("one straight piece: {drawn:?}") };
        let curve = solidcraft_kernel::record_curve(&piece.curve).unwrap();
        let [t0, t1] = piece.interval;
        let on = |t: f64| curve.point(t).unwrap();
        let ends = [on(t0), on(t1)];
        assert!(ends[0].dist(*from) < 1e-6 && ends[1].dist(*to) < 1e-6, "drawn as it is: {ends:?} {drawn:?}");
        for k in 1..8 {
            let p = on(t0 + (t1 - t0) * f64::from(k) / 8.);
            assert!(((p - ends[0]).len() + (ends[1] - p).len() - ends[0].dist(ends[1])).abs() < 1e-6, "straight: {p:?} of {ends:?}");
        }
        ends
    };
    Ok(found.wires.iter().zip(&found.exact).map(line).collect())
}

/// Whether `lines` are `want` and no others, in either order and direction.
fn are_lines(lines: &[[Vec3; 2]], want: [[Vec3; 2]; 2]) -> bool {
    let same = |[a, b]: [Vec3; 2], [c, d]: [Vec3; 2]| a.dist(c) + b.dist(d) < 1e-6 || a.dist(d) + b.dist(c) < 1e-6;
    lines.len() == 2 && want.iter().all(|w| lines.iter().filter(|l| same(**l, *w)).count() == 1)
}

/// The upright lines at ±`x` over the ring's whole height: a round wall's crossing.
fn upright(x: f64) -> [[Vec3; 2]; 2] {
    [x, -x].map(|x| [Vec3::new(x, 60., 0.), Vec3::new(x, 60., 10.1)])
}

/// Where the sheet meets the ring's rim: x² + 60² = 110².
fn rim_x() -> f64 {
    f64::from(110 * 110 - 60 * 60).sqrt()
}

/// Points of the circle x² + y² = 100² off the sheet y = 60, x and y a Pythagorean pair: exact to
/// rounding, all round the upper half, so they fall at the middle and at the ends of facets alike.
fn round_the_bore() -> Vec<[f64; 2]> {
    let pairs = [(3., 4., 5.), (5., 12., 13.), (8., 15., 17.), (7., 24., 25.), (20., 21., 29.), (12., 35., 37.), (9., 40., 41.), (28., 45., 53.)];
    let around = |(a, b, c): (f64, f64, f64)| [[a, b], [b, a], [-a, b], [-b, a]].map(|[x, y]| [100. * x / c, 100. * y / c]);
    pairs.into_iter().flat_map(around).filter(|[_, y]| (y - 60.).abs() > 1.).collect()
}

/// #40364: a point picked half way up the bore of a ring 20 thick lies 0.1 below its top once the
/// ring is 10.1 thick. It is still on the bore: x² + y² = 100². The bore's display triangles
/// leave it by more than 0.1 between their corners, so the top's triangles were nearer.
#[test]
fn an_intersection_side_picked_on_a_bore_near_its_edge_is_the_bore() {
    let state = ring_and_sheet();
    let wrong: Vec<_> = round_the_bore()
        .into_iter()
        .filter(|[x, y]| !are_lines(&meets_sheet(&state, "Ring", Vec3::new(*x, *y, 10.)).unwrap(), upright(80.)))
        .collect();
    assert!(wrong.is_empty(), "not the bore for the picks {wrong:?}");
}

/// #40364: a pick whose body is gone is on the body its point lies on, here half way up the bore.
/// A block inside the bore has an upright edge 0.05 from the point, nearer than the bore's display
/// triangles are between their corners.
#[test]
fn an_intersection_side_whose_body_is_gone_is_on_the_body_at_its_point() {
    let ring = ring_and_sheet();
    let wrong: Vec<_> = round_the_bore()
        .into_iter()
        .filter(|[x, y]| {
            // The block's far corner is the point moved 0.05 towards the axis: 100 · 0.9995 = 99.95.
            let (from, to) = (Vec3::ZERO, Vec3::new(x * 0.9995, y * 0.9995, 10.1));
            let mut state = ring.clone();
            state.bodies.insert(0, ModelBody::new("Block".into(), solidcraft_kernel::box_solid(from, to).unwrap(), 3));
            !are_lines(&meets_sheet(&state, "Gone", Vec3::new(*x, *y, 5.)).unwrap(), upright(80.))
        })
        .collect();
    assert!(wrong.is_empty(), "not the ring's bore for the picks {wrong:?}");
}

/// A click on a curved face saves a point of its display triangles. On the ring's rim that is up to
/// a thousandth of the ring's size, 0.31, inside the material: here 0.13, and 0.02 below the top. It
/// is off every face, and the triangles of the flat top lie in the top, so it is on the rim.
#[test]
fn an_intersection_side_clicked_on_the_rims_triangles_is_the_rim() {
    let state = ring_and_sheet();
    let k = (110. - 0.13) / 100.;
    let clicked = |[x, y]: [f64; 2]| Vec3::new(x * k, y * k, 10.08);
    let wrong: Vec<_> =
        round_the_bore().into_iter().filter(|p| !are_lines(&meets_sheet(&state, "Ring", clicked(*p)).unwrap(), upright(rim_x()))).collect();
    assert!(wrong.is_empty(), "not the rim for the picks {wrong:?}");
}

/// A point on the ring's flat top is on the top, however near the bore: here 0.02 from it.
#[test]
fn an_intersection_side_picked_on_a_flat_face_beside_a_bore_is_the_flat_face() {
    let state = ring_and_sheet();
    let along = [1., -1.].map(|side| [Vec3::new(side * 80., 60., 10.1), Vec3::new(side * rim_x(), 60., 10.1)]);
    for [x, y] in round_the_bore() {
        let at = Vec3::new(x * 1.0002, y * 1.0002, 10.1);
        let lines = meets_sheet(&state, "Ring", at).unwrap();
        assert!(are_lines(&lines, along), "not the top for the pick {at:?}: {lines:?}");
    }
}

/// A point far from the body it was picked on, as after a move, still finds the nearest face: from
/// (0, 40000, 5), over a hundred times the ring's size away, that is the rim.
#[test]
fn an_intersection_side_far_from_its_body_is_the_nearest_face() {
    let state = ring_and_sheet();
    let lines = meets_sheet(&state, "Ring", Vec3::new(0., 40_000., 5.)).unwrap();
    assert!(are_lines(&lines, upright(rim_x())), "{lines:?}");
}

/// With the picked body gone, a body far away does not change which face is nearest: (0, 100.5, 10.6)
/// is 0.5 above the ring's top and √(0.5² + 0.5²) from its bore, both more than the 0.31 the ring's
/// display triangles may leave it by. The box is 2000 wide, so its own may leave it by 3.4.
#[test]
fn an_intersection_side_whose_body_is_gone_ignores_the_size_of_a_far_body() {
    let mut state = ring_and_sheet();
    let along = [1., -1.].map(|side| [Vec3::new(side * 80., 60., 10.1), Vec3::new(side * rim_x(), 60., 10.1)]);
    let top = |state: &ModelState| meets_sheet(state, "Gone", Vec3::new(0., 100.5, 10.6)).unwrap();
    assert!(are_lines(&top(&state), along), "without the box: {:?}", top(&state));
    let far = solidcraft_kernel::box_solid(Vec3::new(10_000., 0., 0.), Vec3::new(12_000., 2_000., 2_000.)).unwrap();
    state.bodies.push(ModelBody::new("Far".into(), far, 3));
    assert!(state.bodies[2].display_tol() > 1. && state.bodies[0].display_tol() < 0.4, "the box's triangles are coarser");
    assert!(are_lines(&top(&state), along), "with the box: {:?}", top(&state));
}

/// A pick 2 mm above the ring, as left by a ring that got thinner, is on the top, 2 mm away, where the
/// bore and the rim are √(2² + 5²) away. All faces are measured in one pass: a kernel call for each
/// took 19 times as long on a plate with 1600 holes.
#[test]
fn an_intersection_side_off_its_body_measures_no_face_alone() {
    let state = ring_and_sheet();
    let along = [1., -1.].map(|side| [Vec3::new(side * 80., 60., 10.1), Vec3::new(side * rim_x(), 60., 10.1)]);
    let (lines, work) = crate::eval::cost_tests::measure(|| meets_sheet(&state, "Ring", Vec3::new(0., 105., 12.1)).unwrap());
    assert!(are_lines(&lines, along), "{lines:?}");
    assert_eq!(work.faces_alone, 0, "faces measured in a call of their own");
}

/// Work that was stopped chooses no face, even for a point that lies on one: some body may not
/// have been measured.
#[test]
fn a_stopped_search_for_a_picked_face_is_stopped() {
    let state = ring_and_sheet();
    let bodies: Vec<_> = state.bodies.iter().collect();
    let pick = || crate::project3d::picked_face(&bodies, Vec3::new(60., 80., 5.));
    assert!(pick().unwrap().is_some_and(|(b, _)| b.name == "Ring"));
    let stop = crate::kernel::Stop::new();
    stop.stop();
    let stopped = stop.within(pick).map(|found| found.map(|(_, face)| face));
    assert!(matches!(stopped, Err(crate::DocError::Kernel(crate::kernel::KernelError::Stopped(_)))), "{stopped:?}");
}

/// A face pick on a mesh body, which holds no exact face, is refused as one, not as a lost face.
#[test]
fn an_intersection_side_on_a_mesh_body_is_refused_as_a_mesh() {
    let mut state = ring_and_sheet();
    let corners = [Vec3::ZERO, Vec3::new(200., 0., 0.), Vec3::new(0., 200., 0.), Vec3::new(0., 0., 50.)];
    let sides = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
    let mesh = solidcraft_kernel::mesh_body(&corners, &sides).unwrap();
    state.bodies.push(ModelBody::new("Mesh".into(), mesh, 3));
    let refused = meets_sheet(&state, "Mesh", Vec3::new(50., 50., 0.)).unwrap_err().to_string();
    assert!(refused.contains("mesh") && !refused.contains("no longer exists"), "{refused}");
}

/// A ring turned from a rectangle on YZ about Z: each side of the rectangle makes one round face.
fn ring() -> Document {
    let doc = Document {
        features: serde_json::from_value(serde_json::json!([
            {
                "id": 1, "name": "Sketch1", "type": "sketch", "plane": {"name": "YZ", "type": "origin"},
                "sketch": {
                    "points": [
                        {"fixed": true, "id": "origin", "pos": [0., 0.]},
                        {"fixed": false, "id": "p1", "pos": [10., 0.]},
                        {"fixed": false, "id": "p2", "pos": [20., 0.]},
                        {"fixed": false, "id": "p3", "pos": [20., 5.]},
                        {"fixed": false, "id": "p4", "pos": [10., 5.]}
                    ],
                    "curves": [
                        {"a": 1, "b": 2, "construction": false, "id": "l1", "type": "line"},
                        {"a": 2, "b": 3, "construction": false, "id": "l2", "type": "line"},
                        {"a": 3, "b": 4, "construction": false, "id": "l3", "type": "line"},
                        {"a": 4, "b": 1, "construction": false, "id": "l4", "type": "line"}
                    ],
                    "constraints": [],
                    "counters": {"l": 4, "p": 4}
                }
            },
            {
                "id": 2, "name": "Revolve1", "type": "revolve", "body_names": ["Ring"], "angle": "360 deg",
                "axis": {"axis": "Z", "type": "world"}, "convention": "sketch_normal",
                "operation": "new_body", "profiles": {"type": "all"}, "sketch": 1
            }
        ]))
        .unwrap(),
        ..Document::default()
    };
    crate::format::read(&doc.to_json()).unwrap()
}

#[test]
fn numbered_edge_projection_recovers_the_edge_between_whole_faces() {
    // 0.30.1 split each round face of a revolve into numbered pieces; the edge between two of
    // them is now the edge between the two whole faces, at the same place.
    let doc = ring();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let at = Vec3::new(0., -20., 5.);
    let source = LinkSource::Edge { body: "Ring".into(), at };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &state, &Plane::XY, LinkKind::Project, &source).unwrap();
    let mut sketch = Sketch::default();
    let link = sketch.add_link(LinkKind::Project, source, &resolved.geom).unwrap();
    let numbered = "F2:side:l2#2|F2:side:l3#2";
    sketch.links[0].edge_name = Some(numbered.into());
    let curves = sketch.link_curves(&link).len();
    let saved = sketch.clone();

    let warnings = crate::project::refresh_links(&doc, &BTreeMap::new(), &state, &Plane::XY, &mut sketch).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(!sketch.links[0].lost);
    assert_eq!(sketch.links[0].edge_name.as_deref(), Some(numbered));
    assert_eq!(sketch.link_curves(&link).len(), curves);

    // Edges picked by fillets, holes and joints keep the name as picked.
    let body = state.body("Ring").unwrap();
    assert!(crate::naming::locate_edge(body, numbered, at).is_err(), "ordinary lookup stays strict");

    // The saved point on another edge (the inner rim): not this edge, so it asks to reselect.
    let mut elsewhere = saved;
    elsewhere.links[0].source = LinkSource::Edge { body: "Ring".into(), at: Vec3::new(0., -10., 5.) };
    let error = crate::project::refresh_links(&doc, &BTreeMap::new(), &state, &Plane::XY, &mut elsewhere).unwrap_err();
    assert!(lost_one(&error, numbered), "{error}");
}

/// #41339: an edge a link keeps by name is read from its exact curve alone. The body here has an
/// empty reference mesh, so nothing can come from display lines: the top rim of a disc of radius 50
/// about Z, picked at (30, 40, 2), is projected, included in 3D and cut at X = 30 (Y = ±40).
#[test]
fn a_named_edge_is_read_without_the_display_mesh() {
    let mut doc = Document::default();
    let disc = crate::FeatureKind::Cylinder {
        base: crate::point_expr(Vec3::ZERO),
        axis: crate::dir_expr(Vec3::Z),
        radius: "50".into(),
        height: "2".into(),
        operation: crate::Operation::NewBody,
        references: Vec::new(),
    };
    doc.add_feature(disc, None).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let mut state = ModelState::clone(&model.state());
    let body = state.bodies[0].clone().with_reference_mesh_for_test(solidcraft_geom::Mesh::default());
    let names = crate::naming::edge_name_index(&body).names.clone();
    let [rim] = names.iter().filter(|name| name.contains(":top") && name.contains(":side")).collect::<Vec<_>>()[..] else {
        panic!("one top rim: {names:?}")
    };
    let name = body.name.clone();
    state.bodies[0] = body;
    let refreshed = |kind, plane: &Plane, geom: &[LinkGeom], wires: &[Vec<Vec3>], at: Vec3| {
        let mut sketch = Sketch::default();
        let link = sketch.add_link_with_wires(kind, LinkSource::Edge { body: name.clone(), at }, geom, wires).unwrap();
        sketch.links[0].edge_name = Some(rim.clone());
        let warnings = crate::project::refresh_links(&doc, &BTreeMap::new(), &state, plane, &mut sketch).unwrap();
        assert!(warnings.is_empty() && !sketch.links[0].lost, "{kind:?}: {warnings:?}");
        (sketch, link)
    };
    let saved_point = |sketch: &Sketch| {
        let LinkSource::Edge { at, .. } = &sketch.links[0].source else { panic!("an edge") };
        *at
    };
    let (pick, circle) = (Vec3::new(30.0, 40.0, 2.0), LinkGeom::Circle(Vec2::ZERO, 50.0));

    let (sketch, link) = refreshed(LinkKind::Project, &Plane::XY, std::slice::from_ref(&circle), &[], pick);
    assert!(saved_point(&sketch).dist(pick) < 1e-9, "{:?}", saved_point(&sketch));
    let [curve] = sketch.link_curves(&link)[..] else { panic!("one curve") };
    let curve = sketch.curve_link_geom(curve).unwrap();
    assert!(matches!(curve, LinkGeom::Circle(c, r) if c.len() < 1e-9 && (r - 50.0).abs() < 1e-9), "{curve:?}");

    // Every point of a circle is as near its axis: any one of them is on the edge.
    let (sketch, _) = refreshed(LinkKind::Project, &Plane::XY, &[circle], &[], Vec3::new(0.0, 0.0, 2.0));
    let at = saved_point(&sketch);
    assert!((Vec2::new(at.x, at.y).len() - 50.0).abs() < 1e-9 && (at.z - 2.0).abs() < 1e-9, "{at:?}");

    let (sketch, link) = refreshed(LinkKind::Include, &Plane::XY, &[], &[vec![pick, Vec3::new(50.0, 0.0, 2.0)]], pick);
    assert!(saved_point(&sketch).dist(pick) < 1e-9, "{:?}", saved_point(&sketch));
    let [wire] = sketch.link_wires(&link)[..] else { panic!("one wire") };
    let wire = &sketch.wires[wire];
    assert_eq!(wire.exact.len(), 1, "the wire has the edge's own curve");
    assert_eq!(wire.pts.first(), wire.pts.last(), "the wire closes");
    for p in &wire.pts {
        assert!((Vec2::new(p.x, p.y).len() - 50.0).abs() < 1e-9 && (p.z - 2.0).abs() < 1e-9, "{p:?}");
    }
    let sag = wire.pts.windows(2).map(|w| 50.0 - ((w[0] + w[1]) * 0.5 - Vec3::new(0.0, 0.0, 2.0)).len()).fold(0.0, f64::max);
    assert!(sag <= state.bodies[0].display_tol(), "{sag}");
    // Once round: chords of at most 20 degrees are sin 10° / 10° = 0.9949 of their arcs.
    let length: f64 = wire.pts.windows(2).map(|w| w[0].dist(w[1])).sum();
    assert!((99.4 * std::f64::consts::PI..=100.0 * std::f64::consts::PI).contains(&length), "{length}");

    let across = Plane { origin: Vec3::new(30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
    let points = [LinkGeom::Point(Vec2::new(-40.0, 2.0)), LinkGeom::Point(Vec2::new(40.0, 2.0))];
    let (sketch, link) = refreshed(LinkKind::Intersect, &across, &points, &[], pick);
    let mut met: Vec<Vec2> = sketch.link_points(&link).iter().map(|p| sketch.points[*p].pos).collect();
    met.sort_by(|a, b| a.x.total_cmp(&b.x));
    let [low, high] = met[..] else { panic!("two points: {met:?}") };
    assert!(low.dist(Vec2::new(-40.0, 2.0)) < 1e-9 && high.dist(Vec2::new(40.0, 2.0)) < 1e-9, "{met:?}");
}

#[test]
fn numbered_arc_projections_keep_the_pieces_that_an_offset_uses() {
    let doc = ring();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let mut sketch = Sketch::default();
    let at = |radius, turn: f64| {
        let angle = turn * std::f64::consts::TAU;
        Vec2::new(angle.det_cos(), angle.det_sin()) * radius
    };
    let mut sources = Vec::new();
    let mut outputs = Vec::new();
    for piece in 0..3 {
        let start = f64::from(piece) / 3.;
        let end = f64::from(piece + 1) / 3.;
        let point = at(20., (start + end) * 0.5);
        let source = LinkSource::Edge { body: "Ring".into(), at: Vec3::new(point.x, point.y, 5.) };
        let arc = LinkGeom::Arc { c: Vec2::ZERO, a: at(20., start), b: at(20., end) };
        let id = sketch.add_link(LinkKind::Project, source, &[arc]).unwrap();
        sketch.links.last_mut().unwrap().edge_name = Some(format!("F2:side:l2#{}|F2:side:l3", piece + 1));
        sources.push((sketch.curves[sketch.link_curves(&id)[0]].id.clone(), true));
        let output = sketch.add_arc(Vec2::ZERO, at(19.5, start), at(19.5, end), [None; 3], None).unwrap();
        outputs.push(sketch.curves[output].id.clone());
    }
    sketch.offsets.push(solidcraft_sketch::OffsetChain {
        sources: sources.clone(),
        outputs: outputs.clone(),
        distance: 0.5,
        closed: true,
        free_ends: false,
        topology: None,
        left_out: Vec::new(),
    });
    sketch.refresh_offsets().unwrap();
    for _ in 0..2 {
        assert!(crate::project::refresh_links(&doc, &BTreeMap::new(), &state, &Plane::XY, &mut sketch).unwrap().is_empty());
        for (id, _) in &sources {
            let curve = sketch.curve_link_geom(sketch.curve_index(id).unwrap()).unwrap();
            assert!(matches!(curve, LinkGeom::Arc { c, a, .. } if (a.dist(c) - 20.).abs() < 1e-8), "{id}: {curve:?}");
        }
        sketch.refresh_offsets().unwrap();
        for id in &outputs {
            let curve = sketch.curve_link_geom(sketch.curve_index(id).unwrap()).unwrap();
            assert!(matches!(curve, LinkGeom::Arc { c, a, .. } if (a.dist(c) - 19.5).abs() < 1e-8), "{id}: {curve:?}");
        }
    }

    // A saved arc on a different carrier, or one that did not contain the pick, cannot trim it.
    for (radius, start, end) in [(19., 0., 0.25), (20., 0.5, 0.75)] {
        let mut other = Sketch::default();
        let source = LinkSource::Edge { body: "Ring".into(), at: Vec3::new(0., 20., 5.) };
        let arc = LinkGeom::Arc { c: Vec2::ZERO, a: at(radius, start), b: at(radius, end) };
        let id = other.add_link(LinkKind::Project, source, &[arc]).unwrap();
        other.links[0].edge_name = Some("F2:side:l2#1|F2:side:l3".into());
        crate::project::refresh_links(&doc, &BTreeMap::new(), &state, &Plane::XY, &mut other).unwrap();
        let curve = other.curve_link_geom(other.link_curves(&id)[0]).unwrap();
        assert!(matches!(curve, LinkGeom::Circle(_, radius) if (radius - 20.).abs() < 1e-8), "{curve:?}");
    }
}

#[test]
fn numbered_revolve_arcs_reopen_after_motion_normal_to_the_projection_plane() {
    // Independent annular section: R=20, r=10, height=5, hence V=1500*pi.
    let mut doc = ring();
    let mut sketch = Sketch::new();
    let at = |turn: f64| {
        let angle = turn * std::f64::consts::TAU;
        Vec2::new(angle.det_cos(), angle.det_sin()) * 20.
    };
    for piece in 0..3 {
        let start = f64::from(piece) / 3.;
        let end = f64::from(piece + 1) / 3.;
        let pick = at((start + end) / 2.);
        let source = LinkSource::Edge { body: "Ring".into(), at: Vec3::new(pick.x, pick.y, 7.) };
        sketch.add_link(LinkKind::Project, source, &[LinkGeom::Arc { c: Vec2::ZERO, a: at(start), b: at(end) }]).unwrap();
        sketch.links.last_mut().unwrap().edge_name = Some(format!("F2:side:l2#{}|F2:side:l3#{}", piece + 1, piece + 1));
    }
    let projected = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    let reopened = crate::format::read(&doc.to_json()).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&reopened);
    assert!(model.result(projected).unwrap().error.is_none(), "{:?}", model.result(projected));
    let state = model.state();
    let body = state.body("Ring").unwrap();
    assert!((body.volume().unwrap() - 1500. * std::f64::consts::PI).abs() < 1e-7);
    let solved = &state.sketches.iter().find(|s| s.feature == projected).unwrap().sketch;
    for (piece, link) in solved.links.iter().enumerate() {
        assert!(!link.lost);
        let curves = solved.link_curves(&link.id);
        assert_eq!(curves.len(), 1);
        let LinkGeom::Arc { c, a, b } = solved.curve_link_geom(curves[0]).unwrap() else { panic!("saved arc must remain an arc") };
        assert!(c.dist(Vec2::ZERO) < 1e-8);
        assert!(a.dist(at(piece as f64 / 3.)) < 1e-8);
        assert!(b.dist(at((piece + 1) as f64 / 3.)) < 1e-8);
    }
    // A radial edit changes the projected carrier, so matching a stem cannot recover it.
    let mut changed = reopened;
    let crate::FeatureKind::Sketch { sketch, .. } = &mut changed.feature_mut(projected).unwrap().kind else { panic!("sketch") };
    let LinkSource::Edge { at, .. } = &mut sketch.links[0].source else { panic!("edge") };
    at.x *= 0.9;
    at.y *= 0.9;
    model.evaluate(&changed);
    assert!(model.result(projected).unwrap().error.is_some());
}

#[test]
fn old_extruded_rim_projections_keep_their_arcs_and_offsets() {
    let mut doc = Document::default();
    let mut section = Sketch::new();
    for (id, radius) in [("c1", 6.), ("c2", 9.), ("c3", 15.)] {
        section.add_circle(Vec2::ZERO, radius, Some(0), Some(id)).unwrap();
    }
    let sketch = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: section }, None).unwrap();
    let extrude = |loops, distance, operation| {
        serde_json::from_value(serde_json::json!({
            "type": "extrude", "sketch": sketch, "profiles": {"type": "curves", "loops": loops},
            "extent": {"distance": distance}, "operation": operation
        }))
        .unwrap()
    };
    let plate = doc.add_feature(extrude(vec![["c3"], ["c2"], ["c1"]], "4", "new_body"), None).unwrap();
    let wall = doc.add_feature(extrude(vec![["c2"]], "11", "join"), None).unwrap();
    let mut lug = Sketch::new();
    for (y, z, sign, cap) in [(9., 11., 1., format!("F{wall}:top")), (-9., 4., -1., format!("F{plate}:top#[F{plate}:side:c3]"))] {
        // The old wall name used the inner circle's ID for both halves of the outer wall.
        let source = LinkSource::Edge { body: "Body1".into(), at: Vec3::new(0., y, z) };
        let arc = LinkGeom::Arc { c: Vec2::ZERO, a: Vec2::new(sign * 9., 0.), b: Vec2::new(-sign * 9., 0.) };
        let link = lug.add_link(LinkKind::Project, source, &[arc]).unwrap();
        lug.links.last_mut().unwrap().edge_name = Some(format!("{cap}|F{wall}:side:c1#2"));
        let source_id = lug.curves[lug.link_curves(&link)[0]].id.clone();
        let offset = lug.add_arc(Vec2::ZERO, Vec2::new(sign * 10., 0.), Vec2::new(-sign * 10., 0.), [None; 3], None).unwrap();
        lug.offsets.push(solidcraft_sketch::OffsetChain {
            sources: vec![(source_id, true)],
            outputs: vec![lug.curves[offset].id.clone()],
            distance: -1.0,
            closed: false,
            free_ends: false,
            topology: None,
            left_out: Vec::new(),
        });
    }
    let lug = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: lug }, None).unwrap();
    let reopened = crate::format::read(&doc.to_json()).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&reopened);
    assert!(model.result(lug).unwrap().error.is_none(), "{:?}", model.result(lug));
    let state = model.state();
    let solved = state.sketches.iter().find(|s| s.feature == lug).expect("the projected sketch should rebuild");
    assert_eq!(solved.sketch.offsets.len(), 2);
    let near = |actual: Vec2, expected: Vec2| (actual.x - expected.x).abs() < 1e-8 && (actual.y - expected.y).abs() < 1e-8;
    for (offset, sign) in solved.sketch.offsets.iter().zip([1., -1.]) {
        for (id, radius) in [(&offset.sources[0].0, 9.), (&offset.outputs[0], 10.)] {
            let geom = solved.sketch.curve_link_geom(solved.sketch.curve_index(id).unwrap()).unwrap();
            let LinkGeom::Arc { c, a, b } = geom else { panic!("{id}: expected an arc, got {geom:?}") };
            assert!(near(c, Vec2::ZERO) && near(a, Vec2::new(sign * radius, 0.)) && near(b, Vec2::new(-sign * radius, 0.)), "{id}: {geom:?}");
        }
    }

    // A point off the rim still projects to the same place in XY. It cannot confirm the edge.
    let mut moved = reopened;
    let crate::FeatureKind::Sketch { sketch, .. } = &mut moved.feature_mut(lug).unwrap().kind else { panic!("a sketch") };
    let LinkSource::Edge { at, .. } = &mut sketch.links[0].source else { panic!("an edge") };
    at.z += 0.01;
    let mut model = crate::Model::new();
    model.evaluate(&moved);
    let result = model.result(lug).unwrap();
    assert!(result.lost_projections.as_ref().is_some_and(|links| links.iter().any(|link| link.curves.iter().any(|id| id == "a1"))), "{result:?}");
}

/// #21739: a 360° revolve saved by 0.45 had its turned seam side faces named after the wrong
/// profile line (e.g. `l7` instead of `l2`), qualified by adjacent faces (`F2:side:l7#[F2:side:l4,F2:side:l3]|F2:side:l3`).
/// In 0.48, each side face is named cleanly after its true profile line (`l2`), but the stored 0.45
/// edge reference must still resolve to the edge under the saved pick on open.
#[test]
fn a_revolve_edge_saved_before_seam_profile_naming_migration_is_found_at_its_pick() {
    let doc = ring();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let body = state.body("Ring").expect("revolve ring body");
    let at = Vec3::new(0., -20., 5.);

    // The edge between l2 and l3 on the ring at z = 5, as saved by 0.45 when turned seam named
    // side faces with neighbour qualifiers or shifted curve stems:
    let saved_qualified = "F2:side:l7#[F2:side:l4,F2:side:l3]|F2:side:l3";
    let hit = crate::name_lookup::locate_edge(body, saved_qualified, at).unwrap_or_else(|e| panic!("{saved_qualified}: {e}"));
    assert!(hit.on_point, "resolves on pick point");
    assert_eq!(hit.point, at);

    let names = crate::naming::edge_names(body);
    assert_eq!(names.get(hit.edge).map(String::as_str), Some("F2:side:l2|F2:side:l3"));

    // A pick elsewhere on another edge fails asking to reselect:
    assert!(crate::name_lookup::locate_edge(body, saved_qualified, Vec3::new(0., -10., 0.)).is_err());
}

/// A drafted face's edge is a circle seen at a slant: an ellipse. The sketch takes it as the
/// ellipse it is, not as the point set a spline of its own would be (#15061).
#[test]
fn a_drafted_face_projects_its_edge_as_one_ellipse() {
    let mut initial = ModelState::default();
    // A cylinder drafted three degrees: its top rim is a circle seen at a slant, an ellipse of
    // axis ratio 1/cos(3 deg).
    let cylinder = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 20.0, 30.0).unwrap();
    let drafted = solidcraft_kernel::draft(&cylinder, &[Vec3::new(0.0, 0.0, 30.0)], &Plane::XZ, Vec3::Y, 3f64.to_radians()).unwrap();
    let faces = drafted.faces(0.01).unwrap();
    // The drafted face leans off the base plane; the sketch lies in the face's own plane, so
    // the edge comes to the sketch as the ellipse it is.
    let lean = faces.iter().filter_map(|f| f.plane_normal).find(|n| n.z > 0.9).unwrap();
    let angle = 3f64.to_radians();
    let lean_sign = if lean.y >= 0.0 { 1.0 } else { -1.0 };
    let normal = Vec3::new(0.0, lean_sign * angle.det_sin(), angle.det_cos());
    let plane = Plane::from_normal(Vec3::new(0.0, 0.0, 30.0), normal).unwrap();
    let mut body = ModelBody::new("Drafted".into(), drafted, 1);
    body.names = crate::naming::NameCell::known(Arc::new(vec![String::new(); faces.len()]));
    initial.bodies.extend([body]);
    let doc = Document::default();
    let source = LinkSource::Face { body: "Drafted".into(), at: Vec3::new(0.0, 0.0, 30.0) };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &initial, &plane, LinkKind::Project, &source).unwrap();
    // The edge comes to the sketch as one ellipse, not as the point set of a spline.
    let [LinkGeom::Ellipse { c, major, minor }] = resolved.geom.as_slice() else { panic!("{:?}", resolved.geom) };
    assert!(c.len() < 1e-10);
    assert!((major.dist(*c) - 20.0 / angle.det_cos()).abs() < 1e-10);
    assert!((minor - 20.0).abs() < 1e-10);
    assert!(
        resolved.geom.iter().any(|g| matches!(g, LinkGeom::Ellipse { .. })),
        "a drafted face's edge is an ellipse, not a point set: {:?}",
        resolved
            .geom
            .iter()
            .map(|g| match g {
                LinkGeom::Ellipse { .. } => "ellipse".to_string(),
                LinkGeom::Spline { pts, .. } => format!("spline with {} points", pts.len()),
                other => format!("{other:?}"),
            })
            .collect::<Vec<_>>()
    );
    assert!(
        !resolved.geom.iter().any(|g| matches!(g, LinkGeom::Spline { pts, .. } if pts.len() > 10)),
        "no projected spline may carry a point set: {:?}",
        resolved.geom
    );
}

fn lens_body(radius: f64, height: f64) -> ModelBody {
    // Two equal arcs meeting at two sharp corners (x = ±half_w, y = 0), so both top vertices
    // share the exact same three incident faces: bottom/top and the two arc walls.
    let half_w = 10.0;
    let d = (radius * radius - half_w * half_w).sqrt();
    let doc = Document {
        features: serde_json::from_value(serde_json::json!([
            {
                "id": 1, "name": "Sketch1", "type": "sketch", "plane": {"name": "XY", "type": "origin"},
                "sketch": {
                    "points": [
                        {"fixed": true, "id": "origin", "pos": [0., 0.]},
                        {"fixed": false, "id": "p1", "pos": [-half_w, 0.]},
                        {"fixed": false, "id": "p2", "pos": [half_w, 0.]},
                        {"fixed": false, "id": "c1", "pos": [0., -d]},
                        {"fixed": false, "id": "c2", "pos": [0., d]}
                    ],
                    "curves": [
                        {"type": "arc", "id": "a1", "a": 2, "b": 1, "c": 3, "reversed": false, "construction": false},
                        {"type": "arc", "id": "a2", "a": 1, "b": 2, "c": 4, "reversed": false, "construction": false}
                    ],
                    "constraints": [],
                    "counters": {"a": 2, "p": 4}
                }
            },
            {
                "id": 2, "name": "Extrude1", "type": "extrude", "body_names": ["Lens"],
                "extent": {"convention": "total_distance", "direction": "positive", "distance": format!("{height} mm")},
                "operation": "new_body", "profiles": {"type": "all"}, "sketch": 1
            }
        ]))
        .unwrap(),
        ..Document::default()
    };
    let doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    model.state().body("Lens").cloned().unwrap()
}

#[test]
fn vertex_names_disambiguate_shared_incident_faces_with_tilde() {
    let body = lens_body(12.0, 5.0);
    let names = crate::naming::vertex_names(&body);
    let record = body.body.try_record().unwrap();
    let numbered: Vec<(usize, &str)> = names.iter().enumerate().filter(|(_, n)| n.contains('~')).map(|(i, n)| (i, n.as_str())).collect();
    assert_eq!(numbered.len(), 4, "two top and two bottom vertices share identical face sets: {names:?}");
    for &(i, name) in &numbered {
        let p = record.vertices[i].point;
        let pt = Vec3::new(p[0], p[1], p[2]);
        let hit = crate::naming::locate_vertex(&body, name, pt).unwrap();
        assert_eq!(hit.vertex, i);
        assert!(hit.point.dist(pt) < 1e-6);
    }
}

#[test]
fn named_vertex_projection_moves_past_closer_neighbor_and_fails_when_removed() {
    let at_height = |h: f64| {
        // Right trapezoid whose bottom-right corner at x = 10 sits near x = 10, y = 0, z = h:
        // when z increases by 20, the other corner at x = 0, y = 0, z = h - 18 would be closer to
        // saved `at` if resolved by distance, while topological naming follows the picked corner.
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 4.0, h)).unwrap();
        let mut names = vec![String::new(); body.faces(0.01).unwrap().len()];
        for f in body.faces(0.01).unwrap() {
            let n = f.plane_normal.unwrap();
            names[f.index] = if n.z > 0.9 {
                "F2:top"
            } else if n.z < -0.9 {
                "F2:bottom"
            } else if n.x > 0.9 {
                "F2:side:right"
            } else if n.x < -0.9 {
                "F2:side:left"
            } else if n.y > 0.9 {
                "F2:side:back"
            } else {
                "F2:side:front"
            }
            .into();
        }
        let mut mb = ModelBody::new("Block".into(), body, 2);
        mb.names = crate::naming::NameCell::known(Arc::new(names));
        mb
    };

    let doc = Document::default();
    let mut initial = ModelState::default();
    initial.bodies.push(at_height(5.0));
    let plane = Plane::XZ;
    let source = LinkSource::Vertex { body: "Block".into(), at: Vec3::new(10.0, 0.0, 5.0) };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &initial, &plane, LinkKind::Project, &source).unwrap();
    let vertex_name = crate::project::resolved_vertex_name(&initial, &resolved).unwrap();
    assert_eq!(vertex_name, "F2:side:front|F2:side:right|F2:top");

    let mut sketch = Sketch::default();
    let link_id = sketch.add_link(LinkKind::Project, resolved.source, &resolved.geom).unwrap();
    sketch.links[0].vertex_name = Some(vertex_name.clone());

    // Grow height from 5 to 40 (well past 0.25 * diagonal and past closer neighbors).
    let mut taller = ModelState::default();
    taller.bodies.push(at_height(40.0));
    let warnings = crate::project::refresh_links(&doc, &BTreeMap::new(), &taller, &plane, &mut sketch).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(!sketch.links[0].lost);
    let p_idx = sketch.link_points(&link_id)[0];
    let pt = sketch.points[p_idx].pos;
    // Plane::XZ has local y_dir = -Z, so z = 40 projects to local y = -40.
    assert!((pt.x - 10.0).abs() < 1e-6 && (pt.y + 40.0).abs() < 1e-6, "vertex followed to height 40: {pt:?}");

    // If the top face is gone, the named vertex fails the sketch, named as a projected vertex with
    // its point, instead of snapping elsewhere.
    let mut renamed = taller;
    renamed.bodies[0].names = crate::naming::NameCell::known(Arc::new(vec!["other".into(); 6]));
    let error = crate::project::refresh_links(&doc, &BTreeMap::new(), &renamed, &plane, &mut sketch).unwrap_err();
    assert!(lost_one(&error, &vertex_name), "{error}");
    let point = &sketch.points[sketch.link_points(&link_id)[0]].id;
    assert_eq!(
        error.to_string(),
        format!("this sketch: projected vertex of Block (point {point}) is lost; delete the projection or project it again")
    );
}

#[test]
fn mesh_body_has_no_vertex_names() {
    let mb = ModelBody::new(
        "MeshPart".into(),
        solidcraft_kernel::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 1, 2], [0, 1, 3], [1, 2, 3], [0, 2, 3]]).unwrap(),
        1,
    );
    assert!(crate::naming::vertex_names(&mb).is_empty());
}

/// #17534: a construction plane of another component, projected onto a sketch, is brought
/// into the sketch's frame: the projected line is the intersection of the two planes, and
/// not a line parallel to it, in the plane's own frame.
#[test]
fn a_projected_plane_of_another_component_lands_where_the_two_planes_meet() {
    // A body with two parallel faces: the midplane between them is the XZ plane at y = 10.
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(20., 20., 20.)).unwrap();
    let mut st = ModelState::default();
    st.bodies.push(ModelBody::new("Case".into(), body, 1));
    let faces = st.bodies[0].body.faces(0.01).unwrap();
    let face_at = |y: f64| {
        faces
            .iter()
            .find(|f| f.plane_normal.is_some_and(|n| n.dot(Vec3::Y).abs() > 0.99) && (f.centroid.y - y).abs() < 1e-6)
            .map(|f| f.centroid)
            .unwrap()
    };
    // The design: a part placed in the world, turned half about X and lifted 100 mm, and a
    // construction plane in the root component, halfway between the body's two XZ faces.
    let mut doc = Document::new("midplane");
    doc.components.push(crate::Component { id: 7, name: "Part".into(), ..Default::default() });
    doc.occurrences.push(crate::Occurrence {
        id: 20,
        component: 7,
        parent: 0,
        name: "Part".into(),
        transform: PART_FRAME,
        base_transform: None,
        grounded: false,
        expressed_moves: Vec::new(),
        bom_type: None,
    });
    let mid = doc
        .add_feature(
            crate::FeatureKind::ConstructionPlane {
                plane: PlaneRef::Midplane {
                    a: Box::new(crate::construct::GeoRef::Face { at: face_at(0.), name: None, body: None }),
                    b: Box::new(crate::construct::GeoRef::Face { at: face_at(20.), name: None, body: None }),
                    old_frame: false,
                    other_bisector: false,
                },
            },
            Some("Mid"),
        )
        .unwrap();
    let vals = doc.param_values().0;
    // The plane as it was built, in the root component's frame.
    let built = doc.resolve_plane_in(&vals, &PlaneRef::Construction { feature: crate::FeatureId(mid), placement: None }, 0, 0, Some(&st)).unwrap();
    assert!((built.origin.y - 10.).abs() < 1e-9, "the midplane is halfway between the two faces: {built:?}");
    st.construct.push(crate::construct::Construct {
        feature: mid,
        name: "Mid".into(),
        geom: crate::construct::ConstructGeom::Plane(built),
        bodies: Vec::new(),
    });
    // The sketch stands in the part's frame: its own XY plane.
    let resolved = crate::project::resolve_at(
        &doc,
        &vals,
        &st,
        &Plane::XY,
        LinkKind::Project,
        &LinkSource::ConstructionPlane { feature: mid },
        Some(&(7, PART_FRAME)),
    )
    .unwrap();
    let LinkGeom::Line(a, b) = &resolved.geom[0] else { panic!("the plane projects to a line: {:?}", resolved.geom) };
    // The part is turned half about X and lifted 100 mm, so the root's midplane at y = 10
    // lies at y = 90 in the part's frame: the trace of the two planes is there.
    assert!(
        (a.y - 90.).abs() < 1e-9 && (b.y - 90.).abs() < 1e-9,
        "the projected line is the intersection of the midplane and the sketch plane: {a:?} {b:?}"
    );
    assert!((a.x - b.x).abs() > 1e-9, "the projected line runs along the sketch plane: {a:?} {b:?}");
}

/// Where the part of the test above stands: turned half about X and lifted 100 mm.
const PART_FRAME: crate::Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 100.0, 0.0, 1.0]];

/// A deleted member of a face projection is kept by its edge family's name. One saved before
/// nested names were written in parentheses (#5857) names the same family as today's name, so it
/// stays deleted in a design opened after that change.
#[test]
fn a_deleted_member_saved_in_the_older_name_form_names_the_same_family() {
    let old = crate::project::omit_name("F5:blend:F2:+x|F2:+z");
    let now = crate::project::omit_name("F5:blend(F2:+x|F2:+z)");
    assert_eq!(old, now);
    assert_eq!(crate::project::omit_name("F2:+x|F3:+z"), "F2:+x|F3:+z", "a name with nothing nested is kept as it is");
}

/// The edge of `b` at `p`, named by the numbers of its two faces, as a body past the naming depth
/// limit named it in designs saved before #38339.
fn numbered_edge_at(b: &crate::ModelBody, p: Vec3) -> String {
    let topology = b.body.topology();
    let edge =
        (0..topology.edge_count()).find(|&i| solidcraft_kernel::edge_distance(&b.body, i, p).ok().flatten().is_some_and(|d| d < 1e-6)).unwrap();
    let mut faces = topology.edge_face_pair(edge).unwrap().map(|f| format!("{}:face:{f}", b.name));
    faces.sort();
    faces.join("|")
}

/// The face of `b` at `p`, named by its number, as [`numbered_edge_at`] names an edge.
fn numbered_face_at(b: &crate::ModelBody, p: Vec3) -> String {
    format!("{}:face:{}", b.name, b.body.face_at_point(p).unwrap().unwrap())
}

/// Two separated blocks, optionally reflected in the YZ plane, after unrelated features.
fn blocks_after_unrelated_features(count: usize, mirrored: bool) -> Document {
    let mut features: Vec<serde_json::Value> = (0..count)
        .map(|i| {
            serde_json::json!({
                "id": i + 1, "name": format!("Small {i}"), "type": "box", "body_names": [format!("Small {i}")],
                "corner": [4 * i, -20, 0], "length": "2", "width": "2", "height": "2", "operation": "new_body"
            })
        })
        .collect();
    for (id, name, y) in [(403, "A", 0), (404, "B", 30)] {
        features.push(serde_json::json!({
            "id": id, "name": name, "type": "box", "body_names": [name], "corner": [if mirrored { -24 } else { 0 }, y, 0],
            "length": "24", "width": "12", "height": "8", "operation": "new_body"
        }));
    }
    Document { features: serde_json::from_value(serde_json::Value::Array(features)).unwrap(), ..Document::default() }
}

/// Save upright edge picks with the face numbers 0.74.0 used, rather than today's history names.
fn saved_block_blend(state: &ModelState, id: u64, kind: &str, picks: &[(&str, Vec3)], size: &str, numbered: bool) -> crate::Feature {
    let mut points = Vec::new();
    let mut names = Vec::new();
    let mut refs = Vec::new();
    for &(name, p) in picks {
        let b = state.body(name).unwrap_or_else(|| panic!("{kind} {id}: missing {name}"));
        points.push([p.x, p.y, p.z]);
        names.push(if numbered {
            numbered_edge_at(b, p)
        } else {
            crate::naming::edge_names_at(b, &[p]).pop().unwrap_or_else(|| panic!("{kind} {id}: no edge on {name}"))
        });
        refs.extend(crate::edge_refs(state, &Some(name.into()), &[p]));
    }
    let mut feature = serde_json::json!({
        "id": id, "name": format!("Saved {kind} {id}"), "type": kind,
        "edges": points, "edge_names": names, "edge_refs": refs, "tangent_chain": false
    });
    feature[if kind == "fillet" { "radius" } else { "distance" }] = serde_json::json!(size);
    serde_json::from_value(feature).unwrap_or_else(|e| panic!("{kind} {id}: {e}"))
}

#[test]
fn saved_blends_over_several_bodies_find_numbered_synonyms() {
    // Each block is 24*12*8 = 2304 mm³. Rounding one upright edge, r=3, removes
    // (3² - pi*3²/4)*8 = 72 - 18*pi mm³. An equal-distance chamfer removes 3²*8/2 = 36 mm³.
    // Reflection in the YZ plane preserves both volumes. The short history, current history
    // names and explicitly named single-body cases already work and must keep working.
    for (count, mirrored, kind, numbered, single_body) in [
        (402, false, "fillet", true, false),
        (402, true, "fillet", true, false),
        (402, false, "chamfer", true, false),
        (402, true, "chamfer", true, false),
        (402, false, "fillet", true, true),
        (20, false, "fillet", false, false),
        (402, false, "fillet", false, false),
    ] {
        let case = format!("count={count}, mirrored={mirrored}, {kind}, numbered={numbered}, single_body={single_body}");
        let mut doc = blocks_after_unrelated_features(count, mirrored);
        let mut before = crate::Model::new();
        before.evaluate(&doc);
        let state = before.state();
        let all = [("A", Vec3::new(0., 0., 4.)), ("B", Vec3::new(0., 30., 4.))];
        let picks = if single_body { &all[..1] } else { &all[..] };
        for &(name, p) in picks {
            let b = state.body(name).unwrap_or_else(|| panic!("{case}: missing {name} before blend"));
            assert!(crate::naming::face_names(b).iter().all(|n| n.starts_with('F')), "{case}, {name}: history names");
            if numbered {
                let saved = numbered_edge_at(b, p);
                let hit = crate::name_lookup::locate_edge(b, &saved, p).unwrap_or_else(|e| panic!("{case}, {name}: {e}"));
                assert!(hit.on_point && !hit.verified, "{case}, {name}: numbered pick already resolves on its body");
            }
        }
        let mut blend = saved_block_blend(&state, 405, kind, picks, "3", numbered);
        if single_body {
            match &mut blend.kind {
                crate::FeatureKind::Fillet { body, .. } | crate::FeatureKind::Chamfer { body, .. } => *body = Some("A".into()),
                _ => panic!("{case}: blend kind"),
            }
        }
        doc.features.push(blend);
        // A fresh model replays the saved numbered picks; it cannot reuse a successful blend.
        let text = serde_json::to_string(&doc).unwrap_or_else(|e| panic!("{case}: {e}"));
        let reopened = crate::format::read(&text).unwrap_or_else(|e| panic!("{case}: {e}"));
        let mut model = crate::Model::new();
        model.evaluate(&reopened);
        let result = model.result(405).unwrap_or_else(|| panic!("{case}: no result"));
        assert!(result.error.is_none(), "{case}: {:?}", result.error);
        let state = model.state();
        for name in ["A", "B"] {
            let b = state.body(name).unwrap_or_else(|| panic!("{case}: missing {name}"));
            let rounded = !single_body || name == "A";
            let expected = if !rounded {
                2304.
            } else if kind == "fillet" {
                2232. + 18. * std::f64::consts::PI
            } else {
                2268.
            };
            let volume = b.body.volume_at(1e-6).unwrap_or_else(|| panic!("{case}, {name}: no volume"));
            assert!((volume - expected).abs() < 1e-6, "{case}, {name}: {volume}, expected {expected}");
            assert_eq!(b.body.face_count(), if rounded { 7 } else { 6 }, "{case}, {name}");
        }
    }
}

#[test]
fn numbered_picks_after_a_multi_body_fillet_survive_an_offset_and_another_blend() {
    for mirrored in [false, true] {
        let case = format!("mirrored={mirrored}");
        let mut doc = blocks_after_unrelated_features(402, mirrored);
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let picks = [("A", Vec3::new(0., 0., 4.)), ("B", Vec3::new(0., 30., 4.))];
        doc.features.push(saved_block_blend(&model.state(), 405, "fillet", &picks, "3", true));
        model.evaluate(&doc);
        let fillet = model.result(405).unwrap_or_else(|| panic!("{case}: no fillet"));
        assert!(fillet.error.is_none(), "{case}: {:?}", fillet.error);

        let sign = if mirrored { -1. } else { 1. };
        let face = Vec3::new(sign * 24., 6., 4.);
        let state = model.state();
        let a = state.body("A").unwrap_or_else(|| panic!("{case}: missing A after fillet"));
        let offset = serde_json::json!({
            "id": 406, "name": "Saved offset", "type": "offset_face", "body": "A", "faces": [[face.x, face.y, face.z]],
            "face_names": [numbered_face_at(a, face)], "distance": "2"
        });
        doc.features.push(serde_json::from_value(offset).unwrap_or_else(|e| panic!("{case}: {e}")));
        model.evaluate(&doc);
        let offset = model.result(406).unwrap_or_else(|| panic!("{case}: no offset"));
        assert!(offset.error.is_none(), "{case}: {:?}", offset.error);

        // Offset A's opposite face outwards by 2: add 2*12*8 = 192 mm³. The original round
        // stays untouched. Chamfer the opposite upright corner of each block, distance 1:
        // remove 1²*8/2 = 4 mm³ each. A ends at x=±26, B at x=±24.
        let picks = [("A", Vec3::new(sign * 26., 12., 4.)), ("B", Vec3::new(sign * 24., 42., 4.))];
        doc.features.push(saved_block_blend(&model.state(), 407, "chamfer", &picks, "1", true));
        let text = serde_json::to_string(&doc).unwrap_or_else(|e| panic!("{case}: {e}"));
        let reopened = crate::format::read(&text).unwrap_or_else(|e| panic!("{case}: {e}"));
        let mut opened = crate::Model::new();
        opened.evaluate(&reopened);
        for id in [405, 406, 407] {
            let result = opened.result(id).unwrap_or_else(|| panic!("{case}: no result for {id}"));
            assert!(result.error.is_none(), "{case}, feature {id}: {:?}", result.error);
        }
        let state = opened.state();
        for (name, added) in [("A", 192.), ("B", 0.)] {
            let b = state.body(name).unwrap_or_else(|| panic!("{case}: missing {name}"));
            let expected = 2228. + 18. * std::f64::consts::PI + added;
            let volume = b.body.volume_at(1e-6).unwrap_or_else(|| panic!("{case}, {name}: no volume"));
            assert!((volume - expected).abs() < 1e-6, "{case}, {name}: {volume}, expected {expected}");
            assert_eq!(b.body.face_count(), 8, "{case}, {name}");
        }
    }
}

/// #38339: a rod with a flat, made after 400 features. Its wall and its flat meet along two edges
/// and at two corners of each end, which designs saved while its faces were named by their numbers
/// tell apart by a number of their own (`Rod:face:0|Rod:face:3~2`). Each such name finds the edge or
/// corner it was given to though the saved point is elsewhere now, a projected edge deleted by such a
/// name stays the only one left out, and a support bound by them keeps its curves.
#[test]
fn numbered_edges_and_corners_saved_past_the_naming_limit_are_found_as_they_were() {
    let mut features: Vec<serde_json::Value> = (0..400)
        .map(|i| {
            serde_json::json!({
                "id": i + 1, "name": format!("B{i}"), "type": "box", "body_names": [format!("B{i}")], "corner": [20 * i, 0, 0],
                "length": "10", "width": "10", "height": "10", "operation": "new_body"
            })
        })
        .collect();
    features.push(serde_json::json!({
        "id": 401, "name": "Rod", "type": "cylinder", "body_names": ["Rod"], "base": [0, 100, 0], "axis": [0, 0, 1],
        "radius": "10", "height": "20", "operation": "new_body"
    }));
    features.push(serde_json::json!({
        "id": 402, "name": "Flat", "type": "box", "corner": [5, 80, -1], "length": "10", "width": "40", "height": "30", "operation": "cut"
    }));
    let doc = Document { features: serde_json::from_value(serde_json::Value::Array(features)).unwrap(), ..Document::default() };
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    assert!(model.result(402).unwrap().error.is_none(), "{:?}", model.result(402).unwrap().error);
    let state = model.state();
    let rod = state.body("Rod").unwrap();
    assert!(crate::naming::face_names(rod).iter().all(|n| !n.contains(":face:")), "{:?}", crate::naming::face_names(rod));

    let numbers: Vec<String> = (0..rod.body.face_count()).map(|k| format!("Rod:face:{k}")).collect();
    let edges = crate::naming::edge_names_from(rod, &numbers);
    assert_eq!(edges.iter().filter(|n| n.contains('~')).count(), 2, "{edges:?}");
    let elsewhere = Vec3::new(3000., 3000., 3000.);
    for (i, name) in edges.iter().enumerate() {
        let hit = crate::name_lookup::locate_edge(rod, name, elsewhere).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((hit.edge, hit.verified, hit.on_point), (i, false, false), "{name}");
    }
    let incident = crate::naming::vertex_incident_faces(rod.body.topology());
    let vertices = crate::naming::vertex_names_of(&rod.body, &incident, &numbers);
    assert_eq!(vertices.iter().filter(|n| n.contains('~')).count(), 4, "{vertices:?}");
    for (i, name) in vertices.iter().enumerate().filter(|(_, name)| !name.is_empty()) {
        let hit = crate::name_lookup::locate_vertex(rod, name, elsewhere).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((hit.vertex, hit.verified, hit.on_point), (i, false, false), "{name}");
    }

    // The component placed a second time has a body of another name, whose faces, edges and corners
    // were saved under the same numbers.
    let mut placed = rod.clone();
    placed.name = "Rod (2)".into();
    placed.names = crate::naming::NameCell::same(rod);
    assert_eq!(crate::naming::face_names(&placed), crate::naming::face_names(rod));
    for (i, name) in edges.iter().enumerate() {
        let hit = crate::name_lookup::locate_edge(&placed, name, elsewhere).unwrap_or_else(|e| panic!("placed, {name}: {e}"));
        assert_eq!((hit.edge, hit.verified), (i, false), "placed, {name}");
    }
    for (i, name) in vertices.iter().enumerate().filter(|(_, name)| !name.is_empty()) {
        let hit = crate::name_lookup::locate_vertex(&placed, name, elsewhere).unwrap_or_else(|e| panic!("placed, {name}: {e}"));
        assert_eq!((hit.vertex, hit.verified), (i, false), "placed, {name}");
    }

    // A whole family is left out, as before: both edges between the wall and the flat.
    for name in &edges {
        let family = crate::project::omit_name(name);
        let same: std::collections::BTreeSet<usize> = (0..edges.len()).filter(|i| crate::project::omit_name(&edges[*i]) == family).collect();
        assert_eq!(crate::project::omitted_edges(rod, std::slice::from_ref(name)).unwrap(), same, "{name}");
    }

    let flat = rod.body.face_at_point(Vec3::new(5., 100., 10.)).unwrap().unwrap();
    let source = crate::forms::SupportRef::face(rod, flat).unwrap();
    let (support, binding) = source.resolve_bound(&state, false, None).unwrap();
    let mut saved = serde_json::to_string(&binding).unwrap();
    let names = crate::naming::edge_names(rod);
    // The longer names first: one can begin another.
    let mut by_length: Vec<usize> = (0..names.len()).collect();
    by_length.sort_by_key(|i| std::cmp::Reverse(names[*i].len()));
    for i in by_length {
        saved = saved.replace(&names[i], &edges[i]);
    }
    assert!(!saved.contains("F401:") && !saved.contains("F402:"), "{saved}");
    let mut saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
    // A saved end lists its edges in the order of their names.
    for curve in saved["curves"].as_array_mut().unwrap() {
        for end in ["start", "end"] {
            curve[end].as_array_mut().unwrap().sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        }
    }
    let saved = serde_json::from_value(saved).unwrap();
    let (again, _) = source.resolve_bound(&state, false, Some(&saved)).unwrap();
    for curve in 0..4 {
        let quarter = crate::forms::support::BoundaryCoordinate { curve, fraction: 0.25 };
        let [now, then] = [&again, &support].map(|s| s.at_coordinate(&quarter).unwrap().0);
        assert!(now.dist(then) < 1e-9, "curve {curve}: {now:?}, not {then:?}");
    }
}

#[test]
fn a_pick_named_by_position_past_the_depth_limit_survives_deleting_unrelated_features() {
    // #20956: 400 unrelated boxes put the naming depth past its limit. The box made after them
    // named its faces by position (`Cleat:face:k`) in the designs saved so far, and a chamfer picked
    // on it stored that name. It is named from its history now, with those boxes and after the first
    // of them are deleted (#38339), and the stored name must still find the edge picked.
    let pick = Vec3::new(25., 100., 20.);
    let design = |first: usize, chamfer: Option<&str>| {
        let mut features: Vec<serde_json::Value> = (first..400)
            .map(|i| {
                serde_json::json!({
                    "id": i + 1, "name": format!("B{i}"), "type": "box", "body_names": [format!("B{i}")], "corner": [20 * i, 0, 0],
                    "length": "10", "width": "10", "height": "10", "operation": "new_body"
                })
            })
            .collect();
        features.push(serde_json::json!({
            "id": 401, "name": "Cleat", "type": "box", "body_names": ["Cleat"], "corner": [0, 100, 0],
            "length": "50", "width": "20", "height": "20", "operation": "new_body"
        }));
        if let Some(name) = chamfer {
            features.push(serde_json::json!({
                "id": 402, "name": "Bevel", "type": "chamfer", "distance": "5", "body": "Cleat", "edges": [[pick.x, pick.y, pick.z]],
                "edge_names": [name], "edge_refs": [{"dir": [1., 0., 0.], "min": [0., 100., 0.], "max": [50., 120., 20.]}]
            }));
        }
        let doc = Document { features: serde_json::from_value(serde_json::Value::Array(features)).unwrap(), ..Document::default() };
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        model
    };
    let past = design(0, None);
    let state = past.state();
    let cleat = state.body("Cleat").unwrap();
    let edge = numbered_edge_at(cleat, pick);
    assert!(crate::naming::face_names(cleat).iter().all(|n| n.starts_with("F401:")), "{:?}", crate::naming::face_names(cleat));
    // Its top face, saved by position too.
    let top = Vec3::new(25., 110., 20.);
    let face = numbered_face_at(cleat, top);
    let hit = crate::name_lookup::locate_face(&state, &face, top).unwrap();
    assert_eq!((state.bodies[hit.body].name.as_str(), hit.on_point, hit.verified), ("Cleat", true, false));
    assert_eq!(crate::naming::face_names(cleat)[hit.face], "F401:+z");
    let model = design(0, Some(&edge));
    assert!(model.result(402).unwrap().error.is_none(), "{:?}", model.result(402).unwrap().error);
    assert_eq!(model.state().body("Cleat").unwrap().body.face_count(), 7, "one chamfer face added");

    let under = design(10, None);
    let state = under.state();
    let cleat = state.body("Cleat").unwrap();
    assert!(crate::naming::face_names(cleat).iter().all(|n| n.starts_with("F401:")), "{:?}", crate::naming::face_names(cleat));

    // The chamfer saved past the limit builds under it, on the edge picked.
    let model = design(10, Some(&edge));
    let result = model.result(402).unwrap();
    assert!(result.error.is_none(), "{:?}", result.error);
    assert_eq!(model.state().body("Cleat").unwrap().body.face_count(), 7, "one chamfer face added");
    // The same name at a point on no edge between those faces still finds nothing.
    assert!(crate::name_lookup::locate_projected_edge(cleat, &edge, Vec3::new(25., 110., 20.)).is_err());
    // A face saved by position is found by its number where the saved point lies on it.
    let hit = crate::name_lookup::locate_face(&state, &face, top).unwrap();
    assert_eq!(state.bodies[hit.body].name, "Cleat");
    assert_eq!(crate::naming::face_names(cleat)[hit.face], "F401:+z");
    assert!(crate::name_lookup::locate_face(&state, &face, Vec3::new(25., 100., 10.)).is_none(), "a point on another face finds nothing");
}

#[test]
fn a_blend_named_by_position_past_the_naming_limit_takes_the_edge_its_pick_lies_on() {
    // #26833: past the naming depth limit a blend stored its edge by the numbers of its two faces
    // (`Cleat:face:1|Cleat:face:5`), their places in the kernel's order, and builds have ordered
    // the same body's faces otherwise. A chamfer saved with the name another build gave the top
    // edge finds a bottom edge here, and the saved pick lies on the top edge. On a body that has
    // not moved since the pick, the edge the pick lies on is the one meant, where it runs the way
    // the picked edge ran.
    let (pick, below) = (Vec3::new(25., 100., 20.), Vec3::new(25., 100., 0.));
    let design = |chamfer: Option<(&str, [f64; 3], [f64; 3])>| {
        let mut features: Vec<serde_json::Value> = (0..400)
            .map(|i| {
                serde_json::json!({
                    "id": i + 1, "name": format!("B{i}"), "type": "box", "body_names": [format!("B{i}")], "corner": [20 * i, 0, 0],
                    "length": "10", "width": "10", "height": "10", "operation": "new_body"
                })
            })
            .collect();
        features.push(serde_json::json!({
            "id": 401, "name": "Cleat", "type": "box", "body_names": ["Cleat"], "corner": [0, 100, 0],
            "length": "50", "width": "20", "height": "20", "operation": "new_body"
        }));
        if let Some((name, dir, max)) = chamfer {
            features.push(serde_json::json!({
                "id": 402, "name": "Bevel", "type": "chamfer", "distance": "5", "body": "Cleat", "edges": [[pick.x, pick.y, pick.z]],
                "edge_names": [name], "edge_refs": [{ "dir": dir, "min": [0., 100., 0.], "max": max }]
            }));
        }
        let doc = Document { features: serde_json::from_value(serde_json::Value::Array(features)).unwrap(), ..Document::default() };
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        model
    };
    // Whether an edge of the cleat passes through `p` (a chamfered edge is gone).
    let sharp = |model: &crate::Model, p: Vec3| {
        let state = model.state();
        let cleat = state.body("Cleat").unwrap();
        (0..cleat.body.topology().edge_count()).any(|i| solidcraft_kernel::edge_distance(&cleat.body, i, p).ok().flatten().is_some_and(|d| d < 1e-6))
    };
    let noted = |model: &crate::Model| model.result(402).unwrap().warning.as_deref().is_some_and(|w| w.contains("found by geometry"));
    let plain = design(None);
    let state = plain.state();
    let cleat = state.body("Cleat").unwrap();
    let (edge_at, face_at) = (|p: Vec3| numbered_edge_at(cleat, p), |p: Vec3| numbered_face_at(cleat, p));
    let (along_x, box_then) = ([1., 0., 0.], [50., 120., 20.]);

    // The name another build gave the picked edge is this build's name for the edge below it.
    let other = edge_at(below);
    assert!(other.starts_with("Cleat:face:") && other != edge_at(pick), "{other}");
    let model = design(Some((other.as_str(), along_x, box_then)));
    assert!(model.result(402).unwrap().error.is_none(), "{:?}", model.result(402).unwrap().error);
    assert!(!sharp(&model, pick) && sharp(&model, below), "the chamfer is on the edge picked, not on the one below");
    assert!(!noted(&model), "{:?}", model.result(402).unwrap().warning);

    // A name of two faces that meet nowhere (the cleat's ends) finds no edge: the pick says which.
    let ends = format!("{}|{}", face_at(Vec3::new(0., 110., 10.)), face_at(Vec3::new(50., 110., 10.)));
    let model = design(Some((ends.as_str(), along_x, box_then)));
    assert!(model.result(402).unwrap().error.is_none(), "{:?}", model.result(402).unwrap().error);
    assert!(!sharp(&model, pick) && sharp(&model, below), "the chamfer is on the edge picked");

    // Not where the body changed since the pick (its saved box was taller), nor where the edge the
    // pick lies on runs another way than the edge picked: the edge the name finds is taken, with a note.
    for (dir, max) in [(along_x, [50., 120., 30.]), ([0., 1., 0.], box_then)] {
        let model = design(Some((other.as_str(), dir, max)));
        assert!(model.result(402).unwrap().error.is_none(), "{:?}", model.result(402).unwrap().error);
        assert!(sharp(&model, pick) && !sharp(&model, below), "the chamfer is on the named edge ({dir:?}, {max:?})");
        assert!(noted(&model), "{:?}", model.result(402).unwrap().warning);
    }
}

#[test]
fn model_plane_resolution_places_both_cached_and_uncached_construction_planes() {
    let mut doc = Document::new("model plane placement");
    doc.components.push(crate::Component { id: 7, name: "Owner".into(), ..Default::default() });
    let mut transform = crate::IDENTITY;
    transform[3][2] = 10.0;
    doc.occurrences.push(crate::Occurrence {
        id: 20,
        component: 7,
        parent: 0,
        name: "Owner".into(),
        transform,
        grounded: false,
        expressed_moves: Vec::new(),
        bom_type: None,
        base_transform: None,
    });
    let built = Plane::new(Vec3::new(0.0, 0.0, 5.0), Vec3::X, Vec3::Y).unwrap();
    let id = doc.add_feature(crate::FeatureKind::ConstructionPlane { plane: PlaneRef::Custom { plane: built } }, Some("Shelf")).unwrap();
    doc.feature_mut(id).unwrap().component = 7;
    let values = doc.param_values().0;
    let mut state = ModelState::default();
    for cached in [false, true] {
        if cached {
            state.construct.push(crate::construct::Construct {
                feature: id,
                name: "Shelf".into(),
                geom: crate::construct::ConstructGeom::Plane(built),
                bodies: Vec::new(),
            });
        }
        let mut target = solidcraft_sketch::ModelPlane {
            source: LinkSource::ConstructionPlane { feature: id },
            face_name: None,
            resolved: None,
            resolved_face: None,
        };
        crate::project::resolve_model_plane(&doc, &values, &state, &mut target, Some(&(0, crate::IDENTITY))).unwrap();
        assert_eq!(target.resolved.unwrap().origin, Vec3::new(0.0, 0.0, 15.0));
    }
}

#[test]
fn a_planar_pick_checks_face_trims_before_testing_plane_ambiguity() {
    use cad_values::{Loop2, Region2, Seg2};
    // An L prism has an X=20 side only for Y>=10. Its supporting plane also
    // crosses the top's interior at (20,5,10), which belongs to the top alone.
    let points = [(0.0, 0.0), (40.0, 0.0), (40.0, 10.0), (20.0, 10.0), (20.0, 20.0), (0.0, 20.0), (0.0, 0.0)];
    let outer = Loop2 { segs: points.windows(2).map(|w| Seg2::Line { a: Vec2::new(w[0].0, w[0].1), b: Vec2::new(w[1].0, w[1].1) }).collect() };
    let body = solidcraft_kernel::extrude_planar_regions(&Plane::XY, &[Region2 { outer, holes: Vec::new() }], 0.0, 10.0).unwrap();
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("L".into(), body, 1));
    let pick = Vec3::new(20.0, 5.0, 10.0);
    let (body, name, plane) = crate::project::pick_planar_face(&state, Some("L"), pick).unwrap();
    assert_eq!(body, "L");
    assert!((plane.origin.z - 10.0).abs() < 1e-9 && plane.normal().z.abs() > 1.0 - 1e-9);
    let (index, _) = crate::naming::face_on_body(&state.bodies[0], &name, pick).unwrap();
    assert!(solidcraft_kernel::query::Query::new(state.bodies[0].body.try_record().unwrap()).face_contains(index, pick, 1e-6));
    assert!(crate::project::pick_planar_face(&state, Some("L"), Vec3::new(20.0, 15.0, 10.0)).unwrap_err().contains("different planes meet"));
}

/// #36301: a design saved without edge names, its projected lines the other way round from how
/// the face is read now, with the offset of two of them. Saved, reopened and evaluated twice, the
/// offset is where it was drawn each time.
#[test]
fn an_offset_of_unnamed_projected_lines_reopens_where_it_was_drawn() {
    let mut doc = Document::default();
    let corners = [Vec2::new(0., 0.), Vec2::new(40., 0.), Vec2::new(40., 30.), Vec2::new(0., 30.)];
    let mut section = Sketch::new();
    let points: Vec<usize> = corners.iter().map(|p| section.add_point(*p, None).unwrap()).collect();
    for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
        section.add_line_pts(*a, *b, None).unwrap();
    }
    let base = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: section }, None).unwrap();
    let extrude = serde_json::from_value(serde_json::json!({
        "type": "extrude", "sketch": base, "profiles": {"type": "all"},
        "extent": {"distance": "10"}, "operation": "new_body"
    }))
    .unwrap();
    doc.add_feature(extrude, None).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let top = LinkSource::Face { body: "Body1".into(), at: Vec3::new(20., 15., 10.) };
    let read = crate::project::resolve(&doc, &BTreeMap::new(), &state, &Plane::XY, LinkKind::Project, &top).unwrap();
    assert_eq!(read.geom.len(), 4, "{:?}", read.geom);

    // As an old design holds it: each line the other way, and a hole the face no longer has.
    let mut saved: Vec<LinkGeom> = read
        .geom
        .iter()
        .map(|g| match g {
            LinkGeom::Line(a, b) => LinkGeom::Line(*b, *a),
            other => panic!("not a line: {other:?}"),
        })
        .collect();
    saved.push(LinkGeom::Circle(Vec2::new(20., 15.), 4.));
    let mut sketch = Sketch::new();
    let link = sketch.add_link(LinkKind::Project, read.source, &saved).unwrap();
    // The edge on y = 0, then the one on x = 40, each the way the chain runs.
    let sources: Vec<(String, bool)> = [(corners[0], corners[1]), (corners[1], corners[2])]
        .into_iter()
        .map(|(from, to)| {
            sketch
                .link_curves(&link)
                .into_iter()
                .find_map(|c| match sketch.curve_link_geom(c)? {
                    LinkGeom::Line(a, b) if a.dist(from) < 1e-6 && b.dist(to) < 1e-6 => Some((sketch.curves[c].id.clone(), true)),
                    LinkGeom::Line(a, b) if a.dist(to) < 1e-6 && b.dist(from) < 1e-6 => Some((sketch.curves[c].id.clone(), false)),
                    _ => None,
                })
                .unwrap()
        })
        .collect();
    let outputs: Vec<String> = [-10., -12.]
        .into_iter()
        .map(|y| {
            let out = sketch.add_line(Vec2::new(0., y), Vec2::new(1., y), None, None, None).unwrap();
            sketch.curves[out].id.clone()
        })
        .collect();
    sketch.offsets.push(solidcraft_sketch::OffsetChain {
        sources,
        outputs: outputs.clone(),
        distance: -2.,
        closed: false,
        free_ends: false,
        topology: None,
        left_out: Vec::new(),
    });
    sketch.refresh_offsets().unwrap();
    let offset = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();

    let reopened = crate::format::read(&doc.to_json()).unwrap();
    let expected = [(Vec2::new(0., -2.), Vec2::new(42., -2.)), (Vec2::new(42., -2.), Vec2::new(42., 30.))];
    for pass in 0..2 {
        let mut model = crate::Model::new();
        model.evaluate(&reopened);
        assert!(model.result(offset).unwrap().error.is_none(), "pass {pass}: {:?}", model.result(offset));
        let state = model.state();
        let solved = &state.sketches.iter().find(|s| s.feature == offset).unwrap().sketch;
        for (id, (from, to)) in outputs.iter().zip(expected) {
            let geom = solved.curve_link_geom(solved.curve_index(id).unwrap()).unwrap();
            let LinkGeom::Line(a, b) = geom else { panic!("pass {pass}, {id}: {geom:?}") };
            assert!(a.dist(from) < 1e-6 && b.dist(to) < 1e-6, "pass {pass}, {id}: {a:?} to {b:?}");
        }
    }
}

/// A cylinder's wall, and the wall of a hole, projected along their axis: both rims fall on one
/// circle (#29732). The saved link stays current when the design is built again, and follows a
/// new radius, and the extrude made of the circle carries no warning.
#[test]
fn a_round_wall_projected_along_its_axis_stays_linked() {
    use serde_json::json;
    let block = json!({"type": "box", "corner": [20, -5, 0], "length": "20", "width": "20", "height": "12"});
    let round = |cut: bool, r: f64| {
        let operation = if cut { "cut" } else { "new_body" };
        json!({"type": "cylinder", "axis": [0.0, 0.0, 1.0], "base": [30.0, 5.0, 0.0], "height": "12", "radius": r.to_string(), "operation": operation})
    };
    for cut in [false, true] {
        let mut doc = Document::default();
        if cut {
            doc.add_feature(serde_json::from_value(block.clone()).unwrap(), None).unwrap();
        }
        let wall = doc.add_feature(serde_json::from_value(round(cut, 4.0)).unwrap(), None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let source = LinkSource::Face { body: state.bodies[0].name.clone(), at: Vec3::new(34.0, 5.0, 6.0) };
        let read = crate::project::resolve(&doc, &BTreeMap::new(), &state, &Plane::XY, LinkKind::Project, &source).unwrap();
        let mut sketch = Sketch::default();
        let link = sketch.add_link(LinkKind::Project, read.source.clone(), &read.geom).unwrap();
        let names = crate::naming::face_names(&state.bodies[0]);
        sketch.links[0].face_name = names.get(read.face_index.unwrap()).cloned();
        assert_eq!(solidcraft_sketch::find_profiles(&sketch).len(), 1, "cut {cut}: {:?}", read.geom);
        let sketch = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Custom { plane: Plane::XY }, sketch }, None).unwrap();
        let disc = json!({"type": "extrude", "sketch": sketch, "profiles": {"type": "all"}, "extent": {"distance": "-3"}, "operation": "new_body"});
        let disc = doc.add_feature(serde_json::from_value(disc).unwrap(), None).unwrap();
        for r in [4.0, 5.0] {
            doc.feature_mut(wall).unwrap().kind = serde_json::from_value(round(cut, r)).unwrap();
            model.evaluate(&doc);
            for feature in [sketch, disc] {
                let result = model.result(feature).unwrap();
                assert!(result.error.is_none() && result.warning.is_none(), "cut {cut}, radius {r}: {result:?}");
            }
            let state = model.state();
            let shown = &state.sketch(sketch).unwrap().sketch;
            assert!(!shown.link(&link).unwrap().lost, "cut {cut}, radius {r}");
            for curve in shown.link_curves(&link) {
                let Some(LinkGeom::Circle(_, radius)) = shown.curve_link_geom(curve) else { panic!("a whole rim") };
                assert!((radius - r).abs() < 1e-9, "cut {cut}: {radius}, not {r}");
            }
        }
    }
}

/// A rounded corner's wall seen along its axis is its quarter arc, not the whole circle round it,
/// and follows the corner. A link saved with the whole circle takes the arc.
#[test]
fn a_rounded_corner_projected_along_its_axis_is_its_arc() {
    use serde_json::json;
    let round = |r: f64| json!({"type": "fillet", "edges": [[20, 20, 5]], "radius": r.to_string()});
    let mut doc = Document::default();
    let block = json!({"type": "box", "corner": [0, 0, 0], "length": "20", "width": "20", "height": "10"});
    doc.add_feature(serde_json::from_value(block).unwrap(), None).unwrap();
    let corner = doc.add_feature(serde_json::from_value(round(3.0)).unwrap(), None).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let on_wall = 17.0 + 3.0 * std::f64::consts::FRAC_1_SQRT_2;
    let source = LinkSource::Face { body: state.bodies[0].name.clone(), at: Vec3::new(on_wall, on_wall, 5.0) };
    let read = crate::project::resolve(&doc, &BTreeMap::new(), &state, &Plane::XY, LinkKind::Project, &source).unwrap();
    let is_the_quarter = |g: &LinkGeom, r: f64| {
        let LinkGeom::Arc { c, a, b } = g else { return false };
        let at = |p: &Vec2, x: f64, y: f64| p.dist(Vec2::new(x, y)) < 1e-9;
        at(c, 20.0 - r, 20.0 - r) && at(a, 20.0, 20.0 - r) && at(b, 20.0 - r, 20.0)
    };
    // Its two straight sides are seen from their ends, as points.
    let arcs = read.geom.iter().filter(|g| !matches!(g, LinkGeom::Point(_)));
    assert!(arcs.clone().count() == 2 && arcs.clone().all(|g| is_the_quarter(g, 3.0)), "{:?}", read.geom);
    let name = crate::naming::face_names(&state.bodies[0]).get(read.face_index.unwrap()).cloned();
    let LinkGeom::Arc { c, a, b } = read.geom[0].clone() else { panic!("an arc") };
    let whole = vec![LinkGeom::Arc { c, a, b }, LinkGeom::Arc { c, a: b, b: a }, LinkGeom::Point(b), LinkGeom::Point(a)];
    for saved in [read.geom.clone(), whole] {
        doc.feature_mut(corner).unwrap().kind = serde_json::from_value(round(3.0)).unwrap();
        let mut sketch = Sketch::default();
        let link = sketch.add_link(LinkKind::Project, read.source.clone(), &saved).unwrap();
        sketch.links[0].face_name = name.clone();
        let sketch = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Custom { plane: Plane::XY }, sketch }, None).unwrap();
        for r in [3.0, 4.0] {
            doc.feature_mut(corner).unwrap().kind = serde_json::from_value(round(r)).unwrap();
            model.evaluate(&doc);
            let result = model.result(sketch).unwrap();
            assert!(result.error.is_none(), "{result:?}");
            let state = model.state();
            let shown = &state.sketch(sketch).unwrap().sketch;
            assert!(!shown.link(&link).unwrap().lost, "radius {r}, saved {saved:?}: {result:?}");
            assert!(solidcraft_sketch::find_profiles(shown).is_empty(), "radius {r}, saved {saved:?}");
            let curves = shown.link_curves(&link);
            assert!(!curves.is_empty());
            for curve in curves {
                let geom = shown.curve_link_geom(curve).unwrap();
                assert!(is_the_quarter(&geom, r), "radius {r}, saved {saved:?}: {geom:?}");
            }
        }
    }
}

/// A cylinder cut in half, seen along its axis, projects its half-round wall as its half arc, not
/// a full circle, whether or not the cylinder's seam lies on the kept half. A link saved with the
/// whole circle takes the half arc, an extruded semicircular wall does the same, and a full
/// cylinder's wall still encloses its circle.
#[test]
fn a_half_cylinder_wall_projected_along_its_axis_is_its_half_arc() {
    use serde_json::json;
    let cyl = |r: f64| json!({"type": "cylinder", "base": [0, 0, 0], "axis": [0, 0, 1], "radius": r.to_string(), "height": "12"});
    let is_the_half = |g: &LinkGeom, r: f64, positive_y: bool| {
        let LinkGeom::Arc { c, a, b } = g else { return false };
        let at = |p: &Vec2, x: f64, y: f64| p.dist(Vec2::new(x, y)) < 1e-9;
        let (ax, bx) = if positive_y { (r, -r) } else { (-r, r) };
        at(c, 0.0, 0.0) && at(a, ax, 0.0) && at(b, bx, 0.0)
    };
    for keep_positive_y in [false, true] {
        let mut doc = Document::default();
        let pin = doc.add_feature(serde_json::from_value(cyl(10.0)).unwrap(), None).unwrap();
        let cut_y = if keep_positive_y { -20.0 } else { 0.0 };
        let cut = json!({"type": "box", "corner": [-20, cut_y, -1], "length": "40", "width": "20", "height": "14", "operation": "cut"});
        doc.add_feature(serde_json::from_value(cut).unwrap(), None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let pick_y = if keep_positive_y { 10.0 } else { -10.0 };
        let source = LinkSource::Face { body: state.bodies[0].name.clone(), at: Vec3::new(0.0, pick_y, 6.0) };
        let read = crate::project::resolve(&doc, &BTreeMap::new(), &state, &Plane::XY, LinkKind::Project, &source).unwrap();
        // No arc may lie on the cut-away half.
        let arcs: Vec<&LinkGeom> = read.geom.iter().filter(|g| !matches!(g, LinkGeom::Point(_))).collect();
        assert!(!arcs.is_empty(), "keep_positive_y={keep_positive_y}: {:?}", read.geom);
        for g in &arcs {
            let LinkGeom::Arc { c, a, b } = **g else { panic!("keep_positive_y={keep_positive_y}: expected arc, got {g:?}") };
            let mid = solidcraft_sketch::arc_middle(c, a, b).unwrap();
            assert!(
                if keep_positive_y { mid.y > 0.0 } else { mid.y < 0.0 },
                "keep_positive_y={keep_positive_y}: arc midpoint {mid:?} lies on the wrong half: {:?}",
                read.geom
            );
        }
        let name = crate::naming::face_names(&state.bodies[0]).get(read.face_index.unwrap()).cloned();
        let (a, b) = if keep_positive_y { (Vec2::new(10.0, 0.0), Vec2::new(-10.0, 0.0)) } else { (Vec2::new(-10.0, 0.0), Vec2::new(10.0, 0.0)) };
        let whole = vec![LinkGeom::Arc { c: Vec2::ZERO, a, b }, LinkGeom::Arc { c: Vec2::ZERO, a: b, b: a }, LinkGeom::Point(b), LinkGeom::Point(a)];
        for saved in [read.geom.clone(), whole] {
            doc.feature_mut(pin).unwrap().kind = serde_json::from_value(cyl(10.0)).unwrap();
            let mut sketch = Sketch::default();
            let link = sketch.add_link(LinkKind::Project, read.source.clone(), &saved).unwrap();
            sketch.links[0].face_name = name.clone();
            let sketch = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Custom { plane: Plane::XY }, sketch }, None).unwrap();
            for r in [10.0, 12.0] {
                doc.feature_mut(pin).unwrap().kind = serde_json::from_value(cyl(r)).unwrap();
                model.evaluate(&doc);
                let result = model.result(sketch).unwrap();
                assert!(result.error.is_none(), "keep_positive_y={keep_positive_y} r={r}: {result:?}");
                assert!(result.warning.is_none(), "keep_positive_y={keep_positive_y} r={r}: {result:?}");
                let state = model.state();
                let shown = &state.sketch(sketch).unwrap().sketch;
                assert!(!shown.link(&link).unwrap().lost, "keep_positive_y={keep_positive_y} r={r}: {result:?}");
                assert!(solidcraft_sketch::find_profiles(shown).is_empty(), "keep_positive_y={keep_positive_y} r={r}, saved {saved:?}");
                let curves = shown.link_curves(&link);
                assert_eq!(curves.len(), 1, "keep_positive_y={keep_positive_y} r={r}: expected one half arc, got {curves:?}");
                let geom = shown.curve_link_geom(curves[0]).unwrap();
                assert!(is_the_half(&geom, r, keep_positive_y), "keep_positive_y={keep_positive_y} r={r}: {geom:?}");
            }
        }
    }

    // An extruded semicircular profile also projects its half-round wall as one half arc.
    let mut doc = Document::default();
    let mut base = Sketch::default();
    let ai = base.add_arc(Vec2::ZERO, Vec2::new(8.0, 0.0), Vec2::new(-8.0, 0.0), [None; 3], None).unwrap();
    let solidcraft_sketch::CurveKind::Arc { a, b, .. } = base.curves[ai].kind else { panic!("expected arc") };
    let li = base.add_line(Vec2::new(-8.0, 0.0), Vec2::new(8.0, 0.0), Some(b), Some(a), None).unwrap();
    let loop_ids = vec![base.curves[ai].id.clone(), base.curves[li].id.clone()];
    let base_id = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: base }, None).unwrap();
    let extrude = json!({"type": "extrude", "sketch": base_id, "profiles": {"type": "curves", "loops": [loop_ids]}, "extent": {"distance": "10"}});
    let extrude_id = doc.add_feature(serde_json::from_value(extrude).unwrap(), None).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    assert!(model.result(extrude_id).unwrap().error.is_none(), "{:?}", model.result(extrude_id));
    let state = model.state();
    let source = LinkSource::Face { body: state.bodies[0].name.clone(), at: Vec3::new(0.0, 8.0, 5.0) };
    let read = crate::project::resolve(&doc, &BTreeMap::new(), &state, &Plane::XY, LinkKind::Project, &source).unwrap();
    let mut sketch = Sketch::default();
    let link = sketch.add_link(LinkKind::Project, read.source.clone(), &read.geom).unwrap();
    assert!(solidcraft_sketch::find_profiles(&sketch).is_empty(), "extruded half-round wall must not enclose a profile");
    let curves = sketch.link_curves(&link);
    assert_eq!(curves.len(), 1);
    assert!(is_the_half(&sketch.curve_link_geom(curves[0]).unwrap(), 8.0, true));

    // A full cylinder's wall still projects as a full circle with one closed profile.
    let mut doc = Document::default();
    doc.add_feature(serde_json::from_value(cyl(10.0)).unwrap(), None).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let source = LinkSource::Face { body: state.bodies[0].name.clone(), at: Vec3::new(10.0, 0.0, 6.0) };
    let read = crate::project::resolve(&doc, &BTreeMap::new(), &state, &Plane::XY, LinkKind::Project, &source).unwrap();
    let mut sketch = Sketch::default();
    sketch.add_link(LinkKind::Project, read.source.clone(), &read.geom).unwrap();
    assert_eq!(solidcraft_sketch::find_profiles(&sketch).len(), 1, "full cylinder wall must keep its closed circle profile");
}
