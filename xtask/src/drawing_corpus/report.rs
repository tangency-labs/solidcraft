//! JSON and Markdown summary reporting for `cargo xtask drawing-corpus`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

/// Top-level outcome of running the drawing corpus pipeline on one STEP file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileOutcome {
    /// Imported, all requested drawing variants exported PDF/SVG, and all enabled checks passed.
    Pass,
    /// Pipeline completed without crashes/timeouts/recipe errors, but checks reported findings.
    CheckFail,
    /// `file.insert_step` failed or produced zero bodies.
    ImportFail,
    /// Drawing creation, view layout, scene generation, or PDF/SVG export returned an error.
    RecipeFail,
    /// Exceeded the per-file wall-clock budget and the child process was killed.
    Timeout,
    /// The `solidcraft-cli` child process crashed or terminated unexpectedly.
    Crash,
}

impl FileOutcome {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::CheckFail => "check_fail",
            Self::ImportFail => "import_fail",
            Self::RecipeFail => "recipe_fail",
            Self::Timeout => "timeout",
            Self::Crash => "crash",
        }
    }
}

/// Compact record of one standards or sufficiency finding for JSON output.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FindingRecord {
    pub rule_id: String,
    pub checklist: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    pub message: String,
}

/// Compact summary of `drawing-standards` results for one sheet variant.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StandardsSummary {
    pub passed: bool,
    pub finding_count: usize,
    pub findings_by_rule: BTreeMap<String, usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<FindingRecord>,
}

/// Compact summary of `drawing-remeasure` results for one sheet variant.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RemeasureSummary {
    pub passed: bool,
    pub checked_count: usize,
    pub failure_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<String>,
}

/// Outcome of the `drawing-sufficiency` hook for one sheet variant.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SufficiencySummary {
    /// Hook not yet active (waiting on codex2's `#26143` or `--sufficiency-cmd`).
    Skipped { reason: String },
    /// Hook ran and returned structured findings.
    Ran { passed: bool, finding_count: usize, findings_by_rule: BTreeMap<String, usize> },
    /// External hook command failed to execute or returned invalid output.
    Error { message: String },
}

impl Default for SufficiencySummary {
    fn default() -> Self {
        Self::Skipped { reason: "hook pending codex2 #26143".to_string() }
    }
}

impl SufficiencySummary {
    pub fn passed_or_skipped(&self) -> bool {
        match self {
            Self::Skipped { .. } => true,
            Self::Ran { passed, .. } => *passed,
            Self::Error { .. } => false,
        }
    }
}

/// Per-stage timings in milliseconds for one variant.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct VariantTimings {
    pub views_ms: u64,
    pub dims_ms: u64,
    pub export_ms: u64,
    pub standards_ms: u64,
    pub remeasure_ms: u64,
    pub sufficiency_ms: u64,
    pub total_ms: u64,
}

/// Results for one recipe variant (`asme_b` or `iso_a3`) on one STEP file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VariantReport {
    pub variant: String,
    pub standard: String,
    pub passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recipe_error: Option<String>,
    pub view_count: usize,
    pub dimensions_placed: usize,
    pub pdf_ok: bool,
    pub svg_ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub svg_bytes: Option<u64>,
    pub standards: StandardsSummary,
    pub remeasure: RemeasureSummary,
    pub sufficiency: SufficiencySummary,
    pub timings: VariantTimings,
}

/// Results for one STEP file across import and all requested variants.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileResult {
    pub name: String,
    pub family: String,
    pub path: String,
    pub outcome: FileOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub body_count: usize,
    pub face_count: usize,
    pub import_ms: u64,
    pub total_ms: u64,
    #[serde(default)]
    pub variants: Vec<VariantReport>,
}

/// Aggregated counts for one rule ID across the whole corpus run.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuleTally {
    pub rule_id: String,
    pub checklist: String,
    pub total: usize,
    pub files: usize,
    pub by_variant: BTreeMap<String, usize>,
}

