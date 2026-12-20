//! `thumbnail` writes the preview picture a save keeps in a design file to a PNG (#35309). It reads
//! only that picture, with [`solidcraft_design_preview`] as Finder and Quick Look do, so the design
//! is not opened, evaluated or drawn again. Every read there is bounded, because the file may come
//! from anyone. `snapshot` is the command that draws a new picture.

use serde_json::json;

pub fn run(args: &[String]) -> Result<(), String> {
    crate::known_args("thumbnail", args, &["--out"], &[], true)?;
    let path = crate::one_positional("thumbnail", "one design", "", args)?.ok_or_else(|| crate::command_usage("thumbnail", &[]))?;
    let out = crate::flag(args, "--out").ok_or("thumbnail needs --out FILE.png")?;
    let target = std::path::Path::new(out);
    if !target.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        return Err(format!("thumbnail: --out must be a .png file, not `{out}`: the saved picture is a PNG"));
    }
    // The reader answers only "no picture", so a file that is missing or can't be read is told apart here.
    std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let picture = solidcraft_design_preview::picture(std::path::Path::new(path)).ok_or_else(|| {
        format!("{path}: no saved preview picture that can be read; saving the design as .sc adds one, and `snapshot` draws a new picture")
    })?;
    solidcraft_engine::io::vfs::check(out).map_err(|e| format!("{out}: {e}"))?;
    solidcraft_engine::io::write_atomic(target, &picture.png, false).map_err(|e| format!("{out}: {e}"))?;
    crate::print_line(&crate::pretty(&json!({"path": out, "width": picture.width, "height": picture.height, "bytes": picture.png.len()})))
}
