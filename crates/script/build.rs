mod package_inputs;

fn main() {
    // Shared-crate builds copy this crate alone. The default script runtime
    // needs no TypeScript client sources or model fixtures.
    if std::env::var_os("CARGO_FEATURE_TSX").is_none() {
        return;
    }
    if let Err(error) = package_inputs::prepare() {
        println!("cargo::warning=package inputs: {error}");
        std::process::exit(1);
    }
}
