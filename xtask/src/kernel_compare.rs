//! `cargo xtask kernel-compare DIR...`: the kernel rig's runs on several kernels joined into one
//! table (`docs/design/kernel-layer.md` §8, "One comparison table"). Each DIR is a run's output
//! folder (`cargo xtask kernel-cases [--kernel NAME]`), its `results.json` the input; the first
//! is the reference (solidcore's run). The table has one row per area, one column group per run
//! (pass, refused, failed, fell back, median seconds), and the cases whose status differs from
//! the reference's, under it. Written to `target/kernel-compare/table.md` and `table.json`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::kernel_cases::{read, save_json};
use crate::root;

/// One run: its kernel (each case says it), and each case's result by its path.
struct Run {
    kernel: String,
    cases: BTreeMap<String, Value>,
}

fn load(dir: &Path) -> Result<Run, String> {
    let path = dir.join("results.json");
    let Value::Array(all) = read(&path) else {
        return Err(format!("{}: no results (run cargo xtask kernel-cases --out {} first)", path.display(), dir.display()));
    };
    let kernel = all.iter().find_map(|r| r["kernel"].as_str()).unwrap_or("solidcore").to_string();
    let cases = all.into_iter().filter_map(|r| Some((r["path"].as_str()?.to_string(), r))).collect();
    Ok(Run { kernel, cases })
}

/// How a case ended, as the table counts it.
fn bucket(status: &str) -> &'static str {
    match status {
        "pass" => "pass",
        "unsupported" => "refused",
        "fallback" => "fell back",
        _ => "failed",
    }
}

/// The median of `v` (sorted here), `None` for none.
fn median(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => v.get(n / 2).copied(),
        _ => Some((v[n / 2 - 1] + v[n / 2]) / 2.0),
    }
}

/// The table of `runs` (the first the reference) as JSON: per area, per run, the counts and the
/// median seconds of its passing cases, and the cases whose status differs from the reference's.
fn table(runs: &[Run]) -> Value {
    let mut areas: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for run in runs {
        for (path, r) in &run.cases {
            let area = r["area"].as_str().map_or_else(|| path.split('/').next().unwrap_or_default().to_string(), str::to_string);
            let list = areas.entry(area).or_default();
            if !list.contains(path) {
                list.push(path.clone());
            }
        }
    }
    let status = |run: &Run, path: &str| run.cases.get(path).and_then(|r| r["status"].as_str()).unwrap_or("missing").to_string();
    let rows: Vec<Value> = areas
        .iter_mut()
        .map(|(area, paths)| {
            paths.sort();
            let columns: Vec<Value> = runs
                .iter()
                .map(|run| {
                    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
                    for p in paths.iter() {
                        *counts.entry(bucket(&status(run, p))).or_insert(0) += 1;
                    }
                    let passing = paths.iter().filter_map(|p| run.cases.get(p)).filter(|r| r["status"] == "pass");
                    let seconds = median(passing.filter_map(|r| r["seconds"].as_f64()).collect());
                    json!({"kernel": run.kernel, "counts": counts, "median_seconds": seconds})
                })
                .collect();
            let differ: Vec<Value> = paths
                .iter()
                .filter(|p| runs.iter().skip(1).any(|run| status(run, p) != status(&runs[0], p)))
                .map(|p| {
                    let each: Vec<Value> = runs
                        .iter()
                        .map(|run| json!({"kernel": run.kernel, "status": status(run, p), "error": run.cases.get(p.as_str()).map(|r| r["error"].clone())}))
                        .collect();
                    json!({"case": p, "runs": each})
                })
                .collect();
            json!({"area": area, "cases": paths.len(), "runs": columns, "differ": differ})
        })
        .collect();
    json!({"kernels": runs.iter().map(|r| r.kernel.clone()).collect::<Vec<_>>(), "areas": rows})
}

