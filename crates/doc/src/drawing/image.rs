//! A drawing's images (W38e, #5426): a PNG or JPEG placed on a sheet, such as a logo or a photo.
//!
//! - **A file and its placements are two records.** A logo sits on every sheet: [`Drawing::images`]
//!   holds it once, and each [`SheetImage`] in [`Drawing::sheet_images`] says where one sits. A file
//!   goes with the last thing that uses it ([`Drawing::images_in_use`]): a placement, or a title
//!   block's cell that shows it in place of its text ([`Drawing::set_logo`]).
//! - **The bytes** travel with the drawing, as a part of its container of their own that the
//!   record names (`part`), so the design opens without the original file, and the file's path is
//!   never saved. The drawing holds them as bytes, never text; an older drawing's base64 `data` is
//!   decoded as it opens, and a plain JSON file can't hold them.
//! - **The caps** are checked from the file's bytes and header, before anything decodes its pixels:
//!   a small file can claim to hold more pixels than memory has. The header can lie in the record
//!   too, so reading a drawing compares the two ([`Drawing::read_image_files`]); an edit, which only
//!   ever adds a checked file, doesn't decode them again.
//! - **The size** saved is the file's, as it stores its pixels. A photo can store them turned and say
//!   so in its EXIF orientation, which every viewer, and the drawing's decoder, applies: the size it
//!   shows at is [`ImageFile::shown_pixels`] (#19106). The orientation is read with the file, never
//!   saved, so older drawings read as they were saved.
//!
//! The rules, beside the record's: a file is used; a placement names a file the drawing has, and is
//! on one of its sheets, in a rectangle on paper with a size; at most [`MAX_IMAGES`] files of at most
//! [`MAX_IMAGE_BYTES`] and [`MAX_IMAGE_PIXELS`] each, and [`MAX_IMAGES_BYTES`] between them; at most
//! [`MAX_SHEET_IMAGES`] placements; each list by id.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use solidcraft_geom::drawing_view::is_paper_coordinate;
use solidcraft_geom::paper::{MAX_IMAGE_PIXELS, MAX_SIDE_MM};
use solidcraft_geom::title_block::{Cell, CellKind, TextCell};
use solidcraft_image_orientation::{Header, header, shown};

use super::by_id::Record;
use super::{Drawing, require};
use crate::blob::Blob;
use crate::canvas::base64_decode;
use crate::{DocError, Result, ids};

/// The most image files a drawing may have.
pub const MAX_IMAGES: usize = 1_000;
/// The most placements of them a drawing may have.
pub const MAX_SHEET_IMAGES: usize = 1_000;
/// The largest file an image may be.
pub const MAX_IMAGE_BYTES: usize = 4 << 20;
/// The most a drawing's image files may be between them: two of the largest and some, whose 12 MiB
/// of text leaves room under [`super::MAX_DRAWING_BYTES`] for the rest of the record.
pub const MAX_IMAGES_BYTES: usize = 9 << 20;

/// One image file of a drawing, however many places it sits.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "ImageRecord")]
pub struct ImageFile {
    pub id: u64,
    /// `png` or `jpeg`, as the file's header says.
    pub format: String,
    /// Its width and height in pixels, as the file's header says: as stored, before its orientation.
    pub pixels: [u32; 2],
    /// The file's bytes.
    pub data: Blob,
    /// The file's EXIF orientation, 1 to 8, as its header says: read with the file, never saved.
    /// 0 until then, which shows the pixels as stored.
    pub(crate) orientation: u8,
}

/// An image file's record: its file is the container's part it names (`part`), or, in an older
/// drawing, base64 in `data`. Written, `data` is always empty: the bytes are never text.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageRecord {
    #[serde(with = "crate::ids")]
    id: u64,
    format: String,
    pixels: [u32; 2],
    #[serde(default)]
    data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    part: Option<String>,
}

