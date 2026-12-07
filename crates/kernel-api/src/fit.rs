//! The words a kernel's refusal of a size uses to name the largest size that fits ("the largest
//! radius that fits is 3 mm"), and their readers: one wording for every kernel, so the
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
    format!("the largest that fits is {} times the distances given", trimmed_mm(scale))
}

/// Whether a refusal already names the largest size that fits ([`largest_fit_note`]).
pub fn names_largest_fit(why: &str) -> bool {
    why.contains("that fits is ")
}

/// `why` with the largest size that fits it names ([`largest_fit_note`]) replaced by `largest`:
/// solidcore names the size less a margin (34.99 where 35 builds), a feature's search the
/// largest it built. `why` itself where it names none.
pub fn with_fit_note(why: &str, size: &str, largest: f64) -> String {
    let Some(start) = why.find("the largest ") else { return why.to_owned() };
    let Some(len) = why.get(start..).and_then(|rest| rest.find(" mm")) else { return why.to_owned() };
    let (head, tail) = (why.get(..start).unwrap_or_default(), why.get(start + len + 3..).unwrap_or_default());
    format!("{head}{}{tail}", largest_fit_note(size, largest))
}

/// `why` without the largest size that fits it names ([`largest_fit_note`]): the clause
/// "the largest … that fits is … mm" and the "; " or ": " before it. `why` itself where it
/// names none.
pub fn without_fit_note(why: &str) -> String {
    let Some(start) = why.find("the largest ") else { return why.to_owned() };
    let Some(len) = why.get(start..).and_then(|rest| rest.find(" mm")) else { return why.to_owned() };
    let head = why.get(..start).unwrap_or_default();
    let head = head.strip_suffix("; ").or_else(|| head.strip_suffix(": ")).unwrap_or(head);
    format!("{head}{}", why.get(start + len + 3..).unwrap_or_default())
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

/// The largest size in mm a refusal names ([`largest_fit_note`]): 3 for "...; the largest radius
/// that fits is 3 mm". `None` where it names none, or names a scale ("2 times the distances").
pub fn named_fit(why: &str) -> Option<f64> {
    let (_, rest) = why.split_once("that fits is ")?;
    let (number, _) = rest.split_once(" mm")?;
    number.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

/// The typed largest fitting size a refusal names ([`largest_fit_note`] or [`scale_fit_note`]).
/// `None` where the refusal names no usable positive size.
pub fn named_blend_fit(why: &str) -> Option<BlendFit> {
    let (_, rest) = why.split_once("the largest ")?;
    let positive = |n: &str| n.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0);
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
    }
}