/// Timing distribution summary in milliseconds.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TimingStats {
    pub count: usize,
    pub min_ms: u64,
    pub p50_ms: u64,
    pub p90_ms: u64,
    pub max_ms: u64,
    pub mean_ms: f64,
    pub total_ms: u64,
}

/// Aggregated counts for one drawing variant (`asme_b` or `iso_a3`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct VariantAggregate {
    pub variant: String,
    pub ran: usize,
    pub passed: usize,
    pub recipe_errors: usize,
    pub pdf_ok: usize,
    pub svg_ok: usize,
    pub dimensions_placed: usize,
    pub standards_passed: usize,
    pub standards_findings: usize,
    pub remeasure_passed: usize,
    pub remeasure_checked: usize,
    pub remeasure_failed: usize,
    pub sufficiency_ran: usize,
    pub sufficiency_passed: usize,
    pub sufficiency_findings: usize,
    pub sufficiency_skipped: usize,
}

/// Aggregated counts across all outcomes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct OutcomeCounts {
    pub total: usize,
    pub pass: usize,
    pub check_fail: usize,
    pub import_fail: usize,
    pub recipe_fail: usize,
    pub timeout: usize,
    pub crash: usize,
}

/// Metadata describing how the corpus run was configured.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunConfigSummary {
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    pub variants: Vec<String>,
    pub timeout_secs: u64,
    pub jobs: usize,
    pub sufficiency_hook: String,
    pub wall_ms: u64,
}

/// Complete JSON report written by `cargo xtask drawing-corpus`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CorpusReport {
    pub config: RunConfigSummary,
    pub outcomes: OutcomeCounts,
    pub variants: Vec<VariantAggregate>,
    pub rules: Vec<RuleTally>,
    pub file_timing: TimingStats,
    pub import_timing: TimingStats,
    pub crashes_and_timeouts: Vec<FailureEntry>,
    pub files: Vec<FileResult>,
}

/// Summary row for a crash, timeout, or import/recipe error.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FailureEntry {
    pub name: String,
    pub outcome: FileOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    pub total_ms: u64,
    pub error: String,
}

struct RuleAccumulator {
    checklist: String,
    total: usize,
    files: BTreeSet<String>,
    by_variant: BTreeMap<String, usize>,
}

