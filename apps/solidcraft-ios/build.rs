#![forbid(unsafe_code)]

use std::{env, error::Error, path::PathBuf, process::Command};

#[path = "../solidcraft-cli/build_stamp.rs"]
mod build_stamp;

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../solidcraft-cli/build_stamp.rs");
    build_stamp::stamp();
    println!("cargo:rerun-if-env-changed=SOLIDCRAFT_IOS_SIMULATOR_BUNDLE_ID");
    println!("cargo:rerun-if-changed=../../packaging/ios/package.py");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("ios") {
        return Ok(());
    }
    // Design changes run on the window (main) thread and the kernel recurses deep (8 MiB, as the
    // desktop app asks for on Windows, #15438). iOS gives the main thread 1 MiB by default; ask
    // the linker for 8 MiB.
    println!("cargo:rustc-link-arg-bins=-Wl,-stack_size,0x800000");
    if env::var("CARGO_CFG_TARGET_ABI").as_deref() != Ok("sim") {
        return Ok(());
    }
    let default = if env::var_os("CARGO_FEATURE_UI_TESTS").is_some() { "io.solidcraft.ipad.uitest" } else { "io.solidcraft.ipad.dev" };
    let identifier = env::var("SOLIDCRAFT_IOS_SIMULATOR_BUNDLE_ID").unwrap_or_else(|_| default.to_owned());
    let output = PathBuf::from(env::var("OUT_DIR")?);
    let script = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("../../packaging/ios/package.py");
    let status = Command::new("python3").arg(script).arg("simulator-entitlements").arg(&output).arg(identifier).status()?;
    if !status.success() {
        return Err("could not generate Simulator Keychain entitlements".into());
    }
    // Match Xcode: Simulator entitlements live in the binary, not its macOS signature.
    for (section, file) in [("__entitlements", "Simulator.plist"), ("__ents_der", "Simulator.der")] {
        let path = output.join(file);
        let path = path.to_str().ok_or("Simulator entitlement path is not UTF-8")?;
        for argument in ["-sectcreate", "__TEXT", section, path] {
            println!("cargo:rustc-link-arg=-Xlinker");
            println!("cargo:rustc-link-arg={argument}");
        }
    }
    Ok(())
}
