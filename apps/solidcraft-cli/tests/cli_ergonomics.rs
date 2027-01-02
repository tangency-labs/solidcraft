//! CLI ergonomics and flag safety tests for `mcp`, `snapshot`, `thumbnail`, `run`, and `exec`.

use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("solidcraft-cli-ergonomics-{tag}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cli() -> Command {
    crate::cli_support::command()
}

fn json_output(output: Output) -> Value {
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

fn stl_triangles(path: &Path) -> u32 {
    let bytes = std::fs::read(path).unwrap();
    u32::from_le_bytes(bytes[80..84].try_into().unwrap())
}

fn parametric_design(scratch: &Scratch) -> PathBuf {
    let script = scratch.0.join("parametric.json");
    std::fs::write(
        &script,
        json!({"commands": [
            {"command": "parameters.add", "params": {"name": "width", "expression": "20 mm"}},
            {"command": "parameters.add", "params": {"name": "depth", "expression": "10 mm"}},
            {"command": "solid.box", "params": {"length": "width", "width": "depth", "height": 5}}
        ]})
        .to_string(),
    )
    .unwrap();
    let design = scratch.0.join("parametric.sc");
    let saved = cli().env("SOLIDCRAFT_GPU", "cpu").arg("run").arg(&script).arg("--save").arg(&design).arg("--quiet").output().unwrap();
    assert!(saved.status.success(), "{}", String::from_utf8_lossy(&saved.stderr));
    design
}

/// Same parametric design saved in-process for non-thumbnail CLI tests (no GPU thumbnail render).
fn parametric_design_no_thumb(scratch: &Scratch) -> PathBuf {
    let mut s = crate::cli_support::session();
    s.run_script(&json!({"commands": [
        {"command": "parameters.add", "params": {"name": "width", "expression": "20 mm"}},
        {"command": "parameters.add", "params": {"name": "depth", "expression": "10 mm"}},
        {"command": "solid.box", "params": {"length": "width", "width": "depth", "height": 5}}
    ]}))
    .unwrap();
    let design = scratch.0.join("parametric.sc");
    s.execute("file.save_as", &json!({"path": design})).unwrap();
    design
}

fn run_with_stdin(args: &[&str], input: &str) -> Output {
    let mut child = cli().args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    child.wait_with_output().unwrap()
}

#[test]
fn mcp_rejects_unknown_flags_and_missing_values() {
    let cases: [(&[&str], &str); 6] = [
        (&["--conect", "127.0.0.1:1234"], "mcp doesn't take --conect"),
        (&["--compcat"], "mcp doesn't take --compcat"),
        (&["--allow-paths", "/tmp"], "mcp doesn't take --allow-paths"),
        (&["stray-arg"], "mcp doesn't take stray-arg"),
        (&["--connect"], "mcp: --connect needs a value"),
        (&["--in"], "mcp: --in needs a value"),
    ];
    for (extra, expected) in cases {
        let output = cli().arg("mcp").args(extra).stdin(Stdio::null()).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{extra:?}");
        assert!(output.stdout.is_empty(), "{extra:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected), "{extra:?}: {stderr}");
    }
    let structured = cli().args(["mcp", "--headless", "--structured"]).stdin(Stdio::null()).output().unwrap();
    assert!(structured.status.success(), "{}", String::from_utf8_lossy(&structured.stderr));
}

/// `exec` and a script step take their parameters as an object: text or a list is refused, not
/// run as no parameters.
#[test]
fn parameters_that_are_not_an_object_are_refused_by_exec_and_run() {
    let dir = Scratch::new("params-not-object");
    let saved = dir.0.join("sketch.sc");
    let output = cli().args(["exec", "sketch.create", r#""{\"plane\": \"XZ\"}""#, "--save"]).arg(&saved).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("params must be a JSON object"), "{stderr}");
    assert!(!saved.exists());
    let script = dir.0.join("listed.json");
    std::fs::write(&script, json!([{"command": "sketch.create", "params": [{"plane": "XZ"}]}]).to_string()).unwrap();
    let output = cli().arg("run").arg(&script).arg("--save").arg(&saved).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("step 1 (sketch.create): `params` must be an object"), "{stderr}");
    assert!(!saved.exists());
}

/// An option that names one file or one value is refused when given twice: all but the first
/// were left out without a word.
#[test]
fn an_option_given_twice_is_refused_instead_of_using_the_first() {
    let dir = Scratch::new("option-twice");
    let design = parametric_design(&dir);
    let (design, a, b) = (design.to_str().unwrap(), dir.0.join("a.sc"), dir.0.join("b.sc"));
    let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
    let cases: [(&[&str], &str); 16] = [
        (&["run", "--in", design, "--save", a, "--save", b], "run: --save may be given only once"),
        (&["run", "--in", design, "--in", b], "run: --in may be given only once"),
        (&["run", "--in", design, "--json-out", a, "--json-out", b], "run: --json-out may be given only once"),
        (&["run", "--in", design, "--profile-out", a, "--profile-out", b], "--profile-out may be given only once"),
        (&["eval", design, "--profile-out", a, "--profile-out", b], "--profile-out may be given only once"),
        (&["eval", "--in", design, "--in", b], "eval: --in may be given only once"),
        (&["eval", design, "--json-out", a, "--json-out", b], "eval: --json-out may be given only once"),
        (&["script", design, "--out", a, "--out", b], "script: --out may be given only once"),
        (&["export-snapshot", design, "--out", a, "--out", b], "export-snapshot: --out may be given only once"),
        (&["check", design, "--json-out", a, "--json-out", b], "check: --json-out may be given only once"),
        (&["snapshot", design, "--out", a, "--out", b], "snapshot: --out may be given only once"),
        (&["snapshot", design, "--out", a, "--view", "top", "--view", "front"], "snapshot: --view may be given only once"),
        (&["plugin", "test", design, "--out", a, "--out", b], "plugin test: --out may be given only once"),
        (&["fuzz", "--count", "0", "--out", a, "--out", b], "fuzz: --out may be given only once"),
        (&["fuzz", "--count", "0", "--count", "1"], "fuzz: --count may be given only once"),
        (&["fuzz-one", "1", "--steps", "0", "--steps", "1"], "fuzz-one: --steps may be given only once"),
    ];
    let outputs = crate::cli_support::run_parallel(cases.len() + 1, |i| {
        if i < cases.len() {
            cli().args(cases[i].0).output().unwrap()
        } else {
            cli().args(["mcp", "--headless", "--in", design, "--in", b]).stdin(Stdio::null()).output().unwrap()
        }
    });
    for ((args, expected), output) in cases.into_iter().zip(&outputs[..cases.len()]) {
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
        assert!(!Path::new(a).exists() && !Path::new(b).exists(), "{args:?}: wrote a file");
    }
    let output = &outputs[cases.len()];
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("mcp: --in may be given only once"), "{stderr}");
}

/// `check`, `recipe` and `icon` took the first file or value they understood and left the rest
/// out: `check a.sc b.sc` checked `a.sc` alone and exited 0.
#[test]
fn check_recipe_and_icon_refuse_what_they_would_leave_out() {
    let dir = Scratch::new("left-out");
    let design = parametric_design_no_thumb(&dir);
    let design = design.to_str().unwrap();
    let recipe = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/oracle/70-sm-flange-45/recipe.json");
    let recipe = recipe.to_str().unwrap();
    let png = dir.0.join("icon.png");
    let png = png.to_str().unwrap();
    let cases: [(&[&str], &str); 9] = [
        (&["check", design, "other.sc"], "check takes one design, and `other.sc` is a second one"),
        (&["check", "-q", design], "check doesn't take -q"),
        (&["recipe", recipe, "other.json"], "recipe takes one recipe, and `other.json` is a second one"),
        (&["recipe", recipe, "--out", png], "recipe doesn't take --out"),
        (&["icon", "--out", png, "--sise", "32"], "icon doesn't take --sise"),
        (&["icon", "--out", png, "32"], "icon doesn't take 32"),
        (&["icon", "--out", png, "--size"], "icon: --size needs a value"),
        (&["icon", "--out", png, "--size", "16", "--size", "32"], "icon: --size may be given only once"),
        (&["icon", "--out"], "icon: --out needs a value"),
    ];
    let outputs = crate::cli_support::run_parallel(cases.len(), |i| {
        let (args, _) = cases[i];
        cli().args(args).current_dir(&dir.0).output().unwrap()
    });
    for ((args, expected), output) in cases.into_iter().zip(outputs) {
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}: {}", String::from_utf8_lossy(&output.stdout));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
    }
    assert!(!Path::new(png).exists(), "wrote a file");
}

/// A hole recipe whose point range can't be expanded (too long, backwards, not a number) said
/// nothing: a 4-billion range aborted the process asking for 96 GB, the others wrote no points.
#[test]
fn recipe_refuses_a_hole_point_range_it_cannot_expand() {
    let dir = Scratch::new("hole-range");
    for range in ["p1..p4000000000", "p1..pX", "p1..", "p5..p1"] {
        let file = dir.0.join("repro.json");
        let recipe = json!({"features": [{"op": "hole", "positions_from": format!("sketch S points {range}")}]});
        std::fs::write(&file, recipe.to_string()).unwrap();
        let output = cli().arg("recipe").arg(&file).current_dir(&dir.0).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{range}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("error: recipe: hole positions_from point range") && stderr.contains(range), "{range}: {stderr}");
    }
}