/// Aggregate per-file results into a complete [`CorpusReport`].
pub fn build_report(config: RunConfigSummary, mut files: Vec<FileResult>) -> CorpusReport {
    files.sort_by(|a, b| a.name.cmp(&b.name));

    let mut outcomes = OutcomeCounts { total: files.len(), ..OutcomeCounts::default() };
    let mut variant_map: BTreeMap<String, VariantAggregate> = BTreeMap::new();
    for v in &config.variants {
        variant_map.insert(v.clone(), VariantAggregate { variant: v.clone(), ..VariantAggregate::default() });
    }

    let mut rule_acc: BTreeMap<String, RuleAccumulator> = BTreeMap::new();
    let mut file_times = Vec::with_capacity(files.len());
    let mut import_times = Vec::new();
    let mut crashes_and_timeouts = Vec::new();

    for f in &files {
        match f.outcome {
            FileOutcome::Pass => outcomes.pass += 1,
            FileOutcome::CheckFail => outcomes.check_fail += 1,
            FileOutcome::ImportFail => outcomes.import_fail += 1,
            FileOutcome::RecipeFail => outcomes.recipe_fail += 1,
            FileOutcome::Timeout => outcomes.timeout += 1,
            FileOutcome::Crash => outcomes.crash += 1,
        }
        file_times.push(f.total_ms);
        if f.import_ms > 0 {
            import_times.push(f.import_ms);
        }
        if matches!(f.outcome, FileOutcome::Timeout | FileOutcome::Crash) {
            crashes_and_timeouts.push(FailureEntry {
                name: f.name.clone(),
                outcome: f.outcome,
                stage: f.stage.clone(),
                total_ms: f.total_ms,
                error: f.error.clone().unwrap_or_else(|| f.outcome.label().to_string()),
            });
        }
        for v in &f.variants {
            let agg = variant_map
                .entry(v.variant.clone())
                .or_insert_with(|| VariantAggregate { variant: v.variant.clone(), ..VariantAggregate::default() });
            agg.ran += 1;
            if v.passed {
                agg.passed += 1;
            }
            if v.recipe_error.is_some() {
                agg.recipe_errors += 1;
            }
            if v.pdf_ok {
                agg.pdf_ok += 1;
            }
            if v.svg_ok {
                agg.svg_ok += 1;
            }
            agg.dimensions_placed += v.dimensions_placed;
            if v.recipe_error.is_none() {
                if v.standards.passed {
                    agg.standards_passed += 1;
                }
                agg.standards_findings += v.standards.finding_count;
                if v.remeasure.passed {
                    agg.remeasure_passed += 1;
                }
                agg.remeasure_checked += v.remeasure.checked_count;
                agg.remeasure_failed += v.remeasure.failure_count;
                match &v.sufficiency {
                    SufficiencySummary::Skipped { .. } => agg.sufficiency_skipped += 1,
                    SufficiencySummary::Ran { passed, finding_count, findings_by_rule } => {
                        agg.sufficiency_ran += 1;
                        if *passed {
                            agg.sufficiency_passed += 1;
                        }
                        agg.sufficiency_findings += *finding_count;
                        for (rule_id, &cnt) in findings_by_rule {
                            let entry = rule_acc.entry(rule_id.clone()).or_insert_with(|| RuleAccumulator {
                                checklist: "sufficiency".to_string(),
                                total: 0,
                                files: BTreeSet::new(),
                                by_variant: BTreeMap::new(),
                            });
                            entry.total += cnt;
                            entry.files.insert(f.name.clone());
                            *entry.by_variant.entry(v.variant.clone()).or_insert(0) += cnt;
                        }
                    }
                    SufficiencySummary::Error { .. } => agg.sufficiency_ran += 1,
                }
                // Tally per-rule findings from drawing-standards and drawing-remeasure for completed variants.
                let mut checklist_by_rule: BTreeMap<&str, &str> = BTreeMap::new();
                for finding in &v.standards.findings {
                    checklist_by_rule.entry(finding.rule_id.as_str()).or_insert(finding.checklist.as_str());
                }
                for (rule_id, &cnt) in &v.standards.findings_by_rule {
                    let checklist = checklist_by_rule.get(rule_id.as_str()).copied().unwrap_or("-");
                    let entry = rule_acc.entry(rule_id.clone()).or_insert_with(|| RuleAccumulator {
                        checklist: checklist.to_string(),
                        total: 0,
                        files: BTreeSet::new(),
                        by_variant: BTreeMap::new(),
                    });
                    entry.total += cnt;
                    entry.files.insert(f.name.clone());
                    *entry.by_variant.entry(v.variant.clone()).or_insert(0) += cnt;
                }
                if v.remeasure.failure_count > 0 {
                    let entry = rule_acc.entry("remeasure.mismatch".to_string()).or_insert_with(|| RuleAccumulator {
                        checklist: "38".to_string(),
                        total: 0,
                        files: BTreeSet::new(),
                        by_variant: BTreeMap::new(),
                    });
                    entry.total += v.remeasure.failure_count;
                    entry.files.insert(f.name.clone());
                    *entry.by_variant.entry(v.variant.clone()).or_insert(0) += v.remeasure.failure_count;
                }
            }
        }
    }

    let mut rules: Vec<RuleTally> = rule_acc
        .into_iter()
        .map(|(rule_id, acc)| RuleTally { rule_id, checklist: acc.checklist, total: acc.total, files: acc.files.len(), by_variant: acc.by_variant })
        .collect();
    rules.sort_by(|a, b| b.total.cmp(&a.total).then_with(|| a.rule_id.cmp(&b.rule_id)));

    let variants: Vec<VariantAggregate> = variant_map.into_values().collect();
    let file_timing = compute_timing_stats(&file_times);
    let import_timing = compute_timing_stats(&import_times);

    CorpusReport { config, outcomes, variants, rules, file_timing, import_timing, crashes_and_timeouts, files }
}

