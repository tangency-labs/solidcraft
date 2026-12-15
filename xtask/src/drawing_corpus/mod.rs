//! `cargo xtask drawing-corpus`: run SolidCraft's headless drawing pipeline and checkers
//! (`drawing-standards`, `drawing-remeasure`, and the `drawing-sufficiency` hook) end-to-end
//! over a manifest of public synthetic STEP parts.
//!
//! Never uses private corpus data. Generates deterministic parts on demand from
//! `tools/synthetic-step/generate.py` when running a tier manifest or `--count`/`--seed`.

pub mod report;
pub mod runner;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use report::{CorpusReport, FileResult, RunConfigSummary, build_report, render_markdown};
use runner::{FileRunSpec, RecipeVariant, SufficiencyHook, run_file_with_budget};

/// Default committed 20-file synthetic tier manifest (no committed binaries).
pub const DEFAULT_MANIFEST: &str = "tools/synthetic-step/drawing-l0.toml";
const GENERATOR_SCRIPT: &str = "tools/synthetic-step/generate.py";
const DEFAULT_OUT_DIR: &str = "target/drawing-corpus";
const DEFAULT_TIMEOUT_SECS: u64 = 60;

const USAGE: &str = "\
usage: cargo xtask drawing-corpus (--manifest FILE | --count N [--seed S]) [options]

inputs (choose one; defaults to --manifest tools/synthetic-step/drawing-l0.toml):
  --manifest FILE         TOML manifest of STEP files (auto-regenerates missing tier files via
                          tools/synthetic-step/generate.py and verifies every sha256)
  --count N               generate N synthetic STEP files via tools/synthetic-step/generate.py
  --seed S                seed offset for --count generation (default: 0)

