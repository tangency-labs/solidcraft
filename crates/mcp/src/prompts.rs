//! MCP workflow prompts (`prompts/list` and `prompts/get`) grounded in SolidCraft's bundled skills
//! and parametric CAD conventions.

use serde_json::{Value, json};

/// Prompts advertised by `prompts/list`. Conjure mode adds `conjure-part` and `conjure-edit`.
pub(crate) fn definitions(conjure: bool) -> Vec<Value> {
    let mut out = vec![
        json!({
            "name": "model-part",
            "title": "Model a parametric part",
            "description": "Plan, build in staged batches, and quantitatively verify a new parametric 3D part in SolidCraft",
            "arguments": [
                {"name": "part", "description": "Short description of the part to model (dimensions, features, constraints)", "required": false},
                {"name": "material", "description": "Optional material or manufacturing process (e.g. 6061 Aluminum, PLA, sheet metal)", "required": false},
            ],
        }),
        json!({
            "name": "edit-design",
            "title": "Edit an existing design",
            "description": "Map an open SolidCraft design and apply parametric in-place edits without rebuilding from scratch",
            "arguments": [
                {"name": "goal", "description": "Requested change (resize, move a feature, add a fillet/cut, or make a fixed dimension parametric)", "required": false},
                {"name": "target", "description": "Optional body, sketch, or feature name to focus on", "required": false},
            ],
        }),
        json!({
            "name": "check-parameters",
            "title": "Sweep and validate design parameters",
            "description": "Test driving user parameters across their allowed ranges without mutating the saved design",
            "arguments": [
                {"name": "parameters", "description": "Optional comma-separated parameter names to test (default: all driving user parameters)", "required": false},
                {"name": "ranges", "description": "Optional min/max ranges or test sets to sweep", "required": false},
            ],
        }),
        json!({
            "name": "diagnose-feature",
            "title": "Diagnose a failing or warning feature",
            "description": "Inspect timeline errors or warnings, trace dependencies, and apply a minimal in-place fix",
            "arguments": [
                {"name": "feature", "description": "Optional feature name or numeric id to inspect (default: first failing or warning feature)", "required": false},
            ],
        }),
        json!({
            "name": "assembly-clearance",
            "title": "Check assembly clearances and motion interference",
            "description": "Verify component grounding, static clearances, and interference across joint sweeps or motion studies",
            "arguments": [
                {"name": "occurrences", "description": "Optional comma-separated occurrence or body names to check (default: all moving parts)", "required": false},
                {"name": "joint", "description": "Optional driving joint name to sweep through its range of motion", "required": false},
            ],
        }),
    ];
    if conjure {
        out.push(json!({
            "name": "conjure-part",
            "title": "Conjure a part from a drawing or spec",
            "description": "Build a mechanical part step-by-step using Conjure's closed visual + numeric loop (auto screenshots, deltas, capture_views, cross_section, compare_picture, finalize_part)",
            "arguments": [
                {"name": "part", "description": "Short description or drawing specification of the part to build", "required": false},
                {"name": "output_path", "description": "Optional STEP output path for finalize_part", "required": false},
            ],
        }));
        out.push(json!({
            "name": "conjure-edit",
            "title": "Conjure-edit an existing STEP part",
            "description": "Inspect, direct-edit or boolean-modify an existing STEP solid in its native coordinate frame with visual + section + numeric verification",
            "arguments": [
                {"name": "input_path", "description": "Optional STEP file path to open", "required": false},
                {"name": "change", "description": "Requested geometric edit", "required": false},
                {"name": "output_path", "description": "Optional STEP output path for finalize_part", "required": false},
            ],
        }));
    }
    out
}

