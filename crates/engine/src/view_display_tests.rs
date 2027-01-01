use super::*;
use cad_values::Vec2;
use solidcraft_derive::json;
use solidcraft_sketch::{CurveKind, LinkGeom, LinkKind, LinkSource};

fn line(sk: &mut Sketch, y: f64) -> usize {
    sk.add_line(Vec2::new(0., y), Vec2::new(2., y), None, None, None).unwrap()
}

#[test]
fn sampler_keeps_style_precedence_hidden_references_text_and_disjoint_parts() {
    let mut sk = Sketch::new();
    let ordinary = line(&mut sk, 0.);
    let fixed = line(&mut sk, 1.);
    sk.curves[fixed].fixed = true;
    sk.curves[fixed].construction = true;
    let centerline = line(&mut sk, 2.);
    sk.curves[centerline].centerline = true;
    let construction = line(&mut sk, 3.);
    sk.curves[construction].construction = true;
    let determined = line(&mut sk, 4.);
    let projected = sk.add_link(LinkKind::Project, LinkSource::Origin, &[LinkGeom::Line(Vec2::new(0., 5.), Vec2::new(2., 5.))]).unwrap();
    let lost = sk.add_link(LinkKind::Project, LinkSource::Origin, &[LinkGeom::Line(Vec2::new(0., 6.), Vec2::new(2., 6.))]).unwrap();
    sk.set_link_lost(&lost, true);
    let text = sk
        .add_link(
            LinkKind::Text,
            LinkSource::Text {
                text: "A".into(),
                at: Vec2::ZERO,
                height: 2.,
                angle: 0.,
                font: None,
                color: None,
                style: Default::default(),
                exprs: Default::default(),
            },
            &[LinkGeom::Line(Vec2::new(0., 7.), Vec2::new(2., 7.))],
        )
        .unwrap();
    let mut determined_flags = vec![false; sk.curves.len()];
    determined_flags[determined] = true;
    let saved = serde_json::to_value(&sk).unwrap();
    let mut called = Vec::new();
    let lines = sketch_lines_with_sampler(&sk, &Plane::XY, true, &determined_flags, |_, i, _| {
        called.push(i);
        vec![vec![Vec3::new(i as f64, 0., 0.), Vec3::new(i as f64, 1., 0.)], vec![Vec3::new(i as f64, 3., 0.), Vec3::new(i as f64, 4., 0.)]]
    });
    assert_eq!(called, (0..sk.curves.len()).collect::<Vec<_>>());
    for (i, expected) in [
        colors::SKETCH,
        colors::SKETCH_LOCKED,
        colors::SKETCH_CENTERLINE,
        colors::SKETCH_CONSTRUCTION,
        colors::SKETCH_FIXED,
        colors::SKETCH_PROJECTED,
        colors::SKETCH_LOST,
        colors::SKETCH,
    ]
    .into_iter()
    .enumerate()
    {
        for part in &lines[2 * i..2 * i + 2] {
            assert_eq!(part.1, expected);
            assert_eq!(part.0.len(), 2);
        }
        assert_eq!(lines[2 * i].2, [fixed, centerline, construction].contains(&i));
    }
    assert_eq!(serde_json::to_value(&sk).unwrap(), saved);
    sk.view.hide_projected = true;
    called.clear();
    let finished = sketch_lines_with_sampler(&sk, &Plane::XY, false, &determined_flags, |_, i, _| {
        called.push(i);
        vec![vec![Vec3::ZERO, Vec3::X]]
    });
    assert_eq!(called, vec![ordinary, fixed, centerline, construction, determined, 7]);
    assert_eq!(finished[0].1, colors::SKETCH_DONE);
    assert_eq!(finished[4].1, colors::SKETCH_DONE);
    assert_eq!(finished[5].1, colors::SKETCH_DONE);
    assert!(sk.link(&projected).is_some() && sk.link(&text).is_some());
}

/// In an active sketch, a fully constrained construction curve takes the constrained colour
/// (`SKETCH_FIXED`) while staying dashed (`construction = true`), so constrained and
/// unconstrained construction lines can be told apart. In a finished sketch it returns to
/// `SKETCH_CONSTRUCTION`.
#[test]
fn constrained_construction_curves_use_fixed_colour_and_stay_dashed() {
    let mut sk = Sketch::new();
    let free = line(&mut sk, 0.);
    sk.curves[free].construction = true;
    let constrained = line(&mut sk, 1.);
    sk.curves[constrained].construction = true;
    let determined = [false, true];
    let sample = |_: &Sketch, i: usize, _: &Plane| vec![vec![Vec3::new(0., i as f64, 0.), Vec3::new(2., i as f64, 0.)]];

    let active = sketch_lines_with_sampler(&sk, &Plane::XY, true, &determined, sample);
    assert_eq!(active[free].1, colors::SKETCH_CONSTRUCTION);
    assert!(active[free].2, "unconstrained construction stays dashed");
    assert_eq!(active[constrained].1, colors::SKETCH_FIXED);
    assert!(active[constrained].2, "constrained construction stays dashed");

    let finished = sketch_lines_with_sampler(&sk, &Plane::XY, false, &determined, sample);
    assert_eq!(finished[free].1, colors::SKETCH_CONSTRUCTION);
    assert_eq!(finished[constrained].1, colors::SKETCH_CONSTRUCTION);
    assert!(finished[constrained].2);
}

/// Construction Geometries hides the `construction` line type and nothing else. Centerlines
/// are their own line type. A projected curve that carries the construction flag (the trace of
/// a plane or an axis) is drawn in the projected colour, so Projected Geometries owns it and
/// Construction Geometries leaves it alone. `sketch_curve_visible` is the one answer the GPU
/// viewport's picking uses as well, so nothing hidden here can still be clicked there.
#[test]
fn hiding_construction_geometry_keeps_ordinary_curves_centerlines_and_projected_traces() {
    let mut sk = Sketch::new();
    let ordinary = line(&mut sk, 0.);
    let construction = line(&mut sk, 1.);
    sk.curves[construction].construction = true;
    let centerline = line(&mut sk, 2.);
    sk.curves[centerline].centerline = true;
    let axis = sk.add_link(LinkKind::Project, LinkSource::Origin, &[LinkGeom::Line(Vec2::new(0., 3.), Vec2::new(2., 3.))]).unwrap();
    let trace = sk.link_curves(&axis)[0];
    sk.curves[trace].construction = true;
    let determined = vec![false; sk.curves.len()];
    let drawn = |sk: &Sketch| -> Vec<usize> {
        let mut seen = Vec::new();
        sketch_lines_with_sampler(sk, &Plane::XY, true, &determined, |_, i, _| {
            seen.push(i);
            vec![vec![Vec3::ZERO, Vec3::X]]
        });
        seen
    };
    assert_eq!(drawn(&sk), vec![ordinary, construction, centerline, trace]);

    sk.view.hide_construction = true;
    assert_eq!(drawn(&sk), vec![ordinary, centerline, trace], "only the construction curve goes");
    for (i, want) in [(ordinary, true), (construction, false), (centerline, true), (trace, true)] {
        assert_eq!(sketch_curve_visible(&sk, i), want, "curve {i}");
    }
    // The projected trace answers to its own toggle, in either order.
    sk.view.hide_projected = true;
    assert_eq!(drawn(&sk), vec![ordinary, centerline]);
    sk.view.hide_construction = false;
    assert_eq!(drawn(&sk), vec![ordinary, construction, centerline]);
    // A curve index that does not exist is not visible, and nothing panics asking.
    assert!(!sketch_curve_visible(&sk, sk.curves.len()));
}

