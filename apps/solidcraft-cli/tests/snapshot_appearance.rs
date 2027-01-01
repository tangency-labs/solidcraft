//! `snapshot --body`, `--tool` and `--section`: a picture of a tool body inside the material it
//! meets, which is the one picture that says whether a cut reaches through.
//!
//! Each option is a shortcut for the command the app itself runs (`appearance.assign`,
//! `inspect.section`), so every test here asserts that the option's picture is the picture of a
//! script that runs those commands — not that the pixels match a stored image. Pictures are
//! compared with a tolerance, and the tests run on whatever renderer the machine has (a GPU, a
//! software adapter, or the CPU rasterizer), because they only ever compare two pictures this
//! same CLI drew.
//!
//! The test that needs a PBR finish is drawn by the GPU alone: the CPU rasterizer draws no
//! finish, so it skips without an adapter (`SOLIDCRAFT_REQUIRE_GPU=1` makes that a failure).
// Test helpers outside #[test] functions print what they skip or measure; clippy.toml
// `allow-print-in-tests` covers only #[test] functions and #[cfg(test)] code.
#![allow(clippy::print_stderr)]

use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

static NEXT: AtomicUsize = AtomicUsize::new(0);

const SIZE: (u32, u32) = (200, 140);

/// Whether pictures can be drawn on the GPU here: the CPU rasterizer draws no finish, so the
/// test that needs one skips without an adapter (`SOLIDCRAFT_REQUIRE_GPU=1` makes that a
/// failure).
fn gpu() -> bool {
    match solidcraft_viewport_gpu::capture::shared(solidcraft_gpu::env::policy().unwrap_or_else(|e| panic!("{e}"))) {
        Ok(_) => true,
        Err(e @ solidcraft_viewport_gpu::GpuError::NoAdapter(_)) if std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none() => {
            eprintln!("skipping: {e}");
            false
        }
        Err(e) => panic!("{e}"),
    }
}

/// A PNG's size and RGBA pixels.
fn decode(png: &[u8]) -> (u32, u32, Vec<u8>) {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).unwrap().to_rgba8();
    (img.width(), img.height(), img.into_raw())
}

/// Pixels of two same-sized pictures that differ by more than a little in some channel.
fn differing(a: &[u8], b: &[u8]) -> usize {
    let ((wa, ha, a), (wb, hb, b)) = (decode(a), decode(b));
    assert_eq!((wa, ha), (wb, hb), "pictures of different sizes");
    a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 16)).count()
}

/// The same picture: a renderer's output may differ by a few levels or a stray edge pixel.
#[track_caller]
fn assert_same(a: &[u8], b: &[u8], what: &str) {
    let (n, total) = (differing(a, b), (SIZE.0 * SIZE.1) as usize);
    assert!(n * 500 <= total, "{what}: {n} of {total} pixels differ");
}

/// Different pictures: more than stray pixels differ.
#[track_caller]
fn assert_differs(a: &[u8], b: &[u8], what: &str) {
    let n = differing(a, b);
    assert!(n >= 100, "{what}: only {n} pixels differ");
}