/// Fill prompt `name` with validated string `args` (MCP `GetPromptResult`).
pub(crate) fn get(name: &str, args: &Value) -> Result<Value, String> {
    let (description, text) = match name {
        "model-part" => ("Plan, build, and verify a parametric 3D part in SolidCraft", model_part_prompt(arg(args, "part"), arg(args, "material"))),
        "edit-design" => ("Map and edit an existing SolidCraft design in place", edit_design_prompt(arg(args, "goal"), arg(args, "target"))),
        "check-parameters" => (
            "Validate driving parameters across ranges without keeping changes",
            check_parameters_prompt(arg(args, "parameters"), arg(args, "ranges")),
        ),
        "diagnose-feature" => ("Diagnose and repair a failing or warning SolidCraft timeline feature", diagnose_feature_prompt(arg(args, "feature"))),
        "assembly-clearance" => {
            ("Check assembly clearances, grounding, and motion interference", assembly_clearance_prompt(arg(args, "occurrences"), arg(args, "joint")))
        }
        "conjure-part" => {
            ("Build and verify a mechanical part with SolidCraft Conjure mode", conjure_part_prompt(arg(args, "part"), arg(args, "output_path")))
        }
        "conjure-edit" => (
            "Edit and verify an existing STEP part with SolidCraft Conjure mode",
            conjure_edit_prompt(arg(args, "input_path"), arg(args, "change"), arg(args, "output_path")),
        ),
        _ => return Err(format!("unknown prompt `{name}`")),
    };
    Ok(json!({
        "description": description,
        "messages": [
            {
                "role": "user",
                "content": {"type": "text", "text": text},
            }
        ],
    }))
}

fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn model_part_prompt(part: Option<&str>, material: Option<&str>) -> String {
    let mut out = String::from("Model a parametric 3D part in SolidCraft following the `solidcraft-modeling` workflow.\n\n");
    if let Some(p) = part {
        out.push_str(&format!("Part specification: {p}\n"));
    }
    if let Some(m) = material {
        out.push_str(&format!("Material / process: {m}\n"));
    }
    if part.is_some() || material.is_some() {
        out.push('\n');
    }
    let sheet_hint = if material.is_some_and(|m| m.to_ascii_lowercase().contains("sheet")) {
        " Also read `solidcraft://skill/solidcraft-sheetmetal/reference.md` and configure an explicit sheet rule via `sheet.manage_rules`."
    } else {
        ""
    };
    out.push_str(&format!(
        "Workflow:\n\
         1. Load `solidcraft://skill/solidcraft-modeling/reference.md` (or `skill_reference {{\"skill\":\"solidcraft-modeling\"}}`){sheet_hint} and run `inspect_design {{\"measure\":false,\"sketches\":false}}`. If connected to the desktop app and the open design already has features, ask before starting a new one (`file.new`).\n\
         2. Plan in numbers first: user parameters (mm/deg, Z up), origin-centered placement, feature order (use `solid.box`/`solid.cylinder`/`solid.hole` when no custom profile is needed; fillet outside edges before `solid.shell`; place interior features after the shell and wall cuts last), exact midpoint picks, and expected volume and bounding box per stage.\n\
         3. Build in 2-4 `batch` calls with `\"verbose\": false`, naming every feature and using expression strings (not bare numbers) wherever geometry must follow parameters. End every sketch at `dof: 0`.\n\
         4. Verify each stage with `measure {{}}` against your computed volume and bbox, check round holes/bosses with `body_topology {{\"faces\":\"cylinders\"}}`, test parametric rebuilds with `inspect.parameter_variants`, which leaves the design unchanged, and finish with `screenshot {{\"source\":\"model\",\"view\":\"iso\",\"width\":480,\"height\":320}}`."
    ));
    out
}

fn edit_design_prompt(goal: Option<&str>, target: Option<&str>) -> String {
    let mut out = String::from("Edit the open SolidCraft design in place following the `solidcraft-editing` workflow.\n\n");
    if let Some(g) = goal {
        out.push_str(&format!("Requested change: {g}\n"));
    }
    if let Some(t) = target {
        out.push_str(&format!("Focus target: {t}\n"));
    }
    if goal.is_some() || target.is_some() {
        out.push('\n');
    }
    out.push_str(
        "Workflow:\n\
         1. Map the design without rebuilding: call `inspect_design {\"measure\":false,\"sketches\":false}`, `call_command {\"id\":\"parameters.list\",\"params\":{\"filter\":\"feature\"}}`, and `measure {}` for a baseline. Use `solidcraft://body/{name}`, `solidcraft://sketch/{name}`, or `solidcraft://feature/{id}` to inspect only the specific targets involved.\n\
         2. Prefer editing existing parameters (`parameters.change`) or feature definitions (`timeline.edit`), through `call_command` or `batch`, rather than deleting and remodeling so downstream picks and history stay intact. Check `timeline.dependents` before deleting any feature, and take `edit.checkpoint` before risky or multi-step edits.\n\
         3. Send independent edits in one `batch`, predict the expected volume or centre-of-mass delta, then verify with `measure {}` and confirm `inspect_design {\"measure\":false,\"sketches\":false}` reports no feature errors or warnings.\n\
         4. If the edit must remain parametric, try low and high values with `inspect.parameter_variants`, which leaves the design unchanged, and take a top-view model render if interior features changed.",
    );
    out
}

