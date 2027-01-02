//! Keyway (#37696): the numbers of a parallel key's seat in a shaft (the keyseat) and of its slot in the bore
//! of a hub (the keyway), checked and worked out before any body is touched. The rebuild of a `keyway` feature
//! (`eval_keyway.rs`) and the command that adds one both go through [`plan`], so they cannot disagree about a
//! value, and every refusal names the parameter to change in the same words.
//!
//! The sizes are the table's ([`crate::key_sizes`]): with no size given, the size is the one the diameter takes,
//! chosen again at every rebuild, so a shaft made larger by a parameter gets the larger key. A size given by
//! name stays, and where the diameter is not one it is for, the plan says so and names the size that is: a
//! valid size is never refused. Any of the width and the two depths may be given instead of the table's.
//!
//! This file computes no geometry: it compares the numbers with the round faces' diameters and lengths, which
//! the rebuild reads off the bodies.

use serde::{Deserialize, Serialize};

use crate::eval::show_mm;
use crate::key_sizes::{self, KeySize};
use crate::shaft_spline::same_size;

/// The standard the sizes come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyStandard {
    /// DIN 6885-1 parallel keys (the same sizes as ISO/R 773 and BS 4235-1), for shafts over 6 mm and up to
    /// 500 mm.
    #[default]
    #[serde(rename = "din6885_1")]
    Din6885Part1,
}

/// How the ends of the keyseat in the shaft are made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyEnds {
    /// Both ends round, a half circle of the keyseat's width, as an end mill leaves them: the seat of a key
    /// with round ends.
    #[default]
    Rounded,
    /// Both ends square: the seat of a key with square ends.
    Square,
    /// It runs out of the shaft at the end it starts from, as a disc cutter leaves it there; the far end round.
    OpenStart,
    /// It runs out of the shaft at the far end; the end it starts from round.
    OpenEnd,
    /// It runs the whole round face and out of both ends.
    Through,
}

impl KeyEnds {
    /// Whether the end the keyseat starts from, and its far end, are round.
    #[must_use]
    pub fn rounded(self) -> (bool, bool) {
        match self {
            KeyEnds::Rounded => (true, true),
            KeyEnds::OpenStart => (false, true),
            KeyEnds::OpenEnd => (true, false),
            KeyEnds::Square | KeyEnds::Through => (false, false),
        }
    }

    /// Whether the keyseat runs out of the shaft at the end it starts from, and at its far end.
    #[must_use]
    pub fn open(self) -> (bool, bool) {
        match self {
            KeyEnds::OpenStart => (true, false),
            KeyEnds::OpenEnd => (false, true),
            KeyEnds::Through => (true, true),
            KeyEnds::Rounded | KeyEnds::Square => (false, false),
        }
    }
}

/// Which of the table's hub depths the keyway takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HubFit {
    /// The deeper keyway: the key slides into the hub with a clearance over its back.
    #[default]
    Clearance,
    /// The shallower keyway: the key is driven in tight, with an interference over its back.
    Interference,
}

impl HubFit {
    /// The depth of the keyway for a key of `size` (mm).
    #[must_use]
    pub fn depth(self, size: &KeySize) -> f64 {
        match self {
            HubFit::Clearance => size.hub_depth,
            HubFit::Interference => size.hub_depth_interference,
        }
    }
}

/// A picked round face as the plan needs it: its diameter and its length along its axis (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundSize {
    pub diameter: f64,
    pub length: f64,
}

/// The numbers of a Keyway, worked out: lengths in mm, the angle in degrees.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeyNumbers {
    /// The size by name (`8x7`) of the one standard there is, [`KeyStandard::Din6885Part1`]; None: the size the
    /// diameter takes.
    pub size: Option<String>,
    /// The width of both slots, b, where it is not the size's.
    pub width: Option<f64>,
    /// The depth of the keyseat, t1, where it is not the size's.
    pub shaft_depth: Option<f64>,
    /// The depth of the keyway, t2, where it is not the size's.
    pub hub_depth: Option<f64>,
    pub hub_fit: HubFit,
    pub ends: KeyEnds,
    /// How far the keyseat runs along the shaft; none with `through` ends.
    pub length: Option<f64>,
    /// How far from the end it starts from the keyseat starts.
    pub offset: f64,
    /// Where the slots are about the axis, from angle 0.
    pub angle: f64,
    /// The picked shaft's round face, where a shaft is cut.
    pub shaft: Option<RoundSize>,
    /// The picked bore, where a bore is cut.
    pub bore: Option<RoundSize>,
}