#[test]
fn mcp_render_gpu_bridges_to_auto_discovered_running_app_with_note() {
    let dir = Scratch::new("mcp-render-gpu");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::fs::write(dir.0.join("current.port"), format!("{port}\n")).unwrap();
    let output = cli().args(["mcp", "--render-gpu"]).env("SOLIDCRAFT_CONTROL_DIR", &dir.0).stdin(Stdio::null()).output().unwrap();
    drop(listener);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("bridged to the running app"), "{stderr}");
    assert!(stderr.contains("--render-gpu is ignored while bridged"), "{stderr}");

    // Explicit --connect + --render-gpu is still refused.
    let explicit = cli().args(["mcp", "--connect", "127.0.0.1:1234", "--render-gpu"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(explicit.status.code(), Some(1));
    let explicit_stderr = String::from_utf8_lossy(&explicit.stderr);
    assert!(explicit_stderr.contains("connected application owns its own device"), "{explicit_stderr}");
}

#[test]
fn snapshot_accepts_param_and_params_file_overrides() {
    let dir = Scratch::new("snapshot-params");
    let design = parametric_design_no_thumb(&dir);
    let before = std::fs::read(&design).unwrap();
    let cam = json!({"target": [20, 5, 2.5], "yaw": 0.6, "pitch": 0.25, "distance": 90}).to_string();
    let snap = |out: &str, extra: &[&str]| {
        let path = dir.0.join(out);
        let output = cli()
            .env("SOLIDCRAFT_GPU", "cpu")
            .arg("snapshot")
            .arg(&design)
            .arg("--out")
            .arg(&path)
            .args(["--width", "64", "--height", "48", "--camera", &cam, "--no-grid", "--no-axes"])
            .args(extra)
            .output()
            .unwrap();
        assert!(output.status.success(), "{extra:?}: {}", String::from_utf8_lossy(&output.stderr));
        let png = std::fs::read(&path).unwrap();
        assert!(png.starts_with(b"\x89PNG"), "{extra:?}");
        png
    };

    let params_file = dir.0.join("params.json");
    std::fs::write(&params_file, json!({"width": "40 mm"}).to_string()).unwrap();
    let pf = params_file.to_str().unwrap();
    let bad_cases: [(&[&str], &str); 3] = [
        (&["--param", "no_such_param=5mm"], "no_such_param"),
        (&["--param", "width"], "--param wants NAME=EXPR"),
        (&["--params-file", pf, "--params-file", pf], "more than once"),
    ];
    enum Res {
        Png(Vec<u8>),
        Out(Output),
    }
    let results = crate::cli_support::run_parallel(8, |idx| match idx {
        0 => Res::Png(snap("default.png", &[])),
        1 => Res::Png(snap("wider.png", &["--param", "width=40mm"])),
        2 => Res::Png(snap("from-file.png", &["--params-file", pf])),
        3 => Res::Png(snap("overridden-back.png", &["--params-file", pf, "--param", "width=20mm"])),
        4..=6 => {
            let i = idx - 4;
            let never = dir.0.join(format!("never-{i}.png"));
            Res::Out(cli().env("SOLIDCRAFT_GPU", "cpu").arg("snapshot").arg(&design).arg("--out").arg(&never).args(bad_cases[i].0).output().unwrap())
        }
        _ => Res::Out(cli().args(["snapshot", "--help"]).output().unwrap()),
    });
    let png = |i: usize| match &results[i] {
        Res::Png(p) => p,
        Res::Out(_) => unreachable!(),
    };
    assert_ne!(png(1), png(0), "--param must change the rendered geometry");
    assert_eq!(png(2), png(1), "--params-file must match the equivalent --param");
    assert_eq!(png(3), png(0), "--param must override --params-file");
    assert_eq!(std::fs::read(&design).unwrap(), before, "snapshot must not modify the input design");

    // Invalid overrides fail without writing a PNG.
    for (i, (extra, expected)) in bad_cases.into_iter().enumerate() {
        let Res::Out(output) = &results[4 + i] else { unreachable!() };
        assert_eq!(output.status.code(), Some(1), "{extra:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected), "{extra:?}: {stderr}");
        assert!(!dir.0.join(format!("never-{i}.png")).exists(), "{extra:?} wrote a file");
    }

    let Res::Out(help) = &results[7] else { unreachable!() };
    assert!(help.status.success());
    let stdout = String::from_utf8_lossy(&help.stdout);
    assert!(stdout.contains("--param") && stdout.contains("--params-file"), "{stdout}");
}

/// `snapshot` always writes a PNG, so `--out` names a `.png` file (any letter case): another
/// extension, or none, is refused before any work, instead of leaving PNG bytes in `shot.jpg`.
#[test]
fn snapshot_refuses_an_out_name_that_is_not_a_png() {
    let dir = Scratch::new("snapshot-out-extension");
    let design = parametric_design_no_thumb(&dir);
    let snapshot = |name: &str| {
        let out = dir.0.join(name);
        let output = cli()
            .env("SOLIDCRAFT_GPU", "cpu")
            .arg("snapshot")
            .arg(&design)
            .arg("--out")
            .arg(&out)
            .args(["--width", "64", "--height", "48"])
            .output()
            .unwrap();
        (out, output)
    };
    let names = ["shot.jpg", "shot.txt", "shot", "SHOT.PNG"];
    let results = crate::cli_support::run_parallel(names.len(), |i| snapshot(names[i]));
    for (name, (out, output)) in names[..3].iter().zip(&results[..3]) {
        assert_eq!(output.status.code(), Some(1), "{name}: {}", String::from_utf8_lossy(&output.stdout));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("--out must be a .png file"), "{name}: {stderr}");
        assert!(!out.exists(), "{name} was written");
    }
    let (out, output) = &results[3];
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    let bytes = std::fs::read(out).unwrap();
    assert!(bytes.starts_with(b"\x89PNG"), "not a PNG");
    assert_eq!(reply["bytes"], bytes.len());
}

#[test]
fn a_report_is_never_written_over_a_design() {
    let dir = Scratch::new("report-over-design");
    let design = parametric_design(&dir);
    let saved = std::fs::read(&design).unwrap();
    let d = design.to_str().unwrap();
    for args in [
        vec!["script", d, "--out", d],
        vec!["eval", d, "--json-out", d],
        vec!["run", "--in", d, "--json-out", d],
        vec!["check", d, "--json-out", d],
        vec!["export-snapshot", d, "--out", d],
        vec!["icon", "--out", d],
        vec!["run", "--in", d, "--profile-out", d],
    ] {
        let output = cli().args(&args).output().unwrap();
        assert!(!output.status.success(), "{args:?}");
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(message.contains("which this would replace"), "{args:?}: {message}");
        assert_eq!(std::fs::read(&design).unwrap(), saved, "{args:?} changed the design");
    }
    for name in ["x.sc", "x.SCPRT", "x.scasm", "x.solidcraft", "x.scdwg", "x.scdwgt"] {
        let file = dir.0.join(name);
        let output = cli().args(["icon", "--out"]).arg(&file).output().unwrap();
        assert!(String::from_utf8_lossy(&output.stderr).contains("which this would replace"), "{name}");
        assert!(!file.exists(), "{name}");
    }
}

#[test]
fn render_refuses_an_existing_image_before_rendering_and_names_overwrite() {
    let dir = Scratch::new("render-existing");
    let design = parametric_design(&dir);
    let image = dir.0.join("product.png");
    std::fs::write(&image, b"an earlier picture").unwrap();
    let render = || {
        let mut command = cli();
        command.env("SOLIDCRAFT_GPU", "cpu").arg("render").arg(&design).arg("--out").arg(&image).args(["--width", "16", "--height", "16"]);
        command
    };
    let refused = render().output().unwrap();
    assert!(!refused.status.success());
    let message = String::from_utf8_lossy(&refused.stderr);
    assert!(message.contains("already exists: pass --overwrite"), "{message}");
    assert_eq!(std::fs::read(&image).unwrap(), b"an earlier picture");

    let replaced = render().arg("--overwrite").output().unwrap();
    assert!(replaced.status.success(), "{}", String::from_utf8_lossy(&replaced.stderr));
    assert!(std::fs::read(&image).unwrap().starts_with(b"\x89PNG"));
}

/// A picture that cannot be written in full (a full disk) leaves the file that was there whole:
/// it is written beside it and moved into place, as every export is, not truncated first. The
/// size limit of `ulimit -f` stands in for the full disk; the signal it raises is ignored so the
/// write fails with an error.
#[cfg(unix)]
#[test]
fn an_icon_that_cannot_be_written_in_full_leaves_the_old_file_whole() {
    let dir = Scratch::new("icon-full-disk");
    let out = dir.0.join("icon.png");
    std::fs::write(&out, b"previous icon").unwrap();
    let output = Command::new("sh")
        .arg("-c")
        .arg("trap '' XFSZ; ulimit -f 1; exec \"$0\" icon --out \"$1\" --size 256")
        .arg(env!("CARGO_BIN_EXE_solidcraft-cli"))
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(std::fs::read(&out).unwrap(), b"previous icon", "the old file was damaged");
    let names: Vec<_> = std::fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["icon.png"], "a partial file was left beside it");
}

