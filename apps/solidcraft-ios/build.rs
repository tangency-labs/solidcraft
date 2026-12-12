#[path = "../solidcraft-cli/build_stamp.rs"]
mod build_stamp;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    build_stamp::stamp();
    // Design changes run on the window (main) thread and the kernel recurses deep (8 MiB, as the
    // desktop app asks for on Windows, #15438). iOS gives the main thread 1 MiB by default; ask
    // the linker for 8 MiB (whether iOS honours it is one of the spike's on-device checks).
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "ios") {
        println!("cargo:rustc-link-arg-bins=-Wl,-stack_size,0x800000");
    }
}
