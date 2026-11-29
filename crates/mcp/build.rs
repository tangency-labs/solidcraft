mod package_inputs;

fn main() {
    if let Err(error) = package_inputs::prepare() {
        eprintln!("package inputs: {error}");
        std::process::exit(1);
    }
}