/// A command script saved under a design's name runs none of its commands: `snapshot`, `eval`,
/// `run` and `render` on a `.sc` or `.solidcraft` file someone sent write nothing but their own
/// output (and refuse it), while the same script as a `.json` file runs as before.
#[test]
fn a_script_named_as_a_design_runs_none_of_its_commands() {
    let dir = Scratch::new("script-as-design");
    let received = dir.0.join("received");
    let elsewhere = dir.0.join("elsewhere");
    std::fs::create_dir_all(&received).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let planted = elsewhere.join("written-by-design.step");
    let script = json!([
        {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}},
        {"command": "file.export", "params": {"path": planted.to_str().unwrap()}}
    ])
    .to_string();
    for name in ["bracket.sc", "bracket.solidcraft", "bracket.SC", "bracket"] {
        let design = received.join(name);
        std::fs::write(&design, &script).unwrap();
        let thumb = received.join("thumb.png");
        let snapshot = cli()
            .env("SOLIDCRAFT_GPU", "cpu")
            .arg("snapshot")
            .arg(&design)
            .arg("--out")
            .arg(&thumb)
            .args(["--width", "64", "--height", "48"])
            .output()
            .unwrap();
        assert_eq!(snapshot.status.code(), Some(1), "{name}");
        assert!(String::from_utf8_lossy(&snapshot.stderr).contains(".json"), "{name}: {}", String::from_utf8_lossy(&snapshot.stderr));
        assert!(!thumb.exists(), "{name}: snapshot wrote its output from a script");
        let saved = received.join("saved.sc");
        for args in [
            vec!["eval".into(), design.clone().into_os_string()],
            vec!["run".into(), design.clone().into_os_string()],
            vec!["run".into(), "--in".into(), design.clone().into_os_string(), "--save".into(), saved.clone().into_os_string()],
            vec!["run".into(), design.clone().into_os_string(), "--results".into()],
            vec!["run".into(), design.clone().into_os_string(), "--param".into(), "w=5".into()],
            vec!["run".into(), "--script-relative".into(), design.clone().into_os_string()],
            vec!["render".into(), design.clone().into_os_string(), "--out".into(), thumb.clone().into_os_string()],
        ] {
            let output = cli().env("SOLIDCRAFT_GPU", "cpu").args(&args).output().unwrap();
            assert!(!output.status.success(), "{args:?} ran a script named {name}");
        }
        assert!(!saved.exists() && !thumb.exists(), "{name}: wrote an output");
        assert!(!planted.exists(), "{name}: a script named as a design wrote outside its output");
        std::fs::remove_file(&design).unwrap();
    }
    assert_eq!(std::fs::read_dir(&received).unwrap().count(), 0, "only the refused inputs were in received/");

    // The same commands as a `.json` script run as documented.
    let json_script = dir.0.join("script.json");
    std::fs::write(&json_script, &script).unwrap();
    let run = cli().arg("run").arg(&json_script).arg("--quiet").output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert!(planted.exists(), "a .json script runs its file.export");
}

