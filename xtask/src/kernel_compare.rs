//! `cargo xtask kernel-compare DIR...`: the kernel rig's runs on several kernels joined into one
//! table (`docs/design/kernel-layer.md` §8, "One comparison table"). Each DIR is a run's output
//! folder (`cargo xtask kernel-cases [--kernel NAME]`), its `results.json` the input; the first
//! is the reference (solidcore's run). The table has one row per area, one column group per run
//! (pass, refused, failed, fell back, median seconds, the worst tolerance its passes carry), the
//! cases looser than the reference (a pass whose worst tolerance is larger than the reference's
//! on the same case), and the cases whose status differs from the reference's, under it. Written
//! to `target/kernel-compare/table.md` and `table.json`.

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
                    let passing: Vec<&Value> = passing.collect();
                    let seconds = median(passing.iter().filter_map(|r| r["seconds"].as_f64()).collect());
                    let worst = passing.iter().filter_map(|r| r["worst_tolerance"].as_f64()).reduce(f64::max);
                    json!({"kernel": run.kernel, "counts": counts, "median_seconds": seconds, "worst_tolerance": worst})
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
            // A pass on another kernel holding a larger tolerance than the reference's pass of the
            // same case: never routed (§8's accuracy gate).
            let tolerance = |run: &Run, p: &str| run.cases.get(p).filter(|r| r["status"] == "pass").and_then(|r| r["worst_tolerance"].as_f64());
            let looser: Vec<Value> = paths
                .iter()
                .flat_map(|p| {
                    let reference = tolerance(&runs[0], p);
                    runs.iter().skip(1).filter_map(move |run| match (reference, tolerance(run, p)) {
                        (Some(a), Some(b)) if b > a * (1.0 + 1e-9) => Some(json!({"case": p, "kernel": run.kernel, "tolerance": b, "reference": a})),
                        _ => None,
                    })
                })
                .collect();
            json!({"area": area, "cases": paths.len(), "runs": columns, "looser": looser, "differ": differ})
        })
        .collect();
    json!({"kernels": runs.iter().map(|r| r.kernel.clone()).collect::<Vec<_>>(), "areas": rows})
}

/// The table as Markdown: one row per area, then each area's differing cases.
fn markdown(t: &Value) -> String {
    let kernels: Vec<&str> = t["kernels"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut out =
        String::from("# Kernel comparison\n\nThe kernel rig's cases on each kernel (`cargo xtask kernel-compare`), the first the reference.\n");
    out.push_str(
        "Each kernel's column: pass / refused / failed / fell back, the median seconds of its passing cases, and the largest tolerance they carry.\n\n| Area | Cases |",
    );
    for k in &kernels {
        out.push_str(&format!(" {k} |"));
    }
    out.push_str(" Cases looser than the reference | Cases that differ |\n|---|---|");
    out.push_str(&"---|".repeat(kernels.len() + 2));
    out.push('\n');
    let areas = t["areas"].as_array().cloned().unwrap_or_default();
    for a in &areas {
        out.push_str(&format!("| {} | {} |", a["area"].as_str().unwrap_or("?"), a["cases"]));
        for col in a["runs"].as_array().into_iter().flatten() {
            let n = |b: &str| col["counts"][b].as_u64().unwrap_or(0);
            let secs = col["median_seconds"].as_f64().map_or_else(|| "-".to_string(), |s| format!("{s:.3} s"));
            let tol = col["worst_tolerance"].as_f64().map_or_else(|| "-".to_string(), |t| format!("{t:.1e} mm"));
            out.push_str(&format!(" {} / {} / {} / {}, {secs}, {tol} |", n("pass"), n("refused"), n("failed"), n("fell back")));
        }
        let count = |key: &str| a[key].as_array().map_or(0, Vec::len);
        out.push_str(&format!(" {} | {} |\n", count("looser"), count("differ")));
    }
    for a in &areas {
        let differ = a["differ"].as_array().cloned().unwrap_or_default();
        let looser = a["looser"].as_array().cloned().unwrap_or_default();
        if differ.is_empty() && looser.is_empty() {
            continue;
        }
        out.push_str(&format!("\n## {}\n\n", a["area"].as_str().unwrap_or("?")));
        for l in &looser {
            out.push_str(&format!(
                "- `{}`: looser on {}: {:.1e} mm against {:.1e} mm\n",
                l["case"].as_str().unwrap_or("?"),
                l["kernel"].as_str().unwrap_or("?"),
                l["tolerance"].as_f64().unwrap_or(0.0),
                l["reference"].as_f64().unwrap_or(0.0)
            ));
        }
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
            .map(|(p, s, secs)| {
                let r = json!({"path": p, "area": p.split('/').next(), "status": s, "seconds": secs, "kernel": kernel, "worst_tolerance": 1e-9});
                (p.to_string(), r)
            })
            .collect();
        Run { kernel: kernel.into(), cases }
    }

    /// Each area counts each kernel's outcomes and the median time of its passes, and lists the
    /// cases whose status is not the reference's.
    #[test]
    fn the_table_counts_each_area_per_kernel_and_lists_the_cases_that_differ() {
        let solidcore = run_of("solidcore", &[("fillets/a", "pass", 1.0), ("fillets/b", "pass", 3.0), ("booleans/c", "fail", 0.5)]);
        let mut probe = run_of("probe", &[("fillets/a", "pass", 2.0), ("fillets/b", "fallback", 1.0), ("booleans/c", "fail", 0.1)]);
        // The probe's pass of fillets/a holds a looser tolerance than solidcore's.
        if let Some(a) = probe.cases.get_mut("fillets/a") {
            a["worst_tolerance"] = json!(1e-7);
        }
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
        assert_eq!(fillets["looser"], json!([{"case": "fillets/a", "kernel": "probe", "tolerance": 1e-7, "reference": 1e-9}]));
        let md = markdown(&t);
        assert!(md.contains("| fillets | 2 | 2 / 0 / 0 / 0, 2.000 s, 1.0e-9 mm | 1 / 0 / 0 / 1, 2.000 s, 1.0e-7 mm | 1 | 1 |"), "{md}");
        assert!(md.contains("- `fillets/a`: looser on probe: 1.0e-7 mm against 1.0e-9 mm"), "{md}");
        assert!(md.contains("- `fillets/b`: solidcore: pass; probe: fallback"), "{md}");
    }
}
