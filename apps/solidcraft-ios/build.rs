#[path = "../solidcraft-cli/build_stamp.rs"]
mod build_stamp;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    build_stamp::stamp();
}
