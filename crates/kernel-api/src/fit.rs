//! The words a kernel's refusal of a size uses to name the largest size that fits ("the largest
//! radius that fits is 3 mm") or a smaller size it builds at ("it builds at a radius of 2.5 mm"),
//! and their readers: one wording for every kernel, so the
//! application reads the size back ([`named_fit`], [`named_blend_fit`]) whichever kernel refused.
//! Moved unchanged from solidcore's adapter (`blend.rs`), which re-exports them.

/// The note on a blend's refusal as too large that names the largest `size` (radius, distance)
/// that fits: "the largest radius that fits is 3 mm". The kernel's own sized refusals and a fillet
/// feature's search for the size (the adapter's `fillet_max`) word it alike.
pub fn largest_fit_note(size: &str, largest: f64) -> String {
    format!("the largest {size} that fits is {} mm", trimmed_mm(largest))
}

/// The note naming the largest scale of a two-sided chamfer's distances that fits: "the largest
/// that fits is 0.6 times the distances given".
pub fn scale_fit_note(scale: f64) -> String {
    format!("{SCALE_FITS}{}{SCALE_UNIT}", trimmed_mm(scale))
}

/// The words before the scale [`scale_fit_note`] names.
const SCALE_FITS: &str = "the largest that fits is ";

/// The words after the scale [`scale_fit_note`] names.
const SCALE_UNIT: &str = " times the distances given";

/// The note on a blend's refusal as too large that names a smaller `size` (radius, distance) the
/// blend was built at (solidcore's refusal of a blend of one size: it builds the size it names):
/// "it builds at a radius of 2.5 mm". Not "the largest": building is not monotone in the size, so
/// a larger size than the one named may build too.
pub fn built_fit_note(size: &str, built: f64) -> String {
    format!("{BUILDS_AT}{size} of {} mm", trimmed_mm(built))
}

/// The words before the size [`built_fit_note`] names.
const BUILDS_AT: &str = "it builds at a ";

/// Where the size note of a refusal starts ([`largest_fit_note`], [`scale_fit_note`] or
/// [`built_fit_note`]).
fn fit_note_start(why: &str) -> Option<usize> {
    why.find("the largest ").or_else(|| why.find(BUILDS_AT))
}

/// Where the size note starting at `start` ends: after its millimetres, or after the words of a
/// scale, which has none.
fn fit_note_end(why: &str, start: usize) -> Option<usize> {
    let note = why.get(start..)?;
    let unit = if note.starts_with(SCALE_FITS) { SCALE_UNIT } else { " mm" };
    Some(start + note.find(unit)? + unit.len())
}

/// Whether a refusal already names a smaller size: the largest that fits
/// ([`largest_fit_note`]) or one it builds at ([`built_fit_note`]).
pub fn names_largest_fit(why: &str) -> bool {
    why.contains("that fits is ") || why.contains(BUILDS_AT)
}

/// Whether a failure's words are a blend's refusal as too large for its faces
/// ([`crate::KernelError::TooLarge`]): the kernel's limit there, not a failure of it.
pub fn blend_too_large(why: &str) -> bool {
    [
        "larger than the faces beside its edges allow",
        // a variable round's room
        "the room for the blend runs out",
        "close to a point at both ends",
    ]
    .iter()
    .any(|words| why.contains(words))
        || names_largest_fit(why)
}

/// `why` with the size it names ([`largest_fit_note`], [`scale_fit_note`], [`built_fit_note`])
/// replaced by `largest`: a feature's search the largest it built. `why` itself where it names none.
pub fn with_fit_note(why: &str, size: &str, largest: f64) -> String {
    let Some(start) = fit_note_start(why) else { return why.to_owned() };
    let Some(end) = fit_note_end(why, start) else { return why.to_owned() };
    let (head, tail) = (why.get(..start).unwrap_or_default(), why.get(end..).unwrap_or_default());
    format!("{head}{}{tail}", largest_fit_note(size, largest))
}

/// `why` without the size it names ([`largest_fit_note`], [`scale_fit_note`],
/// [`built_fit_note`]): the clause "the largest … that fits is … mm", "the largest that fits is …
/// times the distances given" or "it builds at a … of … mm" and the "; " or ": " before it. `why`
/// itself where it names none.
pub fn without_fit_note(why: &str) -> String {
    let Some(start) = fit_note_start(why) else { return why.to_owned() };
    let Some(end) = fit_note_end(why, start) else { return why.to_owned() };
    let head = why.get(..start).unwrap_or_default();
    let head = head.strip_suffix("; ").or_else(|| head.strip_suffix(": ")).unwrap_or(head);
    format!("{head}{}", why.get(end..).unwrap_or_default())
}

