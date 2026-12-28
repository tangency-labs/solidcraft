//! Deflates the non-English shared UI message catalogues (`locales/*.json`) into a single zlib
//! stream so the web binary does not ship 880 KB of raw JSON in `.data`.
#![allow(clippy::print_stderr)]

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::ZlibEncoder;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let locales_dir = manifest.join("locales");
    println!("cargo:rerun-if-changed={}", locales_dir.display());
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());

    let mut files: Vec<(String, PathBuf)> = std::fs::read_dir(&locales_dir)
        .unwrap_or_else(|e| {
            eprintln!("ui-text build.rs: {}: {e}", locales_dir.display());
            std::process::exit(1);
        })
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let id = path.file_name()?.to_str()?.strip_suffix(".json")?.to_owned();
            Some((id, path))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut combined = Vec::new();
    let mut index = Vec::new();
    let mut ids = Vec::new();
    for (id, path) in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        ids.push(id.clone());
        if id == "en" {
            continue;
        }
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
            eprintln!("ui-text build.rs: {}: {e}", path.display());
            std::process::exit(1);
        });
        let start = combined.len();
        combined.extend_from_slice(text.as_bytes());
        let end = combined.len();
        index.push((id.clone(), start, end));
    }

    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    if let Err(e) =
        enc.write_all(&combined).and_then(|()| enc.finish()).and_then(|compressed| std::fs::write(out_dir.join("shared_locales.z"), compressed))
    {
        eprintln!("ui-text build.rs: deflate shared locales: {e}");
        std::process::exit(1);
    }

    let mut rs = String::new();
    let _ = writeln!(rs, "pub const SHARED_IDS: &[&str] = &{ids:?};");
    let _ = writeln!(rs, "const SHARED_PACKED_DATA: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/shared_locales.z\"));");
    let _ = writeln!(rs, "const SHARED_PACKED_INDEX: &[(&str, usize, usize)] = &[");
    for (id, start, end) in index {
        let _ = writeln!(rs, "    ({id:?}, {start}, {end}),");
    }
    let _ = writeln!(rs, "];");
    if let Err(e) = std::fs::write(Path::new(&out_dir).join("shared_locales.rs"), rs) {
        eprintln!("ui-text build.rs: write shared_locales.rs: {e}");
        std::process::exit(1);
    }
}