impl TryFrom<ImageRecord> for ImageFile {
    type Error = DocError;
    fn try_from(record: ImageRecord) -> Result<ImageFile> {
        let data = match &record.part {
            Some(name) => {
                crate::blob::part(name).ok_or_else(|| DocError::Invalid(format!("image {}: its file `{name}` is missing", ids::encode(record.id))))?
            }
            None => base64_decode(&record.data)
                .map(Blob::from)
                .ok_or_else(|| DocError::Invalid(format!("image {}: its file isn't base64", ids::encode(record.id))))?,
        };
        Ok(ImageFile { id: record.id, format: record.format, pixels: record.pixels, data, orientation: 0 })
    }
}

/// Its record, always naming its part (handed to the container being written,
/// [`crate::blob::collecting_parts`]).
impl Serialize for ImageFile {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let part = Some(crate::blob::add_part(&self.data, &self.format));
        ImageRecord { id: self.id, format: self.format.clone(), pixels: self.pixels, data: String::new(), part }.serialize(serializer)
    }
}

/// One place an image file sits, on a sheet of a drawing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetImage {
    #[serde(with = "crate::ids")]
    pub id: u64,
    #[serde(with = "crate::ids")]
    pub sheet: u64,
    /// Where it sits, `[x0, y0, x1, y1]` in millimetres from the sheet's lower-left corner.
    pub rect_mm: [f64; 4],
    /// The file it shows, by id.
    #[serde(with = "crate::ids")]
    pub image: u64,
}

/// What a file's bytes and header say it is, when its caps allow it. Nothing is decoded.
fn file_info(bytes: &[u8]) -> Result<Header> {
    require(bytes.len() <= MAX_IMAGE_BYTES, || format!("the file is over {} MiB", MAX_IMAGE_BYTES >> 20))?;
    let file = header(bytes).ok_or_else(|| DocError::Invalid("the file isn't a PNG or JPEG".into()))?;
    let [w, h] = file.stored;
    require(u64::from(w) * u64::from(h) <= MAX_IMAGE_PIXELS, || format!("the file has {w} by {h} pixels, over {MAX_IMAGE_PIXELS}"))?;
    Ok(file)
}

impl ImageFile {
    /// The image file of a file's `bytes`, when its caps allow it: nothing is decoded.
    pub fn from_file(id: u64, bytes: &[u8]) -> Result<ImageFile> {
        let file = file_info(bytes)?;
        Ok(ImageFile { id, format: file.format.into(), pixels: file.stored, data: bytes.into(), orientation: file.orientation })
    }

    /// Its width and height in pixels as it shows, its EXIF orientation applied: what it is sized by.
    pub fn shown_pixels(&self) -> [u32; 2] {
        shown(self.pixels, self.orientation)
    }
}

impl Record for ImageFile {
    fn id(&self) -> u64 {
        self.id
    }
}

impl Record for SheetImage {
    fn id(&self) -> u64 {
        self.id
    }
}

impl Drawing {
    /// The image files something in the drawing uses: the one list of what keeps a file. Anything new
    /// that shows a file adds its own here.
    pub fn images_in_use(&self) -> BTreeSet<u64> {
        self.sheet_images.iter().map(|placement| placement.image).chain(self.logos()).collect()
    }

