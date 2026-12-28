//! Stage repository inputs in OUT_DIR; published packages carry the same inputs under embedded/.
pub fn prepare() -> Result<(), Box<dyn std::error::Error>> {
    let manifest = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").ok_or("missing CARGO_MANIFEST_DIR")?);
    let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").ok_or("missing OUT_DIR")?).join("package-inputs");
    let repository = manifest.join("../..");
    let workspace = repository.join("Cargo.lock").is_file() && repository.join("xtask").is_dir();
    for input in include_str!("package-inputs.txt").lines() {
        let source = if workspace { repository.join(input) } else { manifest.join("embedded").join(input) };
        let destination = output.join(input);
        println!("cargo:rerun-if-changed={}", source.display());
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&source, &destination)?;
        if packed(input) {
            std::fs::write(output.join(format!("{input}.z")), pack(&std::fs::read(&source)?)?)?;
        }
    }
    println!("cargo:rerun-if-changed=package-inputs.txt");
    Ok(())
}

/// The texts the engine embeds compressed (`src/packed_text.rs`): the licences and the render
/// library's JSON, 5.2 MB that a run seldom reads.
fn packed(input: &str) -> bool {
    matches!(input, "LICENSE-APACHE" | "LICENSE-MIT" | "NOTICE" | "THIRD-PARTY-LICENSES.txt")
        || (input.starts_with("assets/render/") && input.ends_with(".json"))
}

/// The text's length (8 bytes, little-endian), then the text as a zlib stream. The format holds no
/// time or file name and the level is fixed, so the same text always packs to the same bytes.
fn pack(text: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut packer = flate2::write::ZlibEncoder::new((text.len() as u64).to_le_bytes().to_vec(), flate2::Compression::best());
    std::io::Write::write_all(&mut packer, text)?;
    packer.finish()
}
