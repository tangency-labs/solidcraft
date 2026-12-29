//! Stamps `SOLIDCORE_COMPAT_SOURCE`, the digest of this crate's own source ([`main`]): what the
//! kernel adapter keys stored results by beside scx's results epoch, since another reader can make
//! another body of the same record while scx stays the same.

use std::error::Error;
use std::path::Path;

use sha2::{Digest, Sha256};

/// Adds `path` (a file, or a folder's files in name order) to `digest`: each file's path, length
/// and content, its line ends as `\n`, so a checkout on Windows has the same digest.
fn add(root: &Path, path: &str, digest: &mut Sha256) -> Result<(), Box<dyn Error>> {
    let full = root.join(path);
    if full.is_dir() {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(&full)? {
            names.push(entry?.file_name().into_string().map_err(|n| format!("{}: not a UTF-8 name", n.display()))?);
        }
        names.sort();
        for name in names {
            add(root, &format!("{path}/{name}"), digest)?;
        }
    } else {
        let text = std::fs::read_to_string(&full).map_err(|e| format!("{}: {e}", full.display()))?.replace("\r\n", "\n");
        digest.update(format!("{path} {}\n{text}", text.len()));
    }
    Ok(())
}

/// Every file under `src`, the manifest and this script; comments count too. One that cannot be
/// read stops the build: there is no default digest.
fn main() -> Result<(), Box<dyn Error>> {
    let root = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").ok_or("missing CARGO_MANIFEST_DIR")?);
    let mut digest = Sha256::new();
    for path in ["Cargo.toml", "build.rs", "src"] {
        println!("cargo:rerun-if-changed={path}");
        add(&root, path, &mut digest)?;
    }
    let hex: String = digest.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect();
    println!("cargo:rustc-env=SOLIDCORE_COMPAT_SOURCE={hex}");
    Ok(())
}