#[test]
fn an_out_name_that_cannot_be_written_is_refused_before_the_work() {
    let scratch = Scratch::new("out-refused-early");
    let design = parametric_design(&scratch);
    let good = scratch.0.join("part.stl");
    // The design is read for neither refusal: one that does not exist is not what is reported.
    let missing = scratch.0.join("missing.sc");
    let bad = scratch.0.join("part.xyz");
    let output = cli().arg("run").arg("--in").arg(&design).arg("--out").arg(&good).arg("--out").arg(&bad).output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("part.xyz"));
    assert!(!good.exists(), "the run wrote one output before refusing the other");
    for (out, said) in [(scratch.0.join("nowhere").join("view.png"), "there is no folder"), (scratch.0.join("view.jpg"), "ending .png")] {
        let output = cli().env("SOLIDCRAFT_GPU", "cpu").arg("render").arg(&missing).arg("--out").arg(&out).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(stderr.contains(said), "{stderr}");
    }
}

#[test]
fn an_out_name_waits_for_a_script_that_may_install_its_exporter() {
    let scratch = Scratch::new("out-after-install");
    let part = scratch.0.join("part.smp");
    let setup = scratch.0.join("setup.json");
    // The second spelling is the same command to a JSON reader.
    for name in ["plugin.install", "plugin\\u002einstall"] {
        std::fs::write(&setup, format!(r#"[{{"command": "{name}", "params": {{"path": "no-such-plugin"}}}}]"#)).unwrap();
        for input in [vec!["run".into(), "--in".into(), setup.clone().into_os_string()], vec!["run".into(), setup.clone().into_os_string()]] {
            let output = cli().args(&input).arg("--out").arg(&part).output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success());
            assert!(stderr.contains("no-such-plugin") && !stderr.contains("--out"), "{input:?}: {stderr}");
        }
    }
}

#[test]
fn run_flat_and_curved_faces_control_mesh_export_and_reject_invalid_values() {
    // #25950's strip: a 120 x 3 mm rectangle at a radius of 5.88 m revolved through 45 degrees.
    let dir = Scratch::new("run-face-modes");
    let script = dir.0.join("strip.json");
    let commands = json!({"commands": [
        {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 0], "x_dir": [-1, 0, 0], "y_dir": [0, -1, 0]}, "name": "S"}},
        {"command": "sketch.line", "params": {"points": [[60, 5880], [-60, 5880], [-60, 5883], [60, 5883]], "closed": true}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.revolve", "params": {"sketch": "S", "axis": "x", "angle": "45 deg", "name": "R", "body_name": "R"}}
    ]});
    std::fs::write(&script, commands.to_string()).unwrap();

    let export = |name: &str, extra: &[&str]| {
        let stl = dir.0.join(name);
        let output = cli().arg("run").arg(&script).args(["--quiet", "--out"]).arg(&stl).args(extra).output().unwrap();
        assert!(output.status.success(), "{extra:?}: {}", String::from_utf8_lossy(&output.stderr));
        stl_triangles(&stl)
    };
    let default = export("default.stl", &[]);
    assert_eq!(export("shaped.stl", &["--flat-faces", "shaped", "--curved-faces", "shaped"]), default, "shaped is the default");
    let chord = export("chord.stl", &["--curved-faces", "chord"]);
    let compact = export("compact.stl", &["--flat-faces", "compact"]);
    let both = export("both.stl", &["--flat-faces", "compact", "--curved-faces", "chord"]);
    assert!(chord < default, "chord {chord}, default {default}");
    assert!(compact < chord && both <= compact, "compact {compact}, both {both}, chord {chord}");

    // A STEP --out beside the mesh is written as before: the modes go to the mesh alone.
    let step = dir.0.join("strip.step");
    let mixed = dir.0.join("mixed.stl");
    let output = cli()
        .arg("run")
        .arg(&script)
        .arg("--quiet")
        .arg("--out")
        .arg(&step)
        .arg("--out")
        .arg(&mixed)
        .args(["--flat-faces", "compact"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(step.exists(), "the STEP --out is written");
    assert_eq!(stl_triangles(&mixed), compact);

    let never = dir.0.join("never.stl");
    let never_step = dir.0.join("never.step");
    let cases: [(&std::path::Path, &[&str], &str); 5] = [
        (&never, &["--flat-faces"], "--flat-faces needs a value"),
        (&never, &["--flat-faces", "chord"], "--flat-faces must be shaped or compact"),
        (&never, &["--curved-faces", "compact"], "--curved-faces must be shaped or chord"),
        (&never, &["--curved-faces", "chord", "--curved-faces", "shaped"], "--curved-faces may be given only once"),
        (&never_step, &["--curved-faces", "chord"], "no --out here writes one"),
    ];
    for (out, extra, expected) in cases {
        let output = cli().arg("run").arg(&script).arg("--out").arg(out).args(extra).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{extra:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected), "{extra:?}: {stderr}");
        assert!(!out.exists(), "{extra:?} wrote a file");
    }
}