#[test]
fn spline_tangent_guides_are_hidden_from_normal_sketch_drawing_and_extend_both_sides() {
    let mut sk = Sketch::new();
    let positions = [Vec2::new(0., 0.), Vec2::new(8., 6.), Vec2::new(17., 2.), Vec2::new(25., 10.)];
    let points = positions.iter().map(|point| sk.add_point(*point, None).unwrap()).collect();
    let spline = sk
        .add_curve(CurveKind::Spline { pts: points, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, Some("s1"))
        .unwrap();
    sk.add_spline_handles(spline).unwrap();

    let CurveKind::Spline { pts, handles, .. } = &sk.curves[spline].kind else { panic!("expected a fit spline") };
    let natural = solidcraft_sketch::fit_beziers(&positions);
    for (index, handle) in handles.iter().enumerate() {
        let position = sk.point(*handle).unwrap();
        let fit_point = sk.point(pts[index]).unwrap();
        let control_offset = if index == 0 { natural[0][1] - positions[index] } else { natural[index - 1][2] - positions[index] };
        let chord = if index == 0 { positions[1].dist(positions[0]) } else { positions[index - 1].dist(positions[index]) };
        // Measured against a third of the mean of the chords beside the point: as long as the
        // control offset where they are equal, and scaling the spline scales its handles alike.
        let unit = match index {
            0 => chord,
            i if i + 1 == positions.len() => chord,
            i => (positions[i - 1].dist(positions[i]) + positions[i].dist(positions[i + 1])) / 2.0,
        };
        let expected = control_offset.len() * (unit / chord);
        assert!((position.dist(fit_point) - expected).abs() < 1e-9, "handle {index}: arm {}, expected {expected}", position.dist(fit_point));
    }

    let helper = sk.curves.iter().position(|curve| curve.spline_handle_of.as_deref() == Some("s1")).unwrap();
    assert!(!sketch_curve_visible(&sk, helper));
    assert_eq!(spline_handle_display_line(&sk, helper), Some((positions[0] * 2.0 - sk.point(handles[0]).unwrap(), sk.point(handles[0]).unwrap())));

    let mut sampled = Vec::new();
    sketch_lines_with_sampler(&sk, &Plane::XY, true, &[], |_, index, _| {
        sampled.push(index);
        vec![vec![Vec3::ZERO, Vec3::X]]
    });
    assert!(!sampled.contains(&helper), "tangent guides are drawn only by the selected-spline viewport path");
}

#[test]
fn an_arcs_virtual_corner_extension_is_one_dashed_polyline() {
    // A quarter arc from (6, 0) to (0, 6) and a corner 30 degrees past its end, also on a line:
    // the arc's extension comes as 5 degree pieces, drawn as one polyline so its dashes run on.
    let mut sk = Sketch::new();
    let corner = Vec2::new(-3., 27f64.sqrt());
    let p = sk.add_point(corner, None).unwrap();
    let arc = sk.add_arc(Vec2::ZERO, Vec2::new(6., 0.), Vec2::new(0., 6.), [None; 3], None).unwrap();
    let line = sk.add_line(Vec2::new(-3., 10.), Vec2::new(-3., 8.), None, None, None).unwrap();
    for c in [arc, line] {
        sk.add_constraint(solidcraft_sketch::ConstraintKind::PointOnCurve { p, c }, None).unwrap();
    }
    let lines = sketch_lines_with_sampler(&sk, &Plane::XY, true, &[], |_, _, _| Vec::new());
    let ext: Vec<&Vec<Vec3>> =
        lines.iter().filter(|(_, col, construction)| *col == colors::SKETCH_CONSTRUCTION && *construction).map(|(pts, _, _)| pts).collect();
    assert_eq!(ext.len(), 2, "one polyline round the arc, one along the line: {ext:?}");
    assert_eq!(ext[0].len(), 7);
    assert_eq!(ext[0][0], Vec3::new(corner.x, corner.y, 0.));
    assert!(ext[0].last().unwrap().dist(Vec3::new(0., 6., 0.)) < 1e-9);
    assert_eq!(*ext[1], vec![Vec3::new(corner.x, corner.y, 0.), Vec3::new(-3., 8., 0.)]);
}

#[test]
fn legacy_paths_match_sampler_wrapper_and_placed_wires_are_unchanged() {
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::new(2., 3.), 1., None, None).unwrap();
    sk.add_drawn_wire(&[Vec3::new(8., 9., 10.), Vec3::new(11., 12., 13.)]).unwrap();
    let plane = Plane::new(Vec3::new(20., 30., 40.), Vec3::Y, Vec3::Z).unwrap();
    let old = sketch_lines(&sk, &plane, true, &[false]);
    let adapted = sketch_lines_with_sampler(&sk, &plane, true, &[false], world_curve_parts);
    assert_eq!(old, adapted);
    let clipped = sketch_lines_with_sampler(&sk, &plane, true, &[], |_, _, _| Vec::new());
    assert_eq!(clipped, vec![(sk.wires[0].pts.clone(), colors::SKETCH, false)]);
    let mut included = sk.wires[0].clone();
    included.id = "included".into();
    included.fit.clear();
    sk.wires.push(included);
    let wires = sketch_lines_with_sampler(&sk, &plane, false, &[], |_, _, _| Vec::new());
    assert_eq!(wires[0].1, colors::SKETCH_DONE);
    assert_eq!(wires[1], (sk.wires[1].pts.clone(), colors::SKETCH_PROJECTED, false));
    sk.view.hide_projected = true;
    assert_eq!(sketch_lines_with_sampler(&sk, &plane, false, &[], |_, _, _| Vec::new()), vec![wires[0].clone()]);
}

#[test]
fn scene_sampler_uses_exact_active_occurrence_plane_and_preserves_other_scene_content() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":4,"width":5,"height":6})).unwrap();
    let component = s.execute("component.create", &json!({"name":"Part"})).unwrap()["component"].as_u64().unwrap();
    let occurrence = s.execute("occurrence.copy", &json!({"component":component,"translate":[20,30,40]})).unwrap()["occurrence"].as_u64().unwrap();
    s.execute("occurrence.move", &json!({"occurrence":occurrence,"angle":"90 deg","axis":[1,0,0],"origin":[20,30,40],"capture":false})).unwrap();
    s.execute("component.activate", &json!({"component":component,"occurrence":occurrence,"path":[occurrence]})).unwrap();
    s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
    s.execute("sketch.circle.center", &json!({"center":[2,3],"radius":1})).unwrap();
    s.section = vec![crate::SectionPlane { id: 1, origin: Vec3::new(0., 0., 3.), normal: Vec3::Z }];
    let cam = Camera::default();
    let old = scene(&s, &cam).unwrap();
    let default = scene_with_sketch_sampler(&s, &cam, world_curve_parts).unwrap();
    assert_eq!(old.lines.len(), default.lines.len());
    for (a, b) in old.lines.iter().zip(&default.lines) {
        assert_eq!((&a.points, a.color, a.width, a.on_top), (&b.points, b.color, b.width, b.on_top));
    }
    let mut planes = Vec::new();
    let parts = vec![vec![Vec3::new(22., 33., 40.), Vec3::new(23., 33., 40.)], vec![Vec3::new(25., 33., 40.), Vec3::new(26., 33., 40.)]];
    let sampled = scene_with_sketch_sampler(&s, &cam, |_, _, plane| {
        planes.push(*plane);
        parts.clone()
    })
    .unwrap();
    assert_eq!(planes.len(), 1);
    assert!(planes[0].origin.dist(Vec3::new(20., 30., 40.)) < 1e-9);
    assert!(planes[0].x.dist(Vec3::X) < 1e-9);
    assert!(planes[0].y.dist(Vec3::Z) < 1e-9);
    assert_eq!(sampled.clip, old.clip);
    assert_eq!(sampled.background, old.background);
    assert_eq!(sampled.radius, old.radius);
    assert_eq!(sampled.meshes.len(), old.meshes.len());
    assert!(Arc::ptr_eq(&sampled.meshes[0].mesh, &old.meshes[0].mesh));
    assert_eq!(sampled.meshes[0].color, old.meshes[0].color);
    assert_eq!(sampled.meshes[0].face_colors, old.meshes[0].face_colors);
    let lines = &sampled.lines[sampled.lines.len() - 2..];
    for (line, part) in lines.iter().zip(parts) {
        assert_eq!(line.points, part);
        assert!(line.on_top);
        assert_eq!(line.width, 1.6);
    }
    let active = s.active_sketch.unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.visibility.hidden_sketches.push(active);
    let hidden = scene_with_sketch_sampler(&s, &cam, |_, _, _| panic!("hidden sketch sampled")).unwrap();
    assert!(hidden.lines.iter().all(|line| !line.on_top));
}

