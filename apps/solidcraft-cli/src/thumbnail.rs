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
    // The reader answers only "no picture", so a file that is missing or can't be read is told apart
    // here. A pipe or device is refused before it is opened, because opening a pipe can wait forever.
    let regular = |meta: std::fs::Metadata| if meta.is_file() { Ok(()) } else { Err(format!("{path}: not a regular file")) };
    std::fs::metadata(path).map_err(|e| format!("{path}: {e}")).and_then(regular)?;
    std::fs::File::open(path).and_then(|f| f.metadata()).map_err(|e| format!("{path}: {e}")).and_then(regular)?;
    let picture = solidcraft_design_preview::picture(std::path::Path::new(path)).filter(|p| decodes(&p.png)).ok_or_else(|| {
        format!("{path}: no saved preview picture that can be read; saving the design as .sc adds one, and `snapshot` draws a new picture")
    })?;
    solidcraft_engine::io::vfs::check(out).map_err(|e| format!("{out}: {e}"))?;
    if fill_empty(target, &picture.png).map_err(|e| format!("{out}: {e}"))? {
        return reply(out, &picture);
    }
    // A link named `--out` is refused and what it points to is left alone: a `.png` name is no
    // promise that a design isn't behind it.
    solidcraft_engine::io::safe_write::write_atomic_no_follow(target, &picture.png).map_err(|e| {
        // Some of the writer's errors already name the file.
        let e = e.to_string();
        if e.contains(out) { e } else { format!("{out}: {e}") }
    })?;
    reply(out, &picture)
}

fn reply(out: &str, picture: &solidcraft_design_preview::Picture) -> Result<(), String> {
    crate::print_line(&crate::pretty(&json!({"path": out, "width": picture.width, "height": picture.height, "bytes": picture.png.len()})))
}

/// Writes `png` into the file at `target` itself when that file is there and empty; `false` leaves
/// it to the caller. A file manager's preview service makes an empty file, keeps it open and names it
/// as `--out` (Xfce's tumbler): it never sees a new file moved over that name (#31975). An empty file
/// holds nothing that a write cut short could lose. The open file is looked at again, so a file or
/// link that took the name in between is not written to unless it is empty too.
fn fill_empty(target: &std::path::Path, png: &[u8]) -> std::io::Result<bool> {
    use std::io::Write as _;
    let empty = |meta: &std::fs::Metadata| meta.is_file() && meta.len() == 0;
    if !std::fs::symlink_metadata(target).is_ok_and(|meta| empty(&meta)) {
        return Ok(false);
    }
    let mut file = std::fs::OpenOptions::new().write(true).open(target)?;
    if !file.metadata().is_ok_and(|meta| empty(&meta)) {
        return Ok(false);
    }
    if let Err(e) = file.write_all(png) {
        // Empty again, as it was found.
        let _ = file.set_len(0);
        return Err(e);
    }
    Ok(true)
}

/// Whether `png` decodes whole. The reader checks only the header, and a picture that no viewer can
/// show must not replace the one at `--out` as a success. Its size is already bounded by the reader.
fn decodes(png: &[u8]) -> bool {
    let Ok(mut reader) = png::Decoder::new(std::io::Cursor::new(png)).read_info() else { return false };
    let Some(size) = reader.output_buffer_size() else { return false };
    let mut pixels = vec![0; size];
    reader.next_frame(&mut pixels).is_ok()
}