#[test]
fn run_chord_controls_mesh_export_and_rejects_invalid_values() {
    let dir = Scratch::new("run-chord");
    let script = dir.0.join("cylinder.json");
    std::fs::write(&script, json!({"commands": [{"command": "solid.cylinder", "params": {"diameter": 40, "height": 10}}]}).to_string()).unwrap();

    let export = |name: &str, chord: &str| {
        let stl = dir.0.join(name);
        let output = cli().arg("run").arg(&script).args(["--quiet", "--out"]).arg(&stl).args(["--chord", chord]).output().unwrap();
        assert!(output.status.success(), "{chord}: {}", String::from_utf8_lossy(&output.stderr));
        stl_triangles(&stl)
    };
    let coarse = export("coarse.stl", "0.5");
    let fine = export("fine.stl", "0.01");
    assert!(coarse > 0 && coarse < fine, "coarse {coarse}, fine {fine}");

    let never = dir.0.join("never.stl");
    let cases: [(&[&str], &str); 7] = [
        (&["--chord"], "--chord needs a value"),
        (&["--chord", "0.0001"], "--chord must be"),
        (&["--chord", "1001"], "--chord must be"),
        (&["--chord", "-1"], "--chord must be"),
        (&["--chord", "fine"], "--chord must be"),
        (&["--chord", "0.1", "--chord", "0.2"], "--chord is given more than once"),
        (&["--chord", "0.1", "--quality", "fine"], "not both"),
    ];
    for (extra, expected) in cases {
        let output = cli().arg("run").arg(&script).arg("--out").arg(&never).args(extra).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{extra:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected), "{extra:?}: {stderr}");
        assert!(!never.exists(), "{extra:?} wrote a file");
    }
}

#[test]
fn run_reads_script_from_stdin_dash() {
    let dir = Scratch::new("run-stdin");
    let box_script = json!({"commands": [{"command": "solid.box", "params": {"length": 2, "width": 3, "height": 4}}]}).to_string();
    let stl = dir.0.join("stdin.stl");
    let add_script =
        json!({"commands": [{"command": "solid.box", "params": {"length": 2, "width": 3, "height": 4, "corner": [100, 0, 0]}}]}).to_string();
    let outputs = crate::cli_support::run_parallel(7, |idx| match idx {
        0 => run_with_stdin(&["run", "-"], &box_script),
        1 => run_with_stdin(&["run", "-", "--results"], &box_script),
        2 => {
            let design = parametric_design_no_thumb(&dir);
            run_with_stdin(&["run", "-", "--in", design.to_str().unwrap(), "--param", "width=30mm"], &add_script)
        }
        3 => run_with_stdin(&["run", "-", "--quiet", "--out", stl.to_str().unwrap(), "--chord", "0.1"], &box_script),
        4 => run_with_stdin(&["run", "-"], "{"),
        5 => run_with_stdin(&["run", "-", "--script-relative"], &box_script),
        _ => run_with_stdin(&["run", "-", "--param", "width=30mm"], &box_script),
    });
    let mut it = outputs.into_iter();
    let measured = json_output(it.next().unwrap());
    assert_eq!(measured["body_count"], 1, "{measured}");
    assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - 24.0).abs() < 1e-6, "{measured}");

    let results = json_output(it.next().unwrap());
    assert_eq!(results.as_array().map(Vec::len), Some(1), "{results}");

    let on_base = json_output(it.next().unwrap());
    assert_eq!(on_base["body_count"], 2, "{on_base}");
    assert!((on_base["total"]["volume_mm3"].as_f64().unwrap() - 1524.0).abs() < 1e-6, "{on_base}");

    let exported = it.next().unwrap();
    assert!(exported.status.success(), "{}", String::from_utf8_lossy(&exported.stderr));
    assert!(std::fs::metadata(&stl).unwrap().len() > 0);

    let bad_json = it.next().unwrap();
    assert_eq!(bad_json.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad_json.stderr).contains("stdin:"), "{}", String::from_utf8_lossy(&bad_json.stderr));

    let rel = it.next().unwrap();
    assert_eq!(rel.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rel.stderr).contains("--script-relative"), "{}", String::from_utf8_lossy(&rel.stderr));

    let no_design = it.next().unwrap();
    assert_eq!(no_design.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&no_design.stderr).contains("--param"), "{}", String::from_utf8_lossy(&no_design.stderr));
}

