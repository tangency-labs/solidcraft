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
    }
    println!("cargo:rerun-if-changed=package-inputs.txt");
    Ok(())
}
