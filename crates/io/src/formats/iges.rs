//! IGES, restated as STEP by SolidCraft's own reader or, when asked, read by cadmpeg's.

use std::collections::{HashMap, HashSet};

use super::{
    BREP_IMPORT, BrepRead, ExportScope, ExportSpec, FormatReader, FormatSpec, FormatWriter, ImportSpec, ImportTarget, Imported, ReadOptions, Role,
    SourceFile, WriteKind, WriteRequest, write::Cadmpeg,
};
use crate::{IoError, Result, StepReader};

pub static FORMAT: FormatSpec = FormatSpec {
    id: "iges",
    label: "IGES",
    extensions: &["igs", "iges"],
    role: Role::Artifact,
    writes: &[&KIND],
    import: Some(ImportSpec {
        target: ImportTarget::Brep,
        options: BREP_IMPORT,
        native_only: false,
        also_as: &[],
        also_takes: &[],
        reader: Some(&Reader),
    }),
    export: Some(ExportSpec { command: "file.export", format: None, options: &[], scope: ExportScope::Bodies, lossless: false }),
};

pub(super) static KIND: WriteKind = WriteKind {
    names: &["igs", "iges"],
    reply: "Iges",
    label: "IGES",
    extension: "igs",
    takes: &["sketch_curves", "visible_only", "writer"],
    thumbnail: false,
    writer: &Writer,
    cadmpeg: Some(Cadmpeg::As(solidcraft_cadmpeg::Format::Iges)),
};

struct Reader;

impl FormatReader for Reader {
    fn read(&self, file: &mut SourceFile<'_>, _want: ImportTarget, options: &ReadOptions) -> Result<Imported> {
        let feature = if options.reader == StepReader::Cadmpeg {
            let records = crate::cadmpeg_iges_records(file.bytes, file.path).map_err(IoError::Invalid)?;
            crate::records_import_feature(records, file.path, options.names)?
        } else {
            let decoder = crate::iges_decoder(file.bytes);
            let (text, warnings) = solidcraft_kernel::iges_to_step_bytes(file.bytes, &decoder).map_err(IoError::Invalid)?;
            crate::restated_import_feature(text, warnings, file.bytes, file.path, options.names, None, options.step_mode)?
        };
        Ok(Imported::Brep(Box::new(BrepRead { feature, y_up: None, left_out: Default::default() })))
    }
}

struct Writer;

impl FormatWriter for Writer {
    fn write(&self, what: &WriteRequest<'_>) -> Result<(Vec<u8>, Vec<String>)> {
        what.exact_only()?;
        let (exact, mut notes) = crate::exact_bodies(&what.selected()?, "IGES", !what.curves.is_empty())?;
        let exchange: Vec<std::borrow::Cow<'_, solidcraft_kernel::Body>> =
            exact.iter().map(|b| b.exchange_body()).collect::<std::result::Result<_, _>>()?;
        notes.extend(opaque_note(&exact));
        let names: Vec<&str> = exact.iter().map(|b| b.name.as_str()).collect();
        let sketches: Vec<&str> = what.curves.iter().map(|set| set.name.as_str()).collect();
        let renamed = ascii_names(&[names.as_slice(), &sketches].concat());
        notes.extend(renamed_notes("body", &names, &renamed));
        notes.extend(renamed_notes("sketch", &sketches, &renamed));
        let bodies: Vec<solidcraft_kernel::ExportBody> = exact
            .iter()
            .zip(&exchange)
            .map(|(b, body)| solidcraft_kernel::ExportBody {
                name: renamed.get(b.name.as_str()).unwrap_or(&b.name).clone(),
                body: body.as_ref(),
                color: b.body.color(),
            })
            .collect();
        let mut curves = what.curves.to_vec();
        for set in &mut curves {
            if let Some(written) = renamed.get(set.name.as_str()) {
                set.name.clone_from(written);
            }
        }
        let header = crate::step_header(format!("{}.igs", what.name), what.meta);
        Ok((solidcraft_kernel::iges_export_bodies_with_curves(&bodies, &curves, &header)?.into_bytes(), notes))
    }
}

