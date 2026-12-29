mod package_inputs;

use sha2::{Digest, Sha256};

fn main() {
    if let Err(error) = package_inputs::prepare() {
        println!("cargo::warning=package inputs: {error}");
        std::process::exit(1);
    }
    // The code deciding whether to keep a saved body or accept its rebuild is separate
    // from the modelling source in apps/solidcraft-cli/evaluation_source.rs. Include the comparison and the
    // modules that settle kept bodies, piece names and saved geometry around it.
    let mut comparison = Sha256::new();
    for (path, source) in [
        ("src/cmd/open_saved_model.rs", include_str!("src/cmd/open_saved_model.rs")),
        ("src/cmd/kept_body.rs", include_str!("src/cmd/kept_body.rs")),
        ("src/cmd/piece_names.rs", include_str!("src/cmd/piece_names.rs")),
        ("src/cmd/remove_history.rs", include_str!("src/cmd/remove_history.rs")),
    ] {
        println!("cargo::rerun-if-changed={path}");
        comparison.update(path.as_bytes());
        comparison.update([0]);
        let source = source.replace("\r\n", "\n");
        comparison.update((source.len() as u64).to_le_bytes());
        comparison.update(source.as_bytes());
    }
    println!("cargo::rustc-env=SOLIDCRAFT_OPEN_COMPARISON={:x}", comparison.finalize());
}