/// What a Keyway's numbers come to (mm).
#[derive(Clone, Debug, PartialEq)]
pub struct KeyPlan {
    /// The size of the table the numbers come from; None where every number is given.
    pub size: Option<KeySize>,
    /// The diameter the size is for: the shaft's, else the bore's.
    pub diameter: f64,
    /// The width of both slots, b.
    pub width: f64,
    /// The height of the key, h, where the numbers are a size's.
    pub key_height: Option<f64>,
    /// The depth of the keyseat, t1, from the shaft's surface: given, or the size's.
    pub shaft_depth: Option<f64>,
    /// The depth of the keyway, t2, from the bore: given, or the size's for the hub fit asked for.
    pub hub_depth: Option<f64>,
    /// How far the keyseat runs along the shaft (the whole round face with `through` ends); none with no shaft.
    pub length: Option<f64>,
    /// How far from the end it starts from the keyseat starts.
    pub offset: f64,
    /// What is built anyway but deserves a look: a size off its diameters, a length no key is made in, a shaft
    /// and a bore of different diameters.
    pub warnings: Vec<String>,
}

/// Why the numbers make no keyway: the parameter to change, where the refusal names one, and the words.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyRefusal {
    /// The parameter to change.
    pub key: Option<String>,
    /// The words.
    pub words: String,
}

impl std::fmt::Display for KeyRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words)
    }
}

impl std::error::Error for KeyRefusal {}

/// The largest length a Keyway takes (mm).
pub const MAX_LENGTH: f64 = 100_000.0;

/// The refusal of a keyseat with no length, which the command gives before it can read the shaft.
pub const LENGTH_REQUIRED: &str = "`length` is required (mm): how far the keyseat runs along the shaft";

/// The refusal of a Keyway with no face picked.
pub const FACE_REQUIRED: &str = "`shaft_face` or `bore_face` is required: pick the outside of a shaft, the inside of a bore, or both";

/// A refusal that names `key`, whose words start with it.
fn refused(key: &str, words: String) -> KeyRefusal {
    KeyRefusal { key: Some(key.to_string()), words }
}

/// A length given as `key`: a number above zero and at most [`MAX_LENGTH`], or none.
fn length_of(key: &str, value: Option<f64>) -> Result<Option<f64>, KeyRefusal> {
    match value {
        None => Ok(None),
        Some(v) if !v.is_finite() => Err(refused(key, format!("`{key}` must be a number"))),
        Some(v) if v <= 0.0 => Err(refused(key, format!("`{key}` must be more than 0 mm, not {}", show_mm(v)))),
        Some(v) if v > MAX_LENGTH => Err(refused(key, format!("`{key}` must be at most {} mm, not {}", show_mm(MAX_LENGTH), show_mm(v)))),
        Some(v) => Ok(Some(v)),
    }
}

/// The refusal of a size the table does not have.
fn unknown_size(name: &str) -> KeyRefusal {
    refused("size", format!("`size` must be auto or a {} size such as 8x7, not {name:?}", key_sizes::STANDARD))
}

/// The refusal of a diameter the table has no size for, with no number given for what it lacks: the first of
/// `missing` is the parameter named, and all of them are asked for.
fn no_size(diameter: f64, missing: &[&str]) -> KeyRefusal {
    let asked: Vec<String> = missing.iter().map(|k| format!("`{k}`")).collect();
    let give = match asked.as_slice() {
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    };
    let first = missing.first().copied().unwrap_or("size");
    refused(
        first,
        format!(
            "`{first}`: {} has no size for a diameter of {} mm (its sizes are for shafts over 6 mm and up to 500 mm): give {give}",
            key_sizes::STANDARD,
            show_mm(diameter)
        ),
    )
}