#[test]
fn colored_components_toggle_is_stable_and_does_not_change_the_design() {
    let mut s = Session::default();
    let first_id = s.doc_mut().add_component(Some("First"), 0).unwrap();
    let second_id = s.doc_mut().add_component(Some("Second"), 0).unwrap();
    let before = serde_json::to_value(&s.doc).unwrap();
    assert_eq!(component_color(&s, first_id), None);
    assert_eq!(s.execute("inspect.colored_components", &json!({})).unwrap()["enabled"], true);
    s.colored_components = Some(());
    let first = component_color(&s, first_id);
    assert!(first.is_some());
    assert_ne!(first, component_color(&s, second_id));
    s.execute("inspect.colored_components", &json!({"enabled": true})).unwrap();
    assert_eq!(component_color(&s, first_id), first);
    assert!(s.execute("inspect.colored_components", &json!({"enabled": "yes"})).is_err());
    assert_eq!(component_color(&s, first_id), first);
    assert_eq!(s.execute("inspect.colored_components", &json!({})).unwrap()["enabled"], false);
    assert_eq!(component_color(&s, first_id), None);
    assert_eq!(serde_json::to_value(&s.doc).unwrap(), before);
}

#[test]
fn colored_components_override_appearances_and_restore_them() {
    let mut s = Session::default();
    for (name, x) in [("Left", 0), ("Right", 20)] {
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("component.create", &json!({"name": name})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    s.selection.clear();
    let cam = Camera::default();
    let original = scene(&s, &cam).unwrap();
    s.execute("inspect.colored_components", &json!({"enabled": true})).unwrap();
    s.colored_components = Some(());
    let colored = scene(&s, &cam).unwrap();
    assert_eq!(colored.meshes.len(), 2);
    assert_ne!(colored.meshes[0].color, colored.meshes[1].color);
    for (body, mesh) in s.world_state().unwrap().bodies.iter().zip(&colored.meshes) {
        let [r, g, b] = component_color(&s, body.component).unwrap();
        assert_eq!(mesh.color, Rgb(r, g, b));
        assert!(mesh.face_colors.is_empty());
    }
    s.execute("inspect.colored_components", &json!({"enabled": false})).unwrap();
    let restored = scene(&s, &cam).unwrap();
    for (a, b) in original.meshes.iter().zip(restored.meshes) {
        assert_eq!(a.color, b.color);
        assert_eq!(a.face_colors, b.face_colors);
    }
}

/// Surface Types colours a cylinder's wall in the cylinder colour over the body's own look, keeps
/// its planar caps in the stock grey, changes nothing in the design, and gives the look back off.
#[test]
fn surface_types_colours_faces_by_kind_over_appearances_and_restores_them() {
    let mut s = Session::default();
    s.execute("solid.cylinder", &json!({"radius": 5, "height": 12, "body_name": "Rod"})).unwrap();
    s.execute("appearance.assign", &json!({"bodies": ["Rod"], "color": [220, 60, 40]})).unwrap();
    let before = serde_json::to_value(&s.doc).unwrap();
    let cam = Camera::default();
    let original = scene(&s, &cam).unwrap();
    assert_eq!(original.meshes[0].color, Rgb(220, 60, 40));
    assert!(!s.surface_types, "off unless asked for");
    assert_eq!(s.execute("inspect.surface_types", &json!({})).unwrap()["enabled"], true);
    assert!(s.surface_types);
    assert!(s.execute("inspect.surface_types", &json!({"enabled": "yes"})).is_err());
    let debug = scene(&s, &cam).unwrap();
    let mesh = &debug.meshes[0];
    assert_eq!(mesh.color, Palette::DEFAULT.body, "a plane keeps the stock grey, not the body's look");
    let cylinder = KernelKindColors::DEFAULT.of(2).map(|[r, g, b]| Rgb(r, g, b)).unwrap();
    let faces = s.execute("model.faces", &json!({"body": "Rod"})).unwrap();
    let wall = faces["faces"].as_array().unwrap().iter().position(|f| f["surface_type"] == "cylinder").unwrap();
    assert_eq!(mesh.face_colors, vec![(wall as u32, cylinder, None)], "only the wall has a colour of its own");
    assert_eq!(serde_json::to_value(&s.doc).unwrap(), before);
    // A view keeps its own setting, as with the component colours.
    let shown = s.inspect();
    assert!(shown.surface_types);
    assert_eq!(s.execute("inspect.surface_types", &json!({"enabled": false})).unwrap()["enabled"], false);
    s.set_inspect(shown);
    assert!(s.surface_types, "the view's own setting comes back with it");
    assert_eq!(s.execute("inspect.surface_types", &json!({"enabled": false})).unwrap()["enabled"], false);
    let restored = scene(&s, &cam).unwrap();
    assert_eq!(restored.meshes[0].color, original.meshes[0].color);
    assert_eq!(restored.meshes[0].face_colors, original.meshes[0].face_colors);
}

#[test]
fn cycling_component_color_is_saved_undoable_and_shared_by_instances() {
    let mut s = Session::default();
    let component = s.execute("component.create", &json!({"name":"Part"})).unwrap()["component"].as_u64().unwrap();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
    s.execute("occurrence.copy", &json!({"component":component,"translate":[20,0,0]})).unwrap();
    let appearances = s.doc.appearances.clone();
    s.execute("inspect.colored_components", &json!({"enabled":true})).unwrap();
    let automatic = component_color(&s, component).unwrap();
    s.execute("inspect.colored_components", &json!({"enabled":false})).unwrap();
    s.execute("inspect.colored_components", &json!({"enabled":true})).unwrap();
    assert_eq!(component_color(&s, component), Some(automatic));
    let result = s.execute("component.cycle_color", &json!({"component":component})).unwrap();
    let custom = component_color(&s, component).unwrap();
    assert_ne!(custom, automatic);
    assert_eq!(result["color"], json!(custom));
    assert_eq!(s.doc.appearances, appearances);
    let loaded = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(loaded.doc.component_identification_color(component), custom);
    let copies: Vec<_> = s.world_state().unwrap().bodies.iter().map(|b| b.component).collect();
    assert_eq!(copies, [component, component]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(component_color(&s, component), Some(automatic));
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(component_color(&s, component), Some(custom));
    s.execute("component.paste_new", &json!({"component":component,"translate":[40,0,0]})).unwrap();
    assert!(s.doc.components.iter().filter(|c| c.identification_color == Some(custom)).count() >= 2);
    assert!(s.execute("component.cycle_color", &json!({"component":"missing"})).is_err());
    assert!(s.execute("component.cycle_color", &json!({"component":0})).is_err());
}

/// #16677: a component takes a colour of its own, or goes back to the automatic one, without the
/// Component Colors switch moving either way.
#[test]
fn a_components_own_color_is_set_and_cleared_and_leaves_the_colored_components_switch_alone() {
    let mut s = Session::default();
    let component = s.execute("component.create", &json!({"name":"Part"})).unwrap()["component"].as_u64().unwrap();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
    let own = |s: &Session| s.doc.components.iter().find(|c| c.id == component).and_then(|c| c.identification_color);
    let result = s.execute("component.set_color", &json!({"component":component,"color":[12,34,56]})).unwrap();
    assert_eq!((&result["color"], &result["own"]), (&json!([12, 34, 56]), &json!(true)));
    assert_eq!(own(&s), Some([12, 34, 56]));
    assert!(s.colored_components.is_none(), "a colour of its own leaves the 3D view as it was");
    assert_eq!(component_color(&s, component), None, "so the view tints nothing");
    // The colour is the component's, so every instance shares it and the design keeps it.
    s.execute("occurrence.copy", &json!({"component":component,"translate":[20,0,0]})).unwrap();
    let loaded = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(loaded.doc.component_identification_color(component), [12, 34, 56]);
    // "#rrggbb" says the same as [r, g, b].
    s.execute("component.set_color", &json!({"component":component,"color":"#0c2238"})).unwrap();
    assert_eq!(own(&s), Some([12, 34, 56]));
    // No colour: the automatic one, which only Component Colors shows. Undo brings its own back.
    let result = s.execute("component.set_color", &json!({"component":component})).unwrap();
    assert_eq!(own(&s), None);
    assert_eq!((&result["color"], &result["own"]), (&json!(s.doc.component_identification_color(component)), &json!(false)));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(own(&s), Some([12, 34, 56]));
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(own(&s), None);
    s.execute("edit.undo", &json!({})).unwrap();
    for refused in [
        json!({"component":component,"color":[300,0,0]}),
        json!({"component":component,"color":[0,0]}),
        json!({"component":component,"color":"not a colour"}),
        json!({"component":component,"color":{"r":1}}),
        json!({"component":"missing","color":[1,2,3]}),
        json!({"component":0,"color":[1,2,3]}),
    ] {
        assert!(s.execute("component.set_color", &refused).is_err(), "{refused} is refused");
    }
    assert_eq!(own(&s), Some([12, 34, 56]), "a refused call changes nothing");
}

/// #18115: a finished sketch with its own colour draws its curves in it; without one, in the
/// finished-sketch colour.
#[test]
fn a_sketch_colour_draws_the_finished_sketch_in_it() {
    let mut sk = Sketch::new();
    line(&mut sk, 1.);
    let determined = vec![false; sk.curves.len()];
    let sample = |_: &Sketch, i: usize, _: &Plane| vec![vec![Vec3::new(0., i as f64, 0.), Vec3::new(2., i as f64, 0.)]];
    let own = [92, 161, 230];
    let drawn = |color| sketch_lines_in_own_color(&sk, &Plane::XY, false, &determined, color, sample);
    assert!(drawn(Some(own)).iter().all(|l| l.1 == Rgb(own[0], own[1], own[2])));
    assert!(drawn(None).iter().all(|l| l.1 == colors::SKETCH_DONE));
}

/// Custom text colours apply to finished sketches, but not while the sketch is being edited.
#[test]
fn text_curves_use_custom_colors_only_when_finished() {
    let mut sk = Sketch::new();
    line(&mut sk, 0.);

    let custom = [230, 92, 161];
    let text = sk
        .add_link(
            LinkKind::Text,
            LinkSource::Text {
                text: "A".into(),
                at: Vec2::ZERO,
                height: 2.,
                angle: 0.,
                font: None,
                color: Some(custom),
                style: Default::default(),
                exprs: Default::default(),
            },
            &[LinkGeom::Line(Vec2::new(0., 1.), Vec2::new(2., 1.))],
        )
        .unwrap();

    let text_curve = sk.curves.iter().position(|curve| curve.link.as_deref() == Some(text.as_str())).unwrap();

    let mut text_colors = vec![None; sk.curves.len()];
    text_colors[text_curve] = Some(custom);

    let determined = vec![false; sk.curves.len()];
    let sample = |_: &Sketch, i: usize, _: &Plane| vec![vec![Vec3::new(0., i as f64, 0.), Vec3::new(2., i as f64, 0.)]];

    let finished = sketch_lines_in_own_color_and_text(&sk, &Plane::XY, false, &determined, None, &text_colors, sample);
    assert_eq!(finished[0].1, colors::SKETCH_DONE);
    assert_eq!(finished[1].1, Rgb(custom[0], custom[1], custom[2]));

    let active = sketch_lines_in_own_color_and_text(&sk, &Plane::XY, true, &determined, None, &text_colors, sample);
    assert_eq!(active[0].1, colors::SKETCH);
    assert_eq!(active[1].1, colors::SKETCH);
}

/// #18115: `sketch.set_color` gives a sketch a colour and takes it away; undo and redo step
/// through both.
#[test]
fn a_sketch_colour_is_set_cleared_undone_and_redone() {
    let mut s = Session::default();
    s.execute("sketch.create", &json!({"name":"Layout"})).unwrap();
    s.execute("sketch.line", &json!({"points":[[0,0],[10,0]]})).unwrap();
    let sketch = s.active_sketch.unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    let own = [230, 92, 161];

    s.execute("sketch.set_color", &json!({"sketch":"Layout","color":"#e65ca1"})).unwrap();
    assert_eq!(s.doc.sketch_color(sketch), Some(own));
    s.execute("sketch.set_color", &json!({"sketch":"Layout"})).unwrap();
    assert_eq!(s.doc.sketch_color(sketch), None);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.sketch_color(sketch), Some(own));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.sketch_color(sketch), None);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc.sketch_color(sketch), Some(own));
}

