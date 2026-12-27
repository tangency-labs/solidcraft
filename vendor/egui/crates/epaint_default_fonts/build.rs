//! SolidCraft: deflate `Hack-Regular.ttf` and `Ubuntu-Light.ttf` on `wasm32` so the web binary
//! does not embed ~657 KB of uncompressed TrueType tables in `.data`.

use std::io::Write as _;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("wasm32") {
        return;
    }
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    for (rel, out_name) in [
        ("fonts/Hack-Regular.ttf", "Hack-Regular.ttf.z"),
        ("fonts/Ubuntu-Light.ttf", "Ubuntu-Light.ttf.z"),
    ] {
        let src = std::path::Path::new(&manifest).join(rel);
        println!("cargo:rerun-if-changed={}", src.display());
        let raw = std::fs::read(&src).expect("read default font");
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        enc.write_all(&raw).expect("compress default font");
        let z = enc.finish().expect("finish compressed default font");
        std::fs::write(std::path::Path::new(&out_dir).join(out_name), z)
            .expect("write compressed default font");
    }
}
