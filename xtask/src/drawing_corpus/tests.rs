//! Unit tests and 3-file live smoke test for `cargo xtask drawing-corpus`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Duration;

use crate::drawing_standards::remeasure::measure::{KernelEdge, KernelFace, RemeasureBundle};
use crate::drawing_standards::scene::{SheetBundle, Standard};

use super::report::{
    CorpusReport, FileOutcome, FileResult, FindingRecord, RemeasureSummary, RunConfigSummary, StandardsSummary, SufficiencySummary, VariantReport,
    VariantTimings, build_report, compute_timing_stats, render_markdown,
};
use super::runner::{RecipeVariant, SufficiencyHook, drawing_number_for, find_extremal_parallel_faces, find_longest_aligned_edge};
use super::{CorpusConfig, CorpusManifest, DEFAULT_MANIFEST, find_prebuilt_cli, infer_family, load_and_verify_manifest, run_corpus};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask has workspace parent").to_path_buf()
}

fn unique_temp_dir(tag: &str) -> PathBuf {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("solidcraft-drawing-corpus-{tag}-{pid}-{nanos}"));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn infer_family_extracts_synthetic_family_names() {
    assert_eq!(infer_family("cr_shaft_0000"), "shaft");
    assert_eq!(infer_family("cr_spline_block_0024"), "spline_block");
    assert_eq!(infer_family("cr_mix_0076"), "mix");
    assert_eq!(infer_family("cr_plate_0012"), "plate");
    assert_eq!(infer_family("custom_part"), "custom_part");
}

#[test]
fn committed_drawing_l0_manifest_parses_and_covers_all_families() {
    let root = repo_root();
    let manifest_path = root.join(DEFAULT_MANIFEST);
    let raw = std::fs::read_to_string(&manifest_path).expect("drawing-l0.toml exists");
    let manifest: CorpusManifest = toml::from_str(&raw).expect("valid drawing-l0.toml");
    assert_eq!(manifest.file.len(), 20, "drawing-l0.toml should ship 20 synthetic entries");

    let families: BTreeSet<String> = manifest.file.iter().map(|f| infer_family(&f.name)).collect();
    for expected in ["shaft", "washer", "plate", "spline_block", "mix"] {
        assert!(families.contains(expected), "drawing-l0.toml missing family '{expected}' (found {families:?})");
    }

    // No STEP binaries should be committed under tools/synthetic-step/.
    let step_dir = root.join("tools/synthetic-step/step");
    assert!(!step_dir.exists(), "tools/synthetic-step/step should not contain committed binaries");
}

