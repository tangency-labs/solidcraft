use super::*;
use crate::Session;
use solidcraft_derive::json;

fn fresh_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("solidcraft-crash-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    d
}

fn build() -> Build {
    Build { version: "9.9.9", commit: "abc1234", built: "2026-10-12" }
}

/// The child half of the process tests: does nothing unless a parent asks, then installs the
/// hook and crashes the way `SOLIDCRAFT_CRASH_CHILD` says.
#[test]
fn child() {
    let (Some(dir), Some(mode)) = (solidcraft_geom::env::var_os("CRASH_CHILD_DIR"), solidcraft_geom::env::var("CRASH_CHILD")) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let fresh = install(dir.clone(), build());
    println!("FRESH {}", serde_json::to_string(&fresh).unwrap());
    // Dying while starting up, before any command: in a graphics driver, with or without what
    // a native crash handler caught.
    if mode == "startup" || mode == "native" || mode == "signal" {
        phase("window");
        phase("adapter request");
        set_environment("Renderer: Vulkan Test GPU (driver 1.2.3)");
        phase("device creation");
        if mode == "native" {
            let (info, dump) = native_paths().unwrap();
            fs::write(
                info,
                r#"{"code":"0xC0000005","name":"EXCEPTION_ACCESS_VIOLATION","detail":"read of 0x0000000000000010","address":"0x00007FFB12345678","module":"C:\\Windows\\System32\\DriverStore\\igvk64.dll","offset":"0x64EA72","thread":4242}"#,
            )
            .unwrap();
            fs::write(dump, b"MDMP fake").unwrap();
        }
        // What the macOS signal handler writes: no minidump, a walk up the stack instead (with
        // a frame that isn't text, one far too long, and far too many).
        if mode == "signal" {
            let (info, _) = native_paths().unwrap();
            let mut frames = vec![json!("libAGXMetalG13X.dylib+0x1A2B3C"), json!(42), json!("x".repeat(5000))];
            frames.extend((0..100).map(|i| json!(format!("solidcraft+0x{i:X} frame{i}"))));
            let v = json!({"signal": "SIGSEGV", "number": 11, "code": "SIGSEGV", "name": "segmentation fault",
                "detail": "read of 0x0000000000000010 (SEGV_MAPERR)", "address": "0x0000000201A2B3C0",
                "module": "/System/Library/Extensions/AGXMetalG13X.bundle/Contents/MacOS/libAGXMetalG13X.dylib",
                "offset": "0x1A2B3C", "thread": 4242, "thread_name": "main", "pid": 77, "frames": frames});
            fs::write(info, v.to_string()).unwrap();
        }
        std::process::abort();
    }
    // Up and drawing, then the graphics device is lost: the report is written, and the process
    // ends at once, without its clean exit, as `device_lost::end` does.
    if mode == "device_lost" {
        set_environment("Renderer: Vulkan Test GPU (IntegratedGpu, driver Test Corp 1.2.3), MSAA 4x");
        phase(RUNNING);
        let id = device_lost("Lost: Device lost (vkQueueSubmit 17)");
        println!("DEVICE_LOST {id:?}");
        std::process::exit(0);
    }
    // Up and running, a frame stuck a while that ended, then one that did not: the process is
    // killed, as Windows ends a window closed while it is "Not Responding" (#29140).
    if mode == "stuck" {
        phase(RUNNING);
        window_stuck(Some("after the step \"model scene\" (idle)"), 3001);
        window_stuck(None, 3400);
        window_stuck(Some("running engine.execute solid.fillet (in the step \"control jobs\", idle)"), 3012);
        std::process::abort();
    }
    // Up and running, then a second window's surface (the agent chat on its own), then dying.
    if mode == "late_surface" {
        startup_step("window surface");
        startup_step("surface configure");
        phase(RUNNING);
        startup_step("window surface");
        startup_step("surface configure");
        std::process::abort();
    }
    set_environment("Renderer: test");
    let mut s = Session { crash_journal: true, ..Default::default() };
    // Where the session's ids stand at the journal's base, its first command.
    println!("BASE_IDS {}", s.ids.seed());
    s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    if mode == "read_only" {
        let state = STATE.get().unwrap();
        let before = read_live_journal(state);
        assert_eq!(before.base, json!("new"));
        assert_eq!(before.replay, vec![json!({"command":"solid.box","params":{"length":10,"width":20,"height":30}})]);
        let evaluations = s.evaluations;
        s.execute("document.inspect", &json!({})).unwrap();
        assert_eq!(s.evaluations, evaluations, "reading the design does not evaluate it");
        let after = read_live_journal(state);
        assert_eq!(after.base, before.base, "a read must not rebase the recovery journal");
        assert_eq!(after.replay, before.replay, "the command that made the box must remain replayable");
        assert!(after.in_flight.is_none());
        end_session();
        println!("READ_ONLY_JOURNAL_OK");
        return;
    }
    // Commands that only read are not kept.
    for _ in 0..50 {
        s.execute("document.inspect", &json!({})).unwrap();
    }
    match mode.as_str() {
        "prepared" => {
            let original = s.scratch();
            s.execute("timeline.roll_to", &json!({"position":0})).unwrap();
            let source = s.scratch();
            let state = STATE.get().unwrap();
            let journal_before_error = read_live_journal(state).replay;
            let invalid = vec![(
                "timeline.redefine".into(),
                json!({"feature":1,"command":"solid.box","params":{"length":"missing_extent","width":20,"height":30}}),
            )];
            assert!(s.scratch().compute_editor_commands(&invalid, &source, original.scratch()).is_err());
            assert_eq!(read_live_journal(state).replay, journal_before_error, "failed worker work never enters recovery");
            let evaluations = s.evaluations;
            s.restore_editor(&source, original).unwrap();
            assert_eq!(s.evaluations, evaluations, "Cancel restores without evaluating");
            assert_eq!(s.doc.marker, None);
            let original = s.scratch();
            s.execute("timeline.roll_to", &json!({"position":0})).unwrap();
            let source = s.scratch();
            let commands =
                vec![("timeline.redefine".into(), json!({"feature":1,"command":"solid.box","params":{"length":12,"width":20,"height":30}}))];
            let before = read_live_journal(state).replay;
            let discarded = s.scratch().compute_editor_commands(&commands, &source, original.scratch()).unwrap();
            drop(discarded);
            assert_eq!(read_live_journal(state).replay, before, "discarded work never enters recovery");
            let prepared = s.scratch().compute_editor_commands(&commands, &source, original).unwrap();
            s.accept_commands(prepared).unwrap();
            let journal = read_live_journal(state);
            assert_eq!(journal.base, json!("new"), "accepted steps form one continuous replay");
            assert_eq!(journal.replay.len(), before.len() + 2, "restore marker and redefine are recorded once");
            let mut replay = Session::default();
            for command in &journal.replay {
                replay.execute(command["command"].as_str().unwrap(), &command["params"]).unwrap();
            }
            assert_eq!(replay.doc.marker, None);
            let volume = replay.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
            assert!((volume - 7200.0).abs() < 0.001);
            let path = state.dir.join("prepared-source.solidcraft");
            s.execute("file.save_as", &json!({"path":path})).unwrap();
            // A host can adopt an opened tab before any command has rebased its journal.
            state.journal.lock().unwrap().last_doc = 0;
            let commands = vec![("solid.box".into(), json!({"length":1,"width":1,"height":1}))];
            let prepared = s.scratch().compute_commands(&commands, None).unwrap();
            s.accept_commands(prepared).unwrap();
            assert_eq!(read_live_journal(state).base, json!({"file":path}));
            println!("PREPARED_JOURNAL_OK");
        }
        // Live sketch drag frames store the edited design without copying it again: each
        // frame is journaled, and the next frame does not take the design for an outside edit.
        "sketch_drag" => {
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            s.execute("sketch.rectangle.two_point", &json!({"p0": [5, 5], "p1": [25, 20]})).unwrap();
            for k in 1..=3 {
                let (from, to) = ([6.0 - k as f64, 5.0], [5.0 - k as f64, 5.0]);
                s.execute("sketch.drag", &json!({"entity": "l1.start", "from": from, "to": to, "live": true})).unwrap();
            }
            s.execute("sketch.drag_end", &json!({})).unwrap();
            let journal = read_live_journal(STATE.get().unwrap());
            assert_eq!(journal.base, json!("new"), "the drag frames continue the replay");
            // The drag's end only evaluates the model: it changes nothing a replay needs.
            let ids: Vec<&str> = journal.replay.iter().filter_map(|c| c["command"].as_str()).collect();
            assert_eq!(ids, ["solid.box", "sketch.create", "sketch.rectangle.two_point", "sketch.drag", "sketch.drag", "sketch.drag"]);
            let mut replay = Session::default();
            for command in &journal.replay {
                replay.execute(command["command"].as_str().unwrap(), &command["params"]).unwrap();
            }
            let id = s.active_sketch.unwrap();
            assert_eq!(replay.doc.sketch(id).ok(), s.doc.sketch(id).ok(), "the replay drags the sketch to the same place");
            println!("SKETCH_DRAG_JOURNAL_OK");
        }
        // A drag's frames run on a copy of the design and folded into one step: each frame says
        // where to go from where the one before left the part, so the journal keeps them all.
        "reach_frames" => {
            s.execute("component.create", &json!({"name": "Slide"})).unwrap();
            s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]})).unwrap();
            s.execute("component.activate", &json!({"component": 0})).unwrap();
            let slide = s.doc.occurrence_of(s.doc.find_component("Slide").unwrap()).unwrap().id;
            s.execute("occurrence.ground", &json!({"occurrence": slide, "grounded": false})).unwrap();
            let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
            s.execute("joint.as_built", &json!({"type": "slider", "a": 0, "b": "Slide", "at": at, "name": "Rail"})).unwrap();
            let mut frames = s.scratch().compute_commands(&[], None).unwrap();
            for (from, to) in [(25.0, 35.0), (35.0, 36.0)] {
                let params = json!({"occurrence": slide, "at": [from, 5, 5], "point": [to, 5, 5], "quiet": true, "continuous": true});
                frames.execute_step("joint.reach", &params).unwrap();
            }
            s.accept_commands(frames).unwrap();
            let journal = read_live_journal(STATE.get().unwrap());
            assert_eq!(journal.base, json!("new"), "the frames continue the replay");
            let mut replay = Session::default();
            for command in &journal.replay {
                replay.execute(command["command"].as_str().unwrap(), &command["params"]).unwrap();
            }
            let x = |s: &Session| solidcraft_doc::joints::occurrence_world(&s.doc, slide)[3][0];
            assert!((x(&s) - 11.0).abs() < 1e-6, "the drag moved the part 11: {}", x(&s));
            assert!((x(&replay) - x(&s)).abs() < 1e-6, "the replay moves the part {}, the drag {}", x(&replay), x(&s));
            println!("REACH_FRAMES_JOURNAL_OK");
        }
        "form_replay" => {
            s.execute("form.prototype.create", &json!({"primitive":"face","segments":[2,2,1],"levels":0})).unwrap();
            let commands = [
                ("form.prototype.tool.begin".into(), json!({})),
                ("form.prototype.tool.preview".into(), json!({"topology":{"tool":"subdivide","faces":[0]}})),
                ("form.prototype.tool.apply".into(), json!({})),
            ];
            let prepared = s.scratch().compute_commands(&commands, None).unwrap();
            s.accept_commands(prepared).unwrap();
            let control = s.forms_prototype.as_ref().unwrap().control_positions()[0];
            let prepared = s
                .prepare_form_transform(
                    crate::forms_prototype::FormTargetSpace::Control,
                    json!({"vertices":[0],"positions":[[control.x,control.y,control.z+0.25]]}),
                )
                .unwrap()
                .compute()
                .unwrap();
            assert!(s.accept_form_transform(prepared).unwrap().0);
            s.execute("form.prototype.finish_options", &json!({"tolerance":"0.05 mm"})).unwrap();
            s.execute("form.prototype.inspect", &json!({})).unwrap();
            let journal = read_live_journal(STATE.get().unwrap());
            assert_eq!(journal.base, json!("new"));
            let ids: Vec<_> = journal.replay.iter().filter_map(|c| c["command"].as_str()).collect();
            assert_eq!(
                ids,
                [
                    "solid.box",
                    "form.prototype.create",
                    "form.prototype.tool.begin",
                    "form.prototype.tool.preview",
                    "form.prototype.tool.apply",
                    "form.prototype.set_vertices",
                    "form.prototype.finish_options",
                ]
            );
            let mut replay = Session::default();
            for command in &journal.replay {
                replay.execute(command["command"].as_str().unwrap(), &command["params"]).unwrap();
            }
            assert_eq!(crate::recovery::capture_bytes(&replay).unwrap(), crate::recovery::capture_bytes(&s).unwrap());
            println!("FORM_JOURNAL_OK");
        }
        "render" => {
            s.execute("render.settings.set", &json!({"name":"Studio","set":{"exposure_ev":2}})).unwrap();
            s.execute("render.settings.get", &json!({"name":"Studio"})).unwrap();
            s.execute("render.settings.set", &json!({"name":"Studio","set":{"exposure_ev":3}})).unwrap();
            s.execute("edit.undo", &json!({})).unwrap();
            s.execute("edit.redo", &json!({})).unwrap();
            let _ = s.execute("diagnostics.crash_test", &json!({"mode":"abort"}));
        }
        "command" => {
            println!("IDS {}", s.ids.seed());
            for _ in 0..3 {
                let r = s.execute("diagnostics.crash_test", &json!({"mode": "panic"}));
                assert!(matches!(r, Err(crate::EngineError::Internal(..))), "{r:?}");
            }
            assert_eq!(s.doc.features.len(), 1, "the design is unchanged");
        }
        // A design with a kernel of its own, beside a program on solidcore: a panic in a command,
        // then the process dies in a command on the design, or in one on a copy of it.
        "own_kernel" | "own_kernel_copy" => {
            let probe = solidcraft_kernel::held_kernel::WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
            let mut doc = (*s.doc).clone();
            doc.runs_on = solidcraft_doc::kernel_stamp::RunsOn::only(probe);
            s.doc = std::sync::Arc::new(doc);
            assert!(s.execute("diagnostics.crash_test", &json!({"mode": "panic"})).is_err());
            if mode == "own_kernel_copy" {
                s = s.scratch();
            }
            let _ = s.execute("diagnostics.crash_test", &json!({"mode": "abort"}));
        }
        // The process dies after opening a design that runs on a kernel of its own: in the window, or in
        // a session of its own beside it that built a box first.
        "own_kernel_opened" | "own_kernel_opened_beside" => {
            let path = std::env::temp_dir().join(format!("solidcraft-crash-own-kernel-{}.sc", std::process::id()));
            s.execute("file.save", &json!({"path": path})).unwrap();
            if mode == "own_kernel_opened_beside" {
                s = s.fresh_for_background_work();
                s.execute("solid.box", &json!({"length": 40, "width": 50, "height": 60})).unwrap();
            }
            let probe = std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel);
            solidcraft_kernel::held_kernel::with_for_designs(probe, || s.execute("doc.open", &json!({"path": path}))).unwrap();
            let _ = std::fs::remove_file(path);
            let _ = s.execute("diagnostics.crash_test", &json!({"mode": "abort"}));
        }
        "drawing" => {
            s.execute("drawing.create", &json!({"name": "Broken"})).unwrap();
            let mut doc = (*s.doc).clone();
            std::sync::Arc::make_mut(&mut doc.drawings[0]).language = "?".into();
            s.doc = std::sync::Arc::new(doc);
            assert!(s.execute("diagnostics.crash_test", &json!({"mode": "panic"})).is_err());
        }
        // A panic inside a solidcore call: caught there, an internal error of the command.
        "kernel" => {
            let r = s.execute("diagnostics.crash_test", &json!({"mode": "kernel"}));
            assert!(matches!(&r, Err(crate::EngineError::Internal(id, _)) if id == "diagnostics.crash_test"), "{r:?}");
        }
        // A Rayon worker panics while this command is inside the kernel guard. The hook must not
        // write an unrecovered report at once; the command fails with the kernel's internal error
        // and the report is recovered, with this command and the design.
        "worker" => {
            let r = s.execute("diagnostics.crash_test", &json!({"mode": "worker"}));
            assert!(
                matches!(&r, Err(crate::EngineError::Internal(id, msg)) if id == "diagnostics.crash_test" && msg.contains("on a worker")),
                "{r:?}"
            );
            assert_eq!(s.doc.features.len(), 1, "the design is unchanged");
        }
        // Same worker, but the panic is not caught by the kernel guard. It stays a command panic.
        "worker_raw" => {
            let r = s.execute("diagnostics.crash_test", &json!({"mode": "worker_raw"}));
            assert!(
                matches!(&r, Err(crate::EngineError::Internal(id, msg)) if id == "diagnostics.crash_test" && msg.contains("a worker panic in a command")),
                "{r:?}"
            );
            assert_eq!(s.doc.features.len(), 1, "the design is unchanged");
        }
        // Between commands: a worker panic is reported at once, as a panic on any other thread is.
        "worker_idle" => {
            let r = solidcraft_kernel::crash_test_worker_panic("rayon worker outside a command");
            assert!(matches!(&r, Err(solidcraft_kernel::KernelError::Internal(_))), "{r:?}");
        }
        // The kernel's own parallel path: an item panics inside `guard` on a pool worker while a
        // command is open (`map_with_local_pools` runs it on its one-thread pool). Nothing is
        // written until the command ends; then one recovered report with the command's design.
        "guarded_worker" => {
            let before = s.doc.clone();
            let params = json!({"case": "guarded_worker"});
            command_begin(&s, "test.guarded_worker", &params);
            let scope = Scope::enter();
            let r = solidcraft_kernel::map_with_local_pools(&[0], 1, |_| -> solidcraft_kernel::Result<()> {
                std::panic::panic_any(String::from("a guarded panic on a pool worker"))
            });
            drop(scope);
            assert!(matches!(r.as_slice(), [Err(solidcraft_kernel::KernelError::Internal(_))]), "{r:?}");
            assert!(list(&STATE.get().unwrap().dir).is_empty(), "the worker's panic waits for the command to end");
            command_done(true, false, &before, &s.doc, ("test.guarded_worker", &params, s.ids.seed()), Err("the item failed".into()));
        }
        // `thread_dies`: the panic ends the app, as one on the window's thread does.
        "thread" | "thread_dies" => {
            let r = std::thread::Builder::new()
                .name("worker".into())
                .spawn(|| std::panic::panic_any(String::from("worker thread 42 failed")))
                .unwrap()
                .join();
            assert!(r.is_err());
            if mode == "thread_dies" {
                std::process::abort();
            }
        }
        "abort" => {
            let _ = s.execute("diagnostics.crash_test", &json!({"mode": "abort"}));
        }
        "scratch_abort" => {
            let mut discarded = s.scratch();
            discarded.execute("solid.box", &json!({"length": 40, "width": 50, "height": 60})).unwrap();
            drop(discarded);
            let live = read_live_journal(STATE.get().unwrap());
            assert!(live.in_flight.is_none());
            assert_eq!(live.replay, [json!({"command":"solid.box","params":{"length":10,"width":20,"height":30}})]);
            let mut copy = s.scratch();
            copy.execute("solid.box", &json!({"length": 70, "width": 80, "height": 90})).unwrap();
            let feature = copy.doc.features.last().unwrap().id;
            copy.execute("timeline.copy", &json!({"features": [feature]})).unwrap();
            println!("COPY_FEATURE {feature}");
            println!("SCRATCH_READY");
            let _ = copy.execute("diagnostics.crash_test", &json!({"mode": "abort"}));
        }
        "copy_follow_up_abort" => {
            let mut copy = s.scratch();
            copy.run_copy_command("document.inspect", &json!({}), |session| -> crate::Result<()> {
                session.execute("document.inspect", &json!({}))?;
                println!("COPY_FOLLOW_UP_READY");
                std::process::abort();
            })
            .unwrap();
        }
        // Back to the root between two components: only the session's active component changes.
        "components" => {
            s.execute("component.create", &json!({"name": "Tray"})).unwrap();
            s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
            s.execute("component.activate", &json!({"component": "root"})).unwrap();
            s.execute("component.create", &json!({"name": "Bracket"})).unwrap();
            s.execute("solid.box", &json!({"length": 4, "width": 4, "height": 4})).unwrap();
            let _ = s.execute("diagnostics.crash_test", &json!({"mode": "abort"}));
        }
        // A new design and commands on it before the app's next frame (a control-channel batch).
        "new" => {
            s.execute("file.new", &json!({})).unwrap();
            s.execute("solid.sphere", &json!({"diameter": 8})).unwrap();
            let _ = s.execute("diagnostics.crash_test", &json!({"mode": "abort"}));
        }
        // A clean exit whose journal cannot be removed: the directory is read-only.
        "clean_read_only" => {
            // Only Unix makes the folder read-only here; elsewhere the session just ends.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let sessions = dir.join("sessions");
                fs::set_permissions(&sessions, fs::Permissions::from_mode(0o500)).unwrap();
                end_session();
                fs::set_permissions(&sessions, fs::Permissions::from_mode(0o700)).unwrap();
            }
            #[cfg(not(unix))]
            end_session();
            println!("CLEAN_READ_ONLY_OK");
        }
        // A caught failure the caller expects, then another panic inside such a call.
        "expected" => {
            let known = |m: &str| m == "no panel 7";
            assert!(std::panic::catch_unwind(|| expected::<()>(known, || panic!("no panel 7"))).is_err());
            assert!(list(&dir).is_empty(), "the expected panic is not a crash");
            assert!(std::panic::catch_unwind(|| expected::<()>(known, || panic!("another failure 9"))).is_err());
            println!("EXPECTED_OK");
        }
        // A second install in the same process: the journal it opens is an orphan.
        "install_twice" => {
            install(dir.clone(), build());
        }
        _ => {}
    }
    end_session();
}