options:
  --out DIR               output directory for reports and work files (default: target/drawing-corpus)
  --json-out FILE         JSON summary path (default: <out>/summary.json)
  --md-out FILE           Markdown summary path (default: <out>/summary.md)
  --standards LIST        comma-separated recipes: asme,iso (default: asme,iso)
  --timeout SECS          per-file wall-clock budget in seconds (default: 60)
  --jobs N                parallel worker processes (default: 1)
  --only NAME             filter manifest to case NAME (repeatable or comma-separated)
  --limit N               run at most N cases from the manifest
  --cli PATH              path to an already-built solidcraft-cli binary
  --sufficiency-cmd CMD   external drawing-sufficiency hook command (optional; pending #26143)
  --keep-exports          retain exported PDF/SVG files under <out>/exports/
  --no-fail               exit 0 even when checks, imports, timeouts, or crashes occur
";

#[derive(Clone, Debug, Deserialize)]
pub struct ManifestSource {
    pub name: String,
    pub dir: String,
    #[allow(dead_code)]
    pub licence: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ManifestFile {
    pub name: String,
    pub source: String,
    pub path: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CorpusManifest {
    pub source: Vec<ManifestSource>,
    pub file: Vec<ManifestFile>,
}

/// Resolved STEP file ready for execution.
#[derive(Clone, Debug)]
pub struct ResolvedCase {
    pub name: String,
    pub family: String,
    pub path: PathBuf,
    pub display_path: String,
}

/// Configuration for running the drawing corpus stage.
#[derive(Clone, Debug)]
pub struct CorpusConfig {
    pub root: PathBuf,
    pub manifest: Option<PathBuf>,
    pub count: Option<usize>,
    pub seed: Option<u64>,
    pub out_dir: PathBuf,
    pub json_out: PathBuf,
    pub md_out: PathBuf,
    pub variants: Vec<RecipeVariant>,
    pub timeout: Duration,
    pub jobs: usize,
    pub only: Vec<String>,
    pub limit: Option<usize>,
    pub cli: Vec<String>,
    pub sufficiency: SufficiencyHook,
    pub keep_exports: bool,
    pub quiet: bool,
}

pub fn run(root: &Path, rest: &[&str]) -> Result<(), String> {
    if rest.contains(&"-h") || rest.contains(&"--help") {
        print!("{USAGE}");
        return Ok(());
    }
    let arg = |name: &str| rest.iter().position(|a| *a == name).and_then(|i| rest.get(i + 1)).copied();

    let manifest_arg = arg("--manifest").map(PathBuf::from);
    let count_arg: Option<usize> = match arg("--count") {
        Some(raw) => Some(raw.parse::<usize>().map_err(|_| format!("invalid --count '{raw}'"))?),
        None => None,
    };
    let seed_arg: Option<u64> = match arg("--seed") {
        Some(raw) => Some(raw.parse::<u64>().map_err(|_| format!("invalid --seed '{raw}'"))?),
        None => None,
    };
    if manifest_arg.is_some() && count_arg.is_some() {
        return Err(format!("specify either --manifest or --count, not both\n\n{USAGE}"));
    }
    if seed_arg.is_some() && count_arg.is_none() {
        return Err("--seed requires --count N".to_string());
    }

    let manifest = if count_arg.is_some() {
        None
    } else {
        Some(match manifest_arg {
            Some(p) if p.is_absolute() => p,
            Some(p) => root.join(p),
            None => root.join(DEFAULT_MANIFEST),
        })
    };

    let out_dir = match arg("--out").map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        Some(p) => root.join(p),
        None => root.join(DEFAULT_OUT_DIR),
    };
    let json_out = match arg("--json-out").map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        Some(p) => root.join(p),
        None => out_dir.join("summary.json"),
    };
    let md_out = match arg("--md-out").map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        Some(p) => root.join(p),
        None => out_dir.join("summary.md"),
    };

    let variants = match arg("--standards") {
        Some(list) => {
            let mut out = Vec::new();
            for tok in list.split(',').filter(|s| !s.trim().is_empty()) {
                let v = RecipeVariant::parse(tok)?;
                if !out.contains(&v) {
                    out.push(v);
                }
            }
            if out.is_empty() {
                return Err("--standards must specify at least one of asme, iso".into());
            }
            out
        }
        None => vec![RecipeVariant::AsmeB3rdAngle, RecipeVariant::IsoA31stAngle],
    };

    let timeout_secs: u64 = match arg("--timeout") {
        Some(raw) => raw.parse::<u64>().map_err(|_| format!("invalid --timeout '{raw}'"))?,
        None => DEFAULT_TIMEOUT_SECS,
    };
    if timeout_secs == 0 {
        return Err("--timeout must be at least 1 second".into());
    }

    let jobs: usize = match arg("--jobs") {
        Some(raw) => raw.parse::<usize>().map_err(|_| format!("invalid --jobs '{raw}'"))?,
        None => 1,
    };
    if jobs == 0 {
        return Err("--jobs must be at least 1".into());
    }

    let mut only = Vec::new();
    for (i, a) in rest.iter().enumerate() {
        if *a == "--only"
            && let Some(val) = rest.get(i + 1)
        {
            for item in val.split(',').filter(|s| !s.trim().is_empty()) {
                only.push(item.trim().to_string());
            }
        }
    }

    let limit: Option<usize> = match arg("--limit") {
        Some(raw) => Some(raw.parse::<usize>().map_err(|_| format!("invalid --limit '{raw}'"))?),
        None => None,
    };

    let sufficiency = match arg("--sufficiency-cmd") {
        Some(raw) => {
            let parts: Vec<String> = raw.split_whitespace().map(str::to_string).collect();
            if parts.is_empty() {
                return Err("--sufficiency-cmd cannot be empty".into());
            }
            SufficiencyHook::External(parts)
        }
        None => SufficiencyHook::Pending,
    };

    let cli = resolve_or_build_cli(root, arg("--cli"))?;
    let keep_exports = rest.contains(&"--keep-exports");
    let no_fail = rest.contains(&"--no-fail");

    let config = CorpusConfig {
        root: root.to_path_buf(),
        manifest,
        count: count_arg,
        seed: seed_arg,
        out_dir,
        json_out,
        md_out,
        variants,
        timeout: Duration::from_secs(timeout_secs),
        jobs,
        only,
        limit,
        cli,
        sufficiency,
        keep_exports,
        quiet: false,
    };

    let report = run_corpus(&config)?;
    let o = &report.outcomes;
    println!(
        "drawing-corpus: {} total | {} pass | {} check_fail | {} import_fail | {} recipe_fail | {} timeout | {} crash ({:.2} s)",
        o.total,
        o.pass,
        o.check_fail,
        o.import_fail,
        o.recipe_fail,
        o.timeout,
        o.crash,
        report.config.wall_ms as f64 / 1000.0
    );
    println!("  JSON summary:     {}", config.json_out.display());
    println!("  Markdown summary: {}", config.md_out.display());

    if o.pass < o.total && !no_fail {
        return Err(format!("drawing-corpus: {} of {} file(s) did not pass", o.total - o.pass, o.total));
    }
    Ok(())
}