    /// The image files the sheets' title blocks show, once for each cell that shows one.
    pub fn logos(&self) -> impl Iterator<Item = u64> + '_ {
        self.sheets.iter().filter_map(|sheet| sheet.title_block.as_ref()).flat_map(|block| block.logos())
    }

    /// The id of the file with `file`'s bytes: one the drawing has, or `file`, added. The same bytes
    /// are the same file, so a logo on every sheet is stored once.
    pub fn keep_file(&mut self, file: ImageFile) -> u64 {
        if let Some(known) = self.images.iter().find(|known| known.data == file.data) {
            return known.id;
        }
        let id = file.id;
        self.images.add([Arc::new(file)]);
        id
    }

    /// Text cell `cell` of the title blocks of `sheets`, or of every sheet whose block has it, shows
    /// `file` in place of its text; with none, its text again. Answers the sheets it set, each once,
    /// and the file's id. Every sheet is checked before any changes, so a refusal changes nothing.
    pub fn set_logo(&mut self, sheets: Option<&[u64]>, cell: &str, file: Option<ImageFile>) -> Result<(Vec<u64>, Option<u64>)> {
        let chosen = self.sheets_with_text_cell(sheets, cell)?;
        let shown = file.map(|file| self.keep_file(file));
        self.edit_text_cells(&chosen, cell, |text| {
            text.image = shown;
            text.qr_code &= shown.is_none();
        });
        Ok((chosen, shown))
    }

    /// Text cell `cell` of the title blocks of `sheets`, or of every sheet whose block has it, shows
    /// its text as a QR code too, or its text alone again (#25100). A code takes a logo's place. Answers
    /// the sheets it set, each once; a refusal changes nothing.
    pub fn set_qr_code(&mut self, sheets: Option<&[u64]>, cell: &str, on: bool) -> Result<Vec<u64>> {
        let chosen = self.sheets_with_text_cell(sheets, cell)?;
        self.edit_text_cells(&chosen, cell, |text| {
            text.qr_code = on;
            text.image = text.image.filter(|_| !on);
        });
        Ok(chosen)
    }

    /// Edits text cell `cell` of the title blocks of `chosen`, and takes out the files no cell shows now.
    fn edit_text_cells(&mut self, chosen: &[u64], cell: &str, edit: impl Fn(&mut TextCell)) {
        for sheet in self.sheets.iter_mut().filter(|sheet| chosen.contains(&sheet.id)) {
            let found = Arc::make_mut(sheet).title_block.as_mut().and_then(|block| block.cells.iter_mut().find(|c| c.name == cell));
            if let Some(CellKind::Text(text)) = found.map(|c| &mut c.kind) {
                edit(text);
            }
        }
        self.drop_unused_images();
    }

    /// `sheets`, each once, or every sheet whose title block has a cell named `cell`: each has it, and it
    /// is a text cell.
    fn sheets_with_text_cell(&self, sheets: Option<&[u64]>, cell: &str) -> Result<Vec<u64>> {
        /// The cell named `cell` of `sheet`'s title block.
        fn named<'a>(sheet: &'a super::Sheet, cell: &str) -> Option<&'a Cell> {
            sheet.title_block.as_ref().and_then(|block| block.cells.iter().find(|c| c.name == cell))
        }
        let chosen: Vec<u64> = match sheets {
            Some(sheets) => {
                require(!sheets.is_empty(), || "the list of sheets names no sheet".into())?;
                let mut seen = BTreeSet::new();
                sheets.iter().copied().filter(|id| seen.insert(*id)).collect()
            }
            None => {
                let chosen: Vec<u64> = self.sheets.iter().filter(|sheet| named(sheet, cell).is_some()).map(|sheet| sheet.id).collect();
                require(!chosen.is_empty(), || format!("no sheet's title block has a cell named `{cell}`"))?;
                chosen
            }
        };
        for id in &chosen {
            let sheet =
                self.sheets.iter().find(|sheet| sheet.id == *id).ok_or_else(|| DocError::Invalid(format!("no sheet {}", ids::encode(*id))))?;
            match named(sheet, cell).map(|c| &c.kind) {
                Some(CellKind::Text(_)) => {}
                Some(CellKind::ProjectionSymbol) => return Err(DocError::Invalid(format!("`{cell}` isn't a text cell"))),
                None => return Err(DocError::Invalid(format!("sheet {} has no title block cell named `{cell}`", ids::encode(*id)))),
            }
        }
        Ok(chosen)
    }

    /// Takes out each image file nothing uses now.
    pub fn drop_unused_images(&mut self) {
        let used = self.images_in_use();
        self.images.retain(|file| used.contains(&file.id));
    }

    pub(super) fn check_images(&self) -> Result<()> {
        // The placements first: one that names no file says so, before its file reads as unused.
        self.sheet_images.check(MAX_SHEET_IMAGES, "placed image", |placement| self.check_sheet_image(placement))?;
        let used = self.images_in_use();
        for logo in self.logos() {
            require(self.images.by_id(logo).is_some(), || {
                format!("a title block shows image {}, which the drawing doesn't have", ids::encode(logo))
            })?;
        }
        self.images.check(MAX_IMAGES, "image", |file| {
            check_image(file)?;
            require(used.contains(&file.id), || "nothing uses it".into())
        })?;
        let total = self.images.iter().fold(0, |total: usize, i| total.saturating_add(i.data.len()));
        require(total <= MAX_IMAGES_BYTES, || format!("a drawing's images are at most {} MiB between them", MAX_IMAGES_BYTES >> 20))
    }

    fn check_sheet_image(&self, i: &SheetImage) -> Result<()> {
        require(self.images.by_id(i.image).is_some(), || format!("it shows image {}, which the drawing doesn't have", ids::encode(i.image)))?;
        require(self.sheets.iter().any(|s| s.id == i.sheet), || format!("it is on sheet {}, which the drawing doesn't have", ids::encode(i.sheet)))?;
        let [x0, y0, x1, y1] = i.rect_mm;
        let on_paper = [x0, y0, x1, y1].into_iter().all(is_paper_coordinate);
        require(on_paper && x0 < x1 && y0 < y1, || format!("its rectangle has a size and is at most {MAX_SIDE_MM} mm on paper"))
    }

    /// Each image's bytes are the file its record says, and each record learns its file's orientation:
    /// what reading a drawing checks once, so that nothing later trusts a size the file doesn't have.
    pub(super) fn read_image_files(&mut self) -> Result<()> {
        for i in self.images.iter_mut() {
            let file = file_info(&i.data).map_err(|e| DocError::Invalid(format!("image {}: {e}", ids::encode(i.id))))?;
            require(file.format == i.format && file.stored == i.pixels, || format!("image {}: its record and its file disagree", ids::encode(i.id)))?;
            Arc::make_mut(i).orientation = file.orientation;
        }
        Ok(())
    }
}