/// The names among `names`, those of the bodies and then of the sketches whose curves are written,
/// that an IGES file can't hold, each with the name written instead. An IGES string is ASCII
/// without control characters (IGES 5.3, 2.2.2.3), and a name property (406 form 15) has no field
/// for another encoding, so every other character becomes `_`. A name that another body or sketch
/// already has in the file gets a number: `__ (2)`. The names the file can hold are taken first, so
/// those keep theirs (#39408).
fn ascii_names<'a>(names: &[&'a str]) -> HashMap<&'a str, String> {
    let fits = |c: char| c.is_ascii() && !c.is_ascii_control();
    let (kept, changed): (Vec<&str>, Vec<&'a str>) = names.iter().copied().partition(|name| name.chars().all(fits));
    let mut taken: HashSet<String> = kept.into_iter().map(str::to_string).collect();
    // The next number to try after each plain name, so many alike don't each count from 2.
    let mut next: HashMap<String, usize> = HashMap::new();
    let mut out = HashMap::new();
    for name in changed {
        if out.contains_key(name) {
            continue;
        }
        let plain: String = name.chars().map(|c| if fits(c) { c } else { '_' }).collect();
        let mut candidate = plain.clone();
        let n = next.entry(plain.clone()).or_insert(2);
        while !taken.insert(candidate.clone()) {
            candidate = format!("{plain} ({n})");
            *n += 1;
        }
        out.insert(name, candidate);
    }
    out
}

/// How many renamed bodies or sketches the first of [`renamed_notes`] names. The window's status
/// line shows an export's first note only, so that one stays short; Messages lists every note.
const NAMED_FIRST: usize = 3;

/// What the export says of the names it changed among those of one `kind`, body or sketch: a count
/// with the first [`NAMED_FIRST`], then a note for each name after those. The engine takes
/// `: skipped: ` in a note for a body left out of the file (as in the notes of
/// [`crate::exact_bodies`]), so a name that holds those words is quoted with a no-break space after
/// them, which reads the same.
fn renamed_notes(kind: &str, names: &[&str], renamed: &HashMap<&str, String>) -> Vec<String> {
    let quoted = |name: &str| format!("`{}`", name.replace(": skipped: ", ": skipped:\u{a0}"));
    let mut said = HashSet::new();
    let pairs: Vec<String> = names
        .iter()
        .filter(|name| said.insert(**name))
        .filter_map(|name| renamed.get(name).map(|written| format!("{} as {}", quoted(name), quoted(written))))
        .collect();
    let (first, rest) = pairs.split_at(pairs.len().min(NAMED_FIRST));
    if first.is_empty() {
        return Vec::new();
    }
    let what = if pairs.len() == 1 { format!("1 {kind} name is") } else { format!("{} {kind} names are", pairs.len()) };
    let more = if rest.is_empty() { String::new() } else { format!(" and {} more", rest.len()) };
    let mut notes = vec![format!("IGES holds only ASCII characters in names, so {what} changed in the file: {}{more}", first.join(", "))];
    notes.extend(rest.iter().map(|pair| format!("IGES {kind} name changed in the file: {pair}")));
    notes
}

/// What the export says of see-through bodies and faces: an IGES colour (entity 314) is red,
/// green and blue only, so they are written opaque. One note names the first [`NAMED_FIRST`]
/// bodies, quoted as in [`renamed_notes`].
fn opaque_note(bodies: &[&solidcraft_doc::ModelBody]) -> Option<String> {
    let see_through = |b: &&&solidcraft_doc::ModelBody| {
        b.body.paint().is_some_and(|p| {
            // A body's own opacity shows only where a face has no paint of its own. A face may be
            // named more than once, so each is counted once.
            let painted: HashSet<_> = p.faces.iter().map(|f| f.face).collect();
            p.faces.iter().any(|f| f.opacity < 1.0) || (p.opacity < 1.0 && painted.len() < b.body.face_count())
        })
    };
    let names: Vec<String> = bodies.iter().filter(see_through).map(|b| format!("`{}`", b.name.replace(": skipped: ", ": skipped:\u{a0}"))).collect();
    let (first, rest) = names.split_at(names.len().min(NAMED_FIRST));
    if first.is_empty() {
        return None;
    }
    let (what, are) = if names.len() == 1 { ("1 body that is".to_string(), "is") } else { (format!("{} bodies that are", names.len()), "are") };
    let more = if rest.is_empty() { String::new() } else { format!(" and {} more", rest.len()) };
    Some(format!("IGES holds no transparency, so {what} see-through here, wholly or on some faces, {are} written opaque: {}{more}", first.join(", ")))
}
