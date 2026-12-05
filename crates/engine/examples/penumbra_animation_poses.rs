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

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut s = rail();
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