/// How much of a picture is the tool colour (`preview::TOOL_COLOR`, #e8542c): a red neither
/// the default body grey nor the background has, still recognisable once a see-through body in
/// front of it has tinted it (measured on this machine: (200, 108, 85) through a target at
/// opacity 0.3, against (164, 173, 184) for the plain grey).
fn tool_pixels(png: &[u8]) -> usize {
    let (_, _, px) = decode(png);
    px.as_chunks::<4>().0.iter().filter(|p| p[0] > 140 && p[0] > p[1].saturating_add(50) && p[0] > p[2].saturating_add(50)).count()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir =
            std::env::temp_dir().join(format!("solidcraft-snapshot-appearance-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    /// A plate with a pin standing in it: the tool body a cut would remove, reaching 6 mm short
    /// of the far face, which is exactly what a picture is supposed to show and a volume is not.
    /// `more` runs on top.
    fn script(&self, name: &str, more: &[Value]) -> PathBuf {
        let mut steps = vec![
            json!({"command": "solid.box", "params": {"length": 50, "width": 34, "height": 20, "center": [0, 0, 10], "body_name": "Target"}}),
            json!({"command": "solid.cylinder", "params": {"diameter": 12, "height": 14, "base": [0, 0, 0], "operation": "new_body", "body_name": "Tool"}}),
        ];
        steps.extend(more.iter().cloned());
        let path = self.0.join(name);
        std::fs::write(&path, json!({"commands": steps}).to_string()).unwrap();
        path
    }

    fn run(&self, script: &Path, out: &str, extra: &[&str]) -> Output {
        let (w, h) = (SIZE.0.to_string(), SIZE.1.to_string());
        crate::cli_support::command()
            .arg("snapshot")
            .arg(script)
            .arg("--out")
            .arg(self.0.join(out))
            .args(["--width", &w, "--height", &h, "--no-grid", "--no-axes"])
            .args(extra)
            .output()
            .unwrap()
    }

    /// The PNG `snapshot` writes.
    fn snapshot(&self, script: &Path, out: &str, extra: &[&str]) -> Vec<u8> {
        let output = self.run(script, out, extra);
        assert!(output.status.success(), "{extra:?}: {}", String::from_utf8_lossy(&output.stderr));
        let png = std::fs::read(self.0.join(out)).unwrap();
        assert!(png.starts_with(b"\x89PNG"), "{extra:?}");
        png
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `--body NAME:opacity=…` draws that body see-through, and the picture is the one a script
/// gets by assigning the same appearance itself: the option is the command, not a second way
/// of drawing.
#[test]
fn a_body_drawn_see_through_is_the_picture_of_the_same_appearance_assigned() {
    let dir = Scratch::new();
    let plain = dir.script("plain.json", &[]);
    let assigned =
        dir.script("assigned.json", &[json!({"command": "appearance.assign", "params": {"bodies": ["Target"], "color": "#b0bac6", "opacity": 0.3}})]);
    let painted =
        dir.script("painted.json", &[json!({"command": "appearance.assign", "params": {"bodies": ["Target"], "color": "#00aa33", "opacity": 1.0}})]);
    let shots = crate::cli_support::run_parallel(5, |idx| match idx {
        0 => dir.snapshot(&plain, "solid.png", &[]),
        1 => dir.snapshot(&plain, "see-through.png", &["--body", "Target:opacity=0.3"]),
        2 => dir.snapshot(&assigned, "by-script.png", &[]),
        3 => dir.snapshot(&plain, "painted.png", &["--body", "Target:color=#00aa33"]),
        _ => dir.snapshot(&painted, "painted-script.png", &[]),
    });
    assert_differs(&shots[1], &shots[0], "--body opacity was ignored");
    assert_same(&shots[1], &shots[2], "the same appearance assigned by a script");
    // The option's colour is the design's too. It names the target, not the tool: the tool is
    // inside the target, so a solid target hides whatever colour the tool is given.
    assert_differs(&shots[3], &shots[0], "--body color was ignored");
    assert_same(&shots[3], &shots[4], "the same colour assigned by a script");
}

/// A finish is part of the appearance: a body with a metallic finish gives a different picture
/// from the same body without one, as the modelling viewport shows the metal. An appearance
/// without a finish changes nothing: the same body, in the colour it already has, gives the
/// same picture.
#[test]
fn a_pbr_finish_changes_the_picture_and_an_appearance_without_one_does_not() {
    if !gpu() {
        return;
    }
    let dir = Scratch::new();
    let plain = dir.script("plain.json", &[]);
    // The body's own colour (#b0bac6), so the appearance changes nothing but its presence.
    let same =
        dir.script("same.json", &[json!({"command": "appearance.assign", "params": {"bodies": ["Target"], "color": "#b0bac6", "opacity": 1.0}})]);
    let metal = dir.script(
        "metal.json",
        &[json!({
            "command": "appearance.assign",
            "params": {"bodies": ["Target"], "color": "#b0bac6", "opacity": 1.0, "pbr": {"metallic": 1.0, "roughness": 0.4, "dielectric_ior": 1.5}}
        })],
    );
    let shots = crate::cli_support::run_parallel(3, |idx| match idx {
        0 => dir.snapshot(&plain, "plain.png", &[]),
        1 => dir.snapshot(&same, "same.png", &[]),
        _ => dir.snapshot(&metal, "metal.png", &[]),
    });
    assert_same(&shots[1], &shots[0], "an appearance without a finish");
    assert_differs(&shots[2], &shots[1], "the finish was ignored");
}

#[test]
fn body_and_tool_options_can_still_be_repeated() {
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    let by_script = dir.script(
        "painted.json",
        &[
            json!({"command": "appearance.assign", "params": {"bodies": ["Target"], "color": "#00aa33", "opacity": 1.0}}),
            json!({"command": "appearance.assign", "params": {"bodies": ["Tool"], "color": "#2255cc", "opacity": 1.0}}),
        ],
    );
    let shots = crate::cli_support::run_parallel(4, |idx| match idx {
        0 => dir.snapshot(&script, "painted.png", &["--body", "Target:color=#00aa33", "--body", "Tool:color=#2255cc"]),
        1 => dir.snapshot(&by_script, "by-script.png", &[]),
        2 => dir.snapshot(&script, "tools.png", &["--tool", "Target", "--tool", "Tool"]),
        _ => dir.snapshot(&script, "one-tool.png", &["--tool", "Tool"]),
    });
    assert_same(&shots[0], &shots[1], "both body appearances apply");
    assert!(tool_pixels(&shots[2]) > tool_pixels(&shots[3]), "both tool bodies are solid");
}

/// A body whose name holds a colon is drawn by `--body`: the name is what comes before the
/// keys, not what comes before the first colon.
#[test]
fn a_body_whose_name_holds_a_colon_is_drawn_by_the_option() {
    let dir = Scratch::new();
    let renamed = dir.script("renamed.json", &[json!({"command": "body.rename", "params": {"body": "Target", "name": "Bracket:2"}})]);
    // The option is still the command: a script that assigns the same appearance draws the same
    // picture.
    let assigned = dir.script(
        "assigned.json",
        &[
            json!({"command": "body.rename", "params": {"body": "Target", "name": "Bracket:2"}}),
            json!({"command": "appearance.assign", "params": {"bodies": ["Bracket:2"], "color": "#b0bac6", "opacity": 0.3}}),
        ],
    );
    let shots = crate::cli_support::run_parallel(3, |idx| match idx {
        0 => dir.snapshot(&renamed, "solid.png", &[]),
        1 => dir.snapshot(&renamed, "see-through.png", &["--body", "Bracket:2:opacity=0.3"]),
        _ => dir.snapshot(&assigned, "by-script.png", &[]),
    });
    assert_differs(&shots[1], &shots[0], "--body could not address the body named `Bracket:2`");
    assert_same(&shots[1], &shots[2], "the same appearance assigned by a script");
}

/// `--tool NAME` is the whole point: the tool solid in the tool colour, every other body
/// see-through, so the tool shows inside the material it meets. The tool's colour covers more
/// of the picture than it does without the option, because the target no longer hides it.
#[test]
fn a_tool_shows_through_the_bodies_around_it() {
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    // It is the two commands it stands for, run in that order.
    let by_script = dir.script(
        "by-script.json",
        &[
            json!({"command": "appearance.assign", "params": {"bodies": ["Target"], "color": "#b0bac6", "opacity": 0.3}}),
            json!({"command": "appearance.assign", "params": {"bodies": ["Tool"], "color": "#e8542c", "opacity": 1.0}}),
        ],
    );
    let shots = crate::cli_support::run_parallel(4, |idx| match idx {
        0 => dir.snapshot(&script, "plain.png", &["--view", "front"]),
        1 => dir.snapshot(&script, "preview.png", &["--view", "front", "--tool", "Tool"]),
        2 => dir.snapshot(&by_script, "script.png", &["--view", "front"]),
        _ => dir.snapshot(&script, "override.png", &["--view", "front", "--tool", "Tool", "--body", "Tool:color=#2255cc"]),
    });
    assert_differs(&shots[1], &shots[0], "--tool was ignored");
    // Seen from the front the plate hides the pin completely; the preview shows all of it.
    assert_eq!(tool_pixels(&shots[0]), 0, "nothing is the tool colour before the option");
    assert!(tool_pixels(&shots[1]) > 200, "the tool shows through the target: {} pixels", tool_pixels(&shots[1]));
    assert_same(&shots[1], &shots[2], "the appearances --tool assigns");
    // A later --body overrides what --tool said.
    assert!(tool_pixels(&shots[3]) < 50, "--body after --tool decides the tool's colour");
}

/// `--tool NAME` also takes the name a part was given. `parts.insert` and `file.insert_step`
/// name a *component*; the bodies inside it answer to names the part library made up, which the
/// script asking for the picture has no way to know. Naming the part, or one of its placements,
/// draws what that part draws: however deep its bodies sit, and every part that answers to that
/// name.
#[test]
fn a_tool_named_by_an_inserted_part_draws_the_bodies_inside_it() {
    let dir = Scratch::new();
    // The pin in a component of its own, which is how an inserted part is stored: the component
    // answers to the name it was given, the body inside keeps its own.
    let in_component = dir.script(
        "in-component.json",
        &[
            json!({"command": "component.from_bodies", "params": {"bodies": ["Tool"]}}),
            json!({"command": "component.rename", "params": {"component": "Tool", "name": "Pin"}}),
        ],
    );
    // A part from the library, named: the case of the report, where no body name is in sight.
    let step = dir.script(
        "assembly-step.json",
        &[json!({"command": "parts.insert", "params": {"family": "socket_head_cap_screw", "size": "M3", "length": 12, "point": [15, 0, 0], "name": "Motor screw"}})],
    );
    // A part inside a part: what an imported STEP assembly looks like, where the name in sight is
    // the top component's and every body sits in a component below it.
    let nested = dir.script(
        "nested.json",
        &[
            json!({"command": "component.create", "params": {"name": "Holder"}}),
            json!({"command": "component.create", "params": {"name": "Pin", "parent": "Holder"}}),
            json!({"command": "solid.cylinder", "params": {"diameter": 12, "height": 14, "base": [70, 0, 0], "operation": "new_body", "body_name": "Inner"}}),
        ],
    );
    // Two parts with the same name: a part's name is not checked against the other parts', so the
    // name means every part it matches, not the first one found.
    let twins = dir.script(
        "twins.json",
        &[
            json!({"command": "solid.cylinder", "params": {"diameter": 12, "height": 14, "base": [70, 0, 0], "operation": "new_body", "body_name": "Second"}}),
            json!({"command": "component.from_bodies", "params": {"bodies": ["Tool", "Second"]}}),
            json!({"command": "component.rename", "params": {"component": "Tool", "name": "Pin"}}),
            json!({"command": "component.rename", "params": {"component": "Second", "name": "Pin"}}),
        ],
    );
    enum Outcome {
        Png(Vec<u8>),
        Err(Output),
    }
    let results = crate::cli_support::run_parallel(10, |idx| match idx {
        0 => Outcome::Png(dir.snapshot(&in_component, "by-body.png", &["--view", "front", "--tool", "Tool"])),
        1 => Outcome::Png(dir.snapshot(&in_component, "by-part.png", &["--view", "front", "--tool", "Pin"])),
        2 => Outcome::Png(dir.snapshot(&step, "plain.png", &["--view", "front"])),
        3 => Outcome::Png(dir.snapshot(&step, "shown.png", &["--view", "front", "--tool", "Motor screw"])),
        4 => Outcome::Err(dir.run(&step, "nothing.png", &["--tool", "Nowhere"])),
        5 => Outcome::Png(dir.snapshot(&nested, "inner.png", &["--view", "front", "--tool", "Inner"])),
        6 => Outcome::Png(dir.snapshot(&nested, "by-top.png", &["--view", "front", "--tool", "Holder"])),
        7 => Outcome::Png(dir.snapshot(&twins, "both.png", &["--view", "front", "--tool", "Pin"])),
        8 => Outcome::Png(dir.snapshot(&twins, "one.png", &["--view", "front", "--tool", "Tool"])),
        _ => Outcome::Png(dir.snapshot(&twins, "by-bodies.png", &["--view", "front", "--tool", "Tool", "--tool", "Second"])),
    });
    let png = |i: usize| match &results[i] {
        Outcome::Png(p) => p,
        Outcome::Err(_) => unreachable!(),
    };
    assert_same(png(1), png(0), "the part's name and the body inside it draw the same picture");
    assert!(tool_pixels(png(1)) > 200, "the part is drawn solid: {} pixels", tool_pixels(png(1)));
    assert_differs(png(3), png(2), "--tool named the part but drew nothing");
    assert_eq!(tool_pixels(png(2)), 0, "nothing is the tool colour before the option");
    assert!(tool_pixels(png(3)) > 50, "the screw shows through the target: {} pixels", tool_pixels(png(3)));
    // An unknown name says what the design does have, parts included.
    let Outcome::Err(output) = &results[4] else { unreachable!() };
    assert!(!output.status.success(), "a name the design doesn't have");
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("no body `Nowhere`"), "{err}");
    assert!(err.contains("Motor screw"), "the error names the parts too: {err}");
    assert!(!dir.0.join("nothing.png").exists(), "a name that cannot be used writes no picture");
    assert_same(png(6), png(5), "the top part draws what sits in the part under it");
    assert!(tool_pixels(png(6)) > 50, "the body two levels down is drawn solid: {} pixels", tool_pixels(png(6)));
    assert_differs(png(7), png(8), "only one of the parts named Pin was drawn");
    assert_same(png(7), png(9), "both parts named Pin draw the same picture as their bodies");
}

/// `--section` cuts the model where `inspect.section` would, and the same spec written as the
/// command's own JSON, or as the command in a script, gives the same picture.
#[test]
fn a_section_cuts_the_model_as_inspect_section_does() {
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    let by_script = dir.script("sectioned.json", &[json!({"command": "inspect.section", "params": {"plane": "XY", "at": 12}})]);
    let shots = crate::cli_support::run_parallel(6, |idx| match idx {
        0 => dir.snapshot(&script, "whole.png", &[]),
        1 => dir.snapshot(&script, "cut.png", &["--section", "z=12"]),
        2 => dir.snapshot(&script, "cut-json.png", &["--section", r#"{"plane": "XY", "at": 12}"#]),
        3 => dir.snapshot(&by_script, "by-script.png", &[]),
        4 => dir.snapshot(&script, "flipped.png", &["--section", "z=12,flip"]),
        _ => dir.snapshot(&script, "both.png", &["--section", "z=12", "--tool", "Tool"]),
    });
    assert_differs(&shots[1], &shots[0], "--section was ignored");
    assert_same(&shots[1], &shots[2], "the command's own JSON");
    assert_same(&shots[1], &shots[3], "inspect.section in a script");
    // The other side of the same plane is a different picture.
    assert_differs(&shots[4], &shots[1], "flip keeps the other side");
    // A section through a see-through target still shows the tool inside it.
    assert_differs(&shots[5], &shots[1], "--tool and --section together");
    assert!(tool_pixels(&shots[5]) > 100, "the tool is in the cut picture");
}

/// Every way of getting the options wrong is an error that says what it takes, and writes no
/// picture: a snapshot that quietly ignored an option would be a lie about the design.
#[test]
fn a_body_tool_or_section_that_cannot_be_used_is_an_error_and_writes_nothing() {
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    let cases: [(&[&str], &str); 8] = [
        (&["--body", "Nowhere:opacity=0.3"], "no body `Nowhere`"),
        (&["--body", "Target"], "NAME:key=value"),
        (&["--body", "Target:opacity=3"], "0 to 1"),
        (&["--body", "Target:alpha=0.3"], "unknown key `alpha`"),
        (&["--body", "Target:color=red"], "#rrggbb"),
        (&["--tool", "Nowhere"], "no body `Nowhere`"),
        (&["--section", "q=1"], "unknown axis `q`"),
        (&["--section", "nonsense"], "z=27"),
    ];
    let outputs = crate::cli_support::run_parallel(cases.len(), |i| dir.run(&script, &format!("never-{i}.png"), cases[i].0));
    for (i, ((extra, expect), output)) in cases.into_iter().zip(&outputs).enumerate() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{extra:?}: {stderr}");
        assert!(stderr.contains(expect), "{extra:?}: {stderr}");
        assert!(output.stdout.is_empty() && !dir.0.join(format!("never-{i}.png")).exists(), "{extra:?}");
    }
    // An error naming a body says which bodies the design has.
    let stderr = String::from_utf8_lossy(&outputs[5].stderr);
    assert!(stderr.contains("Target") && stderr.contains("Tool"), "{stderr}");
}

/// The usage text says what the options do.
#[test]
fn the_usage_names_the_body_tool_and_section_options() {
    let output = crate::cli_support::command().arg("snapshot").output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    for word in ["--body", "--tool", "--section", "appearance.assign", "inspect.section", "see-through"] {
        assert!(stderr.contains(word), "usage lacks {word}: {stderr}");
    }
}
