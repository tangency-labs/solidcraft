//! The annotations a STEP file draws. They are no bodies: the import counts them in one line, and
//! [`step_read_drawings`] says what each one is.

use solidcore_record::step::drawing::{Drawings, DrawnLines};
use solidcore_step::drawing;

use super::p21::{self, Exchange};
use crate::{KernelError, Result};

/// The annotations `text`, a STEP file, draws. A file with none reads as an empty [`Drawings`];
/// refused only when the text does not parse.
pub fn step_read_drawings(text: &str) -> Result<Drawings> {
    let _span = solidcraft_profile::span("kernel", "step_read_drawings");
    let ex = p21::parse(text).map_err(|e| KernelError::Invalid(format!("STEP drawings: the file does not read: {e}")))?;
    Ok(drawing::read(&ex))
}

/// [`step_read_drawings`], with the lines and triangles of each drawing.
pub fn step_read_drawn_lines(text: &str) -> Result<(Drawings, Vec<DrawnLines>)> {
    let _span = solidcraft_profile::span("kernel", "step_read_drawn_lines");
    let ex = p21::parse(text).map_err(|e| KernelError::Invalid(format!("STEP drawings: the file does not read: {e}")))?;
    Ok(drawing::read_lines(&ex))
}

/// What an import says of the annotations `ex` draws.
pub(super) fn summary(ex: &Exchange) -> String {
    let read = drawing::read(ex);
    let drawn = read.drawings.iter().filter(|d| d.drawn.is_some());
    let (count, only) = drawn.fold((0, 0), |(count, only), d| (count + 1, only + usize::from(d.data.is_empty())));
    let not_read = match read.not_read.as_slice() {
        [] => String::new(),
        [one] => format!(". Not read: {one}"),
        [first, rest @ ..] => format!(". Not read: {first} (and {} more)", rest.len()),
    };
    format!(
        "the file draws {count} annotations (tolerance frames, datums, dimensions, notes) and holds no value or other data for {only} of them. Drawings are not brought in as tolerances: annotation.graphics.list says what each one is{not_read}"
    )
}