/// #28108: a text's colour is only display. A new one is drawn at once, from the design, while
/// neither the sketch nor the extrude made from it is built again.
#[test]
fn a_new_text_colour_is_drawn_without_building_the_model_again() {
    let mut s = Session::default();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "Label"})).unwrap();
    let text = s.execute("sketch.text", &json!({"text": "I", "at": [0, 0], "height": 10, "color": [255, 0, 0]})).unwrap();
    let link = text["link"].as_str().unwrap().to_owned();
    let sketch = s.active_sketch.unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"sketch": "Label", "profiles": [0], "distance": 2})).unwrap();
    s.execute("browser.visibility", &json!({"visible": true, "items": [sketch]})).unwrap();
    let drawn = |s: &Session, [r, g, b]: [u8; 3]| {
        let scene = scene(s, &Camera::default()).unwrap();
        scene.lines.iter().any(|line| line.color == Rgb(r, g, b))
    };
    let (red, blue) = ([255, 0, 0], [0, 0, 255]);
    assert!(drawn(&s, red) && !drawn(&s, blue));

    s.execute("sketch.edit", &json!({"sketch": "Label"})).unwrap();
    s.execute("sketch.edit_text", &json!({"link": link, "color": blue})).unwrap();
    assert_eq!(s.model.last_recomputed, 0, "a colour built the sketch again");
    s.execute("sketch.finish", &json!({})).unwrap();
    assert_eq!(s.model.last_recomputed, 0, "a colour built the extrude again");
    assert!(drawn(&s, blue) && !drawn(&s, red), "the finished sketch shows the new colour");
}

