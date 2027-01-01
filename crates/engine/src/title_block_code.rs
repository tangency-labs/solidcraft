//! A title block cell's QR code (#25100): the cell's text as a code in vector squares, sharp in a PDF or
//! an SVG at any size, with the text itself beside or under it to read.
//! The code is made each time the cell is laid out, so it always says what the text says.

use cad_geom::grid_regions::grid_regions;
use cad_values::{Region2, Vec2};
use qrcodegen::{QrCode, QrCodeEcc};
use solidcraft_geom::Aabb2;
use solidcraft_geom::cell::{DESCENDER_OF_CAP, HAlign, PADDING_MM};

/// The empty squares a code needs round it to be found, on each side (ISO/IEC 18004).
const QUIET: i32 = 4;

/// The smallest squares a phone's camera and an office printer manage, in millimetres: four dots at
/// 300 dpi.
pub const LEAST_MODULE_MM: f64 = 0.33;

/// Squares under this many millimetres neither print nor scan, so the text stands alone: a few such codes
/// have more outlines than a sheet can hold.
const VANISHING_MM: f64 = 0.1;

/// The records a title block's codes may count, together: half a sheet's, so that no text of any length
/// takes the room its lines need. The largest code there is counts about 32,000, a drawing number's 400.
pub const MOST_RECORDS: usize = solidcraft_geom::paper::MAX_RECORDS / 2;

/// A code placed in a cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    /// Its dark squares, on paper.
    pub regions: Vec<Region2>,
    /// The records those count toward a sheet's ([`solidcraft_geom::paper::MAX_RECORDS`]).
    pub records: usize,
    /// How large one of its squares is.
    pub module_mm: f64,
    /// Where the cell's text goes: beside the code, or under it.
    pub text_box: Aabb2,
}

/// How far a code beside its text stands in from the cell's lines, in millimetres.
const INSET_MM: f64 = 0.35;

/// Where a code can stand.
pub struct Room {
    /// The cell inside its lines.
    pub cell: Aabb2,
    /// Where its value goes, under its label.
    pub value: Aabb2,
    /// Where its label starts and ends across the cell, when it has one.
    pub label: Option<[f64; 2]>,
}

/// `text` as a code in `room`, above the text or beside it, whichever leaves the code larger, with
/// letters `cap_mm` high. Above, it sits at `side` of the cell. Beside, it is at the side the text ends on
/// and as high as the cell, or as the value's box when the label reaches that far. `None` for no text,
/// which has no code; `Err` for more than a code holds or the cell can show.
pub fn place(text: &str, room: &Room, cap_mm: f64, side: HAlign, right_to_left: bool) -> Result<Option<Code>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).map_err(|_| "it is too long for a QR code".to_string())?;
    let across = f64::from(code.size() + 2 * QUIET);
    let Room { cell, value, label } = room;
    let row = cap_mm * (1.0 + DESCENDER_OF_CAP) + PADDING_MM;
    let above_mm = value.size().x.min(value.size().y - row);
    // Beside the text: its lower side, and how large it is, at the cell's far side.
    let half = value.size().x / 2.0;
    let far_x = |side_mm: f64| if right_to_left { cell.min.x + INSET_MM } else { cell.max.x - INSET_MM - side_mm };
    let whole = (cell.size().y - 2.0 * INSET_MM).min(half);
    let clear = label.is_none_or(|[from, to]| if right_to_left { far_x(whole) + whole <= from } else { to <= far_x(whole) });
    let (beside_mm, middle) = if clear { (whole, cell.center().y) } else { (value.size().y.min(half), value.center().y) };
    let (corner, side_mm, text_box) = if above_mm >= beside_mm {
        let (left, right) = (value.min.x, value.max.x - above_mm);
        let x = match side {
            HAlign::Left => left,
            HAlign::Centre => (left + right) / 2.0,
            HAlign::Right => right,
        };
        let text_box = Aabb2 { min: value.min, max: Vec2::new(value.max.x, value.min.y + row) };
        (Vec2::new(x, value.max.y - above_mm), above_mm, text_box)
    } else {
        let x = far_x(beside_mm);
        let text_box = if right_to_left {
            Aabb2 { min: Vec2::new(x + beside_mm, value.min.y), max: value.max }
        } else {
            Aabb2 { min: value.min, max: Vec2::new(x, value.max.y) }
        };
        (Vec2::new(x, middle - beside_mm / 2.0), beside_mm, text_box)
    };
    let module_mm = side_mm / across;
    if module_mm < VANISHING_MM {
        return Err("the cell is far too small for a QR code of so long a text".to_string());
    }
    let size = usize::try_from(code.size()).unwrap_or_default();
    // The code's rows run down, the paper's up.
    let dark = |x: usize, y: usize| code.get_module(x as i32, code.size() - 1 - y as i32);
    let quiet = f64::from(QUIET) * module_mm;
    let regions = grid_regions(size, size, corner + Vec2::new(quiet, quiet), module_mm, dark);
    let records = regions.iter().flat_map(Region2::loops).fold(regions.len(), |n, one| n.saturating_add(1).saturating_add(one.segs.len()));
    Ok(Some(Code { regions, records, module_mm, text_box }))
}
