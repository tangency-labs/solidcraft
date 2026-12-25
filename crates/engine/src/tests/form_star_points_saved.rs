use super::*;

/// Points of the one body named `name`'s edges, each at its quarter, half and three quarters.
fn edges_of(s: &Session, name: &str) -> Vec<Vec<[f64; 3]>> {
    let state = s.world_state().unwrap();
    let body = &state.body(name).unwrap().body;
    (0..body.edge_count())
        .filter_map(|e| body.edge_curve(e))
        .map(|curve| {
            let [a, b] = curve.interval();
            [0.25, 0.5, 0.75].iter().filter_map(|t| curve.point(a + t * (b - a))).map(|p| [p.x, p.y, p.z]).collect()
        })
        .collect()
}

/// A Form box cut flat at z = 8, its new rim rounded by 1, drilled from that flat out through the
/// Form's bottom, and with a bar joined into its side: each step picks a face or edge of the Form,
/// or one that a cut made on it.
fn worked_on(s: &mut Session) {
    run(s, "form.prototype.create", json!({"primitive": "box", "dimensions": [40, 40, 40], "segments": [1, 1, 1], "levels": 1}));
    run(s, "form.prototype.commit", json!({"name": "Blob", "tolerance": 0.05}));
    run(s, "solid.box", json!({"corner": [-30, -30, 8], "length": 60, "width": 60, "height": 20, "operation": "cut"}));
    let body = s.world_state().unwrap().bodies[0].name.to_string();
    let rim: Vec<[f64; 3]> =
        edges_of(s, &body).into_iter().filter(|e| e.len() == 3 && e.iter().all(|p| (p[2] - 8.0).abs() < 1e-6)).map(|e| e[1]).collect();
    assert!(rim.len() >= 4, "the cut's rim: {rim:?}");
    run(s, "solid.fillet", json!({"edges": rim, "radius": 1}));
    run(s, "solid.hole", json!({"position": [0, 0, 8], "diameter": 8, "direction": [0, 0, -1]}));
    run(s, "solid.box", json!({"corner": [10, -4, -4], "length": 20, "width": 8, "height": 8, "operation": "join"}));
}

/// A Form box hollowed to a wall of 0.8 all round, then drilled through from the middle of its top.
fn hollowed(s: &mut Session) {
    run(s, "form.prototype.create", json!({"primitive": "box", "dimensions": [40, 40, 40], "segments": [1, 1, 1], "levels": 1}));
    run(s, "form.prototype.commit", json!({"name": "Shell", "tolerance": 0.05}));
    let top = {
        let state = s.world_state().unwrap();
        let body = &state.bodies[0].body;
        let on = body.closest_to_point(&(0..body.face_count()).collect::<Vec<_>>(), &[], [0.0, 0.0, 40.0]).unwrap().unwrap().to;
        let on: solidcraft_kernel::api::Vec3 = on.into();
        [on.x, on.y, on.z]
    };
    run(s, "solid.shell", json!({"faces": [], "thickness": 0.8}));
    run(s, "solid.hole", json!({"position": top, "diameter": 6, "direction": [0, 0, -1]}));
}

/// The design `<design>-<version>.sc`, saved by that release, opened: nothing came out differently.
fn opened(design: &str, version: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/form-star-points-{design}-{version}.sc"));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shown = volume(&mut s);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "{design} {version} opens as saved: {said:?}");
    let rebuilt = volume(&mut s);
    assert!(rel(rebuilt, shown) < 1e-9, "{design} {version}: {rebuilt} rebuilt, {shown} saved");
    s
}

/// The design's Form: its feature, and whether Finish marked it as smooth at its star points.
fn form_of(s: &Session) -> (u64, bool) {
    let found = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Form { definition, .. } => Some((f.id, definition.smooth_star_points)),
        _ => None,
    });
    found.expect("a Form")
}

/// #23996: Finish fits a Form's patches with one tangent plane at each star point. The
/// Forms 0.69.0, 0.70.0 and 0.71.0 saved have no mark of that fit, so they evaluate to the bodies
/// they were saved with and nothing is said. Edited and finished again a Form has the mark, and the
/// steps after it (a cut, a round of the cut's rim, a hole, a joined bar; a shell and a hole) find
/// their faces and edges on the new fit: no step fails and the body has the faces and edges the
/// same edit gives it on the fit it was saved with.
#[test]
fn forms_saved_before_smooth_star_points_open_as_saved_and_finish_again_smooth() {
    let saved = [("0.69.0", &["worked-on"][..]), ("0.70.0", &["worked-on"]), ("0.71.0", &["worked-on", "hollowed"])];
    for (version, designs) in saved {
        for design in designs {
            let mut s = opened(design, version);
            let (id, smooth) = form_of(&s);
            assert!(!smooth, "{design} {version}: saved without the mark");
            run(&mut s, "form.edit", json!({"feature": id}));
            let corner = s.forms_prototype.as_ref().unwrap().cage.points[0];
            let moved = [corner.x * 1.04, corner.y * 1.04, corner.z * 1.04];
            run(&mut s, "form.prototype.set_vertices", json!({"vertices": [0], "positions": [moved]}));
            run(&mut s, "form.prototype.commit", json!({}));
            assert_eq!(form_of(&s), (id, true), "{design} {version}: finished again");
            let measured = |s: &mut Session, fit: &str| {
                let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
                assert!(errors.is_empty(), "{design} {version}, {fit}: {errors:?}");
                let state = s.world_state().unwrap();
                let bodies: Vec<_> = state.bodies.iter().map(|b| (b.name.to_string(), b.body.face_count(), b.body.edge_count())).collect();
                (bodies, volume(s))
            };
            let (bodies, volume_now) = measured(&mut s, "the new fit");
            for f in &mut s.doc_mut().features {
                if let solidcraft_doc::FeatureKind::Form { definition, .. } = &mut f.kind {
                    definition.smooth_star_points = false;
                    definition.smooth_star_seams = false;
                }
            }
            s.refresh();
            let (before, volume_before) = measured(&mut s, "the fit it was saved with");
            assert_eq!(bodies, before, "{design} {version}");
            // (a Shell fits the Form again its own way, whichever fit Finish made)
            assert!(volume_now != volume_before || *design == "hollowed", "{design} {version}: the fits differ");
            assert!(rel(volume_now, volume_before) < 1e-3, "{design} {version}: {volume_now} against {volume_before}");
        }
    }
}

/// The same two designs made here: every step builds on the fit Finish makes now.
#[test]
fn steps_after_a_form_build_on_the_smooth_star_point_fit() {
    for make in [worked_on, hollowed] {
        let mut s = Session::default();
        make(&mut s);
        assert!(form_of(&s).1);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    }
}
