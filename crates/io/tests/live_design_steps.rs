//! How long each step of a live design's writing takes over a real assembly (SELENE: 3,378
//! features, 2,546 bodies), natively: the steps a browser page runs one frame slice at a time
//! (docs/design-container.md, "A live sender's model"). Slow (it evaluates the assembly): the nextest
//! profiles leave it out of their default runs (.config/nextest.toml); name it to run it. The steps' times go to `$LIVE_DESIGN_STEPS` (a file), each
//! stage's count, total and longest, then the twenty longest steps.

use std::sync::Arc;
use std::time::Instant;

use solidcraft_doc::Model;
use solidcraft_io::{BodyEncodings, LiveDesign};

const SELENE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/render/selene/source/SELENE-showcase.solidcraft");

/// The job over `doc` and `model`, its steps timed: each step's stage and milliseconds, and what it
/// leaves the next job.
fn timed(doc: &Arc<solidcraft_doc::Document>, model: &Model, encodings: BodyEncodings) -> (Vec<(&'static str, f64)>, BodyEncodings) {
    let mut job = LiveDesign::new(Arc::clone(doc), Some(model.clone()), encodings);
    let mut steps = Vec::new();
    let mut last = Instant::now();
    loop {
        let done = job.step(&mut |ran| {
            let now = Instant::now();
            steps.push((ran, now.duration_since(last).as_secs_f64() * 1000.0));
            last = now;
            false
        });
        if let Some(bytes) = done {
            steps.push(("finish", last.elapsed().as_secs_f64() * 1000.0));
            assert!(bytes.expect("the live design is written").len() > 1 << 20, "a container with its model cache");
            break;
        }
    }
    (steps, job.into_encodings())
}

fn report(name: &str, steps: &[(&'static str, f64)]) -> String {
    let mut stages: Vec<(&str, usize, f64, f64)> = Vec::new();
    for &(stage, ms) in steps {
        match stages.iter_mut().find(|(s, ..)| *s == stage) {
            Some((_, n, total, max)) => {
                *n += 1;
                *total += ms;
                *max = max.max(ms);
            }
            None => stages.push((stage, 1, ms, ms)),
        }
    }
    let mut out = format!("== {name}: {} steps, {:.0} ms\n", steps.len(), steps.iter().map(|(_, ms)| ms).sum::<f64>());
    for (stage, n, total, max) in &stages {
        out += &format!("{stage:>10} {n:>6} steps {total:>9.1} ms total {max:>8.2} ms longest\n");
    }
    let mut longest = steps.iter().enumerate().collect::<Vec<_>>();
    longest.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
    for (i, (stage, ms)) in longest.into_iter().take(20) {
        out += &format!("  step {i:>6} {stage:>10} {ms:8.2} ms\n");
    }
    out
}

/// Each step of SELENE's live design, opened and after one feature is added, timed.
#[test]
fn live_design_steps_over_selene() {
    let bytes = std::fs::read(SELENE).expect("SELENE");
    let mut doc = solidcraft_io::read_design(&bytes).expect("the design reads");
    let mut model = Model::new();
    let evaluated = Instant::now();
    model.evaluate(&doc);
    let mut out = format!("evaluated in {:.0} ms\n", evaluated.elapsed().as_secs_f64() * 1000.0);
    let doc_arc = Arc::new(doc.clone());
    let (open, encodings) = timed(&doc_arc, &model, BodyEncodings::default());
    out += &report("open", &open);
    let kind = solidcraft_doc::FeatureKind::Box {
        corner: ["5000", "0", "0"].map(solidcraft_doc::Expr::from),
        length: "5".into(),
        width: "5".into(),
        height: "5".into(),
        centred: false,
        operation: solidcraft_doc::Operation::NewBody,
        turn: None,
    };
    doc.add_feature(kind, Some("Probe box")).expect("a box");
    model.evaluate(&doc);
    let (change, _) = timed(&Arc::new(doc), &model, encodings);
    out += &report("one feature added", &change);
    match std::env::var_os("LIVE_DESIGN_STEPS") {
        Some(path) => std::fs::write(path, &out).expect("the report is written"),
        None => println!("{out}"),
    }
}
