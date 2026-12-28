use std::path::{Path, PathBuf};

mod package_inputs;

fn pack_curated_materials(crate_dir: &Path) -> Result<(), String> {
    use std::fmt::Write as _;
    use std::io::Write as _;
    let curated_dir = crate_dir.join("inputs/assets/materials/curated");
    println!("cargo:rerun-if-changed={}", curated_dir.display());
    let mut files: Vec<(String, PathBuf)> = std::fs::read_dir(&curated_dir)
        .map_err(|e| format!("{}: {e}", curated_dir.display()))?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?.to_owned();
            name.ends_with(".json").then_some((name, path))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut combined = Vec::new();
    let mut index = Vec::new();
    for (name, path) in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let start = combined.len();
        combined.extend_from_slice(text.as_bytes());
        let end = combined.len();
        index.push((name.clone(), start, end));
    }

    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").ok_or("OUT_DIR unset")?);
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(&combined).map_err(|e| e.to_string())?;
    let compressed = enc.finish().map_err(|e| e.to_string())?;
    std::fs::write(out_dir.join("curated_materials.z"), compressed).map_err(|e| e.to_string())?;

    let mut rs = String::new();
    let _ = writeln!(rs, "const CURATED_PACKED_DATA: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/curated_materials.z\"));");
    let _ = writeln!(rs, "const CURATED_PACKED_INDEX: &[(&str, usize, usize)] = &[");
    for (name, start, end) in index {
        let _ = writeln!(rs, "    ({name:?}, {start}, {end}),");
    }
    let _ = writeln!(rs, "];");
    std::fs::write(out_dir.join("curated_materials.rs"), rs).map_err(|e| e.to_string())
}

fn main() {
    if let Err(error) = package_inputs::prepare() {
        println!("cargo::warning=package inputs: {error}");
        std::process::exit(1);
    }
    let crate_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    if let Err(error) = pack_curated_materials(&crate_dir) {
        println!("cargo::warning=curated materials: {error}");
        std::process::exit(1);
    }
}