/// What the numbers make, or why they make nothing. A face that is picked must come with its size, read off
/// the body.
///
/// # Errors
///
/// [`KeyRefusal`] naming the parameter to change: no face picked; a number that is not one, not above zero or
/// too large; a size the table does not have; a diameter the table has no size for with the width or a depth
/// not given; a keyseat as wide as the shaft or as deep as its radius, a keyway as wide as the bore; a keyseat
/// with no length, too short for its round ends, running past the shaft's round face, or open at an end it
/// does not reach.
pub fn plan(n: &KeyNumbers) -> Result<KeyPlan, KeyRefusal> {
    let Some(face) = n.shaft.or(n.bore) else { return Err(refused("shaft_face", FACE_REQUIRED.into())) };
    for (what, size) in [("shaft", n.shaft), ("bore", n.bore)] {
        if let Some(s) = size
            && !(s.diameter.is_finite() && s.diameter > 0.0 && s.length.is_finite() && s.length > 0.0)
        {
            return Err(KeyRefusal { key: None, words: format!("the {what}'s round face has no size") });
        }
    }
    let width = length_of("width", n.width)?;
    let shaft_depth = length_of("shaft_depth", n.shaft_depth)?;
    let hub_depth = length_of("hub_depth", n.hub_depth)?;
    let length = length_of("length", n.length)?;
    if !n.offset.is_finite() {
        return Err(refused("offset", "`offset` must be a number".into()));
    }
    if n.offset < 0.0 {
        return Err(refused("offset", format!("`offset` cannot be negative, not {}", show_mm(n.offset))));
    }
    if n.offset > MAX_LENGTH {
        return Err(refused("offset", format!("`offset` must be at most {} mm, not {}", show_mm(MAX_LENGTH), show_mm(n.offset))));
    }
    if !n.angle.is_finite() {
        return Err(refused("angle", "`angle` must be a number".into()));
    }
    // The size: the one given by name; none when every needed slot dimension is given without a size; else the
    // one the diameter takes (the shaft's where both are picked).
    let diameter = face.diameter;
    let all_given = n.size.is_none() && width.is_some() && (n.shaft.is_none() || shaft_depth.is_some()) && (n.bore.is_none() || hub_depth.is_some());
    let size = match &n.size {
        Some(name) => Some(key_sizes::by_name(name).ok_or_else(|| unknown_size(name))?),
        None if all_given => None,
        None => key_sizes::for_diameter(diameter),
    };
    let mut warnings = Vec::new();
    if let Some(k) = size
        && n.size.is_some()
        && !k.fits(diameter)
    {
        let fits = match key_sizes::for_diameter(diameter) {
            Some(other) => format!("the size for it is {}", other.name),
            None => format!("{} has no size for it", key_sizes::STANDARD),
        };
        warnings.push(format!(
            "a {} key is for shafts over {} mm and up to {} mm, and this one is {} mm across: {fits}",
            k.name,
            show_mm(k.over),
            show_mm(k.up_to),
            show_mm(diameter)
        ));
    }
    // What the table does not give must be given.
    let mut missing = Vec::new();
    if width.is_none() && size.is_none() {
        missing.push("width");
    }
    if n.shaft.is_some() && shaft_depth.is_none() && size.is_none() {
        missing.push("shaft_depth");
    }
    if n.bore.is_some() && hub_depth.is_none() && size.is_none() {
        missing.push("hub_depth");
    }
    if !missing.is_empty() {
        return Err(no_size(diameter, &missing));
    }
    let width = width.or_else(|| size.map(|k| k.width)).unwrap_or(0.0);
    let shaft_depth = shaft_depth.or_else(|| size.map(|k| k.shaft_depth));
    let hub_depth = hub_depth.or_else(|| size.map(|k| n.hub_fit.depth(&k)));
    // A number the table gave is changed by changing the size.
    let named = |key: &'static str, given: Option<f64>| if given.is_some() { key } else { "size" };
    let width_key = named("width", n.width);
    if let Some(shaft) = n.shaft {
        if width >= shaft.diameter {
            return Err(refused(
                width_key,
                format!(
                    "`{width_key}` makes the keyseat {} mm wide: it must be narrower than the shaft, {} mm across",
                    show_mm(width),
                    show_mm(shaft.diameter)
                ),
            ));
        }
        let depth = shaft_depth.unwrap_or(0.0);
        if 2.0 * depth >= shaft.diameter {
            let key = named("shaft_depth", n.shaft_depth);
            return Err(refused(
                key,
                format!(
                    "`{key}` makes the keyseat {} mm deep: it must be less than the shaft's radius, {} mm",
                    show_mm(depth),
                    show_mm(shaft.diameter / 2.0)
                ),
            ));
        }
        // At depth `t1` below the cylinder's surface, the cylinder chord across the floor is
        // `2 * sqrt(t1 * (d - t1))`: a keyseat wider than that chord cannot reach full width.
        if width * width >= 4.0 * depth * (shaft.diameter - depth) {
            let key = if n.shaft_depth.is_some() && n.width.is_none() { "shaft_depth" } else { width_key };
            return Err(refused(
                key,
                format!(
                    "`{key}` makes the keyseat {} mm wide, wider than the shaft at {} mm depth: increase `shaft_depth` or reduce `width`",
                    show_mm(width),
                    show_mm(depth)
                ),
            ));
        }
    }
    if let Some(bore) = n.bore
        && width >= bore.diameter
    {
        return Err(refused(
            width_key,
            format!(
                "`{width_key}` makes the keyway {} mm wide: it must be narrower than the bore, {} mm across",
                show_mm(width),
                show_mm(bore.diameter)
            ),
        ));
    }
    let (length, offset) = match n.shaft {
        None => (None, 0.0),
        Some(shaft) => keyseat_along(n, shaft, width, length, size.as_ref().filter(|_| n.width.is_none()), &mut warnings)?,
    };
    if let (Some(shaft), Some(bore)) = (n.shaft, n.bore)
        && (shaft.diameter - bore.diameter).abs() > same_size(shaft.diameter / 2.0)
    {
        warnings.push(format!(
            "the shaft is {} mm across and the bore {} mm: the key is sized for the shaft",
            show_mm(shaft.diameter),
            show_mm(bore.diameter)
        ));
    }
    Ok(KeyPlan { size, diameter, width, key_height: size.map(|k| k.height), shaft_depth, hub_depth, length, offset, warnings })
}

