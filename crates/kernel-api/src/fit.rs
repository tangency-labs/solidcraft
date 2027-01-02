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

/// A fixed-angle chamfer with both feet on the faces but no usable pair of offsets.
pub const CHAMFER_BUILD_LIMIT: &str = "SolidCraft can't build a chamfer of this size here";
/// Why a chamfer beside a round face is not built that no offset from that face holds. A larger one, which
/// runs on past the face, can build again, so the size named with it is one it builds at, not the
/// largest.
pub const TOO_LARGE_FOR_ROUND_FACE: &str = "it is too large for the round face beside the edge";
/// The kernel's reason where the chamfer's offset has no place on a face: it doesn't say how large a
/// chamfer that face holds, so the size a search built is not named as the largest.
const OFFSET_DOES_NOT_FIT: &str = "the chamfer's offset does not fit a face it runs along";
const BUILD_DISTANCE: &str = "the largest distance it can build is ";

/// Keep the original distinction when a search supplies or replaces a distance.
pub fn chamfer_distance_note(why: &str, distance: f64) -> String {
    if why.contains(TOO_LARGE_FOR_ROUND_FACE) || why.contains(OFFSET_DOES_NOT_FIT) {
        built_fit_note("distance", distance)
    } else if why.contains(CHAMFER_BUILD_LIMIT) || why.contains(BUILD_DISTANCE) {
        format!("{BUILD_DISTANCE}{} mm", trimmed_mm(distance))
    } else {
        largest_fit_note("distance", distance)
    }
}

/// The note naming the largest scale of a two-sided chamfer's distances that fits: "the largest
/// that fits is 0.6 times the distances given".
pub fn scale_fit_note(scale: f64) -> String {
    format!("the largest that fits is {} times the distances given", trimmed_mm(scale))
}

/// The note naming a scale of a two-sided chamfer's distances that was built, with no word on larger
/// ones: "it builds at 0.6 times the distances given".
pub fn built_scale_note(scale: f64) -> String {
    format!("{BUILDS_AT_SCALE}{}{TIMES_THE_DISTANCES}", trimmed_mm(scale))
}

/// The note on a blend's refusal as too large that names a smaller `size` (radius, distance) the
/// blend was built at (solidcore's refusal of a blend of one size: it builds the size it names):
/// "it builds at a radius of 2.5 mm". Not "the largest": building is not monotone in the size, so
/// a larger size than the one named may build too. Never more than was built: it can be the limit
/// itself, and 4.834611 said for 4.8346107 was refused when asked (#46312).
pub fn built_fit_note(size: &str, built: f64) -> String {
    format!("{BUILDS_AT}{size} of {} mm", trimmed_mm(shown_below(built)))
}

/// `size` rounded down to the six decimals [`trimmed_mm`] shows, but for the rounding it was computed
/// with (9.999999999999998 is 10). `size` itself where less than that is left of it.
fn shown_below(size: f64) -> f64 {
    let nearest = (size * 1e6).round() / 1e6;
    let shown = if nearest - size > 1e-9 { (size * 1e6).floor() / 1e6 } else { nearest };
    if shown > 0.0 { shown } else { size }
}

/// The words before the size [`built_fit_note`] names.
const BUILDS_AT: &str = "it builds at a ";
/// The words before and after the scale [`built_scale_note`] names as one that was built.
const BUILDS_AT_SCALE: &str = "it builds at ";
const TIMES_THE_DISTANCES: &str = " times the distances given";