/// Run the full drawing corpus stage and write JSON + Markdown summaries.
pub fn run_corpus(config: &CorpusConfig) -> Result<CorpusReport, String> {
    let wall_started = Instant::now();
    std::fs::create_dir_all(&config.out_dir).map_err(|e| format!("{}: {e}", config.out_dir.display()))?;

    let (source_label, mut cases) = prepare_cases(config)?;
    if !config.only.is_empty() {
        cases.retain(|c| config.only.iter().any(|want| want == &c.name));
    }
    if let Some(lim) = config.limit {
        cases.truncate(lim);
    }
    if cases.is_empty() {
        return Err("drawing-corpus: no STEP files matched the manifest/filters".into());
    }

    let export_root = config.out_dir.join("exports");
    std::fs::create_dir_all(&export_root).map_err(|e| format!("{}: {e}", export_root.display()))?;

    let total = cases.len();
    let cursor = AtomicUsize::new(0);
    let completed = AtomicUsize::new(0);
    let results: Mutex<Vec<FileResult>> = Mutex::new(Vec::with_capacity(total));
    let worker_count = config.jobs.clamp(1, total);

    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            let cases_ref = &cases;
            let cursor_ref = &cursor;
            let completed_ref = &completed;
            let results_ref = &results;
            let export_root_ref = &export_root;
            scope.spawn(move || {
                loop {
                    let idx = cursor_ref.fetch_add(1, Ordering::Relaxed);
                    if idx >= cases_ref.len() {
                        break;
                    }
                    let case = &cases_ref[idx];
                    let spec = FileRunSpec {
                        cli: &config.cli,
                        name: &case.name,
                        family: &case.family,
                        step_path: &case.path,
                        display_path: &case.display_path,
                        variants: &config.variants,
                        budget: config.timeout,
                        export_root: export_root_ref,
                        keep_exports: config.keep_exports,
                        sufficiency: &config.sufficiency,
                    };
                    let res = run_file_with_budget(&spec);
                    let done = completed_ref.fetch_add(1, Ordering::Relaxed) + 1;
                    if !config.quiet {
                        let var_info = res
                            .variants
                            .iter()
                            .map(|v| {
                                format!(
                                    "{}:{}(std={},rm={}/{},d={})",
                                    v.variant,
                                    if v.passed { "ok" } else { "fail" },
                                    v.standards.finding_count,
                                    v.remeasure.failure_count,
                                    v.remeasure.checked_count,
                                    v.dimensions_placed
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(" ");
                        println!(
                            "  [{done:>3}/{total}] {:<11} {:<24} {:>5} ms  {}",
                            res.outcome.label(),
                            res.name,
                            res.total_ms,
                            if var_info.is_empty() { res.error.as_deref().unwrap_or("") } else { &var_info }
                        );
                    }
                    if let Ok(mut guard) = results_ref.lock() {
                        guard.push(res);
                    }
                }
            });
        }
    });

    if !config.keep_exports {
        let _ = std::fs::remove_dir_all(&export_root);
    }

    let file_results = results.into_inner().map_err(|_| "results lock poisoned".to_string())?;
    let summary_cfg = RunConfigSummary {
        source: source_label,
        seed: config.seed,
        count: config.count,
        variants: config.variants.iter().map(|v| v.id().to_string()).collect(),
        timeout_secs: config.timeout.as_secs(),
        jobs: worker_count,
        sufficiency_hook: config.sufficiency.describe(),
        wall_ms: wall_started.elapsed().as_millis() as u64,
    };
    let report = build_report(summary_cfg, file_results);

    write_parent(&config.json_out)?;
    let json_text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    std::fs::write(&config.json_out, format!("{json_text}\n")).map_err(|e| format!("{}: {e}", config.json_out.display()))?;

    write_parent(&config.md_out)?;
    let md_text = render_markdown(&report);
    std::fs::write(&config.md_out, md_text).map_err(|e| format!("{}: {e}", config.md_out.display()))?;

    Ok(report)
}