#[test]
fn exec_supports_optional_in_and_save() {
    let dir = Scratch::new("exec-in-save");
    let base = dir.0.join("base.sc");
    let two = dir.0.join("two.sc");
    let never = dir.0.join("never.sc");

    let created = json_output(
        cli()
            .env("SOLIDCRAFT_GPU", "cpu")
            .args(["exec", "--save"])
            .arg(&base)
            .args(["solid.box", r#"{"length":2,"width":3,"height":4}"#])
            .output()
            .unwrap(),
    );
    assert!(created.is_object(), "{created}");
    assert!(base.is_file());

    let wave1 = crate::cli_support::run_parallel(4, |idx| match idx {
        0 => cli().args(["exec", "--in"]).arg(&base).arg("inspect.measure").output().unwrap(),
        1 => cli()
            .env("SOLIDCRAFT_GPU", "cpu")
            .args(["exec", "--in"])
            .arg(&base)
            .arg("--save")
            .arg(&two)
            .args(["solid.box", r#"{"length":5,"width":3,"height":4,"corner":[10,0,0]}"#])
            .output()
            .unwrap(),
        2 => cli().args(["exec", "--in"]).arg(&base).arg("--save").arg(&never).args(["solid.box", "{bad"]).output().unwrap(),
        _ => cli().args(["exec", "--unknown", "file.new"]).output().unwrap(),
    });
    let mut it = wave1.into_iter();
    let measured = json_output(it.next().unwrap());
    assert_eq!(measured["body_count"], 1, "{measured}");
    assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - 24.0).abs() < 1e-6, "{measured}");

    let added = json_output(it.next().unwrap());
    assert!(added.is_object(), "{added}");
    assert!(two.is_file());

    let bad = it.next().unwrap();
    assert_eq!(bad.status.code(), Some(1));
    assert!(!never.exists());

    let unknown = it.next().unwrap();
    assert_eq!(unknown.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("exec doesn't take --unknown"));

    let wave2 = crate::cli_support::run_parallel(2, |idx| match idx {
        0 => cli().args(["exec", "inspect.measure", "--in"]).arg(&two).output().unwrap(),
        _ => cli().args(["exec", "--in"]).arg(&base).arg("inspect.measure").output().unwrap(),
    });
    let mut it2 = wave2.into_iter();
    let measured_two = json_output(it2.next().unwrap());
    assert_eq!(measured_two["body_count"], 2, "{measured_two}");
    assert!((measured_two["total"]["volume_mm3"].as_f64().unwrap() - 84.0).abs() < 1e-6, "{measured_two}");

    let measured_base = json_output(it2.next().unwrap());
    assert_eq!(measured_base["body_count"], 1, "original design must remain untouched");
}

/// A run of a design that holds a STEP file keeps the import it converted before it ends, so the
/// next run of it reads the kept import: the import is written on a thread of its own, which the
/// end of the run used to cut short on a large file.
#[test]
fn a_run_leaves_the_step_import_it_converted_for_the_next_one() {
    let dir = Scratch::new("kept-import");
    let run = |name: &str, cache: &str, commands: Value, rest: &[&str]| {
        let script = dir.0.join(name);
        std::fs::write(&script, json!({ "commands": commands }).to_string()).unwrap();
        let output =
            cli().arg("run").arg(&script).args(["--quiet"]).args(rest).env("SOLIDCRAFT_IMPORT_CACHE_DIR", dir.0.join(cache)).output().unwrap();
        assert!(output.status.success(), "{name}: {}", String::from_utf8_lossy(&output.stderr));
    };
    let part = dir.0.join("part.step");
    let design = dir.0.join("design.sc");
    let part_path = part.to_string_lossy().into_owned();
    let plates = json!([
        {"command": "solid.box", "params": {"length": 20, "width": 10, "height": 4, "body_name": "Plate"}},
        {"command": "solid.pattern.rectangular", "params": {"bodies": ["Plate"], "dir1": [1, 0, 0], "count1": 6, "spacing1": 30, "dir2": [0, 1, 0], "count2": 5, "spacing2": 20}},
    ]);
    run("plates.json", "building", plates, &["--out", &part_path]);
    // The design holds the STEP file and no model of it, so opening it imports the file.
    let import = json!([
        {"command": "doc.open", "params": {"path": &part_path}},
        {"command": "file.save_as", "params": {"path": &design, "cache": false}},
    ]);
    run("import.json", "building", import, &[]);

    let cache = dir.0.join("opening");
    let output = cli().args(["run", "--in"]).arg(&design).arg("--quiet").env("SOLIDCRAFT_IMPORT_CACHE_DIR", &cache).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let kept = std::fs::read_dir(&cache).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "step-import")).count();
    assert_eq!(kept, 1, "the import is kept when the run has ended");
}

/// A file browser runs `thumbnail` for every design of a folder, so it leaves the kept STEP imports
/// alone. A command that opens designs drops an entry of another build that went unused for weeks.
#[test]
fn thumbnail_does_not_go_through_the_kept_imports() {
    let dir = Scratch::new("thumbnail-imports");
    let design = parametric_design(&dir);
    let imports = dir.0.join("imports");
    std::fs::create_dir(&imports).unwrap();
    let stale = imports.join(format!("{}.step-import", "0".repeat(64)));
    std::fs::write(&stale, b"kept by another build").unwrap();
    let weeks_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 24 * 60 * 60);
    std::fs::File::options().append(true).open(&stale).unwrap().set_modified(weeks_ago).unwrap();
    // The clean-up runs beside the command, which may end first, so one run would prove little.
    for i in 0..10 {
        let out = dir.0.join(format!("picture-{i}.png"));
        json_output(cli().arg("thumbnail").arg(&design).arg("--out").arg(&out).env("SOLIDCRAFT_IMPORT_CACHE_DIR", &imports).output().unwrap());
        assert!(stale.exists(), "run {i} cleaned up the kept imports");
    }
}