/// Where a drawing's record keeps its image files, their placements and its logos when it has any:
/// fields of their own at its top level (also in the drawing reader's record fields), which a release that can't read image parts (0.45.0) sets
/// aside, keeps as they came and writes back, opening the rest of the drawing. Its logo cells show
/// their text there; nothing is lost when it saves.
pub(super) const FILES: &str = "image_files";
pub(super) const PLACED: &str = "placed_images";
pub(super) const LOGOS: &str = "logo_cells";

/// A logo's on-disk placement, separate from the text cell it accompanies.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LogoCell {
    #[serde(with = "crate::ids")]
    pub sheet: u64,
    #[serde(rename = "cell")]
    _cell: String,
    #[serde(with = "crate::ids")]
    pub image: u64,
}

/// Moves a drawing record's image files, placements and logos to the fields of their own above.
pub(super) fn set_aside(v: &mut serde_json::Value) {
    use serde_json::{Value, json};
    let Some(top) = v.as_object_mut() else { return };
    let files = top.remove("images").unwrap_or(Value::Null);
    let placed = top.remove("sheet_images").unwrap_or(Value::Null);
    if files.as_array().is_none_or(Vec::is_empty) {
        return;
    }
    let mut logos = Vec::new();
    for sheet in top.get_mut("sheets").and_then(Value::as_array_mut).into_iter().flatten() {
        let id = sheet.get("id").cloned().unwrap_or(Value::Null);
        for cell in sheet.pointer_mut("/title_block/cells").and_then(Value::as_array_mut).into_iter().flatten() {
            let name = cell.get("name").cloned().unwrap_or(Value::Null);
            if let Some(image) = cell.pointer_mut("/kind/text").and_then(Value::as_object_mut).and_then(|text| text.remove("image")) {
                logos.push(json!({"sheet": id, "cell": name, "image": image}));
            }
        }
    }
    top.insert(FILES.into(), files);
    if placed.as_array().is_some_and(|p| !p.is_empty()) {
        top.insert(PLACED.into(), placed);
    }
    if !logos.is_empty() {
        top.insert(LOGOS.into(), Value::Array(logos));
    }
}