fn write_parent(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    Ok(())
}

/// Resolve manifest entries into concrete STEP file paths, auto-regenerating synthetic STEP files
/// via `tools/synthetic-step/generate.py` when running `--count` or a tier manifest without files on disk.
fn prepare_cases(config: &CorpusConfig) -> Result<(String, Vec<ResolvedCase>), String> {
    if let Some(count) = config.count {
        let seed = config.seed.unwrap_or(0);
        let gen_dir = config.out_dir.join(format!("generated-c{count}-s{seed}"));
        run_generator(&config.root, &gen_dir, GeneratorMode::Count { count, seed })?;
        let manifest_path = gen_dir.join("manifest.toml");
        let cases = load_and_verify_manifest(&manifest_path, &gen_dir)?;
        return Ok((format!("synthetic-step(count={count}, seed={seed})"), cases));
    }

    let manifest_path = config.manifest.as_ref().ok_or("missing --manifest or --count")?;
    let raw = std::fs::read_to_string(manifest_path).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let parsed: CorpusManifest = toml::from_str(&raw).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let base_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));

    // Check whether all referenced files exist beside the manifest; if not, regenerate via `--tier`.
    let sources: BTreeMap<&str, &ManifestSource> = parsed.source.iter().map(|s| (s.name.as_str(), s)).collect();
    let all_present =
        parsed.file.iter().all(|entry| sources.get(entry.source.as_str()).is_some_and(|src| base_dir.join(&src.dir).join(&entry.path).is_file()));

    let effective_dir = if all_present {
        base_dir.to_path_buf()
    } else {
        let stem = manifest_path.file_stem().and_then(|s| s.to_str()).unwrap_or("tier");
        let gen_dir = config.out_dir.join(format!("generated-{stem}"));
        run_generator(&config.root, &gen_dir, GeneratorMode::Tier(manifest_path))?;
        gen_dir
    };

    let cases = resolve_manifest_entries(&parsed, &effective_dir)?;
    let label = manifest_path.strip_prefix(&config.root).map(|p| p.display().to_string()).unwrap_or_else(|_| manifest_path.display().to_string());
    Ok((label, cases))
}

enum GeneratorMode<'a> {
    Count { count: usize, seed: u64 },
    Tier(&'a Path),
}