/// The scale of a two-sided chamfer's distances `why` says it builds at ([`built_scale_note`]).
fn built_scale(why: &str) -> Option<f64> {
    let (_, after) = why.split_once(BUILDS_AT_SCALE)?;
    let (number, _) = after.split_once(TIMES_THE_DISTANCES)?;
    number.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

/// The words after a size at which the blend only stays on the faces beside its edge
/// ([`on_its_faces`]).
const ON_ITS_FACES: &str = ", where it stays on its faces; a larger one may build too";

/// `note` ([`largest_fit_note`] or [`built_fit_note`]) for a size at which the blend stays on the
/// faces beside its edge, which is no estimate of the largest that builds: past its faces a blend can
/// build again (#36093). Its reader for a search is [`stays_on_its_faces_at`].
pub fn on_its_faces(note: String) -> String {
    note + ON_ITS_FACES
}

/// The size in mm a refusal names only because the blend stays on its faces there
/// ([`on_its_faces`]); `None` where it names another, or none.
pub fn stays_on_its_faces_at(why: &str) -> Option<f64> {
    named_fit(why).filter(|_| why.contains(ON_ITS_FACES))
}

/// [`stays_on_its_faces_at`], where the refusal says the blend was built at that size
/// ([`built_fit_note`]): a size to offer as one that builds. `None` for one only worked out, as for
/// blends of different sizes, which no build has confirmed.
pub fn builds_on_its_faces_at(why: &str) -> Option<f64> {
    stays_on_its_faces_at(why).filter(|_| why.contains(BUILDS_AT))
}

/// The size in mm a refusal names that leads a search for the largest: [`named_fit`], but for one at
/// which the blend only stays on its faces.
pub fn leading_fit(why: &str) -> Option<f64> {
    named_fit(why).filter(|_| !why.contains(ON_ITS_FACES))
}

/// The typed size a refusal names as the largest that fits: [`named_blend_fit`], but for one at which
/// the blend only stays on its faces, which says nothing of larger ones (#36093 review).
pub fn largest_blend_fit(why: &str) -> Option<BlendFit> {
    named_blend_fit(why).filter(|_| !why.contains(ON_ITS_FACES))
}

/// What follows the size note in a refusal's words: `rest` after the note's " mm", without
/// [`ON_ITS_FACES`], which is the note's.
fn after_the_note(rest: &str) -> &str {
    rest.strip_prefix(ON_ITS_FACES).unwrap_or(rest)
}

/// Where the size note of a refusal starts ([`largest_fit_note`], [`scale_fit_note`] or
/// [`built_fit_note`]).
fn fit_note_start(why: &str) -> Option<usize> {
    why.find("the largest ").or_else(|| why.find(BUILDS_AT))
}

/// Whether a refusal already names a smaller size: the largest that fits
/// ([`largest_fit_note`]) or one it builds at ([`built_fit_note`]).
pub fn names_largest_fit(why: &str) -> bool {
    why.contains("that fits is ") || why.contains(BUILD_DISTANCE) || why.contains(BUILDS_AT) || built_scale(why).is_some()
}

/// Whether a failure's words are a blend's refusal as too large for its faces
/// ([`crate::KernelError::TooLarge`]): the kernel's limit there, not a failure of it.
pub fn blend_too_large(why: &str) -> bool {
    [
        "larger than the faces beside its edges allow",
        CHAMFER_BUILD_LIMIT,
        // a variable round's room
        "the room for the blend runs out",
        "close to a point at both ends",
    ]
    .iter()
    .any(|words| why.contains(words))
        || names_largest_fit(why)
}

/// `why` with the size it names ([`largest_fit_note`], [`built_fit_note`]) replaced by
/// `largest`: a feature's search the largest it built. `why` itself where it names none.
pub fn with_fit_note(why: &str, size: &str, largest: f64) -> String {
    let Some(start) = fit_note_start(why) else { return why.to_owned() };
    let Some(len) = why.get(start..).and_then(|rest| rest.find(" mm")) else { return why.to_owned() };
    let (head, tail) = (why.get(..start).unwrap_or_default(), why.get(start + len + 3..).unwrap_or_default());
    let note = if size == "distance" { chamfer_distance_note(why, largest) } else { largest_fit_note(size, largest) };
    format!("{head}{note}{}", after_the_note(tail))
}

/// `why` without the size it names ([`largest_fit_note`], [`built_fit_note`]): the clause
/// "the largest … that fits is … mm" or "it builds at a … of … mm" and the "; " or ": " before
/// it. `why` itself where it names none.
pub fn without_fit_note(why: &str) -> String {
    if built_scale(why).is_some()
        && let Some((head, after)) = why.split_once(BUILDS_AT_SCALE)
        && let Some((_, tail)) = after.split_once(TIMES_THE_DISTANCES)
    {
        return format!("{}{tail}", head.strip_suffix("; ").unwrap_or(head));
    }
    let Some(start) = fit_note_start(why) else { return why.to_owned() };
    let Some(len) = why.get(start..).and_then(|rest| rest.find(" mm")) else { return why.to_owned() };
    let head = why.get(..start).unwrap_or_default();
    let head = head.strip_suffix("; ").or_else(|| head.strip_suffix(": ")).unwrap_or(head);
    format!("{head}{}", after_the_note(why.get(start + len + 3..).unwrap_or_default()))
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
    let rest = match why.split_once("that fits is ").or_else(|| why.split_once(BUILD_DISTANCE)) {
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
    if let Some(scale) = built_scale(why) {
        return Some(BlendFit::Scale(scale));
    }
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
    if let Some((_, after)) = why.split_once(BUILD_DISTANCE) {
        let (number, _) = after.split_once(" mm")?;
        return positive(number).map(BlendFit::Distance);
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

    #[test]
    fn a_chamfer_build_limit_preserves_its_wording_when_the_fit_changes() {
        let why = CHAMFER_BUILD_LIMIT;
        assert!(blend_too_large(why));
        assert!(!names_largest_fit(why));
        let refusal = format!("{why}; {}", chamfer_distance_note(why, 0.432813));
        assert!(names_largest_fit(&refusal));
        assert_eq!(named_fit(&refusal), Some(0.432813));
        assert_eq!(named_blend_fit(&refusal), Some(BlendFit::Distance(0.432813)));
        assert_eq!(with_fit_note(&refusal, "distance", 0.4), format!("{why}; the largest distance it can build is 0.4 mm"));
        assert_eq!(without_fit_note(&refusal), why);
    }

    #[test]
    fn a_chamfer_too_large_for_a_round_face_names_a_size_it_builds_at_and_no_largest() {
        let why = format!("{CHAMFER_BUILD_LIMIT}: {TOO_LARGE_FOR_ROUND_FACE}");
        assert!(blend_too_large(&why) && !names_largest_fit(&why));
        let refusal = format!("{why}; {}", chamfer_distance_note(&why, 3.0081));
        assert_eq!(refusal, format!("{why}; it builds at a distance of 3.0081 mm"));
        assert_eq!(named_fit(&refusal), Some(3.0081));
        assert_eq!(with_fit_note(&refusal, "distance", 3.008), format!("{why}; it builds at a distance of 3.008 mm"));
        let offset = "too large: the chamfer's offset does not fit a face it runs along";
        assert_eq!(chamfer_distance_note(offset, 6.888), "it builds at a distance of 6.888 mm");
        assert_eq!(chamfer_distance_note("too large", 6.888), largest_fit_note("distance", 6.888));
        assert_eq!(built_scale_note(0.875), "it builds at 0.875 times the distances given");
        let refusal = format!("{why}; {}", built_scale_note(0.875));
        assert!(names_largest_fit(&refusal));
        assert_eq!(named_blend_fit(&refusal), Some(BlendFit::Scale(0.875)));
        assert_eq!(named_fit(&refusal), None);
        assert_eq!(without_fit_note(&refusal), why);
        assert_eq!(without_fit_note(&refusal), why);
    }

    /// The words, byte for byte, as solidcore's adapter wrote them before they moved here, and
    /// the readers that take the size back out of them.
    #[test]
    fn the_fit_words_and_their_readers() {
        assert_eq!(trimmed_mm(3.0), "3");
        assert_eq!(trimmed_mm(0.1234567), "0.123457");
        assert_eq!(trimmed_mm(2.5e-7), "0");
        assert_eq!(largest_fit_note("radius", 3.0), "the largest radius that fits is 3 mm");
        assert_eq!(scale_fit_note(0.6), "the largest that fits is 0.6 times the distances given");
        // a size that was built is never shown larger than it was
        for (built, shown) in
            [(4.834_610_754_786_998, "4.83461"), (1.904_762_3, "1.904762"), (9.999_999_999_999_998, "10"), (0.5, "0.5"), (4.834_611, "4.834611")]
        {
            assert_eq!(built_fit_note("radius", built), format!("it builds at a radius of {shown} mm"));
        }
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

    /// #36093: a size at which the blend only stays on its faces is read as any other named size, and
    /// is told apart by a search, which it does not lead. What a search finds takes its whole note's
    /// place, the words after the number too.
    #[test]
    fn a_size_that_stays_on_its_faces_is_named_and_does_not_lead() {
        let built = format!("the round runs past its faces; {} (edge 1)", on_its_faces(built_fit_note("radius", 0.29)));
        assert_eq!(
            built,
            "the round runs past its faces; it builds at a radius of 0.29 mm, where it stays on its faces; a larger one may build too (edge 1)"
        );
        assert!(names_largest_fit(&built));
        assert_eq!(named_fit(&built), Some(0.29));
        assert_eq!(named_blend_fit(&built), Some(BlendFit::Radius(0.29)));
        assert_eq!((leading_fit(&built), stays_on_its_faces_at(&built)), (None, Some(0.29)));
        assert_eq!(largest_blend_fit(&built), None, "a larger one may build");
        assert_eq!(with_fit_note(&built, "radius", 3.68), "the round runs past its faces; the largest radius that fits is 3.68 mm (edge 1)");
        assert_eq!(without_fit_note(&built), "the round runs past its faces (edge 1)");
        let plain = format!("the round leaves the face; {}", largest_fit_note("radius", 3.0));
        assert_eq!((leading_fit(&plain), stays_on_its_faces_at(&plain)), (Some(3.0), None));
        assert_eq!(largest_blend_fit(&plain), Some(BlendFit::Radius(3.0)));
        assert_eq!((leading_fit("the operation failed"), stays_on_its_faces_at("the operation failed")), (None, None));
    }
}