/// `v` to the micrometre, without trailing zeros.
pub fn trimmed_mm(v: f64) -> String {
    let s = format!("{v:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The largest fitting size reported by a blend refusal: a length in mm (radius, chord width, or
/// chamfer distance) or a scale factor on a two-sided chamfer's distances.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlendFit {
    /// A constant or curvature fillet radius (mm).
    Radius(f64),
    /// A chord-length fillet width (mm).
    Chord(f64),
    /// An equal or fixed-angle chamfer distance (mm).
    Distance(f64),
    /// A scale factor on a two-sided chamfer's distances.
    Scale(f64),
}

impl BlendFit {
    /// The fitting length in mm for a radius, chord width, or chamfer distance (`None` for a
    /// two-sided scale factor).
    pub fn length_mm(self) -> Option<f64> {
        match self {
            BlendFit::Radius(v) | BlendFit::Chord(v) | BlendFit::Distance(v) => Some(v),
            BlendFit::Scale(_) => None,
        }
    }
}

/// The size in mm a refusal names ([`largest_fit_note`], [`built_fit_note`]): 3 for "...; the
/// largest radius that fits is 3 mm" or "...; it builds at a radius of 3 mm". `None` where it
/// names none, or names a scale ("2 times the distances").
pub fn named_fit(why: &str) -> Option<f64> {
    let rest = match why.split_once("that fits is ") {
        Some((_, rest)) => rest,
        None => why.split_once(BUILDS_AT)?.1.split_once(" of ")?.1,
    };
    let (number, _) = rest.split_once(" mm")?;
    number.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

/// The typed size a refusal names ([`largest_fit_note`], [`built_fit_note`] or [`scale_fit_note`]).
/// `None` where the refusal names no usable positive size.
pub fn named_blend_fit(why: &str) -> Option<BlendFit> {
    let positive = |n: &str| n.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0);
    if let Some((_, built)) = why.split_once(BUILDS_AT) {
        let (kind, after) = built.split_once(" of ")?;
        let (number, _) = after.split_once(" mm")?;
        let size = positive(number)?;
        return match kind {
            "radius" => Some(BlendFit::Radius(size)),
            "chord width" => Some(BlendFit::Chord(size)),
            "distance" => Some(BlendFit::Distance(size)),
            _ => None,
        };
    }
    let (_, rest) = why.split_once("the largest ")?;
    if let Some(after) = rest.strip_prefix("radius that fits is ") {
        let (number, _) = after.split_once(" mm")?;
        return positive(number).map(BlendFit::Radius);
    }
    if let Some(after) = rest.strip_prefix("chord width that fits is ") {
        let (number, _) = after.split_once(" mm")?;
        return positive(number).map(BlendFit::Chord);
    }
    if let Some(after) = rest.strip_prefix("distance that fits is ") {
        let (number, _) = after.split_once(" mm")?;
        return positive(number).map(BlendFit::Distance);
    }
    if let Some(after) = rest.strip_prefix("that fits is ") {
        let (number, _) = after.split_once(" times the distances given")?;
        return positive(number).map(BlendFit::Scale);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words, byte for byte, as solidcore's adapter wrote them before they moved here, and
    /// the readers that take the size back out of them.
    #[test]
    fn the_fit_words_and_their_readers() {
        assert_eq!(trimmed_mm(3.0), "3");
        assert_eq!(trimmed_mm(0.1234567), "0.123457");
        assert_eq!(trimmed_mm(2.5e-7), "0");
        assert_eq!(largest_fit_note("radius", 3.0), "the largest radius that fits is 3 mm");
        assert_eq!(scale_fit_note(0.6), "the largest that fits is 0.6 times the distances given");
        let why = format!("the round leaves the face; {}", largest_fit_note("radius", 34.99));
        assert!(names_largest_fit(&why));
        assert_eq!(named_fit(&why), Some(34.99));
        assert_eq!(named_blend_fit(&why), Some(BlendFit::Radius(34.99)));
        assert_eq!(with_fit_note(&why, "radius", 35.0), "the round leaves the face; the largest radius that fits is 35 mm");
        assert_eq!(without_fit_note(&why), "the round leaves the face");
        assert_eq!(named_blend_fit(&largest_fit_note("chord width", 2.0)), Some(BlendFit::Chord(2.0)));
        assert_eq!(named_blend_fit(&largest_fit_note("distance", 1.5)), Some(BlendFit::Distance(1.5)));
        assert_eq!(named_blend_fit(&scale_fit_note(0.6)), Some(BlendFit::Scale(0.6)));
        assert_eq!(named_fit(&scale_fit_note(0.6)), None);
        assert_eq!(named_fit("the operation failed"), None);
        assert_eq!(BlendFit::Scale(0.6).length_mm(), None);
        assert_eq!(BlendFit::Chord(2.0).length_mm(), Some(2.0));
        let built = format!("the round leaves the face; {}", built_fit_note("radius", 2.5));
        assert_eq!(built, "the round leaves the face; it builds at a radius of 2.5 mm");
        assert!(names_largest_fit(&built));
        assert_eq!(named_fit(&built), Some(2.5));
        assert_eq!(named_blend_fit(&built), Some(BlendFit::Radius(2.5)));
        assert_eq!(without_fit_note(&built), "the round leaves the face");
    }

    /// #39432: a scale is replaced and taken out as a size in mm is. Its clause has no " mm", so it
    /// stayed in the refusal beside the size a search had built.
    #[test]
    fn a_scale_is_replaced_and_taken_out_as_a_size_is() {
        let why = format!("the bands overlap; {} (tangent chain, 2 mm)", scale_fit_note(13.084681));
        assert_eq!(with_fit_note(&why, "distance", 0.42), "the bands overlap; the largest distance that fits is 0.42 mm (tangent chain, 2 mm)");
        assert_eq!(without_fit_note(&why), "the bands overlap (tangent chain, 2 mm)");
    }
}