/// Where the keyseat runs along the shaft's round face `shaft`: its length and how far from the end it starts
/// from it starts, from the numbers `n` and the slots' `width`. With a size whose lengths are known (`size`, the
/// table's, where the width is its own), a length no key of that size is made in is a warning.
fn keyseat_along(
    n: &KeyNumbers,
    shaft: RoundSize,
    width: f64,
    length: Option<f64>,
    size: Option<&KeySize>,
    warnings: &mut Vec<String>,
) -> Result<(Option<f64>, f64), KeyRefusal> {
    let room = shaft.length;
    let tol = same_size(shaft.diameter / 2.0);
    if n.ends == KeyEnds::Through {
        return Ok((Some(room), 0.0));
    }
    let length = length.ok_or_else(|| refused("length", LENGTH_REQUIRED.into()))?;
    let (round_start, round_far) = n.ends.rounded();
    let rounds = usize::from(round_start) + usize::from(round_far);
    if rounds == 2 && length <= width {
        return Err(refused(
            "length",
            format!("`length` must be more than the width, {} mm, for rounded ends, not {}", show_mm(width), show_mm(length)),
        ));
    }
    if rounds == 1 && 2.0 * length <= width {
        return Err(refused(
            "length",
            format!("`length` must be more than half the width, {} mm, for a rounded end, not {}", show_mm(width / 2.0), show_mm(length)),
        ));
    }
    let reach = n.offset + length;
    if reach > room + tol {
        return Err(refused(
            "length",
            format!(
                "`length` takes the keyseat to {} mm along the shaft, past the end of its round face, {} mm long: make `offset` and `length` come to at most that",
                show_mm(reach),
                show_mm(room)
            ),
        ));
    }
    let (open_start, open_far) = n.ends.open();
    if open_start && n.offset > tol {
        return Err(refused(
            "offset",
            format!("`offset` must be 0 for a keyseat open at its start, which runs out of the end it starts from, not {}", show_mm(n.offset)),
        ));
    }
    if open_far && reach < room - tol {
        return Err(refused(
            "length",
            format!(
                "`length` must take a keyseat open at its far end to that end: `offset` and `length` must come to {} mm, the length of the shaft's round face, not {}",
                show_mm(room),
                show_mm(reach)
            ),
        ));
    }
    let offset = if open_start { 0.0 } else { n.offset };
    if let Some(k) = size
        && !open_start
        && !open_far
        && let Some((least, most)) = k.length
    {
        let near = key_sizes::nearest_length(k, length).unwrap_or(least);
        if length < least - 1e-6 || length > most + 1e-6 {
            warnings.push(format!(
                "the keyseat is {} mm long, out of the lengths a {} key is made in ({} to {} mm): the nearest is {} mm",
                show_mm(length),
                k.name,
                show_mm(least),
                show_mm(most),
                show_mm(near)
            ));
        } else if !key_sizes::is_made_length(length) {
            warnings.push(format!("no {} key is made {} mm long: the nearest length is {} mm", k.name, show_mm(length), show_mm(near)));
        }
    }
    Ok((Some(length), offset))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A round face `d` mm across and `l` mm long.
    fn round(d: f64, l: f64) -> Option<RoundSize> {
        Some(RoundSize { diameter: d, length: l })
    }

    /// A shaft 20 mm across and 40 mm long, the keyseat 25 mm long 8 mm from the end it starts from.
    fn shaft_numbers() -> KeyNumbers {
        KeyNumbers { length: Some(25.0), offset: 8.0, shaft: round(20.0, 40.0), ..KeyNumbers::default() }
    }

    fn planned(n: &KeyNumbers) -> KeyPlan {
        plan(n).unwrap_or_else(|r| panic!("{r}"))
    }

    fn refusal(n: &KeyNumbers) -> KeyRefusal {
        match plan(n) {
            Err(r) => r,
            Ok(p) => panic!("expected a refusal, got {p:?}"),
        }
    }

    /// The refusal of `n` names `key` in these `words`.
    fn check(n: KeyNumbers, key: &str, words: &str) {
        let r = refusal(&n);
        assert_eq!((r.key.as_deref(), r.words.as_str()), (Some(key), words), "{n:?}");
    }

    /// With no size given, the size is the one the diameter takes, and both depths come from it.
    #[test]
    fn a_shaft_takes_the_size_of_its_diameter_with_both_depths() {
        let p = planned(&shaft_numbers());
        assert_eq!(p.size.map(|k| k.name), Some("6x6"));
        assert_eq!((p.width, p.key_height, p.shaft_depth, p.hub_depth), (6.0, Some(6.0), Some(3.5), Some(2.8)));
        assert_eq!((p.length, p.offset, p.diameter), (Some(25.0), 8.0, 20.0));
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        let tight = planned(&KeyNumbers { hub_fit: HubFit::Interference, ..shaft_numbers() });
        assert_eq!(tight.hub_depth, Some(2.2));
        let larger = planned(&KeyNumbers { shaft: round(24.0, 40.0), ..shaft_numbers() });
        assert_eq!((larger.size.map(|k| k.name), larger.width, larger.shaft_depth), (Some("8x7"), 8.0, Some(4.0)));
    }

    /// A size given by name stays on a shaft it is not for, and the warning names the size that is.
    #[test]
    fn a_named_size_off_its_diameters_is_built_with_a_warning_naming_the_right_one() {
        let p = planned(&KeyNumbers { size: Some("6x6".into()), shaft: round(24.0, 40.0), ..shaft_numbers() });
        assert_eq!((p.size.map(|k| k.name), p.width, p.shaft_depth), (Some("6x6"), 6.0, Some(3.5)));
        assert_eq!(p.warnings, ["a 6x6 key is for shafts over 17 mm and up to 22 mm, and this one is 24 mm across: the size for it is 8x7"]);
        let small = planned(&KeyNumbers { size: Some("2x2".into()), shaft: round(5.0, 40.0), length: Some(16.0), ..shaft_numbers() });
        assert_eq!(small.warnings, ["a 2x2 key is for shafts over 6 mm and up to 8 mm, and this one is 5 mm across: DIN 6885-1 has no size for it"]);
        let unknown = refusal(&KeyNumbers { size: Some("7x7".into()), ..shaft_numbers() });
        assert_eq!(unknown.words, "`size` must be auto or a DIN 6885-1 size such as 8x7, not \"7x7\"");
    }

    /// A diameter the table has no size for needs the numbers given; given, they are built as they are.
    #[test]
    fn a_diameter_off_the_table_needs_the_width_and_depths() {
        let tiny = KeyNumbers { shaft: round(5.0, 40.0), length: Some(10.0), offset: 0.0, ..KeyNumbers::default() };
        check(
            tiny.clone(),
            "width",
            "`width`: DIN 6885-1 has no size for a diameter of 5 mm (its sizes are for shafts over 6 mm and up to 500 mm): give `width` and `shaft_depth`",
        );
        let both = refusal(&KeyNumbers { shaft: round(600.0, 200.0), bore: round(600.0, 50.0), ..tiny.clone() });
        assert!(both.words.ends_with("give `width`, `shaft_depth` and `hub_depth`"), "{}", both.words);
        let p = planned(&KeyNumbers { width: Some(1.5), shaft_depth: Some(0.8), ..tiny });
        assert_eq!((p.size, p.width, p.key_height, p.shaft_depth, p.hub_depth), (None, 1.5, None, Some(0.8), None));
        // On a diameter the table does cover, giving every slot dimension with no size named uses no table row.
        let custom = planned(&KeyNumbers { width: Some(5.0), shaft_depth: Some(2.5), ..shaft_numbers() });
        assert_eq!((custom.size, custom.width, custom.key_height, custom.shaft_depth, custom.hub_depth), (None, 5.0, None, Some(2.5), None));
        assert!(custom.warnings.is_empty(), "{:?}", custom.warnings);
        // Overriding one dimension keeps the rest from the table's row for the diameter.
        let partial = planned(&KeyNumbers { shaft_depth: Some(3.2), ..shaft_numbers() });
        assert_eq!((partial.size.map(|k| k.name), partial.width, partial.shaft_depth, partial.hub_depth), (Some("6x6"), 6.0, Some(3.2), Some(2.8)));
    }

    /// Each refusal names the parameter to change; a number the table gave names the size.
    #[test]
    fn a_refusal_names_the_parameter_to_change() {
        let shaft = shaft_numbers;
        check(
            KeyNumbers { width: Some(20.0), ..shaft() },
            "width",
            "`width` makes the keyseat 20 mm wide: it must be narrower than the shaft, 20 mm across",
        );
        check(
            KeyNumbers { size: Some("100x50".into()), ..shaft() },
            "size",
            "`size` makes the keyseat 100 mm wide: it must be narrower than the shaft, 20 mm across",
        );
        check(
            KeyNumbers { shaft_depth: Some(10.0), ..shaft() },
            "shaft_depth",
            "`shaft_depth` makes the keyseat 10 mm deep: it must be less than the shaft's radius, 10 mm",
        );
        check(KeyNumbers { length: Some(6.0), ..shaft() }, "length", "`length` must be more than the width, 6 mm, for rounded ends, not 6");
        check(
            KeyNumbers { length: Some(3.0), ends: KeyEnds::OpenEnd, offset: 37.0, ..shaft() },
            "length",
            "`length` must be more than half the width, 3 mm, for a rounded end, not 3",
        );
        check(
            KeyNumbers { length: Some(33.0), ..shaft() },
            "length",
            "`length` takes the keyseat to 41 mm along the shaft, past the end of its round face, 40 mm long: make `offset` and `length` come to at most that",
        );
        check(
            KeyNumbers { ends: KeyEnds::OpenStart, ..shaft() },
            "offset",
            "`offset` must be 0 for a keyseat open at its start, which runs out of the end it starts from, not 8",
        );
        check(
            KeyNumbers { ends: KeyEnds::OpenEnd, ..shaft() },
            "length",
            "`length` must take a keyseat open at its far end to that end: `offset` and `length` must come to 40 mm, the length of the shaft's round face, not 33",
        );
        check(KeyNumbers { length: None, ..shaft() }, "length", LENGTH_REQUIRED);
        check(KeyNumbers { offset: -1.0, ..shaft() }, "offset", "`offset` cannot be negative, not -1");
        check(KeyNumbers { shaft: None, length: None, ..shaft() }, "shaft_face", FACE_REQUIRED);
        check(
            KeyNumbers { bore: round(5.0, 10.0), width: Some(6.0), hub_depth: Some(1.0), ..KeyNumbers::default() },
            "width",
            "`width` makes the keyway 6 mm wide: it must be narrower than the bore, 5 mm across",
        );
    }

    /// Numbers that are not numbers, are not above zero or are too large are refused by name, never built.
    #[test]
    fn hostile_numbers_are_refused_by_name() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -2.0, 0.0, 1e9] {
            for (key, n) in [
                ("width", KeyNumbers { width: Some(bad), ..shaft_numbers() }),
                ("shaft_depth", KeyNumbers { shaft_depth: Some(bad), ..shaft_numbers() }),
                ("length", KeyNumbers { length: Some(bad), ..shaft_numbers() }),
            ] {
                let r = refusal(&n);
                assert_eq!(r.key.as_deref(), Some(key), "{bad}: {}", r.words);
                assert!(r.words.starts_with(&format!("`{key}`")), "{}", r.words);
            }
        }
        for bad in [f64::NAN, f64::INFINITY, -0.5, 1e9] {
            assert_eq!(refusal(&KeyNumbers { offset: bad, ..shaft_numbers() }).key.as_deref(), Some("offset"), "{bad}");
        }
        assert_eq!(refusal(&KeyNumbers { angle: f64::NAN, ..shaft_numbers() }).key.as_deref(), Some("angle"));
        let lost = refusal(&KeyNumbers { shaft: round(f64::NAN, 40.0), ..shaft_numbers() });
        assert_eq!(lost.words, "the shaft's round face has no size");
    }

    /// The open and through ends: a through keyseat runs the whole face, an open start starts at the end.
    #[test]
    fn open_and_through_ends_reach_the_ends_of_the_face() {
        let through = planned(&KeyNumbers { ends: KeyEnds::Through, length: None, offset: 0.0, ..shaft_numbers() });
        assert_eq!((through.length, through.offset), (Some(40.0), 0.0));
        let start = planned(&KeyNumbers { ends: KeyEnds::OpenStart, offset: 0.0, ..shaft_numbers() });
        assert_eq!((start.length, start.offset), (Some(25.0), 0.0));
        let far = planned(&KeyNumbers { ends: KeyEnds::OpenEnd, offset: 15.0, ..shaft_numbers() });
        assert_eq!((far.length, far.offset), (Some(25.0), 15.0));
        assert_eq!(KeyEnds::Rounded.rounded(), (true, true));
        assert_eq!(KeyEnds::OpenStart.open(), (true, false));
    }

    /// A length no key of the size is made in is built, with the nearest length it is made in; a key of
    /// numbers given has no lengths to hold it to.
    #[test]
    fn a_length_no_key_is_made_in_is_a_warning_with_the_nearest() {
        let odd = planned(&KeyNumbers { length: Some(24.0), ..shaft_numbers() });
        assert_eq!(odd.warnings, ["no 6x6 key is made 24 mm long: the nearest length is 25 mm"]);
        let short = planned(&KeyNumbers { length: Some(10.0), offset: 0.0, ..shaft_numbers() });
        assert_eq!(short.warnings, ["the keyseat is 10 mm long, out of the lengths a 6x6 key is made in (14 to 70 mm): the nearest is 14 mm"]);
        assert!(planned(&KeyNumbers { length: Some(24.0), width: Some(6.0), ..shaft_numbers() }).warnings.is_empty());
        let square = planned(&KeyNumbers { length: Some(24.0), ends: KeyEnds::Square, ..shaft_numbers() });
        assert_eq!(square.warnings.len(), 1);
    }

    /// A shaft and a bore of different diameters are cut with the shaft's size, with a warning.
    #[test]
    fn a_shaft_and_a_bore_of_different_diameters_take_the_shafts_size() {
        let p = planned(&KeyNumbers { bore: round(24.0, 25.0), ..shaft_numbers() });
        assert_eq!(p.size.map(|k| k.name), Some("6x6"));
        assert_eq!(p.warnings, ["the shaft is 20 mm across and the bore 24 mm: the key is sized for the shaft"]);
        let p = planned(&KeyNumbers { bore: round(20.0, 25.0), ..shaft_numbers() });
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        // The play over the key's back: t1 + t2 - h.
        let play = p.shaft_depth.unwrap_or(0.0) + p.hub_depth.unwrap_or(0.0) - p.key_height.unwrap_or(0.0);
        assert!((play - 0.3).abs() < 1e-9, "{play}");
    }
}
