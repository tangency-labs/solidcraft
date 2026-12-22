#![forbid(unsafe_code)]

#[path = "build/windows_res.rs"]
mod windows_res;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons/app/windows/exports/solidcraft-executable.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("solidcraft.exe.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build/windows_res.rs");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    if std::env::var("CARGO_CFG_TARGET_OS")? != "windows" {
        return Ok(());
    }
    // Design changes run on the window thread, and Windows gives a main thread 1 MiB of stack unless
    // the binary asks for more: the kernel asks for 8 MiB (`KERNEL_STACK`), and fillet certification
    // overflows 1 MiB (#15438).
    if std::env::var("CARGO_CFG_TARGET_ENV")? == "msvc" {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
        // OpenGL loads when the window first calls it, not when the program starts: Windows
        // Server Core has no opengl32.dll (it has every other library the app imports), and
        // `solidcraft-cli.exe` starts this program as the CLI there (src/cli_console.rs). The CLI
        // never calls OpenGL: its headless devices use D3D12 or Vulkan (viewport-gpu `select`).
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:opengl32.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        // The icon, manifest and version resources as a compiled `.res`, written here (build/windows_res.rs)
        // with no resource compiler: the MSVC linker (and lld-link) takes a `.res` as an input as
        // it is. Releases build only the MSVC targets.
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").ok_or("missing OUT_DIR")?);
        let res = out.join("solidcraft.res");
        let version = std::env::var("CARGO_PKG_VERSION")?;
        std::fs::write(&res, windows_res::resource_file(&std::fs::read(&icon)?, &std::fs::read(&manifest)?, &version)?)?;
        println!("cargo:rustc-link-arg-bin=solidcraft={}", res.display());
    }
    Ok(())
}
