//! Deflate the bundled default sketch font (`LiberationSans-Regular.ttf`) into `OUT_DIR` so the
//! `wasm32` build embeds a ~220 KB zlib stream instead of 411 KB of raw TrueType bytes.
#![allow(clippy::print_stderr)]

use std::io::Write as _;
use std::path::PathBuf;

use flate2::Compression;
use flate2::write::ZlibEncoder;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let src = manifest.join("assets/fonts/liberation-sans/LiberationSans-Regular.ttf");
    println!("cargo:rerun-if-changed={}", src.display());
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    let bytes = std::fs::read(&src).unwrap_or_else(|e| {
        eprintln!("sketch build.rs: read {}: {e}", src.display());
        std::process::exit(1);
    });
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    if let Err(e) = enc.write_all(&bytes).and_then(|()| enc.finish()).and_then(|z| std::fs::write(out_dir.join("liberation_sans_regular.ttf.z"), z)) {
        eprintln!("sketch build.rs: deflate LiberationSans-Regular.ttf: {e}");
        std::process::exit(1);
    }
}
