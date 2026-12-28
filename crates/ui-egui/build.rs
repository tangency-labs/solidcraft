//! One test per UI scenario file (`tests/scenarios/*.json`), so adding a scenario needs no Rust
//! edit, the merged locale catalogs and the built-in keyboard profiles (`keyboard-profiles/*.json`).
//! The commit and build date Help › About shows are stamped by each program (apps/solidcraft-cli/
//! build_stamp.rs) and handed to `help::set_build`, so a new commit does not rebuild this crate.
// A build script reports to cargo on stderr; nothing else reads it (see print_stderr in Cargo.toml).
#![allow(clippy::print_stderr)]

mod package_inputs;

fn main() {
    if let Err(error) = package_inputs::prepare() {
        println!("cargo::warning=package inputs: {error}");
        std::process::exit(1);
    }
    println!("cargo:rerun-if-changed=build.rs");
    scenario_tests();
    if let Err(e) = merged_locales() {
        eprintln!("locales: {e}");
        std::process::exit(1);
    }
    if let Err(e) = keyboard_profiles() {
        eprintln!("keyboard profiles: {e}");
        std::process::exit(1);
    }
}

/// `$OUT_DIR/keyboard_profiles.rs`: `BUILTIN`, `(id, JSON text)` for each file in
/// `keyboard-profiles/`, sorted by id, so adding a profile needs no Rust edit (#15302). Each file
/// says where its keys come from on a `"provenance"` line, kept beside its generated entry.
fn keyboard_profiles() -> Result<(), String> {
    let dir = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?).join("keyboard-profiles");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let mut out = String::from("/// The keyboard profiles shipped with SolidCraft.\npub const BUILTIN: &[(&str, &str)] = &[\n");
    for path in files {
        let id = path.file_stem().and_then(|s| s.to_str()).ok_or("profile file name is not UTF-8")?;
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let provenance = text
            .lines()
            .find(|line| line.trim_start().starts_with("\"provenance\":"))
            .ok_or_else(|| format!("{}: missing provenance", path.display()))?;
        out += &format!("    ({id:?}, include_str!({:?})), // {}\n", path.display().to_string(), provenance.trim());
    }
    out += "];\n";
    let dest = std::path::Path::new(&std::env::var("OUT_DIR").map_err(|e| e.to_string())?).join("keyboard_profiles.rs");
    std::fs::write(dest, out).map_err(|e| e.to_string())
}

/// `$OUT_DIR/locales/<id>.json`, which the tests and the English catalog read, and the tables the
/// app embeds ([`numbered_tables`]): each catalog in `assets/locales` and the shared crates' catalogs
/// in `crates/ui-text/locales` (the words of the kit's Preferences window and pages), merged per
/// language, plus the messages of `assets/locales/pending/*.json` (`{"<locale>": {"<id>": "<text>"}}`,
/// one file per change, folded into the catalogs on main), so a pull request's new strings work
/// before they are folded. An id a catalog already has, or a locale without a catalog, fails the
/// build, as `cargo xtask lists` does.
fn merged_locales() -> Result<(), String> {
    let dir = std::path::Path::new("../../assets/locales");
    let shared = std::path::Path::new("../ui-text/locales");
    let catalogs = solidcraft_ui_text::catalog_build::load_merged_catalogs(dir, shared, |path| {
        println!("cargo:rerun-if-changed={}", path.display());
    })?;
    let out = std::path::Path::new(&std::env::var("OUT_DIR").map_err(|e| e.to_string())?).join("locales");
    let _ = solidcraft_ui_text::catalog_build::write_numbered_tables(&catalogs, &out, true)?;
    for (id, catalog) in catalogs {
        let text = serde_json::to_string(&catalog).map_err(|e| e.to_string())?;
        if id == "en" {
            let mut packer = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
            std::io::Write::write_all(&mut packer, text.as_bytes()).map_err(|e| e.to_string())?;
            let packed = packer.finish().map_err(|e| e.to_string())?;
            std::fs::write(out.join("en.json.z"), packed).map_err(|e| e.to_string())?;
        }
        std::fs::write(out.join(format!("{id}.json")), text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `$OUT_DIR/scenario_tests.rs`: a `#[test]` per scenario file, named after it; a scenario with
/// a `{"pending": "why"}` step is `#[ignore]`d with that reason (it waits for a fix).
fn scenario_tests() {
    let dir = std::path::Path::new("tests/scenarios");
    println!("cargo:rerun-if-changed=tests/scenarios");
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "json")).collect())
        .unwrap_or_default();
    files.sort();
    let mut out = String::new();
    for f in files {
        let Some(stem) = f.file_stem().and_then(|s| s.to_str()) else { continue };
        let mut name: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
        if !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
            name.insert_str(0, "s_");
        }
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        let pending = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.as_array().and_then(|a| a.iter().find_map(|s| s.get("pending").map(|p| p.as_str().unwrap_or("pending").to_string()))));
        if let Some(why) = pending {
            out += &format!("#[test]\n#[ignore = {why:?}]\nfn {name}() {{\n    run({stem:?});\n}}\n\n");
        } else {
            out += &format!("#[test]\nfn {name}() {{\n    run({stem:?});\n}}\n\n");
        }
    }
    let path = std::path::Path::new(&std::env::var("OUT_DIR").unwrap_or_else(|_| ".".into())).join("scenario_tests.rs");
    let _ = std::fs::write(path, out);
}