fn check_parameters_prompt(parameters: Option<&str>, ranges: Option<&str>) -> String {
    let mut out = String::from("Validate the open SolidCraft design's parametric stability following the `solidcraft-checking` workflow.\n\n");
    if let Some(p) = parameters {
        out.push_str(&format!("Parameters to test: {p}\n"));
    }
    if let Some(r) = ranges {
        out.push_str(&format!("Target ranges / test sets: {r}\n"));
    }
    if parameters.is_some() || ranges.is_some() {
        out.push('\n');
    }
    out.push_str(
        "Workflow:\n\
         1. Run `inspect_design {\"measure\":false,\"sketches\":false}` to list all user parameters, sketch DOFs, and baseline timeline health. Flag any sketch with `dof > 0`.\n\
         2. Record baseline measurements with `measure {\"summary\":true}` and round-feature axes with `body_topology {\"faces\":\"cylinders\"}` where relevant.\n\
         3. Try the low and high bounds of each driving parameter, and combinations, on copies of the design: `call_command {\"id\":\"inspect.parameter_variants\",\"params\":{\"variants\":[{\"name\":\"low\",\"set\":{\"width\":\"40 mm\"}},{\"name\":\"high\",\"set\":{\"width\":\"120 mm\"}}]}}`. It reports failed features, new warnings, flipped sketches and the volume. For the bbox at a value, send a dry run with only these two steps: `batch {\"dry_run\":true,\"verbose\":false,\"commands\":[{\"command\":\"parameters.change\",\"params\":{\"name\":\"width\",\"expression\":\"120 mm\"}},{\"command\":\"measure\",\"params\":{}}]}`. Neither call keeps the tried values. Check for failed features, boolean-retry warnings, valid closed volumes, expected bbox shifts, and zero-distance sign flips.\n\
         4. Summarize every tested state (values, volume, bbox, errors/warnings) and call out any fragile expressions, hard-coded numbers that failed to follow parameters, or under-constrained sketches.",
    );
    out
}

fn diagnose_feature_prompt(feature: Option<&str>) -> String {
    let mut out = String::from("Diagnose and fix a failing or warning timeline feature in SolidCraft.\n\n");
    if let Some(f) = feature {
        out.push_str(&format!("Target feature: {f}\n\n"));
    }
    out.push_str(
        "Workflow:\n\
         1. Run `inspect_design {\"measure\":false,\"sketches\":false}` to identify every feature with a non-null `error` or `warning` in timeline order.\n\
         2. Inspect the first root-cause feature via `solidcraft://feature/{id}` (`timeline.inspect`), check its downstream impact with `timeline.dependents` (through `call_command`), and inspect any referenced sketch via `solidcraft://sketch/{name}` (`sketch.inspect`).\n\
         3. Identify the root cause (e.g. unresolved edge/face pick, degenerate zero dimension, under-constrained sketch, shell/fillet ordering, boolean coincidence, or bad parameter expression). Use `solidcraft://command/{id}` if you need the exact parameter schema for an edit command.\n\
         4. Take `edit.checkpoint`, apply the smallest in-place fix (`parameters.change` or `timeline.edit`), confirm every timeline feature now has `error: null` and `warning: null`, and verify the resulting geometry with `measure {}`.",
    );
    out
}