fn run_generator(root: &Path, out_dir: &Path, mode: GeneratorMode<'_>) -> Result<(), String> {
    let script = root.join(GENERATOR_SCRIPT);
    if !script.is_file() {
        return Err(format!("synthetic STEP generator not found at {}", script.display()));
    }
    // `python3` is often missing or only the Store placeholder on Windows: use the same lookup as
    // the icon tools.
    let python = crate::icons::python()?;
    let (program, prefix) = python.split_first().ok_or("no Python command")?;
    let mut cmd = Command::new(program);
    cmd.args(prefix).arg(&script).arg(out_dir);
    match mode {
        GeneratorMode::Count { count, seed } => {
            cmd.args(["--count", &count.to_string(), "--seed", &seed.to_string()]);
        }
        GeneratorMode::Tier(tier_path) => {
            cmd.arg("--tier").arg(tier_path);
        }
    }
    let output = cmd.output().map_err(|e| format!("failed to run {} {}: {e}", python.join(" "), script.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(format!("synthetic-step generator failed ({}): {} {}", output.status, stdout.trim(), stderr.trim()));
    }
    Ok(())
}

/// Parse a manifest TOML and verify every file's sha256 against `base_dir`.
pub fn load_and_verify_manifest(manifest_path: &Path, base_dir: &Path) -> Result<Vec<ResolvedCase>, String> {
    let raw = std::fs::read_to_string(manifest_path).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let parsed: CorpusManifest = toml::from_str(&raw).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    resolve_manifest_entries(&parsed, base_dir)
}

fn resolve_manifest_entries(manifest: &CorpusManifest, base_dir: &Path) -> Result<Vec<ResolvedCase>, String> {
    let sources: BTreeMap<&str, &ManifestSource> = manifest.source.iter().map(|s| (s.name.as_str(), s)).collect();
    let mut out = Vec::with_capacity(manifest.file.len());
    for entry in &manifest.file {
        let src = sources
            .get(entry.source.as_str())
            .ok_or_else(|| format!("manifest entry '{}' references unknown source '{}'", entry.name, entry.source))?;
        let file_path = base_dir.join(&src.dir).join(&entry.path);
        if !file_path.is_file() {
            return Err(format!("manifest entry '{}': missing STEP file {}", entry.name, file_path.display()));
        }
        let actual = sha256_file(&file_path)?;
        if !actual.eq_ignore_ascii_case(&entry.sha256) {
            return Err(format!("manifest entry '{}': sha256 mismatch (actual {actual}, manifest {})", entry.name, entry.sha256));
        }
        out.push(ResolvedCase { name: entry.name.clone(), family: infer_family(&entry.name), path: file_path, display_path: entry.path.clone() });
    }
    Ok(out)
}

/// Infer the synthetic family name from a case id like `cr_spline_block_0020` -> `spline_block`.
pub fn infer_family(name: &str) -> String {
    let trimmed = name.strip_prefix("cr_").unwrap_or(name);
    if let Some((prefix, suffix)) = trimmed.rsplit_once('_')
        && !prefix.is_empty()
        && suffix.chars().all(|c| c.is_ascii_digit())
    {
        return prefix.to_string();
    }
    trimmed.to_string()
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Locate an already-built `solidcraft-cli` binary without triggering a build.
pub fn find_prebuilt_cli(root: &Path) -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("SOLIDCRAFT_CLI") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Some(p);
        }
    }
    let target_dir = std::env::var("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|_| root.join("target"));
    let bin_name = format!("solidcraft-cli{}", std::env::consts::EXE_SUFFIX);
    for profile in ["ci", "release", "debug"] {
        let candidate = target_dir.join(profile).join(&bin_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn resolve_or_build_cli(root: &Path, cli_arg: Option<&str>) -> Result<Vec<String>, String> {
    if let Some(p) = cli_arg {
        return Ok(vec![p.to_string()]);
    }
    if let Some(bin) = find_prebuilt_cli(root) {
        return Ok(vec![bin.display().to_string()]);
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    println!("drawing-corpus: building solidcraft-cli (--profile ci) once...");
    let status = Command::new(&cargo)
        .current_dir(root)
        .args(["build", "--profile", "ci", "-p", "solidcraft-cli"])
        .status()
        .map_err(|e| format!("failed to run cargo build solidcraft-cli: {e}"))?;
    if !status.success() {
        return Err(format!("cargo build --profile ci -p solidcraft-cli failed with {status}"));
    }
    if let Some(bin) = find_prebuilt_cli(root) {
        return Ok(vec![bin.display().to_string()]);
    }
    Ok(vec![cargo, "run".into(), "-q".into(), "--profile".into(), "ci".into(), "-p".into(), "solidcraft-cli".into(), "--".into()])
}
