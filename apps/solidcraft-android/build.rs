//! Stamp the native host, rather than rebuilding the shared engine for every commit.
#[path = "../solidcraft-cli/build_stamp.rs"]
mod build_stamp;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../solidcraft-cli/build_stamp.rs");
    build_stamp::stamp();
}
