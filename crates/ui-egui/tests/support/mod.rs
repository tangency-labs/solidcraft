use serde_json::json;
use solidcraft_ui_egui::scenario::Harness;

/// Run independent test cases in parallel with bounded worker threads (8 MiB stack each).
#[allow(dead_code)]
pub fn run_parallel<T: Sync, F: Fn(&T) + Sync>(items: &[T], f: F) {
    if items.len() <= 1 {
        for item in items {
            f(item);
        }
        return;
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(items.len()).clamp(1, 8);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(item) = items.get(idx) else { break };
                            f(item);
                        }
                    })
                    .unwrap(),
            );
        }
        for handle in handles {
            handle.join().unwrap();
        }
    });
}

/// Identical tool-first line fixtures, retaining optional connect and scenario frame timing.
pub fn sketch_lines(points: &[[[i32; 2]; 2]], connect: Option<bool>) -> Harness {
    let mut h = Harness::new();
    let mut steps = vec![json!({"call":"engine.execute","params":{"command":"sketch.create","params":{"plane":"XY"}}})];
    for points in points {
        let mut params = json!({"points":points,"infer":false});
        if let Some(connect) = connect {
            params["connect"] = json!(connect);
        }
        steps.push(json!({"call":"engine.execute","params":{"command":"sketch.line","params":params}}));
    }
    steps.push(json!({"call":"ui.view","params":{"view":"top"}}));
    h.run(&json!(steps)).unwrap();
    h
}