fn assembly_clearance_prompt(occurrences: Option<&str>, joint: Option<&str>) -> String {
    let mut out = String::from("Check assembly clearances, grounding, and motion interference following the `solidcraft-mechanisms` workflow.\n\n");
    if let Some(o) = occurrences {
        out.push_str(&format!("Target occurrences / bodies: {o}\n"));
    }
    if let Some(j) = joint {
        out.push_str(&format!("Driving joint to sweep: {j}\n"));
    }
    if occurrences.is_some() || joint.is_some() {
        out.push('\n');
    }
    out.push_str(
        "Workflow:\n\
         1. Read `solidcraft://skill/solidcraft-mechanisms/reference.md` if needed, then map the assembly with `inspect_design {\"measure\":false,\"sketches\":false,\"joints\":\"summary\"}` and `call_command {\"id\":\"joint.list\",\"params\":{\"moving_only\":true,\"dof_free_only\":true,\"summary\":true}}`.\n\
         2. Verify grounding (`fixed` vs `floating`), unexpected `conflicts`, and per-occurrence `dof`. Inspect individual parts with `solidcraft://body/{name}` or `occurrence.properties` (through `call_command`) rather than dumping full `component.list`.\n\
         3. Check static overlaps and gaps with `call_command`: `contact.check`, `inspect.interference`, `inspect.clearance`.\n\
         4. For moving joints or motion studies, run `joint.sweep` (`\"report_gaps\": true`), `joint.find_limits` or `motion.interference` through `call_command`, without leaving the assembly out of its nominal pose. Report colliding pairs, minimum clearance in mm, stop angles/positions, and actionable clearance fixes.",
    );
    out
}

fn conjure_part_prompt(part: Option<&str>, output_path: Option<&str>) -> String {
    let mut out = String::from("Build a mechanical part using SolidCraft Conjure mode (visual + numeric closed loop).\n\n");
    if let Some(p) = part {
        out.push_str(&format!("Part specification: {p}\n"));
    }
    if let Some(path) = output_path {
        out.push_str(&format!("Target STEP path: {path}\n"));
    }
    if part.is_some() || output_path.is_some() {
        out.push('\n');
    }
    out.push_str(
        "Workflow:\n\
         1. Call `skill_reference {\"skill\":\"solidcraft-conjure\"}` for command shapes and traps.\n\
         2. Read every reference image/drawing first and write down the views, overall envelope (X/Y/Z mm), and every feature with dimensions and coordinates before touching CAD.\n\
         3. Build one logical feature or cohesive sketch+extrude stage at a time (`call_command` or `batch`). Inspect the auto-returned isometric screenshot and `delta` after every step; verify the base solid's bounding box matches the drawing envelope immediately.\n\
         4. Bookmark milestones with `checkpoint` before risky cuts, shells, or fillets (`restore_checkpoint` or `undo` if anything drifts).\n\
         5. Call `capture_views {}` to compare Top/Front/Right/Iso against the drawing, `compare_picture` where clean orthographic outlines exist, `cross_section` for hidden bores/pockets/walls, and `body_topology {\"faces\":\"cylinders\"}` / `inspect.holes` to verify exact hole sizes and positions.\n\
         6. Add fillets and chamfers last, then finish with `finalize_part` (confirming `ok: true` and passing round-trip STEP verification).",
    );
    out
}

fn conjure_edit_prompt(input_path: Option<&str>, change: Option<&str>, output_path: Option<&str>) -> String {
    let mut out = String::from("Edit an existing STEP part using SolidCraft Conjure mode (visual + numeric closed loop).\n\n");
    if let Some(p) = input_path {
        out.push_str(&format!("Input STEP file: {p}\n"));
    }
    if let Some(c) = change {
        out.push_str(&format!("Requested change: {c}\n"));
    }
    if let Some(o) = output_path {
        out.push_str(&format!("Target STEP path: {o}\n"));
    }
    if input_path.is_some() || change.is_some() || output_path.is_some() {
        out.push('\n');
    }
    out.push_str(
        "Workflow:\n\
         1. Call `open` on the input STEP file, then `capture_views {}` and `measure {}` to lock in the part's +X/+Y/+Z coordinate frame without moving or rescaling it.\n\
         2. Locate every referenced face, bore, pocket, or edge with `body_topology`, `inspect.holes`, and `cross_section` before editing. Count every feature named in the request.\n\
         3. Save `checkpoint {\"name\":\"input\"}`. Prefer direct B-rep edits (`solid.offset_face`, `solid.press_pull`, `face.delete`) for moving/removing existing faces, or clean primitives/sketches with `solid.combine` / `solid.extrude` (`operation: \"cut\"` or `\"join\"`) for new features.\n\
         4. Verify with `capture_views {}`, `cross_section`, and `measure {}` that ONLY the requested change occurred in the expected direction and magnitude.\n\
         5. Finish with `finalize_part` (`canonical_pose: false`) and confirm `ok: true`.",
    );
    out
}