#[test]
fn identification_colors_follow_a_pocket_through_a_second_cut_but_never_reach_the_finish() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":40,"width":30,"height":10,"body_name":"Stock"})).unwrap();
    s.execute("material.assign", &json!({"bodies":["Stock"],"material":"Steel"})).unwrap();
    s.execute("appearance.assign", &json!({"bodies":["Stock"],"color":"#124578"})).unwrap();
    s.execute("solid.hole", &json!({"position":[15,15,10],"diameter":16,"depth":3})).unwrap();
    let pocket = s.doc.features.last().unwrap().id;
    let grey = Rgb(128, 128, 128);
    let red = Rgb(255, 0, 0);
    s.execute("appearance.identification_color", &json!({"feature":pocket,"color":"#ff0000"})).unwrap();
    s.execute("appearance.identification_color", &json!({"body":"Stock","color":[128,128,128]})).unwrap();
    let check = |s: &Session| {
        let view = scene(s, &Camera::default()).unwrap();
        let body = &view.meshes[0];
        assert_eq!(body.color, grey);
        assert_eq!(body.face_colors.len(), 2, "pocket floor and cylindrical wall");
        assert!(body.face_colors.iter().all(|(_, c, _)| *c == red));
        let product = crate::product_scene::extract(s).unwrap();
        assert_eq!(product.meshes[0].color, [18, 69, 120]);
        assert!(product.meshes[0].faces.is_empty());
        let exported = s.doc.painted(&s.world_state().unwrap());
        let solid = &exported.bodies[0].body;
        assert_eq!(solid.color(), Some([18. / 255., 69. / 255., 120. / 255.]));
        assert!(solid.paint().is_none_or(|paint| paint.faces.is_empty()));
    };
    s.selection.clear();
    check(&s);
    s.execute("timeline.edit", &json!({"feature":pocket,"set":{"diameter":"14 mm"}})).unwrap();
    s.selection.clear();
    check(&s);
    s.execute("solid.hole", &json!({"position":[15,15,7],"diameter":6,"depth":7})).unwrap();
    s.execute("body.rename", &json!({"body":"Stock","name":"Flange"})).unwrap();
    s.selection.clear();
    check(&s);
    assert_eq!(s.doc.body_material("Flange"), "Steel");
    let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(s.colored_components.is_none());
    let finish = scene(&s, &Camera::default()).unwrap();
    assert_eq!(finish.meshes[0].color, Rgb(18, 69, 120));
    assert!(finish.meshes[0].face_colors.is_empty());
    s.execute("inspect.colored_components", &json!({"enabled":true})).unwrap();
    check(&s);
    for target in [json!({"component":0}), json!({"body":"Flange"})] {
        let mut override_color = target.clone();
        override_color["color"] = json!("#334455");
        override_color["uniform"] = json!(true);
        s.execute("appearance.identification_color", &override_color).unwrap();
        let uniform = scene(&s, &Camera::default()).unwrap();
        assert_eq!(uniform.meshes[0].color, Rgb(51, 68, 85));
        assert!(uniform.meshes[0].face_colors.is_empty());
        s.execute("edit.undo", &json!({})).unwrap();
        check(&s);
    }
    s.execute("appearance.identification_color", &json!({"feature":pocket})).unwrap();
    assert!(scene(&s, &Camera::default()).unwrap().meshes[0].face_colors.is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    check(&s);
    // Trim off the end of the forging. Both halves keep the stock colour.
    s.execute("solid.split_body", &json!({"body":"Flange","plane":{"origin":[30,0,0],"normal":[1,0,0]}})).unwrap();
    s.selection.clear();
    let split = scene(&s, &Camera::default()).unwrap();
    assert_eq!(split.meshes.len(), 2);
    assert!(split.meshes.iter().all(|body| body.color == grey));
    let faces: Vec<_> = split.meshes.iter().flat_map(|b| b.face_colors.iter().map(|(_, c, _)| *c)).collect();
    assert_eq!(faces, [red, red]);
}

