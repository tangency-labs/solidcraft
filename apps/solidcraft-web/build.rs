//! Links the browser build with an 8 MiB stack: solidcore's kernel algorithms (subdivision,
//! intersection, filleting) recurse legitimately, and wasm has no guard page to catch an
//! overflow (solidcore's README recommends 8 MiB). Also stamps the commit and build date the app
//! reports (`build_stamp`, shared with the CLI).

#[path = "../solidcraft-cli/build_stamp.rs"]
mod build_stamp;
#[path = "../solidcraft-cli/evaluation_source.rs"]
mod evaluation_source;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../solidcraft-cli/build_stamp.rs");
    println!("cargo:rerun-if-changed=../solidcraft-cli/evaluation_source.rs");
    build_stamp::stamp();
    evaluation_source::stamp();
    if std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|a| a == "wasm32") {
        println!("cargo:rustc-link-arg=-zstack-size=8388608");
    }
}
