#![forbid(unsafe_code)]

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons/app/windows/exports/solidcraft-executable.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("solidcraft.exe.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rerun-if-changed=build.rs");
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
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").ok_or("missing OUT_DIR")?);
    let copy = out.join("solidcraft.ico");
    std::fs::copy(icon, &copy)?;
    let manifest_copy = out.join("solidcraft.exe.manifest");
    std::fs::copy(manifest, &manifest_copy)?;
    let rc = out.join("solidcraft.rc");
    let icon_line = format!("1 ICON \"{}\"\n", copy.display().to_string().replace('\\', "/"));
    // Resource type 24 is RT_MANIFEST, and 1 the id Windows reads for a program: it picks the
    // process heap (why: solidcraft.exe.manifest).
    let manifest_line = format!("1 24 \"{}\"\n", manifest_copy.display().to_string().replace('\\', "/"));
    std::fs::write(&rc, format!("{icon_line}{manifest_line}{}", version_resource(&std::env::var("CARGO_PKG_VERSION")?)))?;
    embed_resource::compile_for(&rc, ["solidcraft"], embed_resource::NONE).manifest_required()?;
    Ok(())
}

/// The Windows version resource (what Explorer's Details tab shows and what a launcher reads).
/// `FileVersion` and `ProductVersion` are the package version verbatim (`0.25.1`, `0.26.0-rc.1`):
/// ArtCraft's launcher parses the `ProductVersion` string as semver, so a fourth `.0` would not
/// read. The binary `FILEVERSION` fields need four numbers and take the leading `major.minor.patch`.
fn version_resource(version: &str) -> String {
    let mut numbers = version.split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse::<u16>().unwrap_or(0));
    let mut next = || numbers.next().unwrap_or(0);
    let (major, minor, patch) = (next(), next(), next());
    format!(
        "1 VERSIONINFO\nFILEVERSION {major},{minor},{patch},0\nPRODUCTVERSION {major},{minor},{patch},0\nFILEOS 0x40004\nFILETYPE 0x1\n{{\nBLOCK \"StringFileInfo\"\n{{\nBLOCK \"040904B0\"\n{{\nVALUE \"CompanyName\", \"SolidCraft contributors\"\nVALUE \"FileDescription\", \"SolidCraft, parametric 3D CAD\"\nVALUE \"FileVersion\", \"{version}\"\nVALUE \"InternalName\", \"solidcraft\"\nVALUE \"OriginalFilename\", \"solidcraft.exe\"\nVALUE \"ProductName\", \"SolidCraft\"\nVALUE \"ProductVersion\", \"{version}\"\n}}\n}}\nBLOCK \"VarFileInfo\"\n{{\nVALUE \"Translation\", 0x0409, 1200\n}}\n}}\n"
    )
}