/// The table as Markdown: one row per area, then each area's differing cases.
fn markdown(t: &Value) -> String {
    let kernels: Vec<&str> = t["kernels"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut out =
        String::from("# Kernel comparison\n\nThe kernel rig's cases on each kernel (`cargo xtask kernel-compare`), the first the reference.\n");
    out.push_str("Each kernel's column: pass / refused / failed / fell back, and the median seconds of its passing cases.\n\n| Area | Cases |");
    for k in &kernels {
        out.push_str(&format!(" {k} |"));
    }
    out.push_str(" Cases that differ |\n|---|---|");
    out.push_str(&"---|".repeat(kernels.len() + 1));
    out.push('\n');
    let areas = t["areas"].as_array().cloned().unwrap_or_default();
    for a in &areas {
        out.push_str(&format!("| {} | {} |", a["area"].as_str().unwrap_or("?"), a["cases"]));
        for col in a["runs"].as_array().into_iter().flatten() {
            let n = |b: &str| col["counts"][b].as_u64().unwrap_or(0);
            let secs = col["median_seconds"].as_f64().map_or_else(|| "-".to_string(), |s| format!("{s:.3} s"));
            out.push_str(&format!(" {} / {} / {} / {}, {secs} |", n("pass"), n("refused"), n("failed"), n("fell back")));
        }
        out.push_str(&format!(" {} |\n", a["differ"].as_array().map_or(0, Vec::len)));
    }
    for a in &areas {
        let differ = a["differ"].as_array().cloned().unwrap_or_default();
        if differ.is_empty() {
            continue;
        }
        out.push_str(&format!("\n## {}\n\n", a["area"].as_str().unwrap_or("?")));
        for d in &differ {
            let each: Vec<String> = d["runs"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| {
                    let error = r["error"].as_str().map(|e| format!(" ({})", e.chars().take(160).collect::<String>())).unwrap_or_default();
                    format!("{}: {}{error}", r["kernel"].as_str().unwrap_or("?"), r["status"].as_str().unwrap_or("?"))
                })
                .collect();
            out.push_str(&format!("- `{}`: {}\n", d["case"].as_str().unwrap_or("?"), each.join("; ")));
        }
    }
    out
}

pub fn run(rest: &[&str]) -> Result<(), String> {
    let dirs: Vec<PathBuf> = rest.iter().filter(|a| !a.starts_with("--")).map(|d| root().join(d)).collect();
    if dirs.len() < 2 {
        return Err("usage: cargo xtask kernel-compare DIR DIR... (kernel-cases output folders, the reference first)".into());
    }
    let runs = dirs.iter().map(|d| load(d)).collect::<Result<Vec<_>, _>>()?;
    let t = table(&runs);
    let out = root().join("target/kernel-compare");
    save_json(&out, "table.json", &t)?;
    let md = markdown(&t);
    std::fs::write(out.join("table.md"), &md).map_err(|e| format!("{}: {e}", out.join("table.md").display()))?;
    println!("{md}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_of(kernel: &str, cases: &[(&str, &str, f64)]) -> Run {
        let cases = cases
            .iter()
            .map(|(p, s, secs)| (p.to_string(), json!({"path": p, "area": p.split('/').next(), "status": s, "seconds": secs, "kernel": kernel})))
            .collect();
        Run { kernel: kernel.into(), cases }
    }

    /// Each area counts each kernel's outcomes and the median time of its passes, and lists the
    /// cases whose status is not the reference's.
    #[test]
    fn the_table_counts_each_area_per_kernel_and_lists_the_cases_that_differ() {
        let solidcore = run_of("solidcore", &[("fillets/a", "pass", 1.0), ("fillets/b", "pass", 3.0), ("booleans/c", "fail", 0.5)]);
        let probe = run_of("probe", &[("fillets/a", "pass", 2.0), ("fillets/b", "fallback", 1.0), ("booleans/c", "fail", 0.1)]);
        let t = table(&[solidcore, probe]);
        assert_eq!(t["kernels"], json!(["solidcore", "probe"]));
        let fillets = &t["areas"][1];
        assert_eq!((fillets["area"].as_str(), fillets["cases"].as_u64()), (Some("fillets"), Some(2)));
        assert_eq!(fillets["runs"][0]["counts"], json!({"pass": 2}));
        assert_eq!(fillets["runs"][0]["median_seconds"], json!(2.0));
        assert_eq!(fillets["runs"][1]["counts"], json!({"pass": 1, "fell back": 1}));
        assert_eq!(fillets["differ"].as_array().map(Vec::len), Some(1));
        assert_eq!(fillets["differ"][0]["case"], "fillets/b");
        assert_eq!(t["areas"][0]["differ"].as_array().map(Vec::len), Some(0));
        let md = markdown(&t);
        assert!(md.contains("| fillets | 2 | 2 / 0 / 0 / 0, 2.000 s | 1 / 0 / 0 / 1, 2.000 s | 1 |"), "{md}");
        assert!(md.contains("- `fillets/b`: solidcore: pass; probe: fallback"), "{md}");
    }
}