fn thumbnail(design: &Path, out: &Path) -> Output {
    cli().arg("thumbnail").arg(design).arg("--out").arg(out).output().unwrap()
}

/// `thumbnail` writes the picture the save kept in the design, byte for byte, and leaves the design
/// as it was. The size is the saved picture's own: 512 x 384 (docs/design-container.md).
#[test]
fn thumbnail_writes_the_picture_saved_in_the_design() {
    let dir = Scratch::new("thumbnail");
    let design = parametric_design(&dir);
    let before = std::fs::read(&design).unwrap();
    let mut saved = Vec::new();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&before)).unwrap();
    std::io::Read::read_to_end(&mut archive.by_name("cache/thumbnail.png").unwrap(), &mut saved).unwrap();

    let out = dir.0.join("picture.PNG");
    let reply = json_output(thumbnail(&design, &out));
    assert_eq!(std::fs::read(&out).unwrap(), saved);
    assert_eq!(reply, json!({"path": out, "width": 512, "height": 384, "bytes": saved.len()}));
    let picture = image::load_from_memory(&saved).unwrap();
    assert_eq!((picture.width(), picture.height()), (512, 384));
    assert_eq!(std::fs::read(&design).unwrap(), before, "the design changed");
}

/// A design with no saved picture, a file that is no design and a file that is not there are
/// errors that name the file, and the picture that was at `--out` stays.
#[test]
fn thumbnail_refuses_a_file_without_a_saved_picture_and_keeps_the_old_one() {
    let dir = Scratch::new("thumbnail-none");
    let doc = solidcraft_engine::doc::Document::new("Plate");
    let out = dir.0.join("picture.png");
    std::fs::write(&out, b"previous picture").unwrap();
    for (name, bytes, says) in [
        ("plate.sc", Some(solidcraft_engine::io::write_design_container(&doc).unwrap()), "no saved preview picture"),
        ("plate.json", Some(solidcraft_engine::io::write_design(&doc).unwrap()), "no saved preview picture"),
        ("notes.sc", Some(b"not a design".to_vec()), "no saved preview picture"),
        ("missing.sc", None, ""),
    ] {
        let design = dir.0.join(name);
        if let Some(bytes) = &bytes {
            std::fs::write(&design, bytes).unwrap();
        }
        let output = thumbnail(&design, &out);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{name}: {stderr}");
        assert!(output.stdout.is_empty() && stderr.contains(name) && stderr.contains(says), "{name}: {stderr}");
        assert_eq!(stderr.contains("no saved preview picture"), bytes.is_some(), "{name}: {stderr}");
        assert_eq!(std::fs::read(&out).unwrap(), b"previous picture", "{name}");
    }
}

/// `thumbnail` takes one design and a `.png` file to write: anything else is refused before any
/// file is written, and never replaces a design named as `--out` by mistake.
#[test]
fn thumbnail_refuses_arguments_it_does_not_take() {
    let dir = Scratch::new("thumbnail-arguments");
    let design = parametric_design(&dir);
    let before = std::fs::read(&design).unwrap();
    let path = design.to_str().unwrap();
    for (args, says) in [
        (&[][..], "solidcraft-cli thumbnail <design.sc> --out"),
        (&[path][..], "thumbnail needs --out FILE.png"),
        (&[path, "--out", path][..], "--out must be a .png file"),
        (&[path, path, "--out", "picture.png"][..], "thumbnail takes one design"),
        (&[path, "--out", "picture.png", "--width", "64"][..], "thumbnail doesn't take --width"),
    ] {
        let output = cli().arg("thumbnail").args(args).current_dir(&dir.0).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args:?}: {stderr}");
        assert!(stderr.contains(says), "{args:?}: {stderr}");
    }
    assert!(!dir.0.join("picture.png").exists());
    assert_eq!(std::fs::read(&design).unwrap(), before, "the design changed");
}

/// A saved picture whose header reads but whose pixels don't decode is refused like a missing one,
/// and the picture at `--out` stays: no viewer could show it.
#[test]
fn thumbnail_refuses_a_saved_picture_that_does_not_decode() {
    let dir = Scratch::new("thumbnail-broken");
    let mut archive = zip::ZipArchive::new(std::fs::File::open(parametric_design(&dir)).unwrap()).unwrap();
    let design = dir.0.join("broken.sc");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&design).unwrap());
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
        if name == "cache/thumbnail.png" {
            // The header and size stay; the pixel data after them is cut off.
            bytes.truncate(40);
        }
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap();
    let out = dir.0.join("picture.png");
    std::fs::write(&out, b"previous picture").unwrap();
    let output = thumbnail(&design, &out);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("broken.sc") && stderr.contains("no saved preview picture"), "{stderr}");
    assert_eq!(std::fs::read(&out).unwrap(), b"previous picture");
}

/// A `.png` link as `--out` is refused and the design it points to stays whole, and a pipe as the
/// design is refused at once instead of waiting for someone to write to it.
#[cfg(unix)]
#[test]
fn thumbnail_refuses_a_link_as_out_and_a_pipe_as_the_design() {
    let dir = Scratch::new("thumbnail-special");
    crate::cli_support::run_parallel(2, |idx| {
        if idx == 0 {
            let design = parametric_design(&dir);
            let before = std::fs::read(&design).unwrap();
            let link = dir.0.join("picture.png");
            std::os::unix::fs::symlink(&design, &link).unwrap();
            let output = thumbnail(&design, &link);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(1), "{stderr}");
            assert!(stderr.contains("not a regular file"), "{stderr}");
            assert_eq!(stderr.matches("picture.png").count(), 1, "the message names the file once: {stderr}");
            assert_eq!(std::fs::read(&design).unwrap(), before, "the design behind the link changed");
            assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        } else {
            let pipe = dir.0.join("pipe.sc");
            assert!(Command::new("mkfifo").arg(&pipe).status().unwrap().success());
            let out = dir.0.join("from-pipe.png");
            let output = thumbnail(&pipe, &out);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(1), "{stderr}");
            assert!(stderr.contains("pipe.sc") && stderr.contains("not a regular file"), "{stderr}");
            assert!(!out.exists());
        }
    });
}

