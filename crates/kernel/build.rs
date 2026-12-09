//! Lists the pending kernel result changes: one file per change in `src/result_versions/pending/`
//! (its `README.md`), each raising its family's number in `RESULT_VERSIONS` by one. The list is
//! generated so that two changes to one family each add a file and never edit the same line.
//!
//! A file is `<family>-<what-changed>.txt` holding one line, `<family>: <why>`, where `<family>`
//! is one of the families of the `BASE` table in `src/result_versions.rs`. Anything else stops the
//! build with the file's name and what is wrong with it.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let table = manifest.join("src/result_versions.rs");
    let pending = manifest.join("src/result_versions/pending");
    println!("cargo:rerun-if-changed={}", table.display());
    println!("cargo:rerun-if-changed={}", pending.display());
    let code = generate(&table, &pending).unwrap_or_else(|e| panic!("{e}"));
    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("result_versions_pending.rs");
    std::fs::write(dest, code).unwrap();
}

/// The families of the `BASE` table, by the name a saved tag writes (the variant, lowercase).
fn families(table: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(table).map_err(|e| format!("{}: {e}", table.display()))?;
    let start = text.find("const BASE").ok_or_else(|| format!("{}: no `const BASE` table", table.display()))?;
    let end = text[start..].find("];").ok_or_else(|| format!("{}: `const BASE` has no end", table.display()))?;
    let names: Vec<String> = text[start..start + end]
        .split("(Family::")
        .skip(1)
        .filter_map(|s| s.split(',').next())
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    if names.is_empty() {
        return Err(format!("{}: `const BASE` names no family", table.display()));
    }
    Ok(names)
}

/// `PENDING`'s value: `(family, file name, why)` for every pending file, by file name.
fn generate(table: &Path, dir: &Path) -> Result<String, String> {
    let families = families(table)?;
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries.filter_map(|e| e.ok().map(|e| e.path())).collect(),
        Err(_) => Vec::new(),
    };
    files.sort();
    let mut out = String::from("&[\n");
    for path in files {
        let file = path.file_name().and_then(|s| s.to_str()).unwrap_or_default().to_string();
        if file == "README.md" {
            continue;
        }
        let bad = |what: &str| format!("{}: {what} (see src/result_versions/pending/README.md)", path.display());
        let Some(stem) = file.strip_suffix(".txt") else {
            return Err(bad("a pending result change is a `.txt` file"));
        };
        if stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return Err(bad("name it with lowercase letters, digits and dashes"));
        }
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let [line] = lines.as_slice() else {
            return Err(bad("write one line, `<family>: <why>`"));
        };
        let Some((family, why)) = line.split_once(':') else {
            return Err(bad("write one line, `<family>: <why>`"));
        };
        let (family, why) = (family.trim(), why.trim());
        if !families.iter().any(|f| f == family) {
            return Err(bad(&format!("`{family}` is not a family; the families are {}", families.join(", "))));
        }
        if !stem.starts_with(&format!("{family}-")) {
            return Err(bad(&format!("start the file name with its family, `{family}-`")));
        }
        if why.is_empty() {
            return Err(bad("say after the family what gives another result, and why"));
        }
        let _ = writeln!(out, "    ({family:?}, {stem:?}, {why:?}),");
    }
    out.push(']');
    Ok(out)
}