/// Puts a record's set-aside image files, placements and logos back where the drawing reads them.
/// A placement on a sheet the drawing no longer has, or a logo for a cell that is gone or no
/// longer text (an older release changed the drawing around them), is left out, and so is a file
/// nothing then uses: the rest of the drawing reads.
pub(super) fn take_back(v: &mut serde_json::Value) {
    use serde_json::Value;
    let Some(top) = v.as_object_mut() else { return };
    let Some(files) = top.remove(FILES) else { return };
    let placed = top.remove(PLACED);
    let logos = top.remove(LOGOS);
    let sheet_ids: BTreeSet<String> = top
        .get("sheets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| s.get("id").and_then(Value::as_str).map(String::from))
        .collect();
    let mut used = BTreeSet::new();
    let placed: Vec<Value> = placed
        .and_then(|p| p.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.get("sheet").and_then(Value::as_str).is_some_and(|s| sheet_ids.contains(s)))
        .inspect(|p| {
            if let Some(image) = p.get("image").and_then(Value::as_str) {
                used.insert(image.to_string());
            }
        })
        .collect();
    for logo in logos.and_then(|l| l.as_array().cloned()).unwrap_or_default() {
        let (Some(sheet), Some(cell), Some(image)) =
            (logo.get("sheet").and_then(Value::as_str), logo.get("cell").and_then(Value::as_str), logo.get("image").and_then(Value::as_str))
        else {
            continue;
        };
        let text = top
            .get_mut("sheets")
            .and_then(Value::as_array_mut)
            .and_then(|sheets| sheets.iter_mut().find(|s| s.get("id").and_then(Value::as_str) == Some(sheet)))
            .and_then(|s| s.pointer_mut("/title_block/cells"))
            .and_then(Value::as_array_mut)
            .and_then(|cells| cells.iter_mut().find(|c| c.get("name").and_then(Value::as_str) == Some(cell)))
            .and_then(|c| c.pointer_mut("/kind/text"))
            .and_then(Value::as_object_mut);
        if let Some(text) = text {
            text.insert("image".into(), Value::String(image.to_string()));
            used.insert(image.to_string());
        }
    }
    let files: Vec<Value> = files
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|f| f.get("id").and_then(Value::as_str).is_some_and(|id| used.contains(id)))
        .collect();
    if !files.is_empty() {
        top.insert("images".into(), Value::Array(files));
    }
    if !placed.is_empty() {
        top.insert("sheet_images".into(), Value::Array(placed));
    }
}

