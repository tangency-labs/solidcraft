//! Drive a renderer's read-only ProductScene from existing CAD animation tools.
//! Run with: cargo run -p solidcraft-engine --example penumbra_animation_poses
use serde_json::{Value, json};
use solidcraft_engine::{EngineError, Result, Session, product_scene};
use std::cell::Cell;
use std::sync::Arc;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params)
        .unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn rail() -> Session {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component":"root"}));
        run(&mut s, "component.create", json!({"name":name}));
        run(
            &mut s,
            "solid.box",
            json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"body_name":name}),
        );
    }
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(
        &mut s,
        "occurrence.ground",
        json!({"occurrence":"A","grounded":true}),
    );
    run(
        &mut s,
        "joint.create",
        json!({"type":"slider","a":{"face":[10,5,5]},"b":{"face":[20,5,5]},"name":"Rail"}),
    );
    run(&mut s, "joint.drive", json!({"joint":"Rail","value":10}));
    s
}

fn right_edge(s: &Session) -> Result<f64> {
    Ok(product_scene::extract(s)?.bounds.max.x)
}

fn camera_samples(s: &mut Session) {
    use solidcraft_viewport::Camera;
    run(
        s,
        "render.settings.set",
        json!({
            "name": "Studio tracked",
            "set": {"camera": {"target": [0., 0., 0.], "yaw": 0.6, "pitch": 0.4,
                               "distance": 80., "fov": 0.6, "up": "z"}}
        }),
    );
    let name = json!({"name":"Studio tracked"});
    let fetched = run(s, "render.settings.get", name.clone());
    let base: Camera = serde_json::from_value(fetched["setup"]["camera"].clone()).unwrap();
    let keys = json!([
        {"at": 0.0, "target": [0.0, 0.0, 0.0], "yaw": 0.0, "distance": 100.0, "easing": "ease_in"},
        {"at": 0.5, "target": [8.0, 0.0, 0.0], "yaw": 8.0, "distance": 200.0, "easing": "step"},
        {"at": 1.0, "target": [20.0, 0.0, 0.0], "yaw": 16.0}
    ]);
    let frames = Session::sample_animation_cameras(base, Some(&keys), 5, 0..5).unwrap();
    assert_eq!(
        frames.iter().map(|x| x.yaw).collect::<Vec<_>>(),
        [0., 2., 8., 8., 16.]
    );
    assert_eq!(
        frames.iter().map(|x| x.target.x).collect::<Vec<_>>(),
        [0., 2., 8., 8., 20.]
    );
    assert_eq!(
        frames.iter().map(|x| x.distance).collect::<Vec<_>>(),
        [100., 125., 200., 200., 80.]
    );
    let signature = |c: &Camera| (c.target.x, c.target.y, c.yaw, c.distance, c.fov);
    let sought = Session::sample_animation_cameras(base, Some(&keys), 5, 3..4).unwrap();
    assert_eq!(signature(&sought[0]), signature(&frames[3]));

    // The camera and sparse CAD frame both resolve the range [3,4) on the
    // same grid while preserving the explicit authoring base camera.
    let mut seen = Vec::new();
    s.visit_animation_poses(
        &json!({}),
        5,
        3..4,
        || false,
        |i, staged| {
            seen.push((i, right_edge(staged)?, sought[i - 3].yaw));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(seen, [(3, 30.0, 8.0)]);
    let delivery = Session::sample_animation_cameras(base, Some(&keys), 1441, 0..1440).unwrap();
    assert_eq!(delivery.len(), 1440);
    assert_eq!(delivery[1439].yaw, 8.0); // Last step is an implicit seam, not an extra displayed frame.
    assert_eq!(
        signature(&Session::sample_animation_cameras(base, None, 2, 0..1).unwrap()[0]),
        signature(&base)
    );

    assert_eq!(fetched, run(s, "render.settings.get", name));
    assert!(
        Session::sample_animation_cameras(base, Some(&json!([{"at":0},{"at":0}])), 5, 0..5)
            .is_err()
    );
    assert!(
        Session::sample_animation_cameras(
            base,
            Some(&json!([{"at":0,"target":[0,1]},{"at":1}])),
            5,
            0..5
        )
        .is_err()
    );
    assert!(Session::sample_animation_cameras(base, Some(&keys), 5, 4..6).is_err());
    assert!(
        Session::sample_animation_cameras(
            Camera {
                distance: f64::NAN,
                ..base
            },
            None,
            5,
            0..5
        )
        .is_err()
    );
    println!(
        "native camera evidence: saved Render Workspace camera, deterministic camera/CAD seek, unwrapped yaw, eased and step intervals, strict validation, 1440 half-open frames"
    );
}

fn light_samples() {
    use solidcraft_render::job::{
        AreaLight, AreaLights, PunctualLightOptions, PunctualLights, SpotConeOptions,
    };
    let spot = PunctualLightOptions {
        position_mm: [0.0, 0.0, 10.0],
        color: [0.5, 0.25, 1.0],
        intensity: 4.0,
        reference_distance_mm: 100.0,
        minimum_distance_mm: 2.0,
        cone: Some(SpotConeOptions {
            emitted_axis: [0.0, 0.0, -1.0],
            inner_half_angle_radians: 0.1,
            outer_half_angle_radians: 0.5,
        }),
    };
    let point = PunctualLightOptions {
        cone: None,
        intensity: 1.0,
        ..spot
    };
    let rect = AreaLight {
        center: [0.0, 2.0, 4.0],
        u: [1.0, 0.0, 0.0],
        v: [0.0, 2.0, 0.0],
        radiance: [4.0, 5.0, 6.0],
    };
    let rig = PunctualLights::new(&[spot, point]).unwrap();
    let area = AreaLights::new(&[rect]).unwrap();
    let tracks = json!([
        {"kind":"punctual", "slot":0, "keys":[{"at":0, "easing":"ease_in"},
            {"at":1, "position_mm":[16,0,10], "output":[0,0,0]}]},
        {"kind":"area", "slot":0, "keys":[{"at":0.25, "easing":"step"},
            {"at":0.75, "position_mm":[0,10,4], "output":[1,2,3]}]},
    ]);
    let run = |t: &Value, n, r| Session::sample_animation_lights(rig, area, t, n, r);
    let frames = run(&tracks, 5, 0..5).unwrap();
    assert_eq!(frames[0], (rig, area));
    assert_eq!(
        frames[1].0.iter().next().unwrap().position_mm,
        [1.0, 0.0, 10.0]
    );
    assert_eq!(frames[2].1.iter().next(), Some(&rect));
    assert_eq!(frames[3].1.iter().next().unwrap().radiance, [1.0, 2.0, 3.0]);
    assert_eq!(frames[4].1.iter().next().unwrap().center, [0.0, 10.0, 4.0]);
    assert_eq!(frames[4].1.iter().next().unwrap().v, rect.v);
    for (i, (p, _)) in frames.iter().enumerate() {
        let actual = p.iter().next().unwrap();
        assert_eq!(actual.cone, spot.cone);
        assert_eq!(actual.reference_distance_mm, spot.reference_distance_mm);
        assert_eq!(
            actual.color.map(|c| c * actual.intensity),
            [2.0, 1.0, 4.0].map(|c| c * (1.0 - (i as f64 / 4.0).powi(2)))
        );
        assert_eq!(p.iter().nth(1), Some(&point));
    }
    assert_eq!(run(&tracks, 5, 2..4).unwrap(), frames[2..4]);
    assert_eq!(run(&json!([]), 5, 2..3).unwrap(), vec![(rig, area)]);
    assert_eq!(run(&tracks, 1441, 0..1440).unwrap().len(), 1440);
    assert!(run(&tracks, 3602, 0..2).is_err());
    assert!(run(&tracks, 5, 3..6).is_err());
    for invalid in [
        json!([tracks[0].clone(), tracks[0].clone()]),
        json!([{"kind":"punctual","slot":2,"keys":[{"at":0}]}]),
        json!([{"kind":"area","slot":0,"keys":[{"at":0.5},{"at":0.5}]}]),
        json!([{"kind":"area","slot":0,"keys":[{"at":0,"easing":"bogus"}]}]),
        json!([{"kind":"punctual","slot":0,"keys":[{"at":0,"output":[65,0,0]}]}]),
        json!([{"kind":"punctual","slot":0,"keys":[{"at":0,"position_mm":[0,0,1e10]}]}]),
        json!([{"kind":"area","slot":0,"keys":[{"at":0,"output":[-1,2,3]}]}]),
        json!([{"kind":"area","slot":0,"keys":[{"at":0,"orientation":[0,1,1]}]}]),
        json!([{"kind":"area","slot":0,"keys":vec![json!({"at":0});257]}]),
    ] {
        assert!(run(&invalid, 5, 0..1).is_err(), "{invalid}");
    }
    println!(
        "native light evidence: point/spot and area snapshots, easing and dwell, RGB energy, immutable untargeted lights, exact seek and 1440 half-open frames, nine invalid track refusals"
    );
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut s = rail();
    camera_samples(&mut s);
    light_samples();
    run(&mut s, "contact.create", json!({"occurrences":["A","B"]}));
    let study = run(
        &mut s,
        "motion.study",
        json!({"name":"Push","steps":12,"keys":[{"joint":"Rail","points":[[0,10],[12,-5]]}]}),
    );
    let view = run(
        &mut s,
        "explode.create",
        json!({"name":"Apart","moves":[{"occurrence":"B","translate":[30,0,0]}]}),
    );
    let baseline = s.doc.clone();
    let baseline_wire = s.doc.to_json();
    let at = |s: &Session| right_edge(s).unwrap();
    assert!((at(&s) - 30.0).abs() < 1e-8);
    let read = |s: &Session, selection: &Value, n, frames| {
        let mut edges = Vec::new();
        let stop = s
            .visit_animation_poses(
                selection,
                n,
                frames,
                || false,
                |i, staged| {
                    edges.push((i, right_edge(staged)?));
                    Ok(())
                },
            )
            .unwrap();
        (edges, stop)
    };

    let drive = json!({"joint":"Rail","from":10,"to":-5});
    let (moving, stop) = read(&s, &drive, 5, 0..5);
    assert_eq!(moving.len(), 5);
    assert!((moving[0].1 - 30.0).abs() < 1e-8);
    assert!((moving[4].1 - 20.0).abs() < 2e-3);
    assert!(stop.as_ref().unwrap()["stopped_by_contact"].is_object());
    let (replayed, replayed_stop) = read(&s, &drive, 5, 4..5);
    assert_eq!(replayed, moving[4..]);
    assert_eq!(stop, replayed_stop);
    let (studied, studied_stop) = read(&s, &json!({"study":study["study"]}), 5, 0..5);
    assert_eq!(studied, moving);
    assert_eq!(studied_stop, stop);

    let (apart, absent_stop) = read(&s, &json!({"view":view["view"],"back":true}), 5, 0..5);
    assert!(absent_stop.is_none());
    assert_eq!(
        apart
            .iter()
            .map(|(_, x)| x.round() as i32)
            .collect::<Vec<_>>(),
        [30, 45, 60, 45, 30]
    );
    run(&mut s, "explode.show", json!({"view":"Apart"}));
    assert!((at(&s) - apart[2].1).abs() < 1e-8);
    let view_only = json!({"view":view["view"]});
    let (open_only, _) = read(&s, &view_only, 48, 47..48);
    let (wrong_extra_seam, _) = read(&s, &view_only, 49, 47..48);
    assert_eq!(open_only, [(47, apart[2].1)]);
    assert!(wrong_extra_seam[0].1 < open_only[0].1);

    let (still, _) = read(&s, &json!({}), 1441, 1439..1440);
    assert_eq!(still, [(1439, 30.0)]);
    assert!((at(&s) - 60.0).abs() < 1e-8); // Existing UI pose stays visible.

    let samples = Cell::new(0);
    let mut received = 0;
    let err = s
        .visit_animation_poses(
            &drive,
            5,
            0..5,
            || {
                samples.set(samples.get() + 1);
                samples.get() == 3
            },
            |_, _| {
                received += 1;
                Ok(())
            },
        )
        .unwrap_err();
    assert_eq!(received, 2);
    assert!(matches!(err, EngineError::Cancelled(_)));
    for bad in [
        json!({"joint":"Rail","study":"Push","from":0,"to":1}),
        json!({"view":"Missing"}),
        json!({"joint":"Rail","from":5}),
        json!({"view":"Apart","back":"invalid"}),
    ] {
        assert!(
            s.visit_animation_poses(&bad, 5, 0..5, || false, |_, _| unreachable!())
                .is_err()
        );
    }
    assert!(
        s.visit_animation_poses(&drive, 5, 4..6, || false, |_, _| unreachable!())
            .is_err()
    );
    assert!(
        s.visit_animation_poses(&drive, 3602, 0..2, || false, |_, _| unreachable!())
            .is_err()
    );
    assert!(Arc::ptr_eq(&baseline, &s.doc));
    assert_eq!(baseline_wire, s.doc.to_json());

    // Stable recorded IDs survive project serialization and reopening.
    let bytes = solidcraft_io::write_design(&s.doc)?;
    let reloaded = Session::new(solidcraft_io::read_design(&bytes)?);
    let (reopened, _) = read(
        &reloaded,
        &json!({"view":view["view"],"back":true}),
        5,
        0..5,
    );
    assert_eq!(reopened, apart);
    println!(
        "native pose evidence: 5 joint and 5 study frames; staged CAD contact and seek parity; 5 exploded frames match explode.show; cancellation, invalid selector/range, 1441-pose clock and project reopen pass; no renderer run"
    );
    Ok(())
}
