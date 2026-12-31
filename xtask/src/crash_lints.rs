//! Part of `cargo xtask layers`: every crate in `crates/` refuses `unwrap`, `expect` and `panic!`
//! outside tests. Clippy checks that only in a crate whose `src/lib.rs` starts with [`LINE`], so
//! a new crate without the line would go unchecked (#39376).
//!
//! The lints are not in `[workspace.lints.clippy]`: that table also covers examples, integration
//! tests, build scripts and xtask, which may stop with a panic.

use std::path::Path;

/// The line, as every crate writes it.
pub const LINE: &str = "#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]";

/// Whether a crate root carries [`LINE`] on a line of its own.
fn has_line(source: &str) -> bool {
    source.lines().any(|line| line.trim_end() == LINE)
}

/// One message for each crate of `crates` (paths from `root`, `/` between folders) that lies in
/// `crates/` and whose `src/lib.rs` has no [`LINE`].
pub fn check(root: &Path, crates: &[crate::layers::Crate]) -> Result<Vec<String>, String> {
    let mut missing = Vec::new();
    for c in crates.iter().filter(|c| c.path.starts_with("crates/")) {
        let file = format!("{}/src/lib.rs", c.path);
        let source = std::fs::read_to_string(root.join(&file)).map_err(|e| format!("{file}: {e}"))?;
        if !has_line(&source) {
            missing.push(format!("{file} lets code panic: put this line under its `//!` comment: {LINE}"));
        }
    }
    Ok(missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn krate(path: &str) -> crate::layers::Crate {
        crate::layers::Crate { name: "x".into(), path: path.into(), deps: Vec::new() }
    }

    #[test]
    fn a_crate_root_without_the_line_is_named() {
        let root = std::env::temp_dir().join(format!("solidcraft-xtask-crash-lints-{}", std::process::id()));
        for (krate, source) in [
            ("crates/good", format!("//! Good.\n{LINE}\n\npub mod a;\n")),
            ("crates/bare", "//! Bare.\n\npub mod a;\n".to_string()),
            // Named in a comment only, and one lint short: neither turns all six on.
            ("crates/quoted", format!("//! {LINE}\n")),
            ("crates/short", "#![deny(clippy::unwrap_used, clippy::expect_used)]\n".to_string()),
            ("apps/tool", String::new()),
        ] {
            let src = root.join(krate).join("src");
            std::fs::create_dir_all(&src).unwrap();
            std::fs::write(src.join("lib.rs"), source).unwrap();
        }
        let crates = ["apps/tool", "crates/bare", "crates/good", "crates/quoted", "crates/short"].map(krate);
        let found = check(&root, &crates);
        let _ = std::fs::remove_dir_all(&root);
        let files: Vec<String> = found.unwrap().iter().filter_map(|m| m.split(' ').next().map(str::to_string)).collect();
        assert_eq!(files, ["crates/bare/src/lib.rs", "crates/quoted/src/lib.rs", "crates/short/src/lib.rs"]);
    }

    /// Read from the folders, so it needs no `cargo metadata`.
    #[test]
    fn every_crate_of_the_app_has_the_line() {
        let root = crate::root();
        let mut crates = vec![krate("crates/kernel/services")];
        for entry in std::fs::read_dir(root.join("crates")).unwrap() {
            let entry = entry.unwrap();
            if entry.path().join("Cargo.toml").is_file() {
                crates.push(krate(&format!("crates/{}", entry.file_name().to_string_lossy())));
            }
        }
        assert!(crates.len() > 60, "found only {} crates", crates.len());
        assert_eq!(check(&root, &crates).unwrap(), Vec::<String>::new());
    }
}