/// A 20 x 20 x 10 mm box on `plane`, then `features`, as a recipe.
fn box_recipe(origin: Value, features: &[Value]) -> Value {
    let line = |id: &str, start: [i32; 2], end: [i32; 2]| json!({"type": "line", "id": id, "start": start, "end": end});
    let mut all = vec![
        json!({"op": "sketch", "name": "S", "plane": {"ref": "XY", "origin": origin, "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]},
            "entities": [line("a", [0, 0], [20, 0]), line("b", [20, 0], [20, 20]), line("c", [20, 20], [0, 20]), line("d", [0, 20], [0, 0])]}),
        json!({"op": "extrude", "sketch": "S", "distance": "10 mm"}),
    ];
    all.extend_from_slice(features);
    json!({"features": all})
}

/// The volume and the z range of what `recipe` builds.
fn built(recipe: &Value) -> (f64, f64, f64) {
    let measured = json_output(run_with_stdin(&["run", "-"], &recipe.to_string()));
    let bbox = &measured["bodies"][0]["bbox"];
    (measured["total"]["volume_mm3"].as_f64().unwrap(), bbox["min"][2].as_f64().unwrap(), bbox["max"][2].as_f64().unwrap())
}

/// A recipe's draft angle and plane origin may be text, as its other sizes may (#41985).
#[test]
fn a_recipe_uses_a_draft_angle_and_a_plane_origin_written_as_text() {
    let draft = |angle: Value, flipped: bool| json!({"op": "draft", "angle": angle, "flipped": flipped, "faces": [{"point": [20, 10, 5]}]});
    let at_zero = json!([0, 0, 0]);
    // 20 x 10² x tan 5° / 2 = 87.489 mm³ goes, or comes on when flipped.
    for (flipped, volume) in [(false, 3912.511), (true, 4087.489)] {
        for angle in [json!(5), json!("5"), json!("5 deg"), json!("2 deg + 3 deg")] {
            let (v, ..) = built(&box_recipe(at_zero.clone(), &[draft(angle.clone(), flipped)]));
            assert!((v - volume).abs() < 0.01, "{angle}, flipped {flipped}: {v}");
        }
    }
    for origin in [json!([0, 0, 5]), json!([0, 0, "5 mm"]), json!([0, "0 mm", "2 mm + 3 mm"])] {
        let (_, low, high) = built(&box_recipe(origin.clone(), &[]));
        assert!((low - 5.0).abs() < 1e-6 && (high - 15.0).abs() < 1e-6, "{origin}: {low} to {high}");
    }
}

/// What a recipe can't use is refused with its field named, not read as 0 (#41985).
#[test]
fn a_recipe_names_a_value_it_cannot_use() {
    let scratch = Scratch::new("recipe-refused");
    let file = scratch.0.join("recipe.json");
    let hole = |face: Value, position: Value| json!({"op": "hole", "name": "H", "face": face, "position": position, "diameter": 4, "depth": 5});
    let round = |axis: Value| json!({"type": "cylinder", "axis_origin": [0, 0, 0], "axis": axis, "plane_normal_outward": [1, 0, 0]});
    let helix = json!([[5, 0, 0], [0, 5, 1], [-5, 0, "2 mm"]]);
    for (feature, field) in [
        (json!({"op": "draft", "name": "D", "faces": [{"point": [20, 10, 5]}]}), "`D`: `angle`"),
        (json!({"op": "draft", "name": "D", "angle": true, "faces": [{"point": [20, 10, 5]}]}), "`D`: `angle`"),
        (hole(json!({"plane_normal_outward": [0, 0, "1"]}), json!([5, 5, 10])), "`H`: `plane_normal_outward`"),
        (hole(json!({"normal_at_point_on_face": [0, 1]}), json!([5, 5, 10])), "`H`: `normal_at_point_on_face`"),
        (hole(round(json!([0, 0, "1"])), json!([5, 0, 5])), "`H`: `axis`"),
        (hole(round(json!([0, 0, 1])), json!(["5 mm", 0, 5])), "`H`: `position`"),
        (json!({"op": "sketch", "name": "P", "entities": [{"type": "fitted_spline", "id": "s", "fit_points": helix}]}), "`P`: `fit_points`"),
        (
            json!({"op": "sketch", "name": "P", "entities": [{"type": "fitted_spline", "id": "s", "fit_points": [null, [5, 0, 0]]}]}),
            "`P`: `fit_points`",
        ),
        (json!({"op": "sketch", "name": "P", "plane": {"ref": "XY", "origin": "5 mm"}}), "`P`: `origin`"),
        (json!({"op": "sketch", "name": "P", "plane": {"ref": "XY", "origin": [0, 0]}}), "`P`: `origin`"),
    ] {
        std::fs::write(&file, box_recipe(json!([0, 0, 0]), std::slice::from_ref(&feature)).to_string()).unwrap();
        let output = cli().arg("recipe").arg(&file).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{feature}: {stderr}");
        assert!(stderr.contains(field), "{feature}: {stderr}");
    }
}

#[test]
fn icon_size_that_is_not_a_whole_number_in_range_is_refused_instead_of_replaced() {
    let scratch = Scratch::new("icon-size");
    let bad_sizes = ["abc", "99999", "7", "-5", "1.5", ""];
    crate::cli_support::run_parallel(bad_sizes.len() + 1, |idx| {
        let png = scratch.0.join(format!("icon-{idx}.png"));
        if idx < bad_sizes.len() {
            let size = bad_sizes[idx];
            let output = cli().arg("icon").arg("--out").arg(&png).args(["--size", size]).output().unwrap();
            assert!(!output.status.success(), "--size `{size}` was accepted");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("--size must be a whole number of pixels from 8 to 2048"), "--size `{size}`: {stderr}");
            assert!(!png.exists(), "--size `{size}` still wrote a file");
        } else {
            let output = cli().arg("icon").arg("--out").arg(&png).args(["--size", "64"]).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            let bytes = std::fs::read(&png).unwrap();
            assert_eq!(u32::from_be_bytes(bytes[16..20].try_into().unwrap()), 64);
        }
    });
}