#[test]
fn identification_colors_keep_local_assignments_under_a_uniform_assembly() {
    let mut s = Session::default();
    let parent = s.execute("component.create", &json!({"name":"Assembly"})).unwrap()["component"].as_u64().unwrap();
    let child = s.execute("component.create", &json!({"name":"Part"})).unwrap()["component"].as_u64().unwrap();
    s.execute("solid.box", &json!({"length":30,"width":20,"height":10,"body_name":"Plate"})).unwrap();
    s.selection.clear();
    let color = |s: &Session| scene(s, &Camera::default()).unwrap().meshes[0].color;
    s.execute("appearance.identification_color", &json!({"component":parent,"color":"#112233"})).unwrap();
    assert_eq!(color(&s), Rgb(17, 34, 51));
    s.execute("component.set_color", &json!({"component":child,"color":"#aabbcc"})).unwrap();
    s.execute("appearance.identification_color", &json!({"component":parent,"color":"#010203"})).unwrap();
    assert_eq!(color(&s), Rgb(170, 187, 204));
    s.execute("appearance.identification_color", &json!({"component":parent,"color":"#010203","uniform":true})).unwrap();
    assert_eq!(color(&s), Rgb(1, 2, 3));
    s.execute("appearance.identification_color", &json!({"component":parent})).unwrap();
    assert_eq!(color(&s), Rgb(170, 187, 204));
    let before = s.doc.to_json();
    for invalid in [
        json!({}),
        json!({"body":"Missing"}),
        json!({"feature":99999}),
        json!({"component":99999}),
        json!({"body":"Plate","component":child}),
        json!({"body":"Plate","color":[256,0,0]}),
        json!({"body":"Plate","uniform":true}),
    ] {
        assert!(s.execute("appearance.identification_color", &invalid).is_err(), "{invalid}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// What the marks show on body `name`, by the feature that made each face: every colour with how
/// many faces have it, `None` where nobody marked them. The picture draws the same.
fn marked_faces(s: &mut Session, name: &str) -> std::collections::BTreeMap<u64, std::collections::BTreeMap<Option<[u8; 3]>, usize>> {
    s.selection.clear();
    s.execute("inspect.colored_components", &json!({"enabled": true})).unwrap();
    let state = s.world_state().unwrap();
    let at = state.bodies.iter().position(|b| b.name == name).unwrap_or_else(|| panic!("no body {name}"));
    let body = &state.bodies[at];
    let marks = s.doc.identification_marks(body);
    let view = scene(s, &Camera::default()).unwrap();
    let drawn = &view.meshes[at];
    let mut out = std::collections::BTreeMap::<_, std::collections::BTreeMap<_, _>>::new();
    for (face, face_name) in solidcraft_doc::naming::face_names(body).iter().enumerate() {
        let color = marks.faces.iter().find(|(f, _)| *f == face).map(|(_, c)| *c).or(marks.body.map(|tint| tint.color));
        let shown = drawn.face_colors.iter().find(|(f, _, _)| *f as usize == face).map_or(drawn.color, |(_, c, _)| *c);
        if let Some([r, g, b]) = color {
            assert_eq!(shown, Rgb(r, g, b), "{face_name}");
        }
        let maker = solidcraft_doc::persistent_name::made_by(face_name).unwrap();
        *out.entry(maker).or_default().entry(color).or_insert(0) += 1;
    }
    out
}

/// #45740: the plate, tool and control body of the report, by their features and body names.
fn plate_tool_and_control(s: &mut Session) -> [u64; 3] {
    let mut made = |name: &str, corner: [i32; 3], size: [i32; 3]| {
        let block = json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "body_name": name});
        s.execute("solid.box", &block).unwrap()["feature"].as_u64().unwrap()
    };
    [made("Plate", [0, 0, 0], [40, 30, 10]), made("Tool", [10, 10, 5], [12, 10, 10]), made("Control", [70, 0, 0], [10, 10, 10])]
}

const MARK: [u8; 3] = [224, 32, 64];

#[test]
fn a_marked_body_s_faces_keep_its_colour_through_a_combine_and_what_follows() {
    for operation in ["join", "cut", "intersect"] {
        for (target, tool) in [("Plate", "Tool"), ("Tool", "Plate")] {
            let mut s = Session::default();
            let [plate_feature, tool_feature, _] = plate_tool_and_control(&mut s);
            let red = |faces: usize| std::collections::BTreeMap::from([(Some(MARK), faces)]);
            s.execute("appearance.identification_color", &json!({"body": "Tool", "color": "#E02040"})).unwrap();
            let joined = s.execute("solid.combine", &json!({"operation": operation, "target": target, "tools": [tool]})).unwrap();
            let combine = joined["feature"].as_u64().unwrap();
            let faces = marked_faces(&mut s, target);
            assert_eq!(faces[&tool_feature], red(5), "{operation} into {target}");
            assert!(faces[&plate_feature].keys().all(Option::is_none), "{faces:?}");
            assert!(s.doc.identification_marks(s.world_state().unwrap().body("Control").unwrap()).is_empty());

            // Undo and redo, a rename of the result, and another size of the tool.
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(marked_faces(&mut s, "Tool")[&tool_feature], red(6));
            s.execute("edit.redo", &json!({})).unwrap();
            assert_eq!(marked_faces(&mut s, target), faces);
            s.execute("body.rename", &json!({"body": target, "name": "Part"})).unwrap();
            assert_eq!(marked_faces(&mut s, "Part"), faces);
            s.execute("timeline.edit", &json!({"feature": tool_feature, "set": {"height": "12 mm"}})).unwrap();
            assert_eq!(marked_faces(&mut s, "Part"), faces);

            // Saved with its model and opened again, then changed.
            let path = std::env::temp_dir().join(format!("solidcraft-marks-{}-{operation}-{target}.solidcraft", std::process::id()));
            s.execute("file.save", &json!({"path": path})).unwrap();
            let mut open = Session::default();
            open.execute("doc.open", &json!({"path": path})).unwrap();
            let _ = std::fs::remove_file(&path);
            assert_eq!(marked_faces(&mut open, "Part"), faces);
            open.execute("timeline.edit", &json!({"feature": tool_feature, "set": {"height": "14 mm"}})).unwrap();
            assert_eq!(marked_faces(&mut open, "Part"), faces);

            // A mark on the result covers all of it; without it the tool's shows again, and goes with
            // the Combine only.
            open.execute("appearance.identification_color", &json!({"body": "Part", "color": "#0060C0"})).unwrap();
            let all = marked_faces(&mut open, "Part");
            assert!(all.values().all(|colors| colors.keys().eq([&Some([0, 0x60, 0xC0])])), "{all:?}");
            open.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(marked_faces(&mut open, "Part"), faces);
            open.execute("timeline.delete", &json!({"feature": combine})).unwrap();
            let bodies: Vec<String> = open.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
            assert_eq!(bodies.len(), 3, "{bodies:?}");
        }
    }
}

#[test]
fn a_combine_s_colour_goes_to_its_tool_s_faces_or_says_why_not() {
    let mut s = Session::default();
    let [plate, tool, _] = plate_tool_and_control(&mut s);
    let combine = s.execute("solid.combine", &json!({"operation": "cut", "target": "Plate", "tools": ["Tool"]})).unwrap();
    let combine = combine["feature"].as_u64().unwrap();
    s.execute("appearance.identification_color", &json!({"feature": combine, "color": "#E02040"})).unwrap();
    let faces = marked_faces(&mut s, "Plate");
    assert_eq!(faces[&tool], [(Some(MARK), 5)].into());
    assert!(faces[&plate].keys().all(Option::is_none));
    s.execute("appearance.identification_color", &json!({"feature": combine})).unwrap();
    assert!(marked_faces(&mut s, "Plate").values().all(|colors| colors.keys().all(Option::is_none)));

    // A tool wholly inside the plate it is joined to leaves no face, a suppressed Combine none either.
    s.execute("timeline.edit", &json!({"feature": combine, "set": {"operation": "join"}})).unwrap();
    s.execute("timeline.edit", &json!({"feature": tool, "set": {"corner": [10, 10, 2], "height": "5 mm"}})).unwrap();
    let before = s.doc.to_json();
    let why = |s: &mut Session| {
        let error = s.execute("appearance.identification_color", &json!({"feature": combine, "color": "#E02040"})).unwrap_err().to_string();
        assert!(s.doc.identification.features.is_empty());
        error
    };
    assert!(why(&mut s).contains("no face of the result comes from a tool"));
    assert_eq!(s.doc.to_json(), before);
    s.execute("timeline.suppress", &json!({"feature": combine})).unwrap();
    assert!(why(&mut s).contains("not in the model now"));
    s.execute("appearance.identification_color", &json!({"feature": combine})).unwrap();
}

#[test]
fn pattern_copies_and_their_own_marks_come_and_go() {
    let mut s = Session::default();
    let [plate, tool, _] = plate_tool_and_control(&mut s);
    s.execute("appearance.identification_color", &json!({"body": "Tool", "color": "#E02040"})).unwrap();
    s.execute("solid.combine", &json!({"operation": "join", "target": "Plate", "tools": ["Tool"]})).unwrap();
    let row = json!({"bodies": ["Plate"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 50});
    let row = s.execute("solid.pattern.rectangular", &row).unwrap()["feature"].as_u64().unwrap();
    let copy = s.world_state().unwrap().bodies.iter().find(|b| b.feature == row).unwrap().name.clone();
    let seed = marked_faces(&mut s, "Plate");
    assert_eq!(seed[&tool], [(Some(MARK), 5)].into());
    assert_eq!(marked_faces(&mut s, &copy), seed);
    // Of its own: the whole copy, the seed as it was; cleared, the tool's faces are red again.
    s.execute("appearance.identification_color", &json!({"body": copy, "color": "#0060C0"})).unwrap();
    assert!(marked_faces(&mut s, &copy).values().all(|colors| colors.keys().eq([&Some([0, 0x60, 0xC0])])));
    assert_eq!(marked_faces(&mut s, "Plate"), seed);
    s.execute("appearance.identification_color", &json!({"body": copy})).unwrap();
    assert_eq!(marked_faces(&mut s, &copy), seed);
    // By the plate's feature, through another count and size.
    s.execute("appearance.identification_color", &json!({"feature": plate, "color": "#00A040"})).unwrap();
    s.execute("timeline.edit", &json!({"feature": row, "set": {"pattern": {"count1": 3}}})).unwrap();
    s.execute("timeline.edit", &json!({"feature": plate, "set": {"length": "44 mm"}})).unwrap();
    let copies: Vec<String> = s.world_state().unwrap().bodies.iter().filter(|b| b.feature == row).map(|b| b.name.clone()).collect();
    assert_eq!(copies.len(), 2);
    for name in copies.iter().map(String::as_str).chain(["Plate"]) {
        let faces = marked_faces(&mut s, name);
        assert_eq!(faces[&plate], [(Some([0, 0xA0, 0x40]), 6)].into(), "{name}");
        assert_eq!(faces[&tool], [(Some(MARK), 5)].into(), "{name}");
    }
}

#[test]
fn a_tool_renamed_after_its_combine_still_gives_its_faces_its_colour() {
    for (keep_tools, by_feature) in [(false, false), (true, false), (true, true)] {
        let mut s = Session::default();
        let [_, tool, _] = plate_tool_and_control(&mut s);
        let mut join = json!({"operation": "join", "target": "Plate", "keep_tools": keep_tools});
        if by_feature {
            join["tool_features"] = json!([tool]);
        } else {
            join["tools"] = json!(["Tool"]);
        }
        s.execute("solid.combine", &join).unwrap();
        if !keep_tools {
            s.execute("timeline.rollback", &json!({"position": 2})).unwrap();
        }
        s.execute("body.rename", &json!({"body": "Tool", "name": "Pin"})).unwrap();
        s.execute("appearance.identification_color", &json!({"body": "Pin", "color": "#E02040"})).unwrap();
        s.execute("timeline.rollback", &json!({"position": "end"})).unwrap();
        assert_eq!(marked_faces(&mut s, "Plate")[&tool], [(Some(MARK), 5)].into(), "tools kept: {keep_tools}, by feature: {by_feature}");
    }
}

#[test]
fn a_cloned_component_s_marks_reach_as_far_as_the_original_s() {
    let mut s = Session::default();
    let part = s.execute("component.create", &json!({"name": "Part", "activate": true})).unwrap()["component"].as_u64().unwrap();
    let [plate, tool, _] = plate_tool_and_control(&mut s);
    s.execute("appearance.identification_color", &json!({"body": "Plate", "color": "#E02040"})).unwrap();
    s.execute("solid.combine", &json!({"operation": "join", "target": "Plate", "tools": ["Tool"]})).unwrap();
    let faces = marked_faces(&mut s, "Plate");
    assert_eq!(faces[&plate], [(Some(MARK), 6)].into());
    assert_eq!(faces[&tool], [(None, 5)].into());
    let before: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    s.execute("component.paste_new", &json!({"component": part})).unwrap();
    let state = s.world_state().unwrap();
    let copy = state.bodies.iter().find(|b| !before.contains(&b.name) && b.body.face_count() == 11).unwrap().name.clone();
    let counts = |faces: std::collections::BTreeMap<u64, _>| faces.into_values().collect::<Vec<_>>();
    assert_eq!(counts(marked_faces(&mut s, &copy)), counts(faces));
}

/// #45740: a history pasted whole has the looks of its original: the tools its mark covers, and not
/// those it leaves out.
#[test]
fn a_pasted_history_keeps_the_reach_of_its_mark() {
    for covered in [true, false] {
        for gone in [false, true] {
            let mut s = Session::default();
            let [plate, tool, _] = plate_tool_and_control(&mut s);
            let mark = json!({"body": "Plate", "color": "#E02040"});
            let join = json!({"operation": "join", "target": "Plate", "tools": ["Tool"]});
            if !covered {
                s.execute("appearance.identification_color", &mark).unwrap();
            }
            let combine = s.execute("solid.combine", &join).unwrap()["feature"].as_u64().unwrap();
            if covered {
                s.execute("appearance.identification_color", &mark).unwrap();
            }
            let faces = marked_faces(&mut s, "Plate");
            assert_eq!(faces[&tool], [(covered.then_some(MARK), 5)].into());
            s.execute("timeline.copy", &json!({"features": [plate, tool, combine]})).unwrap();
            if gone {
                // The originals are deleted before the paste.
                s.execute("timeline.delete", &json!({"features": [plate, tool, combine]})).unwrap();
            }
            let before: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
            s.execute("timeline.paste", &json!({"translate": [0, 80, 0]})).unwrap();
            let copy = s.world_state().unwrap().bodies.iter().find(|b| !before.contains(&b.name)).unwrap().name.clone();
            let pasted: Vec<_> = marked_faces(&mut s, &copy).into_values().collect();
            assert_eq!(pasted, faces.into_values().collect::<Vec<_>>(), "covered {covered}, originals deleted {gone}");
        }
    }
}

/// #45740: a component's own colour (Component Color, all an older design has) is a mark like any
/// other: what has none keeps its own look beside it.
#[test]
fn a_component_s_own_colour_alone_leaves_the_rest_its_look() {
    let mut s = Session::default();
    stock_with_two_pockets(&mut s);
    s.execute("component.create", &json!({"name":"Other","activate":true})).unwrap();
    let other = s.doc.components.last().unwrap().id;
    s.execute("solid.box", &json!({"corner":[200,0,0],"length":5,"width":5,"height":5,"operation":"new_body"})).unwrap();
    s.execute("component.activate", &json!({"component":0})).unwrap();
    let own = drawn_looks(&s);
    s.execute("component.set_color", &json!({"component":other,"color":[224,32,64]})).unwrap();
    assert!(s.doc.identification.is_empty(), "no other mark in the design");
    let mut open = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut open] {
        s.execute("inspect.colored_components", &json!({"enabled":true})).unwrap();
        let shown = drawn_looks(s);
        assert!(s.shows_marks_only());
        assert_eq!(shown.len(), own.len());
        assert_eq!(shown[..own.len() - 1], own[..own.len() - 1], "the unmarked bodies");
        assert_eq!(component_color(s, other), Some(MARK));
        s.execute("component.set_color", &json!({"component":other})).unwrap();
        assert!(!s.shows_marks_only(), "without a mark the automatic colours");
    }
}

#[test]
fn a_pattern_of_a_tool_and_its_combine_keeps_the_tool_s_colour_until_it_has_its_own() {
    let mut s = Session::default();
    let [plate, tool, _] = plate_tool_and_control(&mut s);
    s.execute("timeline.edit", &json!({"feature": plate, "set": {"length": "80 mm"}})).unwrap();
    s.execute("appearance.identification_color", &json!({"body": "Tool", "color": "#E02040"})).unwrap();
    let cut = s.execute("solid.combine", &json!({"operation": "cut", "target": "Plate", "tools": ["Tool"]})).unwrap();
    let row = json!({"features": [tool, cut["feature"]], "dir1": [1, 0, 0], "count1": 2, "spacing1": 25});
    let row = s.execute("solid.pattern.rectangular", &row).unwrap()["feature"].as_u64().unwrap();
    let count = |s: &mut Session, color: [u8; 3]| {
        let faces = marked_faces(s, "Plate");
        assert!(faces[&plate].keys().all(Option::is_none), "{faces:?}");
        faces.values().filter_map(|colors| colors.get(&Some(color))).sum::<usize>()
    };
    assert_eq!(count(&mut s, MARK), 10);
    let blue = [0, 0x60, 0xC0];
    s.execute("appearance.identification_color", &json!({"feature": row, "color": "#0060C0"})).unwrap();
    assert_eq!((count(&mut s, MARK), count(&mut s, blue)), (5, 5));
    s.execute("appearance.identification_color", &json!({"feature": row})).unwrap();
    assert_eq!((count(&mut s, MARK), count(&mut s, blue)), (10, 0));
    s.execute("timeline.edit", &json!({"feature": tool, "set": {"width": "8 mm"}})).unwrap();
    assert_eq!(count(&mut s, MARK), 10);
    s.execute("appearance.identification_color", &json!({"body": "Tool"})).unwrap_err();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(count(&mut s, MARK), 10);
}

/// A steel stock with two pockets in it, and a see-through blue body with one red face beside it.
/// Returns the pockets' features.
fn stock_with_two_pockets(s: &mut Session) -> [u64; 2] {
    s.execute("solid.box", &json!({"length":60,"width":30,"height":10,"body_name":"Stock"})).unwrap();
    let metal = json!({"metallic":1.0,"roughness":0.3,"dielectric_ior":1.5});
    s.execute("appearance.assign", &json!({"bodies":["Stock"],"color":"#8a8f98","pbr":metal})).unwrap();
    let pockets = [15, 45].map(|x| {
        s.execute("solid.hole", &json!({"position":[x,15,10],"diameter":16,"depth":3})).unwrap();
        s.doc.features.last().unwrap().id
    });
    s.execute("solid.box", &json!({"corner":[80,0,0],"length":20,"width":30,"height":10,"operation":"new_body","body_name":"Guard"})).unwrap();
    s.execute("appearance.assign", &json!({"bodies":["Guard"],"color":"#1f4fd8","opacity":0.4})).unwrap();
    s.execute("appearance.assign", &json!({"faces":[[90,15,10]],"color":"#cc2222"})).unwrap();
    s.selection.clear();
    pockets
}

/// What a picture draws of each body: its colour, opacity, finish and the faces of their own look.
fn drawn_looks(s: &Session) -> Vec<String> {
    let looks = |m: &SceneMesh| format!("{:?} {} {:?} {:?}", m.color, m.opacity, m.finish, m.face_colors);
    scene(s, &Camera::default()).unwrap().meshes.iter().map(looks).collect()
}

/// #45740: what has no identification colour keeps its own colour, face colours, finish and
/// transparency; the automatic component colours come back by choice.
#[test]
fn unmarked_geometry_keeps_its_own_look_beside_identification_colors() {
    let mut s = Session::default();
    let pockets = stock_with_two_pockets(&mut s);
    let own = drawn_looks(&s);
    s.execute("inspect.colored_components", &json!({"enabled":true})).unwrap();
    let palette = drawn_looks(&s);
    assert_ne!(palette, own, "without an identification colour every component has its automatic one");
    s.execute("inspect.colored_components", &json!({"enabled":false})).unwrap();

    s.execute("appearance.identification_color", &json!({"features":pockets,"color":"#ff0000"})).unwrap();
    let marked = scene(&s, &Camera::default()).unwrap();
    let stock = &marked.meshes[0];
    assert_eq!(stock.color, Rgb(138, 143, 152));
    assert!(stock.finish.is_some(), "the metal of the unmarked faces");
    assert_eq!(stock.face_colors.len(), 4, "floor and wall of both pockets");
    assert!(stock.face_colors.iter().all(|(_, c, finish)| *c == Rgb(255, 0, 0) && finish.is_none()));
    assert_eq!(drawn_looks(&s)[1], own[1], "the unmarked body as it is without Component Colors");

    // A marked body is covered whole, its own face colours included.
    s.execute("appearance.identification_color", &json!({"body":"Guard","color":"#00ff00"})).unwrap();
    let guard = &scene(&s, &Camera::default()).unwrap().meshes[1];
    assert_eq!((guard.color, guard.face_colors.len(), guard.finish.is_none()), (Rgb(0, 255, 0), 0, true));
    s.execute("edit.undo", &json!({})).unwrap();

    // The choice alone neither turns the colours off nor on.
    let reply = s.execute("inspect.colored_components", &json!({"keep_original":false})).unwrap();
    assert_eq!((&reply["enabled"], &reply["keep_original"]), (&json!(true), &json!(false)));
    let everything = drawn_looks(&s);
    assert_eq!(everything[1], palette[1]);
    assert_ne!(everything[0], palette[0], "the pockets stay marked");
    s.execute("inspect.colored_components", &json!({"clear":true})).unwrap();
    assert_eq!(drawn_looks(&s), own);
    s.execute("inspect.colored_components", &json!({"keep_original":true})).unwrap();
    assert!(s.colored_components.is_none());

    // Undoing the last mark leaves the view as it was, not in the automatic colours.
    s.execute("inspect.colored_components", &json!({"enabled":true})).unwrap();
    s.execute("appearance.identification_color", &json!({"features":pockets})).unwrap();
    s.execute("appearance.identification_color", &json!({"features":pockets,"color":"#ff0000"})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc.identification.is_empty() && s.colored_components.is_some());
    assert_eq!(drawn_looks(&s), own);
    assert!(s.execute("inspect.colored_components", &json!({"keep_original":1})).is_err());
    assert!(s.execute("inspect.colored_components", &json!({"clear":true,"enabled":true})).is_err());
}

/// #45755: a picture draws a face as see-through as its own look, as the window does, marked or not.
#[test]
fn a_picture_keeps_a_faces_own_opacity_with_and_without_a_mark() {
    let mut s = Session::default();
    let [pocket, _] = stock_with_two_pockets(&mut s);
    s.execute("appearance.assign", &json!({"faces":[[15,15,7]],"color":"#00ff00","opacity":0.25})).unwrap();
    s.selection.clear();
    // Of each body, the faces in a look of their own with their colour and alpha, in percent.
    let drawn = |s: &Session| {
        let scene = scene(s, &Camera::default()).unwrap();
        let state = s.world_state().unwrap();
        let bodies = state.bodies.iter().zip(&scene.meshes).map(|(body, mesh)| {
            let percent = |alpha: f64| (alpha * 100.0).round() as i32;
            let mut faces: Vec<_> = mesh.face_colors.iter().map(|(f, c, _)| (percent(mesh.face_alpha(Some(*f))), (c.0, c.1, c.2))).collect();
            faces.sort_unstable();
            let marks = crate::view::component_colors(s, &s.doc, body).filter(|own| own.body.is_none()).map(|own| own.faces);
            if mesh.color != Rgb(0, 0, 255) {
                let mut window: Vec<_> = crate::view::marked_face_looks(&s.doc, body, &marks.unwrap_or_default())
                    .into_iter()
                    .map(|(_, look)| (percent(look.opacity), (look.color[0], look.color[1], look.color[2])))
                    .collect();
                window.sort_unstable();
                assert_eq!(faces, window, "the picture as the window");
            }
            (percent(mesh.alpha()), faces)
        });
        bodies.collect::<Vec<_>>()
    };
    let (red, green) = ((255, 0, 0), (0, 255, 0));
    let guard = (40, vec![(100, (204, 34, 34))]);
    assert_eq!(drawn(&s), [(100, vec![(25, green)]), guard.clone()]);
    s.execute("appearance.identification_color", &json!({"feature":pocket,"color":"#ff0000"})).unwrap();
    assert!(s.shows_marks_only());
    assert_eq!(drawn(&s), [(100, vec![(25, red), (100, red)]), guard]);
    // A marked body is drawn in one colour at its own opacity.
    s.execute("appearance.identification_color", &json!({"body":"Stock","color":"#0000ff"})).unwrap();
    assert_eq!(drawn(&s)[0], (100, vec![(100, red), (100, red)]));
}

/// #45740: one call marks features, bodies and components together, in one undo step, or nothing.
#[test]
fn one_identification_color_reaches_mixed_targets_in_one_undo_step() {
    let mut s = Session::default();
    let pockets = stock_with_two_pockets(&mut s);
    let part = s.execute("component.create", &json!({"name":"Part"})).unwrap()["component"].as_u64().unwrap();
    s.execute("appearance.identification_color", &json!({"feature":pockets[1],"color":"#0000ff"})).unwrap();
    let (before, undo) = (s.doc.to_json(), s.undo.len());
    let targets = json!({"features":pockets,"bodies":["Stock","Guard"],"components":[part,0]});
    let with = |mut p: serde_json::Value, key: &str, value: serde_json::Value| {
        p[key] = value;
        p
    };
    let red = with(targets.clone(), "color", json!("#ff0000"));
    let reply = s.execute("appearance.identification_color", &red).unwrap();
    assert_eq!(reply, json!({"color":[255,0,0],"uniform":false,"enabled":true}));
    let tint = Some(solidcraft_doc::component_color::Tint { color: [255, 0, 0], uniform: false });
    let marks = |s: &Session| {
        let doc = &s.doc;
        let features = pockets.map(|id| doc.identification_feature(id));
        [
            features[0],
            features[1],
            doc.identification_body("Stock"),
            doc.identification_body("Guard"),
            doc.identification_component(part),
            doc.identification_component(0),
        ]
    };
    assert_eq!(marks(&s), [tint; 6]);
    assert_eq!(s.undo.len(), undo + 1);
    let saved = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(marks(&saved), [tint; 6]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.to_json(), before, "the second pocket is blue again");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(marks(&s), [tint; 6]);
    s.execute("appearance.identification_color", &targets).unwrap();
    assert_eq!(marks(&s), [None; 6]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(marks(&s), [tint; 6]);

    let (before, undo) = (s.doc.to_json(), s.undo.len());
    let blue = |p: serde_json::Value| with(p, "color", json!("#0000ff"));
    for invalid in [
        blue(json!({"features":[pockets[0],99999]})),
        blue(json!({"features":pockets,"bodies":["Stock","Missing"]})),
        blue(json!({"bodies":["Stock"],"components":[part,99999]})),
        blue(json!({"body":"Stock","features":pockets})),
        blue(json!({"bodies":[],"features":[]})),
        with(blue(json!({"features":pockets,"bodies":["Stock"]})), "uniform", json!(true)),
        json!({"bodies":["Stock"],"uniform":true}),
    ] {
        assert!(s.execute("appearance.identification_color", &invalid).is_err(), "{invalid}");
        assert_eq!((s.doc.to_json(), s.undo.len()), (before.clone(), undo), "{invalid}");
    }
}

/// #45740: Component Colors is among the effects the view names, with the call that ends it.
#[test]
fn component_colors_is_a_persistent_effect_that_ends_by_its_own_command() {
    use crate::status_items::{StatusId, StatusSetting};
    let mut s = Session::default();
    let pockets = stock_with_two_pockets(&mut s);
    let shown = |s: &Session| s.status_items().into_iter().find(|item| item.id == StatusId::ComponentColors);
    assert_eq!(shown(&s), None);
    s.execute("inspect.colored_components", &json!({})).unwrap();
    assert_eq!(shown(&s).unwrap().setting, StatusSetting::ComponentColors { marks_only: false, keep_original: true });
    s.execute("appearance.identification_color", &json!({"features":pockets,"color":"#ff0000"})).unwrap();
    let effect = shown(&s).unwrap();
    assert_eq!(effect.setting, StatusSetting::ComponentColors { marks_only: true, keep_original: true });
    assert_eq!(s.newest_status_item(&[StatusId::ComponentColors]), Some(effect.clone()));
    // Another view of the design keeps its own.
    let view = s.inspect();
    s.execute(&effect.clear.command, &serde_json::to_value(&effect.clear.params).unwrap()).unwrap();
    assert_eq!(shown(&s), None);
    assert!(!s.doc.identification.is_empty(), "the marks stay in the design");
    s.set_inspect(view);
    assert_eq!(shown(&s), Some(effect));
}