/// Run [`child`] in a new process; returns its stdout and whether it succeeded.
fn run_child(dir: &Path, mode: &str) -> (String, bool) {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash::tests::child", "--test-threads=1", "--nocapture"])
        .env("SOLIDCRAFT_CRASH_CHILD_DIR", dir)
        .env("SOLIDCRAFT_CRASH_CHILD", mode)
        .env("SOLIDCRAFT_CRASH_TEST", "1")
        .env("RUST_BACKTRACE", "0")
        .output()
        .unwrap();
    (String::from_utf8_lossy(&out.stdout).into_owned(), out.status.success())
}

/// The id seed a child printed after `label`.
fn printed_seed(out: &str, label: &str) -> u64 {
    out.lines().find_map(|l| l.strip_prefix(label)).and_then(|x| x.trim().parse().ok()).unwrap()
}

#[test]
fn accepted_prepared_commands_replay_and_discarded_work_is_not_journaled() {
    let directory = fresh_dir("prepared");
    let (output, ok) = run_child(&directory, "prepared");
    assert!(ok && output.contains("PREPARED_JOURNAL_OK"), "{output}");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_read_only_command_keeps_the_replay_after_body_names_are_pinned() {
    let directory = fresh_dir("read-only");
    let (output, ok) = run_child(&directory, "read_only");
    assert!(ok && output.contains("READ_ONLY_JOURNAL_OK"), "{output}");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn live_sketch_drag_frames_keep_the_replay() {
    let directory = fresh_dir("sketch-drag");
    let (output, ok) = run_child(&directory, "sketch_drag");
    assert!(ok && output.contains("SKETCH_DRAG_JOURNAL_OK"), "{output}");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn drag_frames_folded_into_one_step_replay_each_from_where_the_last_left_the_part() {
    let directory = fresh_dir("reach-frames");
    let (output, ok) = run_child(&directory, "reach_frames");
    assert!(ok && output.contains("REACH_FRAMES_JOURNAL_OK"), "{output}");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn live_form_commands_and_accepted_workers_replay_the_same_draft() {
    let directory = fresh_dir("form-replay");
    let (output, ok) = run_child(&directory, "form_replay");
    assert!(ok && output.contains("FORM_JOURNAL_OK"), "{output}");
    let _ = fs::remove_dir_all(directory);
}

fn only_report(dir: &Path) -> (Summary, Value) {
    let all = list(dir);
    assert_eq!(all.len(), 1, "{all:?}");
    let s = all.into_iter().next().unwrap();
    let v = read(dir, &s.id).unwrap();
    (s, v)
}

#[test]
fn a_command_panic_is_reported_once_with_the_design_and_the_command() {
    let d = fresh_dir("command");
    let (out, ok) = run_child(&d, "command");
    assert!(ok, "the panics were caught");
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "command_panic");
    assert_eq!(s.count, 3, "repeats are counted, not written again");
    assert_eq!(s.command.as_deref(), Some("diagnostics.crash_test"));
    assert!(s.replayable);
    assert_eq!(v["format"], FORMAT);
    assert_eq!(v["app"]["version"], "9.9.9");
    assert_eq!(v["app"]["commit"], "abc1234");
    assert_eq!(v["system"]["environment"], "Renderer: test");
    assert_eq!(v["kernel"], serde_json::to_value(solidcraft_kernel::kernel_route()).unwrap(), "the kernel that made the bodies: {v}");
    assert!(v["run"]["pid"].as_u64().is_some() && v["run"]["start"].as_str().is_some(), "the run, for its log: {v}");
    assert!(v["message"].as_str().unwrap().contains("an internal error in a command"), "{v}");
    assert!(v["location"].as_str().unwrap().contains("diagnostics.rs"), "{v}");
    let bt = v["backtrace"].as_array().unwrap();
    assert!(bt.iter().any(|f| f.as_str().unwrap().contains("crash_test")), "{bt:?}");
    assert!(!bt.iter().any(|f| f.as_str().unwrap().contains("crash::hook")), "the hook's own frames are dropped: {bt:?}");
    assert_eq!(v["recent_commands"][0]["command"], "solid.box");
    // The design from before the command, and the command: together they reproduce the crash.
    assert!(v["design_path"].as_str().unwrap().ends_with("design.sc"), "{v}");
    let design = solidcraft_io::read_design(&fs::read(v["design_path"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(design.features.len(), 1);
    let replay: Value = serde_json::from_slice(&fs::read(v["replay_path"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(replay["commands"], json!([{"command": "diagnostics.crash_test", "params": {"mode": "panic"}}]));
    assert_eq!(replay["ids"], json!(printed_seed(&out, "IDS ")), "the session's id seed when the command started");
    assert!(fs::read_dir(d.join("sessions")).unwrap().next().is_none(), "a clean exit leaves no journal");
    let _ = fs::remove_dir_all(&d);
}

/// A drawing that breaks a rule of the record would keep the report's design from opening: the
/// copy leaves it out, and the report's notes name it and the rule.
#[test]
fn a_crash_reports_design_leaves_out_a_drawing_that_breaks_a_rule() {
    let d = fresh_dir("drawing");
    let (_, ok) = run_child(&d, "drawing");
    assert!(ok, "the panic was caught");
    let (_, v) = only_report(&d);
    let design = solidcraft_io::read_design(&fs::read(v["design_path"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(design.features.len(), 1);
    assert!(design.drawings.is_empty());
    let notes = v["notes"].to_string();
    assert!(notes.contains(r#"drawing \"Broken\" ("#) && notes.contains(") left out: the language is not"), "{notes}");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_kernel_panic_is_reported_as_recovered() {
    let d = fresh_dir("kernel");
    let (_, ok) = run_child(&d, "kernel");
    assert!(ok);
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "kernel_panic_recovered");
    assert!(s.replayable);
    assert!(v["message"].as_str().unwrap().contains("in the kernel"), "{v}");
    let _ = fs::remove_dir_all(&d);
}

/// A panic on a Rayon worker inside the kernel guard, during a command (child case `worker`):
/// one `kernel_panic_recovered` report with the command, its design and its replay.
#[test]
fn a_worker_panic_during_a_command_is_recovered_with_the_command() {
    let d = fresh_dir("worker");
    let (_, ok) = run_child(&d, "worker");
    assert!(ok, "the worker panic was caught");
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "kernel_panic_recovered");
    assert_eq!(s.command.as_deref(), Some("diagnostics.crash_test"));
    assert!(s.replayable);
    assert_eq!(v["thread"], "solidcraft-kernel-0");
    assert!(v["message"].as_str().unwrap().contains("on a worker"), "{v}");
    assert_eq!(v["base"], "the design as it was when the command started");
    let design = solidcraft_io::read_design(&fs::read(v["design_path"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(design.features.len(), 1);
    let replay: Value = serde_json::from_slice(&fs::read(v["replay_path"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(replay["commands"], json!([{"command": "diagnostics.crash_test", "params": {"mode": "worker"}}]));
    let _ = fs::remove_dir_all(&d);
}

/// The same worker panic resumed outside the guard (child case `worker_raw`): one
/// `command_panic` with the command and its design, not a recovered kernel panic.
#[test]
fn a_worker_panic_outside_the_kernel_guard_is_a_command_panic() {
    let d = fresh_dir("worker-raw");
    let (_, ok) = run_child(&d, "worker_raw");
    assert!(ok, "the worker panic was caught by the command");
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "command_panic");
    assert_eq!(s.command.as_deref(), Some("diagnostics.crash_test"));
    assert!(s.replayable);
    assert_eq!(v["thread"], "solidcraft-kernel-0");
    assert!(v["message"].as_str().unwrap().contains("a worker panic in a command"), "{v}");
    assert_eq!(v["base"], "the design as it was when the command started");
    let _ = fs::remove_dir_all(&d);
}

/// A worker panic while no command is open (child case `worker_idle`): written at once as a
/// `panic`, with no command and the journal's base.
#[test]
fn a_worker_panic_outside_a_command_is_reported_at_once() {
    let d = fresh_dir("worker-idle");
    let (_, ok) = run_child(&d, "worker_idle");
    assert!(ok, "the worker panic was caught");
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "panic");
    assert_eq!(s.command, None, "no command was running");
    assert_eq!(v["thread"], "solidcraft-kernel-0");
    assert_eq!(v["message"], "rayon worker outside a command");
    assert_eq!(v["base"], "new");
    assert_eq!(v["recent_commands"][0]["command"], "solid.box");
    let _ = fs::remove_dir_all(&d);
}

/// A panic inside `guard` on a kernel pool worker (`map_with_local_pools`, child case
/// `guarded_worker`): nothing is written until the command ends, then one recovered report.
#[test]
fn a_guarded_panic_on_a_pool_worker_is_reported_when_the_command_ends() {
    let d = fresh_dir("guarded-worker");
    let (_, ok) = run_child(&d, "guarded_worker");
    assert!(ok, "the worker panic was caught");
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "kernel_panic_recovered");
    assert_eq!(s.command.as_deref(), Some("test.guarded_worker"));
    assert!(s.replayable);
    assert_ne!(v["thread"], "crash::tests::child", "it ran on the pool's worker");
    assert_eq!(v["message"], "a guarded panic on a pool worker");
    assert_eq!(v["base"], "the design as it was when the command started");
    let design = solidcraft_io::read_design(&fs::read(v["design_path"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(design.features.len(), 1);
    let replay: Value = serde_json::from_slice(&fs::read(v["replay_path"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(replay["commands"], json!([{"command": "test.guarded_worker", "params": {"case": "guarded_worker"}}]));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_panic_outside_commands_is_reported() {
    let d = fresh_dir("thread");
    let (_, ok) = run_child(&d, "thread");
    assert!(ok);
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "panic");
    assert_eq!(v["thread"], "worker");
    assert_eq!(v["message"], "worker thread 42 failed");
    // What the journal knew: a new design and the box.
    assert_eq!(v["base"], "new");
    assert_eq!(v["recent_commands"][0]["command"], "solid.box");
    let _ = fs::remove_dir_all(&d);
}

/// #37497: a panic the caller catches and reports itself is not offered as a crash.
#[test]
fn an_expected_panic_writes_no_report() {
    let d = fresh_dir("expected");
    let (out, ok) = run_child(&d, "expected");
    assert!(ok && out.contains("EXPECTED_OK"), "{out}");
    let (_, v) = only_report(&d);
    assert_eq!(v["message"], "another failure 9");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_known_panic_that_ends_the_app_is_counted_not_reported_again_as_an_unclean_exit() {
    let d = fresh_dir("repeat");
    assert!(run_child(&d, "thread").1);
    assert!(!run_child(&d, "thread_dies").1, "the child aborted");
    assert!(run_child(&d, "none").1);
    let (s, _) = only_report(&d);
    assert_eq!(s.kind, "panic");
    assert_eq!(s.count, 2);
    // A repeat the app survives is counted once, though it then ends cleanly.
    assert!(run_child(&d, "thread").1);
    assert_eq!(only_report(&d).0.count, 3);
    let _ = fs::remove_dir_all(&d);
}

/// A clean exit whose journal cannot be removed (its directory is read-only) is not an unclean
/// exit at the next start: the journal says the session ended cleanly.
#[test]
fn a_clean_exit_whose_journal_cannot_be_removed_is_not_reported_as_an_unclean_exit() {
    let d = fresh_dir("clean-exit");
    let (out, ok) = run_child(&d, "clean_read_only");
    assert!(ok && out.contains("CLEAN_READ_ONLY_OK"), "{out}");
    // The next start finds the journal the clean exit could not remove: it says nothing about it.
    let (out, ok) = run_child(&d, "none");
    assert!(ok);
    assert!(out.contains("FRESH []"), "{out}");
    let reports = list(&d);
    assert!(reports.is_empty(), "{reports:?}");
    let _ = fs::remove_dir_all(&d);
}

/// A second install in the same process leaves no journal behind: the next start has nothing to
/// report about it.
#[test]
fn a_journal_left_behind_by_a_second_install_is_not_reported_as_an_unclean_exit() {
    let d = fresh_dir("install-twice");
    let (out, ok) = run_child(&d, "install_twice");
    assert!(ok, "{out}");
    let (out, ok) = run_child(&d, "none");
    assert!(ok);
    assert!(out.contains("FRESH []"), "{out}");
    let reports = list(&d);
    assert!(reports.is_empty(), "{reports:?}");
    let _ = fs::remove_dir_all(&d);
}

/// An idle session of another version that ended without a clean exit was most likely closed by
/// an update or an installer: it is not reported (#17890). The same version idle, or another
/// version in a command, while starting up, before its first startup step or with a journal
/// that stopped recording, still is.
#[test]
fn an_idle_unclean_exit_of_another_version_is_not_reported() {
    let d = fresh_dir("update-exit");
    fs::create_dir_all(&d).unwrap();
    let journal = |name: &str, version: &str, more: &[&str]| {
        let p = d.join(format!("{name}.jsonl"));
        let mut lines = vec![format!(r#"{{"start":"2026-11-15T16:01:58Z","version":"{version}"}}"#), r#"{"base":"new"}"#.to_string()];
        lines.extend(more.iter().map(|l| l.to_string()));
        fs::write(&p, lines.join("\n")).unwrap();
        p
    };
    let running = format!(r#"{{"phase":"{RUNNING}","ms":900}}"#);
    let idle = [running.as_str(), r#"{"run":"solid.box","params":{"length":1}}"#, r#"{"ok":true}"#];
    unclean_exit(&d, &build(), &journal("older-idle", "9.9.8", &idle));
    assert!(list(&d).is_empty(), "{:?}", list(&d));
    let in_command = [running.as_str(), r#"{"run":"solid.fillet","params":{"radius":1}}"#];
    unclean_exit(&d, &build(), &journal("older-busy", "9.9.8", &in_command));
    let starting = [r#"{"phase":"device creation","ms":400}"#];
    unclean_exit(&d, &build(), &journal("older-starting", "9.9.8", &starting));
    unclean_exit(&d, &build(), &journal("same-idle", "9.9.9", &idle));
    let mut messages: Vec<String> = list(&d).into_iter().map(|s| s.message).collect();
    messages.sort();
    assert_eq!(messages.len(), 3, "{messages:?}");
    assert!(messages.iter().any(|m| m.starts_with("SolidCraft 9.9.8") && m.contains("while running `solid.fillet`")), "{messages:?}");
    assert!(messages.iter().any(|m| m.starts_with("SolidCraft 9.9.8") && m.contains("during startup (device creation")), "{messages:?}");
    assert!(messages.iter().any(|m| m.starts_with("SolidCraft 9.9.9") && m.contains("between commands")), "{messages:?}");
    let _ = fs::remove_dir_all(&d);
    // Each on its own, as they would share the report above (the signature leaves out numbers):
    // a run with no startup step recorded never got up, so it did not end idle; and a journal
    // that stopped recording may have missed the command the app was in.
    let full = [running.as_str(), r#"{"full":true}"#];
    for (name, more) in [("older-no-phase", &[][..]), ("older-full", &full[..])] {
        let d = fresh_dir(name);
        fs::create_dir_all(&d).unwrap();
        let p = d.join(format!("{name}.jsonl"));
        let mut lines = vec![r#"{"start":"2026-11-15T16:01:58Z","version":"9.9.8"}"#.to_string(), r#"{"base":"new"}"#.to_string()];
        lines.extend(more.iter().map(|l| l.to_string()));
        fs::write(&p, lines.join("\n")).unwrap();
        unclean_exit(&d, &build(), &p);
        let messages: Vec<String> = list(&d).into_iter().map(|s| s.message).collect();
        assert!(messages.len() == 1 && messages[0].starts_with("SolidCraft 9.9.8"), "{name}: {messages:?}");
        let _ = fs::remove_dir_all(&d);
    }
}

/// A restart after a crash reads what the run left before it becomes a report: the changes after
/// its last copy, the command in flight, whether it died in the graphics. Only that run's journal,
/// by process id and time: process ids repeat.
#[test]
fn a_dead_session_says_what_its_copy_lacks() {
    let d = fresh_dir("dead-session");
    fs::create_dir_all(d.join("sessions")).unwrap();
    // As the app writes them: every line ends with a newline.
    let write = |name: &str, lines: &[&str]| fs::write(d.join("sessions").join(format!("{name}.jsonl")), format!("{}\n", lines.join("\n"))).unwrap();
    let header = r#"{"start":"2026-11-28T16:01:58Z","version":"9.9.9"}"#;
    write(
        "20261128-160158-4242-0",
        &[
            header,
            r#"{"base":{"autosave":"/r/1.sc"}}"#,
            r#"{"phase":"running","ms":900}"#,
            r#"{"run":"solid.box","params":{"length":1}}"#,
            r#"{"ok":true}"#,
            r#"{"run":"solid.fillet","params":{"radius":1}}"#,
        ],
    );
    write("20261128-160158-4343-0", &[header, r#"{"base":"new"}"#, r#"{"phase":"device creation","ms":400}"#]);
    write("20261128-160158-4444-0", &[header, r#"{"base":"new"}"#, r#"{"reported":"clean"}"#]);
    fs::write(d.join("sessions/20261128-160158-4545-0.jsonl"), format!("{header}\n{{\"base\":\"new\"}}\n{{\"run\":\"solid.box\",\"par")).unwrap();
    // The run's window, taken after every journal is written: it covers them all.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let run = crate::recovery::Run { pid: 4242, from: now - 86_400, to: now };
    let dead = dead_session(&d, &run).unwrap();
    assert_eq!(dead, DeadSession { changes_since_copy: 1, complete: true, in_flight: Some("solid.fillet".into()), graphics: false, native: false });
    // Another run with the same process id, long before: not this one's.
    assert_eq!(dead_session(&d, &crate::recovery::Run { pid: 4242, from: 1, to: 2 }), None);
    assert_eq!(dead_session(&d, &crate::recovery::Run { pid: 4243, ..run }), None);
    // Died while the graphics came up; one that ended cleanly has nothing to say.
    assert!(dead_session(&d, &crate::recovery::Run { pid: 4343, ..run }).unwrap().graphics);
    assert_eq!(dead_session(&d, &crate::recovery::Run { pid: 4444, ..run }), None);
    // A journal cut off in the middle of a line is not known to be complete.
    assert!(!dead_session(&d, &crate::recovery::Run { pid: 4545, ..run }).unwrap().complete);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn different_exit_codes_between_commands_keep_separate_reports() {
    let d = fresh_dir("exit-codes");
    fs::create_dir_all(&d).unwrap();
    let journal = d.join("session.jsonl");
    fs::write(&journal, r#"{"version":"9.9.9"}"#).unwrap();
    // The same idle session context, once closed by End task, twice by an access violation.
    for code in [1_i32, 0xC000_0005_u32.cast_signed(), 0xC000_0005_u32.cast_signed()] {
        fs::write(journal.with_extension("exit.json"), json!({ "code": code }).to_string()).unwrap();
        unclean_exit(&d, &build(), &journal);
    }
    let reports = list(&d);
    assert_eq!(reports.len(), 2);
    assert!(reports.iter().any(|s| s.count == 1 && s.message.contains("exit code 1)")));
    assert!(reports.iter().any(|s| s.count == 2 && s.message.contains("exit code 0xC0000005")));
    let _ = fs::remove_dir_all(&d);
}

/// A crash report names the kernel of the design it happened in, whatever the program runs on:
/// for a panic caught in a command, and for a run that died in a command on the design or on a
/// copy of it.
#[test]
fn a_crash_report_names_the_kernel_of_the_design() {
    for mode in ["own_kernel", "own_kernel_copy"] {
        let d = fresh_dir(mode);
        assert!(!run_child(&d, mode).1, "the child aborted");
        assert!(run_child(&d, "none").1);
        let kernels: std::collections::BTreeMap<String, Value> =
            list(&d).into_iter().map(|s| (s.kind.clone(), read(&d, &s.id).unwrap()["kernel"]["route"].clone())).collect();
        let want = ["command_panic", "unclean_exit"].map(|kind| (kind.to_string(), json!("all probe")));
        assert_eq!(kernels, want.into(), "{mode}");
        let _ = fs::remove_dir_all(&d);
    }
}

/// The same command that ends the app on two kernels is two reports, each naming its kernel, also where
/// the design came to its kernel by a command since the journal's base.
#[test]
fn the_same_abort_on_two_kernels_is_two_reports() {
    let d = fresh_dir("two_kernels");
    for mode in ["abort", "own_kernel_opened", "own_kernel_opened"] {
        assert!(!run_child(&d, mode).1, "the child aborted");
        assert!(run_child(&d, "none").1);
    }
    // The same again, in a program that asks the test kernel first for every design.
    let journal = [
        json!({"start": "2026-11-28T16:01:58Z", "version": "9.9.9", "kernel": {"route": "probe first, solidcore the rest"}}),
        json!({"base": "new"}),
        json!({"run": "diagnostics.crash_test", "params": {"mode": "abort"}}),
    ];
    fs::write(d.join("sessions/20261128-160158-4545-0.jsonl"), journal.map(|line| format!("{line}\n")).concat()).unwrap();
    assert!(run_child(&d, "none").1);
    let reports: std::collections::BTreeMap<String, (u64, Value)> = list(&d)
        .into_iter()
        .map(|s| {
            let report = read(&d, &s.id).unwrap();
            (report["kernel"]["route"].as_str().unwrap().to_owned(), (s.count, report["base_kernel"]["route"].clone()))
        })
        .collect();
    let want = [("all probe", 2, json!("all solidcore")), ("all solidcore", 1, Value::Null), ("probe first, solidcore the rest", 1, Value::Null)];
    assert_eq!(reports, want.map(|(route, count, base)| (route.to_owned(), (count, base))).into());
    let _ = fs::remove_dir_all(&d);
}

/// Work beside the window that began on solidcore and then opened a design on another kernel: the report
/// names both, so its replay begins where the work did.
#[test]
fn a_crash_beside_the_window_names_the_kernel_its_work_began_on() {
    let d = fresh_dir("kernel_beside");
    assert!(!run_child(&d, "own_kernel_opened_beside").1, "the child aborted");
    assert!(run_child(&d, "none").1);
    let (_, report) = only_report(&d);
    assert_eq!((&report["kernel"]["route"], &report["base_kernel"]["route"]), (&json!("all probe"), &json!("all solidcore")), "{report}");
    let _ = fs::remove_dir_all(&d);
}

/// A full journal still says that the design came to another kernel: a crash after that is this kernel's.
#[test]
fn a_full_journal_names_the_kernel_the_design_came_to() {
    let d = fresh_dir("full_kernel");
    fs::create_dir_all(d.join("sessions")).unwrap();
    let mut j = Journal::open(&d, &build(), now());
    let probe = solidcraft_kernel::held_kernel::WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
    let on_the_probe = Document { runs_on: solidcraft_doc::kernel_stamp::RunsOn::only(probe), ..Document::default() };
    j.bytes = MAX_JOURNAL_BYTES + 1;
    j.run("doc.open", &json!({}));
    j.follow(&std::sync::Arc::new(on_the_probe));
    let read = read_journal_file(j.file.as_ref().unwrap().try_clone().unwrap());
    assert_eq!((read.full, read.kernel.unwrap()["route"].as_str()), (true, Some("all probe")));
    drop(j);
    let _ = fs::remove_dir_all(&d);
}

/// A replay runs on the kernel the report names; one this build doesn't have is said, not passed over.
#[test]
fn a_report_is_replayed_on_the_kernel_it_names() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    let report = |route: &str| json!({"kernel": {"route": route, "versions": {}}});
    let probe = std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel);
    let opened = json!({"kernel": {"route": "all probe"}, "base_kernel": {"route": "all solidcore"}});
    let why = replay_on_its_kernel(&mut s, &opened).unwrap_err();
    assert!(why.contains("probe"), "no command puts it there again in this build: {why}");
    solidcraft_kernel::held_kernel::with_for_designs(probe, || {
        replay_on_its_kernel(&mut s, &report("all solidcore")).unwrap();
        assert_eq!(s.doc.runs_on.name(), None, "it ran on the program's");
        replay_on_its_kernel(&mut s, &opened).unwrap();
        assert_eq!(s.doc.runs_on.name(), None, "a command put it on the test kernel, and does so again");
        replay_on_its_kernel(&mut s, &report("all probe")).unwrap();
        assert_eq!(s.doc.runs_on.name(), Some("probe"));
        let held = s.model.state().bodies.iter().all(|b| b.body.held_body().is_some_and(|body| body.backend().0 == "probe"));
        assert!(held && s.model.state().bodies.len() == 1 && s.model.results.iter().all(|r| r.error.is_none()));
        let why = replay_on_its_kernel(&mut s, &report("all gone")).unwrap_err();
        assert!(why.contains("no kernel gone"), "{why}");
    });
}

#[test]
fn an_abort_is_reported_at_the_next_start_with_a_replay() {
    let d = fresh_dir("abort");
    let (started, ok) = run_child(&d, "abort");
    assert!(!ok, "the child aborted");
    assert!(list(&d).is_empty(), "no hook sees an abort");
    // The next start finds the journal nobody holds and tells about it.
    let (out, ok) = run_child(&d, "none");
    assert!(ok);
    let fresh: Vec<Value> = out.lines().find_map(|l| l.split_once("FRESH ").map(|x| x.1)).and_then(|j| serde_json::from_str(j).ok()).unwrap();
    assert_eq!(fresh.len(), 1, "{out}");
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "unclean_exit");
    assert!(s.message.contains("while running `diagnostics.crash_test`"), "{}", s.message);
    assert_eq!(v["app"]["version"], "9.9.9");
    // The kernel of the run that aborted, from its journal.
    assert_eq!(v["kernel"], serde_json::to_value(solidcraft_kernel::kernel_route()).unwrap(), "{v}");
    // From a new design: the box, then the command in flight.
    let replay: Value = serde_json::from_slice(&fs::read(v["replay_path"].as_str().unwrap()).unwrap()).unwrap();
    let ids: Vec<&str> = replay["commands"].as_array().unwrap().iter().map(|c| c["command"].as_str().unwrap()).collect();
    assert_eq!(ids, ["solid.box", "diagnostics.crash_test"], "read-only commands are not journaled");
    assert_eq!(replay["ids"], json!(printed_seed(&started, "BASE_IDS ")), "the id seed kept at the journal's base");
    assert!(v.get("design_path").is_none());
    // Told once: the start after that has nothing new.
    let (out, _) = run_child(&d, "none");
    assert!(out.contains("FRESH []"), "{out}");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_scratch_abort_names_the_command_and_replays_its_copy() {
    let dir = fresh_dir("scratch-abort");
    let (started, ok) = run_child(&dir, "scratch_abort");
    assert!(!ok && started.contains("SCRATCH_READY"), "{started}");
    let (out, ok) = run_child(&dir, "none");
    assert!(ok, "{out}");
    let (summary, report) = only_report(&dir);
    assert_eq!(summary.kind, "unclean_exit");
    assert_eq!(report["command"], json!({"command": "diagnostics.crash_test"}));
    assert!(summary.message.contains("while computing `diagnostics.crash_test` beside the window"), "{}", summary.message);
    let replay: Value = serde_json::from_slice(&fs::read(report["replay_path"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(
        replay["commands"],
        json!([
            {"command":"solid.box","params":{"length":10,"width":20,"height":30}},
            {"command":"solid.box","params":{"length":70,"width":80,"height":90}},
            {"command":"timeline.copy","params":{"features":[printed_seed(&started, "COPY_FEATURE ")]}},
            {"command":"diagnostics.crash_test","params":{"mode":"abort"}},
        ])
    );
    assert_eq!(replay["ids"], json!(printed_seed(&started, "BASE_IDS ")));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_copy_keeps_its_command_if_the_live_journal_rebases() {
    let dir = fresh_dir("copy-rebase");
    fs::create_dir_all(dir.join("sessions")).unwrap();
    let path = dir.join("sessions/copy-rebase.jsonl");
    // Both base records would yield valid, replayable prefixes. Only the generation changed.
    let prefix = format!("{}\n{}\n", json!({"version":"9.9.9"}), json!({"base":"new","generation":101}));
    let base = ComputeBase::Journal { generation: 100, bytes: prefix.len() as u64 };
    fs::write(&path, format!("{prefix}{}\n", json!({"phase":"opening file","ms":50}))).unwrap();

    let record = |id, thread| json!({"base":base,"commands":[],"running":{"command":id,"params":{"path":"private.sc"}},"thread":thread}).to_string();
    fs::write(path.with_extension("compute-1"), record("file.export", "export")).unwrap();
    fs::write(path.with_extension("compute-2"), record("doc.open", "file-load")).unwrap();
    fs::write(path.with_extension("compute-3"), "{\"running\":").unwrap();
    let mut named = read_journal(&path);
    named.use_compute(&path, Some("export"));
    assert_eq!(named.in_flight.unwrap()["command"], "file.export");

    unclean_exit(&dir, &build(), &path);
    let (summary, report) = only_report(&dir);
    assert!(summary.message.contains("while computing `doc.open` beside the window"), "{}", summary.message);
    assert_eq!(sig_of(&summary.id), Some(signature("unclean exit", "copy doc.open")));
    assert_eq!(report["command"], json!({"command":"doc.open"}));
    assert!(!summary.replayable);
    assert!(report.get("replay_path").is_none());
    assert!(!report.to_string().contains("private.sc"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_copy_command_is_still_named_during_its_follow_up_work() {
    let dir = fresh_dir("copy-follow-up");
    let (output, ok) = run_child(&dir, "copy_follow_up_abort");
    assert!(!ok && output.contains("COPY_FOLLOW_UP_READY"), "{output}");
    assert!(run_child(&dir, "none").1);
    let (_, report) = only_report(&dir);
    assert_eq!(report["command"], json!({"command":"document.inspect"}));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn render_settings_survive_unclean_exit_and_journal_replay() {
    let d = fresh_dir("render");
    assert!(!run_child(&d, "render").1);
    assert!(run_child(&d, "none").1);
    let (_, report) = only_report(&d);
    let replay: Value = serde_json::from_slice(&fs::read(report["replay_path"].as_str().unwrap()).unwrap()).unwrap();
    let commands = replay["commands"].as_array().unwrap();
    assert!(!commands.iter().any(|c| c["command"] == "render.settings.get"));
    assert_eq!(commands.iter().filter(|c| c["command"] == "render.settings.set").count(), 2);
    let mut recovered = Session::default();
    for command in commands {
        let id = command["command"].as_str().unwrap();
        if id != "diagnostics.crash_test" {
            recovered.execute(id, &command["params"]).unwrap();
        }
    }
    assert_eq!(recovered.doc.features.len(), 1);
    assert_eq!(recovered.doc.render.setups["Studio"].exposure_ev, 3.0);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn activating_a_component_is_journaled_so_the_replay_builds_in_the_same_component() {
    let d = fresh_dir("components");
    assert!(!run_child(&d, "components").1);
    assert!(run_child(&d, "none").1);
    let (_, report) = only_report(&d);
    let replay: Value = serde_json::from_slice(&fs::read(report["replay_path"].as_str().unwrap()).unwrap()).unwrap();
    let commands = replay["commands"].as_array().unwrap();
    assert_eq!(commands.iter().filter(|c| c["command"] == "component.activate").count(), 1, "{replay}");
    let mut recovered = Session::default();
    for command in commands {
        let id = command["command"].as_str().unwrap();
        if id != "diagnostics.crash_test" {
            recovered.execute(id, &command["params"]).unwrap();
        }
    }
    let bracket = recovered.doc.components.iter().find(|c| c.name == "Bracket").unwrap();
    assert_eq!(bracket.parent, 0, "the Bracket was made under the root");
    let _ = fs::remove_dir_all(&d);
}

/// A new design is journaled at once, not from the app's next frame: commands sent right after
/// `file.new` are in the replay, and the report names the command in flight, not `file.new`.
#[test]
fn commands_right_after_a_new_design_are_journaled() {
    let d = fresh_dir("new");
    assert!(!run_child(&d, "new").1);
    assert!(run_child(&d, "none").1);
    let (s, report) = only_report(&d);
    assert!(s.message.contains("while running `diagnostics.crash_test`"), "{}", s.message);
    let replay: Value = serde_json::from_slice(&fs::read(report["replay_path"].as_str().unwrap()).unwrap()).unwrap();
    let commands = replay["commands"].as_array().unwrap();
    let ids: Vec<&str> = commands.iter().map(|c| c["command"].as_str().unwrap()).collect();
    assert_eq!(ids, ["solid.box", "file.new", "solid.sphere", "diagnostics.crash_test"]);
    let mut recovered = Session::default();
    for command in commands {
        let id = command["command"].as_str().unwrap();
        if id != "diagnostics.crash_test" {
            recovered.execute(id, &command["params"]).unwrap();
        }
    }
    assert_eq!(recovered.doc.features.len(), 1, "the sphere, on the new design");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_crash_while_starting_up_names_the_step_and_the_renderer() {
    let d = fresh_dir("startup");
    let (_, ok) = run_child(&d, "startup");
    assert!(!ok, "the child aborted");
    let (_, ok) = run_child(&d, "none");
    assert!(ok);
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "unclean_exit");
    assert!(s.message.contains("during startup (device creation"), "{}", s.message);
    assert_eq!(v["location"], "unclean exit during startup: device creation");
    assert_eq!(v["startup_phase"]["step"], "device creation");
    assert_eq!(v["system"]["environment"], "Renderer: Vulkan Test GPU (driver 1.2.3)", "{v}");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_native_crash_is_reported_with_the_module_the_step_and_the_minidump() {
    let d = fresh_dir("native");
    let (_, ok) = run_child(&d, "native");
    assert!(!ok, "the child aborted");
    let (_, ok) = run_child(&d, "none");
    assert!(ok);
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "unclean_exit");
    assert!(s.message.contains("EXCEPTION_ACCESS_VIOLATION (0xC0000005) in igvk64.dll+0x64EA72 during startup (device creation"), "{}", s.message);
    assert_eq!(v["location"], "native exception in igvk64.dll+0x64EA72");
    assert_eq!(v["native"]["thread"], 4242);
    let bt: Vec<&str> = v["backtrace"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
    assert_eq!(bt[0], "0xC0000005 EXCEPTION_ACCESS_VIOLATION (read of 0x0000000000000010)");
    assert!(bt[1].contains("igvk64.dll+0x64EA72"), "{bt:?}");
    assert_eq!(fs::read(v["minidump_path"].as_str().unwrap()).unwrap(), b"MDMP fake");
    assert_eq!(v["files"]["minidump"], "minidump.dmp");
    // Nothing is left behind next to the journals.
    let left: Vec<_> = fs::read_dir(d.join("sessions")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert!(left.iter().all(|n| n.to_string_lossy().ends_with(".jsonl")), "{left:?}");
    // The same crash again is counted, not written again.
    let _ = run_child(&d, "native");
    let _ = run_child(&d, "none");
    let (s, _) = only_report(&d);
    assert_eq!(s.count, 2);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_crash_signal_is_reported_with_its_thread_and_its_walk_up_the_stack() {
    let d = fresh_dir("signal");
    let (_, ok) = run_child(&d, "signal");
    assert!(!ok, "the child aborted");
    let (_, ok) = run_child(&d, "none");
    assert!(ok);
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "unclean_exit");
    assert!(s.message.contains("segmentation fault (SIGSEGV) in libAGXMetalG13X.dylib+0x1A2B3C during startup (device creation"), "{}", s.message);
    assert_eq!(v["native"]["signal"], "SIGSEGV");
    assert_eq!(v["exit_status"], json!({ "signal": 11 }));
    let bt: Vec<&str> = v["backtrace"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
    assert_eq!(bt[0], "SIGSEGV segmentation fault (read of 0x0000000000000010 (SEGV_MAPERR))");
    assert_eq!(bt[2], "on thread 4242 (main)");
    assert_eq!(bt[3], "libAGXMetalG13X.dylib+0x1A2B3C");
    // Frames that aren't text are dropped, long ones cut, and only so many kept.
    assert_eq!(bt[4], format!("{}… (5000 bytes)", "x".repeat(300)));
    assert_eq!(bt[5], "solidcraft+0x0 frame0");
    assert_eq!(bt.len(), 3 + MAX_FRAMES, "{bt:?}");
    assert!(v.get("minidump_path").is_none(), "{v}");
    let _ = fs::remove_dir_all(&d);
}

/// The next start names the app's own frames of a native crash from the package's symbol index, when
/// it is the build that crashed; else, and without a readable index, they stay numbers (#46727).
#[test]
fn a_native_crash_names_the_apps_own_functions_when_the_same_build_starts_next_46727() {
    use crate::crash_symbols::tests::{INDEX, gzipped};
    let exe = std::env::current_exe().unwrap().file_name().unwrap().to_str().unwrap().to_owned();
    let walk = ["libsystem_kernel.dylib+0x1000".to_string(), format!("{exe}+0x1234"), format!("{exe}+0x2000 _mh_execute_header+0x2000")];
    let report = |name: &str, build: Build, index: &[u8]| {
        let d = fresh_dir(name);
        let (_, ok) = run_child(&d, "signal");
        assert!(!ok, "the child aborted");
        let journal = dead_journals(&d).pop().unwrap();
        fs::write(
            native_paths_for(&journal).0,
            json!({"signal": "SIGABRT", "number": 6, "code": "SIGABRT", "name": "abort", "frames": walk}).to_string(),
        )
        .unwrap();
        let path = d.join("index.sym.gz");
        fs::write(&path, index).unwrap();
        INDEX.set(Some(path));
        unclean_exit(&d, &build, &journal);
        INDEX.set(None);
        let (_, v) = only_report(&d);
        assert_eq!(v["native"]["frames"], json!(walk), "what the handler wrote is kept");
        let bt: Vec<String> = v["backtrace"].as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_owned()).collect();
        let _ = fs::remove_dir_all(&d);
        bt[bt.len() - walk.len()..].to_vec()
    };
    let index = gzipped(&format!(
        "solidcraft-symbols 1\narch {}\nanchor 0x100001000\ntext 0x100003000\n0000000100001000 first\n0000000100002000 second\n",
        std::env::consts::ARCH
    ));
    assert_eq!(report("named", build(), &index), [walk[0].clone(), format!("{exe}+0x1234 first"), format!("{exe}+0x2000 first")]);
    assert_eq!(report("named-version", Build { version: "0.0.0-other", ..build() }, &index), walk);
    assert_eq!(report("named-commit", Build { commit: "other", ..build() }, &index), walk);
    assert_eq!(report("named-damaged", build(), &index[..index.len() / 2]), walk);
    assert_eq!(report("named-not-an-index", build(), b"not gzip"), walk);
}

/// A run is this build only when its journal says so in version, commit and architecture.
#[test]
fn a_run_of_another_build_or_architecture_is_not_this_build() {
    let b = build();
    let header = json!({"version": b.version, "commit": b.commit, "arch": std::env::consts::ARCH});
    assert!(same_build(&header, &b));
    for (key, other) in [("version", json!("0.0.0-other")), ("commit", json!("other")), ("arch", json!("other")), ("arch", Value::Null)] {
        let mut header = header.clone();
        header[key] = other;
        assert!(!same_build(&header, &b), "{header}");
    }
}

/// A lost graphics device leaves a report the next start offers (#4172): with the run's renderer
/// and which run it was, and not an unclean exit as well. The same loss again is counted.
#[test]
fn a_lost_graphics_device_leaves_a_report_the_next_start_offers() {
    let d = fresh_dir("device_lost");
    let (out, ok) = run_child(&d, "device_lost");
    assert!(ok, "{out}");
    assert!(out.contains("DEVICE_LOST Some("), "{out}");
    let (out, ok) = run_child(&d, "none");
    assert!(ok);
    let fresh = out.lines().find_map(|l| l.split_once("FRESH ").map(|x| x.1)).unwrap_or_else(|| panic!("{out}"));
    assert!(fresh.contains("\"device_lost\""), "the next start is told about it: {fresh}");
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "device_lost");
    assert!(s.graphics_failure);
    assert!(s.message.contains("Lost: Device lost (vkQueueSubmit 17)"), "{}", s.message);
    assert_eq!(s.renderer.as_deref(), Some("Renderer: Vulkan Test GPU (IntegratedGpu, driver Test Corp 1.2.3), MSAA 4x"));
    assert!(v["run"]["pid"].as_u64().is_some() && v["run"]["start"].as_str().is_some(), "{v}");
    assert!(v.get("startup_phase").is_none(), "not a startup crash: {v}");
    let _ = run_child(&d, "device_lost");
    let _ = run_child(&d, "none");
    let (s, _) = only_report(&d);
    assert_eq!(s.count, 2, "the same loss again is counted");
    let _ = fs::remove_dir_all(&d);
}

/// A graphics failure is a lost device, a death in a graphics startup step, or a native crash in
/// a graphics driver; a crash in a command or a native one in another module is not.
#[test]
fn graphics_failures_are_told_apart_from_other_crashes() {
    assert!(graphics_failure(&json!({"kind": "device_lost"})));
    // A device replaced in place still counts as a graphics failure, though nothing closed.
    assert!(graphics_failure(&json!({"kind": "device_lost_recovered"})));
    assert!(graphics_failure(&json!({"kind": "unclean_exit", "startup_phase": {"step": "device creation"}})));
    assert!(graphics_failure(&json!({"kind": "unclean_exit", "native": {"module": "C:\\Windows\\System32\\DriverStore\\igvk64.dll"}})));
    assert!(graphics_failure(&json!({"kind": "unclean_exit", "native": {"module": "C:\\Windows\\System32\\nvoglv64.dll"}})));
    assert!(!graphics_failure(&json!({"kind": "unclean_exit", "startup_phase": {"step": "design"}})));
    assert!(!graphics_failure(&json!({"kind": "unclean_exit", "native": {"module": "C:\\Program Files\\SolidCraft\\solidcraft.exe"}})));
    assert!(!graphics_failure(&json!({"kind": "unclean_exit"})));
    assert!(!graphics_failure(&json!({"kind": "command_panic", "startup_phase": {"step": "device creation"}})));
}

/// A run that died in the "window" step (eframe making the window, its surface and the device)
/// died in the graphics coming up, as the finer steps inside it do; "app setup", after, did not.
#[test]
fn a_death_while_making_the_window_is_a_graphics_failure() {
    assert!(GRAPHICS_STEPS.contains(&"window"));
    assert!(graphics_failure(&json!({"kind": "unclean_exit", "startup_phase": {"step": "window"}})));
    assert!(!graphics_failure(&json!({"kind": "unclean_exit", "startup_phase": {"step": "app setup"}})));
}

/// The same for the journal a restart reads ([`dead_session`]): a death in "window" is graphics.
#[test]
fn a_dead_session_in_the_window_step_is_a_graphics_death() {
    let d = fresh_dir("dead-session-window");
    fs::create_dir_all(d.join("sessions")).unwrap();
    let header = r#"{"start":"2026-11-28T16:01:58Z","version":"9.9.9"}"#;
    for (pid, step) in [(5151, "window"), (5252, "app setup")] {
        let lines = format!("{header}\n{{\"base\":\"new\"}}\n{{\"phase\":\"{step}\",\"ms\":400}}\n");
        fs::write(d.join("sessions").join(format!("20261128-160158-{pid}-0.jsonl")), lines).unwrap();
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let run = crate::recovery::Run { pid: 5151, from: now - 86_400, to: now };
    assert!(dead_session(&d, &run).unwrap().graphics);
    assert!(!dead_session(&d, &crate::recovery::Run { pid: 5252, ..run }).unwrap().graphics);
    let _ = fs::remove_dir_all(&d);
}

/// The renderer line reads back as the API, adapter, device type and driver, in the form the
/// adapter step and the running app write it and in earlier releases' form.
#[test]
fn a_renderer_line_reads_back_as_api_adapter_and_driver() {
    let g = graphics("Renderer: Vulkan Intel(R) UHD Graphics 620 (IntegratedGpu, driver Intel Corporation 31.0.101.2111)").unwrap();
    assert_eq!((g.api.as_str(), g.api_id()), ("Vulkan", Some("vulkan")));
    assert_eq!(g.adapter, "Intel(R) UHD Graphics 620");
    assert_eq!(g.device_type.as_deref(), Some("IntegratedGpu"));
    assert_eq!(g.driver.as_deref(), Some("Intel Corporation 31.0.101.2111"));
    let g = graphics("Renderer: Dx12 Microsoft Basic Render Driver (Cpu, driver  ), MSAA 1x").unwrap();
    assert_eq!(
        (g.api_id(), g.adapter.as_str(), g.device_type.as_deref(), g.driver),
        (Some("dx12"), "Microsoft Basic Render Driver", Some("Cpu"), None)
    );
    // Earlier releases: the driver's name alone, then MSAA.
    let g = graphics("Renderer: Gl NVIDIA GeForce GT 220 (nvidia), MSAA 4x").unwrap();
    assert_eq!((g.api_id(), g.adapter.as_str(), g.device_type, g.driver.as_deref()), (Some("gl"), "NVIDIA GeForce GT 220", None, Some("nvidia")));
    // A driver's own brackets stay in it.
    let g = graphics("Renderer: Vulkan llvmpipe (LLVM 19.1.7, 256 bits) (Cpu, driver llvmpipe Mesa 25.0 (LLVM 19.1.7)), MSAA 4x").unwrap();
    assert_eq!(g.adapter, "llvmpipe (LLVM 19.1.7, 256 bits)");
    assert_eq!((g.device_type.as_deref(), g.driver.as_deref()), (Some("Cpu"), Some("llvmpipe Mesa 25.0 (LLVM 19.1.7)")));
    let g = graphics("Renderer: Vulkan Test GPU (driver 1.2.3)").unwrap();
    assert_eq!((g.adapter.as_str(), g.driver.as_deref()), ("Test GPU", Some("1.2.3")));
    assert_eq!(graphics("Renderer: CPU"), None);
    assert_eq!(graphics("Renderer: test"), None);
    assert_eq!(graphics(""), None);
}

#[test]
fn a_window_surface_after_startup_is_not_a_startup_crash() {
    let d = fresh_dir("late_surface");
    let (_, ok) = run_child(&d, "late_surface");
    assert!(!ok, "the child aborted");
    let (_, ok) = run_child(&d, "none");
    assert!(ok);
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "unclean_exit");
    assert!(!s.message.contains("during startup"), "{}", s.message);
    assert!(s.message.contains("between commands"), "{}", s.message);
    assert!(v.get("startup_phase").is_none(), "{v}");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn startup_steps_survive_a_rebase_and_running_ends_startup() {
    let d = fresh_dir("rebase");
    fs::create_dir_all(d.join("sessions")).unwrap();
    let mut j = Journal::open(&d, &build(), now());
    j.phase = Some(json!({"phase": "first frame", "ms": 5}).to_string());
    j.environment = Some(json!({"environment": "Renderer: X"}).to_string());
    j.start_at(&json!("new"), 1, None, None);
    // Read through the journal's own handle, as `read_live_journal` does: Windows refuses a
    // second handle on a live journal's locked range (#1448).
    let r = read_journal_file(j.file.as_ref().unwrap().try_clone().unwrap());
    assert_eq!(r.phase, Some(("first frame".to_string(), 5)));
    assert_eq!(r.environment.as_deref(), Some("Renderer: X"));
    j.write(&json!({"phase": RUNNING, "ms": 9}).to_string());
    let r = read_journal_file(j.file.as_ref().unwrap().try_clone().unwrap());
    assert_eq!(r.phase, Some((RUNNING.to_string(), 9)));
    assert!(from_journal(r).fields.get("startup_phase").is_none(), "a running app is past startup");
    drop(j);
    let _ = fs::remove_dir_all(&d);
}

/// An old weld library given as a text may hold welders' certificates: nothing of them stands in the journal.
#[test]
fn an_old_weld_library_given_as_text_leaves_no_certificate_in_the_journal() {
    use std::io::{Read, Seek, SeekFrom};
    let d = fresh_dir("old-certificates");
    fs::create_dir_all(d.join("sessions")).unwrap();
    let mut j = Journal::open(&d, &build(), now());
    let library = json!({"certificates": [{"welder_id": "W-07", "certificate_no": "C-1", "name": "Example Welder"}]});
    j.run("solid.box", &json!({"length": 1, "name": "Welder cart"}));
    j.done(&Ok(()), true);
    j.run("weld.library.import", &json!({"text": library.to_string()}));
    let mut file = j.file.as_ref().unwrap().try_clone().unwrap();
    let mut text = String::new();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.read_to_string(&mut text).unwrap();
    assert!(text.contains("Welder cart") && text.contains("weld.library.import"), "{text}");
    assert_eq!(text.matches("params_omitted").count(), 1, "{text}");
    for word in ["W-07", "C-1", "Example Welder"] {
        assert!(!text.contains(word), "{word}: {text}");
    }
    drop(file);
    drop(j);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_journal_reads_back_its_base_commands_and_the_one_in_flight() {
    let d = fresh_dir("journal");
    fs::create_dir_all(&d).unwrap();
    let p = d.join("j.jsonl");
    let lines = [
        r#"{"start":"2026-10-12T10:00:00Z","version":"1.0"}"#,
        r#"{"base":"new"}"#,
        r#"{"run":"solid.box","params":{"length":1}}"#,
        r#"{"ok":true}"#,
        r#"{"base":{"autosave":"/tmp/a.solidcraft"}}"#,
        r#"{"run":"solid.fillet","params":{"radius":1}}"#,
        r#"{"ok":false,"error":"no edges"}"#,
        "not json",
        r#"{"run":"solid.shell","params":{"thickness":1}}"#,
        r#"{"ok":true}"#,
        r#"{"run":"solid.extrude","params_omitted":true}"#,
    ];
    fs::write(&p, lines.join("\n")).unwrap();
    let j = read_journal(&p);
    assert_eq!(j.header["version"], "1.0");
    assert_eq!(j.base, json!({"autosave": "/tmp/a.solidcraft"}));
    assert_eq!(j.replay, vec![json!({"command": "solid.shell", "params": {"thickness": 1}})], "failed commands change nothing");
    assert_eq!(j.recent.len(), 2);
    assert_eq!(j.recent[0]["error"], "no edges");
    assert_eq!(j.in_flight.unwrap()["command"], "solid.extrude");
    assert!(!j.complete, "omitted parameters make the replay incomplete");
    assert!(!j.reported);
    let _ = fs::remove_dir_all(&d);
}

fn fake_report(dir: &Path, secs: u64, sig: u64, kind: &str) -> String {
    let id = format!("{}-{sig:016x}", stamp(secs));
    fs::create_dir_all(dir.join(&id)).unwrap();
    let f = dir.join(&id).join("report.json");
    fs::write(&f, json!({"format": FORMAT, "id": id, "kind": kind, "message": "m", "count": 1, "first_seen": utc(secs)}).to_string()).unwrap();
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    File::options().write(true).open(&f).unwrap().set_modified(t).unwrap();
    id
}

/// A report folder an earlier release wrote holds `design.solidcraft`: still found.
#[test]
fn a_report_from_an_earlier_release_still_finds_its_design() {
    let d = fresh_dir("legacy-design");
    let id = fake_report(&d, 1_700_000_000, 7, "command_panic");
    fs::write(d.join(&id).join("design.solidcraft"), solidcraft_io::write_design(&solidcraft_doc::Document::default()).unwrap()).unwrap();
    let v = read(&d, &id).unwrap();
    assert!(v["design_path"].as_str().unwrap().ends_with("design.solidcraft"), "{v}");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn reports_stay_within_their_limits() {
    let d = fresh_dir("limits");
    let t0 = 1_790_000_000;
    let old = fake_report(&d, t0 - (MAX_AGE_DAYS + 1) * 86_400, 1, "panic");
    let recovered = fake_report(&d, t0 - 100, 2, "kernel_panic_recovered");
    let mut ids = Vec::new();
    for i in 0..MAX_REPORTS as u64 {
        ids.push(fake_report(&d, t0 - 50 + i, 100 + i, "panic"));
    }
    prune(&d, t0);
    let left: Vec<String> = list(&d).into_iter().map(|s| s.id).collect();
    assert_eq!(left.len(), MAX_REPORTS);
    assert!(!left.contains(&old), "expired");
    assert!(!left.contains(&recovered), "recovered kernel panics go before real crashes");
    // One more: the oldest goes.
    let newest = fake_report(&d, t0 + 10, 999, "panic");
    prune(&d, t0 + 10);
    let left: Vec<String> = list(&d).into_iter().map(|s| s.id).collect();
    assert_eq!(left.len(), MAX_REPORTS);
    assert_eq!(left.first(), Some(&newest), "newest first");
    assert!(!left.contains(&ids[0]));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn hostile_crash_folders_never_panic() {
    let d = fresh_dir("hostile");
    fs::create_dir_all(d.join("sessions")).unwrap();
    let good = fake_report(&d, 1_790_000_000, 7, "panic");
    // Junk: a report that is not JSON, one that is an array, stray files and folders.
    let broken = format!("{}-{:016x}", stamp(1_790_000_001), 8u64);
    fs::create_dir_all(d.join(&broken)).unwrap();
    fs::write(d.join(&broken).join("report.json"), b"\xff\xfe{{{").unwrap();
    let array = format!("{}-{:016x}", stamp(1_790_000_002), 9u64);
    fs::create_dir_all(d.join(&array)).unwrap();
    fs::write(d.join(&array).join("report.json"), "[1,2]").unwrap();
    fs::create_dir_all(d.join("..evil")).unwrap();
    fs::write(d.join("notes.txt"), "x").unwrap();
    fs::write(d.join("sessions").join("junk.jsonl"), b"\x00\x01garbage\n{\"run\":5}\n{\"ok\":\"yes\"}").unwrap();
    let all = list(&d);
    assert_eq!(all.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), [good.as_str()]);
    for id in ["", "../..", "..", "a/b", &"x".repeat(500), &broken] {
        assert!(read(&d, id).is_err(), "{id}");
        assert_eq!(clear(&d, Some(id)), usize::from(id == broken), "{id}");
    }
    let j = read_journal(&d.join("sessions").join("junk.jsonl"));
    assert!(j.replay.is_empty());
    assert!(read_journal(&d.join("missing.jsonl")).replay.is_empty());
    for (loc, msg) in [("", ""), ("x", &"é".repeat(5000))] {
        let _ = signature(loc, msg);
        let _ = limited(msg, 7);
    }
    assert!(frames("garbage\n  at nothing\n 99999999999999999999: x").len() <= MAX_FRAMES);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn signatures_ignore_numbers_but_not_places() {
    assert_eq!(signature("a.rs:1", "face 12 of 40"), signature("a.rs:1", "face 7 of 3"));
    assert_ne!(signature("a.rs:1", "face 12"), signature("a.rs:2", "face 12"));
    assert_ne!(signature("a.rs:1", "edge"), signature("a.rs:1", "face"));
}

/// A graphics device reset met first by a queue write panics inside wgpu-core (#10240, #6528):
/// that is the device loss, which the app restarts after, not a crash to report. The same words
/// from anywhere else, and wgpu's other panics, still are.
#[test]
fn a_lost_graphics_device_met_inside_wgpu_is_not_a_crash() {
    let lost = "called `Result::unwrap()` on an `Err` value: Lost";
    let windows = r"C:\Users\runneradmin\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\wgpu-core-30.0.1\src\device\queue.rs:503";
    let linux = "/home/runner/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/wgpu-core-30.0.1/src/device/queue.rs:503";
    assert!(graphics_device_lost(lost, windows, None));
    assert!(graphics_device_lost(lost, linux, None));
    assert!(!graphics_device_lost(lost, "crates/gpu/src/view.rs:3189", None), "not inside wgpu");
    assert!(!graphics_device_lost("called `Result::unwrap()` on an `Err` value: OutOfMemory", linux, None));
    assert!(!graphics_device_lost("Error in Queue::submit: Validation Error", linux, None));
    assert!(!graphics_device_lost(lost, "/home/runner/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/wgpu-30.0.1/src/api/queue.rs:1", None));
    // egui-wgpu's panic when a frame of the UI gets no staging buffer, which the window's painter
    // catches (`window-gpu`'s `upload_buffers`) on the thread that draws the windows (#42766).
    let refused = "Failed to create staging buffer for index data. Index count: 140949. Required index buffer size: 563796. Actual size 1126536 and capacity: 1126536 (bytes)";
    let vendored = r"vendor\egui\crates\egui-wgpu\src\renderer.rs:1095";
    let main = Some("main");
    assert!(graphics_device_lost(refused, vendored, main));
    assert!(graphics_device_lost(&refused.replace("index", "vertex"), "vendor/egui/crates/egui-wgpu/src/renderer.rs:1142", main));
    assert!(!graphics_device_lost(refused, vendored, Some("picture")), "a thread that doesn't survive it");
    assert!(!graphics_device_lost(refused, "crates/viewport-gpu/src/view.rs:10", main), "not inside egui-wgpu");
    assert!(!graphics_device_lost("index out of bounds", vendored, main), "another panic there");
    // wgpu's panic for a lost device's poll, on the thread that releases it and survives it
    // (#27752). The same panic on another thread (a frame, a plugin screen's poll) ends the app
    // and is still a crash, as are wgpu's other fatal errors.
    let backend = "~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/wgpu-30.0.2/src/backend/wgpu_core.rs:1924";
    let poll = "Error in Device::poll: Validation Error\n\nCaused by:\n  Parent device is lost\n";
    let releasing = Some("lost device");
    assert!(graphics_device_lost(poll, backend, releasing));
    assert!(graphics_device_lost(poll, backend, Some("viewport pipelines")), "the startup check survives it");
    assert!(!graphics_device_lost(poll, backend, Some("main")), "a poll the thread doesn't survive");
    assert!(!graphics_device_lost(poll, backend, None));
    let submit = "Error in Queue::submit: Validation Error\n\nCaused by:\n  Parent device is lost\n";
    assert!(!graphics_device_lost(submit, backend, releasing), "only the poll is survived");
    assert!(!graphics_device_lost(poll, "crates/window-gpu/src/painter.rs:790", releasing), "not inside wgpu");
    assert!(!graphics_device_lost("Error in Device::poll: Validation Error\n\nCaused by:\n  Out of memory\n", backend, releasing));
    // wgpu-hal's Vulkan swap chain dropped with a frame still taken, on the thread that releases
    // the lost device's surfaces and survives it (#28986); the same panic elsewhere is a crash.
    let swapchain = r"C:\Users\u\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\wgpu-hal-30.0.2\src\vulkan\swapchain\native.rs:400";
    let taken = "Trying to destroy a SwapchainAcquireSemaphore that is still in use by a SurfaceTexture";
    assert!(graphics_device_lost(taken, swapchain, releasing));
    assert!(!graphics_device_lost(taken, swapchain, Some("main")), "a drop the thread doesn't survive");
    assert!(!graphics_device_lost(taken, swapchain, None));
    assert!(!graphics_device_lost(taken, "crates/window-gpu/src/painter.rs:779", releasing), "not inside wgpu-hal");
}

#[test]
fn dates_are_formatted_in_utc() {
    assert_eq!(utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(utc(1_791_656_982), "2026-10-10T18:29:42Z");
    assert_eq!(stamp(1_791_656_982), "20261010-182942");
}

#[test]
fn backtraces_lose_the_panic_machinery_and_the_home_folder() {
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| "/home/u".into());
    let bt = format!(
        "   0: std::backtrace::Backtrace::force_capture\n             at /rustc/abc123/library/std/src/backtrace.rs:312:13\n   1: hook\n   1: {{closure#3}}\n   1: <alloc::boxed::Box<F,A> as core::ops::function::Fn<Args>>::call\n   2: std::panicking::rust_panic_with_hook\n   3: core::panicking::panic_fmt\n   4: solidcraft_kernel::fillet::blend\n             at {home}/src/kernel/fillet.rs:10:5\n   5: do_call<F>\n             at /rustc/abc/library/std/src/panicking.rs:1:1\n   5: std::sys::backtrace::__rust_begin_short_backtrace\n   6: main"
    );
    assert_eq!(frames(&bt), ["solidcraft_kernel::fillet::blend (~/src/kernel/fillet.rs:10:5)"]);
}

#[test]
fn without_install_nothing_is_recorded() {
    // Tests, the CLI and the web build never install the hook: commands cost nothing extra.
    let mut s = Session { crash_journal: true, ..Default::default() };
    s.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1})).unwrap();
    assert!(!enabled());
    assert!(PENDING.with(|p| p.borrow().is_empty()));
}

/// A window closed while it was stuck in one frame (#29140): its journal ends in that frame, and
/// the next start's report names what the window was doing. A frame that ended is not named.
#[test]
fn a_run_ended_while_its_window_was_stuck_says_what_it_was_doing() {
    let d = fresh_dir("stuck");
    let (_, ok) = run_child(&d, "stuck");
    assert!(!ok, "the child was killed");
    let (out, ok) = run_child(&d, "none");
    assert!(ok, "{out}");
    let (s, v) = only_report(&d);
    assert_eq!(s.kind, "unclean_exit");
    let what = "running engine.execute solid.fillet (in the step \"control jobs\", idle)";
    assert!(s.message.ends_with(&format!("between commands, the window not responding (3.0 s in one frame, {what})")), "{}", s.message);
    assert_eq!(v["window_stuck"], json!({"in": what, "ms": 3012}));
    let _ = fs::remove_dir_all(&d);
    // The frame ended before the run did; and a stuck frame is no idle close by an update.
    let d = fresh_dir("unstuck");
    fs::create_dir_all(&d).unwrap();
    let journal = |name: &str, version: &str, more: &[&str]| {
        let p = d.join(format!("{name}.jsonl"));
        let mut lines = vec![format!(r#"{{"start":"2026-11-15T16:01:58Z","version":"{version}"}}"#), r#"{"base":"new"}"#.to_string()];
        lines.extend(more.iter().map(|l| l.to_string()));
        fs::write(&p, lines.join("\n")).unwrap();
        p
    };
    let running = format!(r#"{{"phase":"{RUNNING}","ms":900}}"#);
    let stuck = r#"{"stuck":"after the step \"model scene\" (idle)","ms":3001}"#;
    unclean_exit(&d, &build(), &journal("ended", "9.9.9", &[running.as_str(), stuck, r#"{"stuck":null,"ms":3400}"#]));
    let (s, v) = only_report(&d);
    assert!(!s.message.contains("not responding"), "{}", s.message);
    assert!(v.get("window_stuck").is_none(), "{v}");
    let _ = fs::remove_dir_all(&d);
    let d = fresh_dir("stuck-older");
    fs::create_dir_all(&d).unwrap();
    let p = d.join("older.jsonl");
    fs::write(&p, [r#"{"start":"2026-11-15T16:01:58Z","version":"9.9.8"}"#, r#"{"base":"new"}"#, running.as_str(), stuck].join("\n")).unwrap();
    unclean_exit(&d, &build(), &p);
    let (s, _) = only_report(&d);
    assert!(s.message.contains("the window not responding (3.0 s in one frame, after the step \"model scene\" (idle))"), "{}", s.message);
    let _ = fs::remove_dir_all(&d);
}