/// Compute min/p50/p90/max/mean/total timing statistics in milliseconds.
pub fn compute_timing_stats(samples: &[u64]) -> TimingStats {
    if samples.is_empty() {
        return TimingStats::default();
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let n = sorted.len();
    let total_ms: u64 = sorted.iter().copied().sum();
    let p50_ms = sorted[(n - 1) / 2];
    let p90_ms = sorted[((n - 1) * 9) / 10];
    TimingStats { count: n, min_ms: sorted[0], p50_ms, p90_ms, max_ms: sorted[n - 1], mean_ms: total_ms as f64 / n as f64, total_ms }
}

/// Render a [`CorpusReport`] as a GitHub-Flavored Markdown summary.
pub fn render_markdown(report: &CorpusReport) -> String {
    let mut md = String::new();
    let _ = writeln!(md, "# Drawing Corpus Summary");
    let _ = writeln!(md);
    let _ = writeln!(
        md,
        "- **Source**: `{}`{}{}",
        report.config.source,
        report.config.count.map(|c| format!(" (`--count {c}`)")).unwrap_or_default(),
        report.config.seed.map(|s| format!(" (`--seed {s}`)")).unwrap_or_default(),
    );
    let _ = writeln!(
        md,
        "- **Recipes**: {} | **Per-file budget**: {} s | **Jobs**: {} | **Wall time**: {:.2} s",
        report.config.variants.join(", "),
        report.config.timeout_secs,
        report.config.jobs,
        report.config.wall_ms as f64 / 1000.0
    );
    let _ = writeln!(md, "- **Sufficiency hook**: {}", report.config.sufficiency_hook);
    let _ = writeln!(md);

    // Overall outcomes
    let o = &report.outcomes;
    let _ = writeln!(md, "## Outcomes");
    let _ = writeln!(md);
    let _ = writeln!(md, "| Total | Pass | Check fail | Import fail | Recipe fail | Timeout | Crash |");
    let _ = writeln!(md, "| ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
    let _ = writeln!(md, "| {} | {} | {} | {} | {} | {} | {} |", o.total, o.pass, o.check_fail, o.import_fail, o.recipe_fail, o.timeout, o.crash);
    let _ = writeln!(md);

    // Per-variant summary
    let _ = writeln!(md, "## Per-variant summary");
    let _ = writeln!(md);
    let _ = writeln!(
        md,
        "| Variant | Ran | Pass | Recipe err | PDF ok | SVG ok | Dims placed | Standards pass | Standards findings | Re-measure pass | Re-measure dims (fail) | Sufficiency |"
    );
    let _ = writeln!(md, "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |");
    for v in &report.variants {
        let suff = if v.sufficiency_ran == 0 {
            format!("hook pending ({} skipped)", v.sufficiency_skipped)
        } else {
            format!("{}/{} pass ({} findings)", v.sufficiency_passed, v.sufficiency_ran, v.sufficiency_findings)
        };
        let _ = writeln!(
            md,
            "| `{}` | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} ({}) | {} |",
            v.variant,
            v.ran,
            v.passed,
            v.recipe_errors,
            v.pdf_ok,
            v.svg_ok,
            v.dimensions_placed,
            v.standards_passed,
            v.standards_findings,
            v.remeasure_passed,
            v.remeasure_checked,
            v.remeasure_failed,
            suff,
        );
    }
    let _ = writeln!(md);

    // Timings
    let _ = writeln!(md, "## Timings (ms)");
    let _ = writeln!(md);
    let _ = writeln!(md, "| Scope | Count | Min | p50 | p90 | Max | Mean | Total (s) |");
    let _ = writeln!(md, "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
    for (label, t) in [("Per-file total", &report.file_timing), ("STEP import", &report.import_timing)] {
        let _ = writeln!(
            md,
            "| {label} | {} | {} | {} | {} | {} | {:.1} | {:.2} |",
            t.count,
            t.min_ms,
            t.p50_ms,
            t.p90_ms,
            t.max_ms,
            t.mean_ms,
            t.total_ms as f64 / 1000.0
        );
    }
    let _ = writeln!(md);

    // Per-rule counts
    let _ = writeln!(md, "## Findings by rule");
    let _ = writeln!(md);
    if report.rules.is_empty() {
        let _ = writeln!(md, "No rule findings reported.");
    } else {
        let variant_cols = &report.config.variants;
        let _ = write!(md, "| Rule | Checklist | Total | Files |");
        for vc in variant_cols {
            let _ = write!(md, " `{vc}` |");
        }
        let _ = writeln!(md);
        let _ = write!(md, "| --- | --- | ---: | ---: |");
        for _ in variant_cols {
            let _ = write!(md, " ---: |");
        }
        let _ = writeln!(md);
        for r in &report.rules {
            let _ = write!(md, "| `{}` | {} | {} | {} |", r.rule_id, r.checklist, r.total, r.files);
            for vc in variant_cols {
                let c = r.by_variant.get(vc).copied().unwrap_or(0);
                let _ = write!(md, " {c} |");
            }
            let _ = writeln!(md);
        }
    }
    let _ = writeln!(md);

    // Crashes & timeouts
    let _ = writeln!(md, "## Crashes and timeouts");
    let _ = writeln!(md);
    if report.crashes_and_timeouts.is_empty() {
        let _ = writeln!(md, "None (0 crashes, 0 timeouts).");
    } else {
        let _ = writeln!(md, "| File | Outcome | Stage | Time (ms) | Error |");
        let _ = writeln!(md, "| --- | --- | --- | ---: | --- |");
        for ct in &report.crashes_and_timeouts {
            let stage = ct.stage.as_deref().unwrap_or("-");
            let err = sanitize_md_cell(&ct.error, 140);
            let _ = writeln!(md, "| `{}` | `{}` | `{stage}` | {} | {err} |", ct.name, ct.outcome.label(), ct.total_ms);
        }
    }
    let _ = writeln!(md);

    // Per-file table
    let _ = writeln!(md, "## Per-file results");
    let _ = writeln!(md);
    let _ = writeln!(md, "| File | Family | Bodies | Faces | Outcome | Variants | Time (ms) | Note |");
    let _ = writeln!(md, "| --- | --- | ---: | ---: | --- | --- | ---: | --- |");
    for f in &report.files {
        let var_summary = if f.variants.is_empty() {
            "-".to_string()
        } else {
            f.variants
                .iter()
                .map(|v| {
                    if v.recipe_error.is_some() {
                        format!("{}:err", v.variant)
                    } else {
                        format!(
                            "{}:{}({}std/{}rm/{}d)",
                            v.variant,
                            if v.passed { "ok" } else { "fail" },
                            v.standards.finding_count,
                            v.remeasure.failure_count,
                            v.dimensions_placed
                        )
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let note = f
            .error
            .as_deref()
            .or_else(|| f.variants.iter().find_map(|v| v.recipe_error.as_deref()))
            .map(|s| sanitize_md_cell(s, 100))
            .unwrap_or_else(|| "-".to_string());
        let _ = writeln!(
            md,
            "| `{}` | `{}` | {} | {} | `{}` | {} | {} | {} |",
            f.name,
            f.family,
            f.body_count,
            f.face_count,
            f.outcome.label(),
            var_summary,
            f.total_ms,
            note
        );
    }

    md
}

fn sanitize_md_cell(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            '|' => '/',
            other => other,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut s: String = trimmed.chars().take(max_chars.saturating_sub(3)).collect();
        s.push_str("...");
        s
    }
}