#[test]
fn generator_reproduces_drawing_l0_manifest_deterministically() {
    let root = repo_root();
    let script = root.join("tools/synthetic-step/generate.py");
    let tier = root.join(DEFAULT_MANIFEST);
    let out = unique_temp_dir("l0-regen");

    // The same Python lookup as the icon tools: on Windows `python3` is often missing.
    let Some((program, prefix)) = crate::icons::python().ok().and_then(|python| python.split_first()) else {
        eprintln!("SKIP generator_reproduces_drawing_l0_manifest_deterministically: no Python 3.11+ found");
        let _ = std::fs::remove_dir_all(&out);
        return;
    };
    let output = match std::process::Command::new(program).args(prefix).arg(&script).arg(&out).arg("--tier").arg(&tier).output() {
        Ok(o) => o,
        Err(e) => panic!("failed to invoke {program}: {e}"),
    };
    assert!(
        output.status.success(),
        "generate.py --tier drawing-l0.toml failed: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let cases = load_and_verify_manifest(&out.join("manifest.toml"), &out).expect("sha256 verified");
    assert_eq!(cases.len(), 20);
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn report_aggregates_outcomes_rules_timings_and_renders_markdown() {
    let cfg = RunConfigSummary {
        source: "tools/synthetic-step/drawing-l0.toml".into(),
        seed: None,
        count: None,
        variants: vec!["asme_b".into(), "iso_a3".into()],
        timeout_secs: 60,
        jobs: 2,
        sufficiency_hook: "pending codex2 #26143".into(),
        wall_ms: 4200,
    };

    let files = vec![
        FileResult {
            name: "cr_mix_0076".into(),
            family: "mix".into(),
            path: "cr_mix_0076.step".into(),
            outcome: FileOutcome::Pass,
            stage: None,
            error: None,
            body_count: 1,
            face_count: 6,
            import_ms: 80,
            total_ms: 500,
            variants: vec![
                VariantReport {
                    variant: "asme_b".into(),
                    standard: "ASME Y14".into(),
                    passed: true,
                    recipe_error: None,
                    view_count: 4,
                    dimensions_placed: 3,
                    pdf_ok: true,
                    svg_ok: true,
                    pdf_bytes: Some(12000),
                    svg_bytes: Some(8000),
                    standards: StandardsSummary { passed: true, finding_count: 0, findings_by_rule: BTreeMap::new(), findings: Vec::new() },
                    remeasure: RemeasureSummary { passed: true, checked_count: 3, failure_count: 0, failures: Vec::new() },
                    sufficiency: SufficiencySummary::default(),
                    timings: VariantTimings::default(),
                },
                VariantReport {
                    variant: "iso_a3".into(),
                    standard: "ISO 128/129".into(),
                    passed: true,
                    recipe_error: None,
                    view_count: 4,
                    dimensions_placed: 3,
                    pdf_ok: true,
                    svg_ok: true,
                    pdf_bytes: Some(11000),
                    svg_bytes: Some(7500),
                    standards: StandardsSummary { passed: true, finding_count: 0, findings_by_rule: BTreeMap::new(), findings: Vec::new() },
                    remeasure: RemeasureSummary { passed: true, checked_count: 3, failure_count: 0, failures: Vec::new() },
                    sufficiency: SufficiencySummary::default(),
                    timings: VariantTimings::default(),
                },
            ],
        },
        FileResult {
            name: "cr_shaft_0000".into(),
            family: "shaft".into(),
            path: "cr_shaft_0000.step".into(),
            outcome: FileOutcome::CheckFail,
            stage: None,
            error: None,
            body_count: 1,
            face_count: 10,
            import_ms: 120,
            total_ms: 900,
            variants: vec![VariantReport {
                variant: "asme_b".into(),
                standard: "ASME Y14".into(),
                passed: false,
                recipe_error: None,
                view_count: 4,
                dimensions_placed: 4,
                pdf_ok: true,
                svg_ok: true,
                pdf_bytes: Some(14000),
                svg_bytes: Some(9000),
                standards: StandardsSummary {
                    passed: false,
                    finding_count: 2,
                    findings_by_rule: BTreeMap::from([("title_block.required_fields".into(), 2)]),
                    findings: vec![FindingRecord {
                        rule_id: "title_block.required_fields".into(),
                        checklist: "15".into(),
                        object: Some("title_block".into()),
                        message: "missing author".into(),
                    }],
                },
                remeasure: RemeasureSummary { passed: true, checked_count: 4, failure_count: 0, failures: Vec::new() },
                sufficiency: SufficiencySummary::default(),
                timings: VariantTimings::default(),
            }],
        },
        FileResult {
            name: "cr_plate_0032".into(),
            family: "plate".into(),
            path: "cr_plate_0032.step".into(),
            outcome: FileOutcome::Timeout,
            stage: Some("asme_b:export".into()),
            error: Some("exceeded per-file budget of 60 s".into()),
            body_count: 0,
            face_count: 0,
            import_ms: 0,
            total_ms: 60000,
            variants: Vec::new(),
        },
    ];

    let report = build_report(cfg, files);
    assert_eq!(report.outcomes.total, 3);
    assert_eq!(report.outcomes.pass, 1);
    assert_eq!(report.outcomes.check_fail, 1);
    assert_eq!(report.outcomes.timeout, 1);
    assert_eq!(report.crashes_and_timeouts.len(), 1);
    assert_eq!(report.rules.len(), 1);
    assert_eq!(report.rules[0].rule_id, "title_block.required_fields");
    assert_eq!(report.rules[0].total, 2);
    assert_eq!(report.rules[0].files, 1);

    let stats = compute_timing_stats(&[500, 900, 60000]);
    assert_eq!(stats.min_ms, 500);
    assert_eq!(stats.p50_ms, 900);
    assert_eq!(stats.max_ms, 60000);

    let md = render_markdown(&report);
    assert!(md.contains("# Drawing Corpus Summary"));
    assert!(md.contains("`title_block.required_fields`"));
    assert!(md.contains("`cr_plate_0032`"));
    assert!(md.contains("`asme_b:export`"));
    assert!(md.contains("hook pending"));
}

#[test]
fn geometry_selection_helpers_pick_extremal_faces_and_longest_edge() {
    let faces = vec![
        KernelFace { plane_normal: Some([1.0, 0.0, 0.0]), point: Some([0.0, 0.0, 0.0]), ..KernelFace::default() },
        KernelFace { plane_normal: Some([1.0, 0.0, 0.0]), point: Some([25.0, 0.0, 0.0]), ..KernelFace::default() },
        KernelFace { plane_normal: Some([1.0, 0.0, 0.0]), point: Some([50.0, 0.0, 0.0]), ..KernelFace::default() },
        KernelFace { plane_normal: Some([0.0, 0.0, 1.0]), point: Some([10.0, 0.0, 10.0]), ..KernelFace::default() },
    ];
    assert_eq!(find_extremal_parallel_faces(&faces, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]), Some((0, 2)));

    let edges = vec![
        KernelEdge { mid: [5.0, 0.0, 0.0], length: 10.0, start: Some([0.0, 0.0, 0.0]), end: Some([10.0, 0.0, 0.0]), name: None },
        KernelEdge { mid: [20.0, 0.0, 0.0], length: 40.0, start: Some([0.0, 0.0, 0.0]), end: Some([40.0, 0.0, 0.0]), name: None },
        KernelEdge { mid: [0.0, 30.0, 0.0], length: 60.0, start: Some([0.0, 0.0, 0.0]), end: Some([0.0, 60.0, 0.0]), name: None },
    ];
    assert_eq!(find_longest_aligned_edge(&edges, [1.0, 0.0, 0.0]), Some(1));
    assert_eq!(find_longest_aligned_edge(&edges, [0.0, 1.0, 0.0]), Some(2));
    assert_eq!(drawing_number_for("cr_plate_0010"), "SC-0010");
    assert_eq!(drawing_number_for("cr_spline_block_0020"), "SC-0020");
    assert_eq!(drawing_number_for("custom_bracket"), "SC-CUSTOMBRA");
}

#[test]
fn sufficiency_hook_defaults_to_skipped_and_supports_external_command() {
    let dir = unique_temp_dir("suff-hook");
    let sheet = SheetBundle::default();
    let remeasure = RemeasureBundle::default();

    let pending = SufficiencyHook::Pending.evaluate(Standard::Asme, &sheet, &remeasure, &dir);
    assert!(matches!(pending, SufficiencySummary::Skipped { .. }));
    assert!(pending.passed_or_skipped());

    if std::process::Command::new("python3").arg("--version").output().is_ok() {
        let script = dir.join("fake_sufficiency.py");
        std::fs::write(&script, "import json\nprint(json.dumps({'passed': False, 'findings': [{'rule_id': 'sufficiency.missing_depth'}]}))\n")
            .expect("write fake hook");
        let hook = SufficiencyHook::External(vec!["python3".into(), script.display().to_string()]);
        let res = hook.evaluate(Standard::Iso, &sheet, &remeasure, &dir);
        match res {
            SufficiencySummary::Ran { passed, finding_count, findings_by_rule } => {
                assert!(!passed);
                assert_eq!(finding_count, 1);
                assert_eq!(findings_by_rule.get("sufficiency.missing_depth"), Some(&1));
            }
            other => panic!("expected Ran from external sufficiency hook, got {other:?}"),
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn smoke_three_synthetic_files() {
    let root = repo_root();
    let Some(cli_bin) = find_prebuilt_cli(&root) else {
        eprintln!(
            "SKIP drawing_corpus::tests::smoke_three_synthetic_files: solidcraft-cli binary is not built \
             (run `cargo build --profile ci -p solidcraft-cli` or set SOLIDCRAFT_CLI to enable)"
        );
        return;
    };

    let out_dir = unique_temp_dir("smoke-3");
    let json_out = out_dir.join("summary.json");
    let md_out = out_dir.join("summary.md");
    let config = CorpusConfig {
        root: root.clone(),
        manifest: Some(root.join("tests/synthetic-step/manifest.toml")),
        count: None,
        seed: None,
        out_dir: out_dir.clone(),
        json_out: json_out.clone(),
        md_out: md_out.clone(),
        variants: vec![RecipeVariant::AsmeB3rdAngle, RecipeVariant::IsoA31stAngle],
        timeout: Duration::from_secs(60),
        jobs: crate::parallel::threads().min(3),
        only: vec!["cr_mix_0076".into(), "cr_plate_0012".into(), "cr_shaft_0000".into()],
        limit: Some(3),
        cli: vec![cli_bin.display().to_string()],
        sufficiency: SufficiencyHook::Pending,
        keep_exports: false,
        quiet: true,
    };

    let report = run_corpus(&config).expect("3-file drawing-corpus smoke run succeeded");
    assert_eq!(report.outcomes.total, 3);
    assert_eq!(report.outcomes.crash, 0, "unexpected crash: {:?}", report.crashes_and_timeouts);
    assert_eq!(report.outcomes.timeout, 0, "unexpected timeout: {:?}", report.crashes_and_timeouts);
    assert_eq!(report.outcomes.import_fail, 0, "unexpected import fail: {:?}", report.files);
    assert_eq!(report.outcomes.recipe_fail, 0, "unexpected recipe fail: {:?}", report.files);

    for f in &report.files {
        assert_eq!(f.variants.len(), 2, "{}: expected both ASME and ISO variants", f.name);
        for v in &f.variants {
            assert!(v.pdf_ok, "{} ({}): PDF export failed", f.name, v.variant);
            assert!(v.svg_ok, "{} ({}): SVG export failed", f.name, v.variant);
            assert!(v.dimensions_placed > 0, "{} ({}): expected auto-dimensions to be placed", f.name, v.variant);
            assert!(v.remeasure.checked_count > 0, "{} ({}): expected re-measure checks", f.name, v.variant);
            for rule in ["title_block_filled", "asme_general_tolerance_keyed", "iso_line_width", "implied_zero_or_90"] {
                assert!(
                    !v.standards.findings_by_rule.contains_key(rule),
                    "{} ({}): unexpected `{rule}` finding: {:?}",
                    f.name,
                    v.variant,
                    v.standards.findings
                );
            }
        }
    }

    let json_raw = std::fs::read_to_string(&json_out).expect("summary.json written");
    let parsed: CorpusReport = serde_json::from_str(&json_raw).expect("summary.json parses back as CorpusReport");
    assert_eq!(parsed.files.len(), 3);

    let md_raw = std::fs::read_to_string(&md_out).expect("summary.md written");
    assert!(md_raw.contains("# Drawing Corpus Summary"));
    assert!(md_raw.contains("`cr_mix_0076`"));
    assert!(md_raw.contains("`cr_plate_0012`"));
    assert!(md_raw.contains("`cr_shaft_0000`"));

    let _ = std::fs::remove_dir_all(&out_dir);
}