/// Typed equivalent of [`take_back`] for direct streaming deserialization (no whole-document
/// `serde_json::Value` tree). Restores set-aside image fields before falling back to any legacy
/// `images` / `sheet_images` lists so superseded legacy entries are never decoded first.
pub(super) fn take_back_typed(
    drawing: &mut Drawing,
    legacy_images: Option<&serde_json::value::RawValue>,
    legacy_sheet_images: Option<&serde_json::value::RawValue>,
    image_files: Option<&serde_json::value::RawValue>,
    placed_images: Option<&serde_json::value::RawValue>,
    logo_cells: Option<&serde_json::value::RawValue>,
) -> Result<()> {
    let Some(files_raw) = image_files else {
        if placed_images.is_some() {
            return Err(DocError::Invalid(format!("unknown field `{PLACED}`")));
        }
        if logo_cells.is_some() {
            return Err(DocError::Invalid(format!("unknown field `{LOGOS}`")));
        }
        if let Some(raw) = legacy_images {
            drawing.images = serde_json::from_str(raw.get()).map_err(|e| DocError::Invalid(e.to_string()))?;
        }
        if let Some(raw) = legacy_sheet_images {
            drawing.sheet_images = serde_json::from_str(raw.get()).map_err(|e| DocError::Invalid(e.to_string()))?;
        }
        return Ok(());
    };
    let sheet_ids: BTreeSet<u64> = drawing.sheets.iter().map(|s| s.id).collect();
    let mut used: BTreeSet<u64> = BTreeSet::new();
    let mut placed_out: Vec<Arc<SheetImage>> = Vec::new();
    if let Some(raw) = placed_images
        && let Ok(items) = serde_json::from_str::<Vec<&serde_json::value::RawValue>>(raw.get())
    {
        #[derive(Deserialize)]
        struct SheetPeek {
            #[serde(default)]
            sheet: Option<String>,
        }
        for item in items {
            let on_sheet = serde_json::from_str::<SheetPeek>(item.get())
                .ok()
                .and_then(|p| p.sheet)
                .and_then(|s| ids::decode(&s))
                .is_some_and(|id| sheet_ids.contains(&id));
            if !on_sheet {
                continue;
            }
            let placed: SheetImage = serde_json::from_str(item.get()).map_err(|e| DocError::Invalid(e.to_string()))?;
            used.insert(placed.image);
            placed_out.push(Arc::new(placed));
        }
    }
    if let Some(raw) = logo_cells
        && let Ok(items) = serde_json::from_str::<Vec<&serde_json::value::RawValue>>(raw.get())
    {
        #[derive(Deserialize)]
        struct LogoPeek {
            #[serde(default)]
            sheet: Option<String>,
            #[serde(default)]
            cell: Option<String>,
            #[serde(default)]
            image: Option<String>,
        }
        for item in items {
            let Ok(LogoPeek { sheet: Some(sheet_s), cell: Some(cell_name), image: Some(image_s) }) = serde_json::from_str(item.get()) else {
                continue;
            };
            let Some(sheet_id) = ids::decode(&sheet_s) else { continue };
            let Some(sheet) = drawing.sheets.iter_mut().find(|s| s.id == sheet_id) else { continue };
            let has_text_cell = sheet
                .title_block
                .as_ref()
                .and_then(|block| block.cells.iter().find(|c| c.name == cell_name))
                .is_some_and(|c| matches!(c.kind, CellKind::Text(_)));
            if !has_text_cell {
                continue;
            }
            let image_id = ids::decode(&image_s).ok_or_else(|| DocError::Invalid(format!("invalid logo image id `{image_s}`")))?;
            if let Some(CellKind::Text(text)) =
                Arc::make_mut(sheet).title_block.as_mut().and_then(|block| block.cells.iter_mut().find(|c| c.name == cell_name)).map(|c| &mut c.kind)
            {
                text.image = Some(image_id);
                used.insert(image_id);
            }
        }
    }
    let mut files_out: Vec<Arc<ImageFile>> = Vec::new();
    if let Ok(items) = serde_json::from_str::<Vec<&serde_json::value::RawValue>>(files_raw.get()) {
        #[derive(Deserialize)]
        struct IdPeek {
            #[serde(default)]
            id: Option<String>,
        }
        for item in items {
            let needed =
                serde_json::from_str::<IdPeek>(item.get()).ok().and_then(|p| p.id).and_then(|s| ids::decode(&s)).is_some_and(|id| used.contains(&id));
            if !needed {
                continue;
            }
            let file: ImageFile = serde_json::from_str(item.get()).map_err(|e| DocError::Invalid(e.to_string()))?;
            files_out.push(Arc::new(file));
        }
    }
    if !files_out.is_empty() {
        drawing.images = super::by_id::ById::default();
        drawing.images.extend(files_out);
    } else if let Some(raw) = legacy_images {
        drawing.images = serde_json::from_str(raw.get()).map_err(|e| DocError::Invalid(e.to_string()))?;
    }
    if !placed_out.is_empty() {
        drawing.sheet_images = super::by_id::ById::default();
        drawing.sheet_images.extend(placed_out);
    } else if let Some(raw) = legacy_sheet_images {
        drawing.sheet_images = serde_json::from_str(raw.get()).map_err(|e| DocError::Invalid(e.to_string()))?;
    }
    Ok(())
}

/// A file's own rules, from its record alone: what every edit keeps, without decoding it.
fn check_image(i: &ImageFile) -> Result<()> {
    require(matches!(i.format.as_str(), "png" | "jpeg"), || "it is a PNG or a JPEG".into())?;
    let [w, h] = i.pixels;
    require(w > 0 && h > 0 && u64::from(w) * u64::from(h) <= MAX_IMAGE_PIXELS, || format!("it has 1 to {MAX_IMAGE_PIXELS} pixels"))?;
    require(i.data.len() <= MAX_IMAGE_BYTES, || format!("its file is at most {} MiB", MAX_IMAGE_BYTES >> 20))
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod tests;
