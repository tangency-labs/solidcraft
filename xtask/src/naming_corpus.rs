//! `cargo xtask naming-corpus --kernel NAME [--loopback-operations | --route SPEC...] [--strict] [--report FILE]`:
//! the naming corpus on solidcore and again on another kernel (or, once per `--route`, with only
//! the operations that route names on it, `--route fillet=loopback`: `NAMING_CORPUS_KERNEL_ROUTE`),
//! each design compared
//! (`NAMING_CORPUS_KERNEL`, `apps/solidcraft-cli/tests/naming_corpus.rs`;
//! `docs/design/kernel-layer.md` §8, "One comparison table"). One command for what otherwise takes
//! environment variables, so a check that takes only a cargo command can run it.

use std::path::PathBuf;

/// The kernels the router builds in, and the feature of `solidcraft-kernel` each needs; any
/// other name is a kernel the CLI is built with (`kernel-probe`'s probe).
fn feature(kernel: &str) -> Option<&'static str> {
    match kernel {
        "loopback" => Some("solidcraft-cli/kernel-loopback"),
        "probe" => Some("solidcraft-cli/kernel-probe"),
        _ => None,
    }
}

pub fn run(rest: &[&str]) -> Result<(), String> {
    let (mut kernel, mut operations, mut strict, mut report, mut routes) = (None, false, false, None, Vec::new());
    let mut args = rest.iter();
    while let Some(&a) = args.next() {
        match a {
            "--kernel" => kernel = args.next().copied(),
            "--loopback-operations" => operations = true,
            "--strict" => strict = true,
            "--report" => report = args.next().map(PathBuf::from),
            "--route" => routes.extend(args.next().copied().filter(|r| !r.trim().is_empty())),
            other => return Err(format!("naming-corpus: unknown argument {other}")),
        }
    }
    let kernel = kernel
        .filter(|k| !k.trim().is_empty())
        .ok_or("usage: cargo xtask naming-corpus --kernel NAME [--loopback-operations | --route SPEC...] [--strict] [--report FILE]")?;
    let feature = feature(kernel).ok_or_else(|| format!("naming-corpus: no kernel {kernel} (loopback, probe)"))?;
    if operations && kernel != "loopback" {
        return Err("naming-corpus: --loopback-operations is for --kernel loopback".into());
    }
    if operations && !routes.is_empty() {
        return Err("naming-corpus: --route sends single operations to the kernel; --loopback-operations sends all of them".into());
    }
    let report = report.unwrap_or_else(|| crate::root().join(format!("target/naming-corpus-{kernel}.txt")));
    let mut c = crate::cargo();
    c.args(["test", "--profile", "ci", "-p", "solidcraft-cli", "--test", "naming_corpus", "--features", feature, "--"])
        // The whole corpus, not the sample every merge checks.
        .args(["corpus_designs_name_alike_every_build_and_fail_where_a_reference_is_gone", "--exact", "--nocapture"])
        .env_remove("SOLIDCRAFT_KERNEL")
        .env("NAMING_CORPUS_KERNEL", kernel)
        .env("NAMING_CORPUS_KERNEL_REPORT", &report);
    if operations {
        c.env("SOLIDCRAFT_LOOPBACK_OPERATIONS", "1");
    }
    if strict {
        c.env("NAMING_CORPUS_KERNEL_STRICT", "1");
    }
    // Each `--route` is a run of its own against the one solidcore build.
    if !routes.is_empty() {
        c.env("NAMING_CORPUS_KERNEL_ROUTE", routes.join(";"));
    }
    let what = if routes.is_empty() {
        format!("the naming corpus on solidcore and on {kernel}{}", if operations { " with its operations" } else { "" })
    } else {
        format!("the naming corpus on solidcore and on {kernel} for routes {}", routes.join(", "))
    };
    let ran = crate::run(c, &what);
    match std::fs::read_to_string(&report) {
        Ok(text) => println!("{text}\n(report: {})", report.display()),
        Err(e) => eprintln!("naming-corpus: no report at {} ({e})", report.display()),
    }
    ran
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernels_the_router_builds_in_take_their_features() {
        assert_eq!(feature("loopback"), Some("solidcraft-cli/kernel-loopback"));
        assert_eq!(feature("probe"), Some("solidcraft-cli/kernel-probe"));
        assert_eq!(feature("missing"), None);
        assert!(run(&["--kernel", "missing"]).is_err());
        assert!(run(&["--kernel", "probe", "--loopback-operations"]).is_err());
        assert!(run(&["--kernel", "loopback", "--loopback-operations", "--route", "fillet=loopback"]).is_err());
        assert!(run(&[]).is_err());
    }
}
