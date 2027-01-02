#![forbid(unsafe_code)]

// The CLI evaluates features on its main thread, and Windows gives a main thread 1 MiB of stack
// unless the binary asks for more: the kernel asks for 8 MiB (`KERNEL_STACK` in
// crates/kernel/src/par.rs), and fillet certification overflows 1 MiB (#15438).
mod build_stamp;
mod evaluation_source;

/// True only for Cargo's `release` profile (not `profiling`, which also sets `PROFILE=release`).
fn is_release_profile() -> bool {
    let Some(out_dir) = std::env::var_os("OUT_DIR") else { return false };
    let components: Vec<_> = std::path::Path::new(&out_dir).components().collect();
    components
        .iter()
        .rposition(|c| c.as_os_str() == "build")
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| components.get(i))
        .is_some_and(|c| c.as_os_str() == "release")
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build_stamp.rs");
    println!("cargo:rerun-if-changed=evaluation_source.rs");
    build_stamp::stamp();
    evaluation_source::stamp();
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "macos" && is_release_profile() {
        // Restrict Mach-O exports of the standalone CLI executable to `_main` so `LC_DYLD_INFO_ONLY`
        // does not retain unstrippable export trie entries.
        println!("cargo:rustc-link-arg-bin=solidcraft-cli=-Wl,-exported_symbol,_main");
    }
    if target_os == "windows" && std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
        // As the app does (apps/solidcraft/build.rs): opengl32.dll loads only if something calls
        // OpenGL, which the CLI never does (its headless devices use D3D12 or Vulkan), so it starts on
        // Windows Server Core, which has no opengl32.dll. This lets packaging/windows/package.ps1
        // build the CLI in the same cargo invocation as the app, where wgpu's GL backend (turned on
        // by the app's eframe) is compiled into the CLI too.
        // Only the real CLI: the launcher (solidcraft-cli-bundle) links no OpenGL at all, and the
        // linker warns (LNK4199) about a delay-load of a library nothing imports.
        println!("cargo:rustc-link-arg-bin=solidcraft-cli=/DELAYLOAD:opengl32.dll");
        println!("cargo:rustc-link-arg-bin=solidcraft-cli=delayimp.lib");
    }
}
