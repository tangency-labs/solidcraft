mod package_inputs;

use sha2::{Digest, Sha256};

fn main() {
    if let Err(error) = package_inputs::prepare() {
        println!("cargo::warning=package inputs: {error}");
        std::process::exit(1);
    }
    // Only a local rebuild that passed the saved-model comparison depends on this code.
    // Keep it separate from the modelling source in crates/io/build.rs.
    println!("cargo::rerun-if-changed=src/cmd/open_saved_model.rs");
    let comparison = include_str!("src/cmd/open_saved_model.rs").replace("\r\n", "\n");
    println!("cargo::rustc-env=SOLIDCRAFT_OPEN_COMPARISON={:x}", Sha256::digest(comparison));
}
