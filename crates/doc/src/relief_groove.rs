//! Relief Groove (#36469): the numbers of a relief groove turned into a shaft where it meets a shoulder, checked
//! and worked out before any body is touched. The rebuild of a `relief_groove` feature (`eval_relief_groove.rs`)
//! and the command that adds one both go through [`plan`], so they cannot disagree about a value, and every
//! refusal names the parameter to change in the same words.
//!
//! The sizes are the table's ([`crate::relief_groove_sizes`]): with no size given, the size is the one the
//! shaft's diameter takes, chosen again at every rebuild, so a shaft made larger by a parameter gets the larger
//! groove. A size given by name stays, and where the diameter is not one it is for, the plan says so and names
//! the size that is: a valid size is never refused. Any of the radius, the depths and the width may be given
//! instead of the table's.
//!
//! This file computes no geometry: the section, its tool and the numbers it comes to are solidcore's
//! ([`cad_geom::relief_groove`]); the shaft's diameter, its round face's length and the shoulder's height are
//! read off the body by the rebuild.

use cad_geom::relief_groove::{self as section, Quantity, Refusal, Section};
use serde::{Deserialize, Serialize};

use crate::eval::show_mm;
use crate::relief_groove_sizes::{self as sizes, GrooveSize};

/// The forms of relief groove.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GrooveForm {
    /// A runout, a flat floor and a round that meets the shoulder's face square: for a shaft whose round face
    /// is ground and whose shoulder is not.
    #[default]
    E,
    /// As E, with a recess in the shoulder's face: for a shaft whose round face and shoulder are both ground.
    F,
    /// The shape of a turning insert with a 55° included angle, for parts under little fatigue load.
    G,
    /// The shape of a turning insert with a 60° included angle.
    H,
}

impl GrooveForm {
    /// The form's letter.
    #[must_use]
    pub fn letter(self) -> &'static str {
        match self {
            GrooveForm::E => "E",
            GrooveForm::F => "F",
            GrooveForm::G => "G",
            GrooveForm::H => "H",
        }
    }

    /// The form as solidcore's section takes it.
    #[must_use]
    pub fn section_form(self) -> section::Form {
        match self {
            GrooveForm::E => section::Form::E,
            GrooveForm::F => section::Form::F,
            GrooveForm::G => section::Form::G,
            GrooveForm::H => section::Form::H,
        }
    }

    /// The numbers of a groove of this form the table does not give for a diameter off it, by parameter.
    fn numbers(self) -> &'static [&'static str] {
        match self {
            GrooveForm::E => &["radius", "depth", "width"],
            GrooveForm::F => &["radius", "depth", "width", "face_depth"],
            GrooveForm::G | GrooveForm::H => &["radius", "depth", "face_depth"],
        }
    }
}

/// The table's columns: what the shaft is loaded with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrooveLoad {
    /// A shaft under a normal stress concentration.
    #[default]
    Normal,
    /// A shaft under higher fatigue loads: larger radii.
    Fatigue,
}

impl GrooveLoad {
    /// The column in words.
    #[must_use]
    pub fn words(self) -> &'static str {
        match self {
            GrooveLoad::Normal => "normal loads",
            GrooveLoad::Fatigue => "higher fatigue loads",
        }
    }
}

/// The standard the sizes come from, with its edition (#40773).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GrooveStandard {
    /// ISO 18388:2016 (DIN EN ISO 18388:2020 in Germany, which replaced DIN 509:2006).
    #[default]
    #[serde(rename = "iso_18388_2016")]
    Iso18388_2016,
}

impl GrooveStandard {
    /// The standard and its edition, as a drawing cites it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            GrooveStandard::Iso18388_2016 => sizes::STANDARD,
        }
    }
}

/// The name a groove's designation starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GrooveDesignation {
    /// `DIN 509 - F 0.6 x 0.3`, the name most drawings use.
    #[default]
    #[serde(rename = "din_509")]
    Din509,
    /// `ISO 18388 - F 0.6 x 0.3`.
    #[serde(rename = "iso_18388")]
    Iso18388,
}

impl GrooveDesignation {
    /// The name the designation starts with.
    #[must_use]
    pub fn prefix(self) -> &'static str {
        match self {
            GrooveDesignation::Din509 => "DIN 509",
            GrooveDesignation::Iso18388 => "ISO 18388",
        }
    }
}

/// The shaft a groove is turned into, as the rebuild reads it off the body (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatSize {
    /// The diameter d of the shaft's round face.
    pub diameter: f64,
    /// How far the round face runs along the axis from the shoulder's face.
    pub length: f64,
    /// The diameter D the shoulder's face reaches out to.
    pub shoulder_diameter: f64,
}

/// The numbers of a Relief Groove, worked out: lengths in mm.
#[derive(Clone, Debug, PartialEq)]
pub struct GrooveNumbers {
    pub form: GrooveForm,
    pub load: GrooveLoad,
    pub designation: GrooveDesignation,
    /// The size by name (`0.8x0.3`); None: the size the diameter takes.
    pub size: Option<String>,
    /// The radius r of the round, where it is not the size's.
    pub radius: Option<f64>,
    /// The depth t1 under the shaft's round face, where it is not the size's.
    pub depth: Option<f64>,
    /// The width f along the axis (E and F), where it is not the size's.
    pub width: Option<f64>,
    /// The depth t2 into the shoulder's face (F, G and H), where it is not the size's.
    pub face_depth: Option<f64>,
    /// The shaft and the shoulder, read off the body.
    pub seat: SeatSize,
}

/// What a Relief Groove's numbers come to (mm).
#[derive(Clone, Debug, PartialEq)]
pub struct GroovePlan {
    /// The size of the table the numbers come from; None where every number is given.
    pub size: Option<GrooveSize>,
    /// `DIN 509 - F 0.6 x 0.3`: the groove's designation, where it is a size of the table as the table gives it.
    pub designation: Option<String>,
    pub form: GrooveForm,
    /// The column the size is in: a named size's own, else the one asked for.
    pub load: GrooveLoad,
    /// The radius r of the round.
    pub radius: f64,
    /// The depth t1 under the shaft's round face.
    pub depth: f64,
    /// The section: its tool, the corner the round takes, the width f, the face's depth t2 and height g, and how
    /// far the round rises above the shaft on the shoulder's face.
    pub section: Section,
    /// Table 3's least chamfer of the mating hub, for a size of the table.
    pub mating_chamfer: Option<f64>,
    /// What is built anyway but deserves a look: a size off its diameters, a series 2 radius, a round that
    /// rises above the shaft on the shoulder's face.
    pub warnings: Vec<String>,
}

/// Why the numbers make no groove: the parameter to change, where the refusal names one, and the words.
#[derive(Clone, Debug, PartialEq)]
pub struct GrooveRefusal {
    /// The parameter to change.
    pub key: Option<String>,
    /// The words.
    pub words: String,
}

impl std::fmt::Display for GrooveRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words)
    }
}

impl std::error::Error for GrooveRefusal {}

/// The largest length a Relief Groove takes (mm).
pub const MAX_LENGTH: f64 = 10_000.0;

/// The refusal of a Relief Groove with no edge picked.
pub const EDGE_REQUIRED: &str = "`edge` is required: a point on the round edge where the shaft meets its shoulder";

/// A refusal that names `key`, whose words start with it.
fn refused(key: &str, words: String) -> GrooveRefusal {
    GrooveRefusal { key: Some(key.to_string()), words }
}

/// A length given as `key`: a number above zero and at most [`MAX_LENGTH`], or none.
fn length_of(key: &str, value: Option<f64>) -> Result<Option<f64>, GrooveRefusal> {
    match value {
        None => Ok(None),
        Some(v) if !v.is_finite() => Err(refused(key, format!("`{key}` must be a number"))),
        Some(v) if v <= 0.0 => Err(refused(key, format!("`{key}` must be more than 0 mm, not {}", show_mm(v)))),
        Some(v) if v > MAX_LENGTH => Err(refused(key, format!("`{key}` must be at most {} mm, not {}", show_mm(MAX_LENGTH), show_mm(v)))),
        Some(v) => Ok(Some(v)),
    }
}

/// `first, second and third`.
fn listed(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The names of the sizes the form has, as the refusal of a size it does not have lists them.
fn names_of(form: GrooveForm) -> String {
    listed(&sizes::sizes_of(form).map(|s| s.name.to_string()).collect::<Vec<_>>())
}

/// The diameters the table has sizes of the form `form` for in the column `load`, in words.
fn column_words(form: GrooveForm, load: GrooveLoad) -> String {
    let column: Vec<&GrooveSize> = sizes::sizes_of(form).filter(|s| s.load == load).collect();
    let over = column.iter().map(|s| s.over).reduce(f64::min);
    let open = column.iter().any(|s| s.up_to.is_none());
    let up_to = column.iter().filter_map(|s| s.up_to).reduce(f64::max);
    match (over, open, up_to) {
        (None, ..) => format!("it has none of form {} for {}", form.letter(), load.words()),
        (Some(over), true, _) | (Some(over), false, None) => format!("its sizes are for shafts over {} mm", show_mm(over)),
        (Some(over), false, Some(up)) => format!("its sizes are for shafts over {} mm and up to {} mm", show_mm(over), show_mm(up)),
    }
}

/// The size `name` names for the form `form`, or why it names none: the command reads a size given with it, so
/// the design saves the size's own name.
///
/// # Errors
///
/// [`GrooveRefusal`] naming `size`: text that is not a size's name, a letter that is not the form's, a size the
/// form does not have.
pub fn size_named(form: GrooveForm, name: &str) -> Result<GrooveSize, GrooveRefusal> {
    let Some((letter, radius, depth)) = sizes::read_name(name) else {
        return Err(refused(
            "size",
            format!("`size` must be auto or an {} size such as 0.8x0.3 or {} 0.8 x 0.3, not {name:?}", sizes::STANDARD, form.letter()),
        ));
    };
    if let Some(letter) = letter
        && letter != form
    {
        return Err(refused(
            "size",
            format!("`size` names form {}, and `form` is {}: give the same letter, or none", letter.letter(), form.letter()),
        ));
    }
    sizes::by_numbers(form, radius, depth).ok_or_else(|| {
        refused(
            "size",
            format!("`size`: form {} has no {} x {} size; its sizes are {}", form.letter(), show_mm(radius), show_mm(depth), names_of(form)),
        )
    })
}

/// What the numbers make, or why they make nothing.
///
/// # Errors
///
/// [`GrooveRefusal`] naming the parameter to change: a number that is not one, not above zero or too large; a
/// width given to a form that takes its own (G, H) or a face depth to a form that has none (E); a size the table
/// does not have, or one of another form; a diameter the table has no size for with a number it lacks not
/// given; a shaft read with no size; a section solidcore refuses (a groove that reaches the axis, a width too
/// short for the runout, a face depth or a depth too small for the round, a groove wider than the round face, a
/// shoulder too low).
pub fn plan(n: &GrooveNumbers) -> Result<GroovePlan, GrooveRefusal> {
    let form = n.form;
    let radius = length_of("radius", n.radius)?;
    let depth = length_of("depth", n.depth)?;
    let width = length_of("width", n.width)?;
    let face_depth = length_of("face_depth", n.face_depth)?;
    if width.is_some() && !form.section_form().has_floor() {
        return Err(refused(
            "width",
            format!("`width` is for forms E and F: form {} takes its width from the insert's shape; leave it out", form.letter()),
        ));
    }
    if face_depth.is_some() && !form.section_form().has_face_depth() {
        return Err(refused("face_depth", "`face_depth` is for forms F, G and H: form E does not cut into the shoulder's face; leave it out".into()));
    }
    let seat = n.seat;
    let read = |v: f64| v.is_finite() && v > 0.0;
    if !(read(seat.diameter) && read(seat.length) && read(seat.shoulder_diameter)) {
        return Err(GrooveRefusal { key: None, words: "the shaft's round face or its shoulder has no size".into() });
    }
    let d = seat.diameter;
    let given = |key: &str| match key {
        "radius" => radius.is_some(),
        "depth" => depth.is_some(),
        "width" => width.is_some(),
        _ => face_depth.is_some(),
    };
    let missing: Vec<&'static str> = form.numbers().iter().copied().filter(|k| !given(k)).collect();
    let size = match &n.size {
        Some(name) => Some(size_named(form, name)?),
        None if missing.is_empty() => None,
        None => sizes::for_diameter(form, n.load, d),
    };
    if size.is_none()
        && let Some(first) = missing.first()
    {
        let missing: Vec<String> = missing.iter().map(|k| format!("`{k}`")).collect();
        return Err(refused(
            first,
            format!(
                "`{first}`: {} has no form {} size for a shaft {} mm across under {} ({}): give {}",
                sizes::STANDARD,
                form.letter(),
                show_mm(d),
                n.load.words(),
                column_words(form, n.load),
                listed(&missing)
            ),
        ));
    }
    let mut warnings = Vec::new();
    if let Some(k) = size.filter(|_| n.size.is_some()) {
        if !k.fits(d) {
            let fits = match sizes::for_diameter(form, k.load, d) {
                Some(other) => format!("the size for it is {}", other.label()),
                None => format!("{} has no form {} size for it under {}", sizes::STANDARD, form.letter(), k.load.words()),
            };
            warnings.push(format!("a {} groove is for shafts {}, and this one is {} mm across: {fits}", k.label(), k.range_words(), show_mm(d)));
        } else if k.series == 2
            && let Some(first) = sizes::for_diameter(form, k.load, d).filter(|s| s.series == 1)
        {
            warnings.push(format!(
                "{} has a series 2 radius: {} prefers the series 1 radius, {} for this shaft",
                k.label(),
                sizes::STANDARD,
                first.label()
            ));
        }
    }
    let r = radius.or(size.map(|k| k.radius)).unwrap_or(0.0);
    let t1 = depth.or(size.map(|k| k.depth)).unwrap_or(0.0);
    let f = width.or(size.map(|k| k.width)).unwrap_or(0.0);
    let t2 = face_depth.or(size.map(|k| k.face_depth)).unwrap_or(0.0);
    let numbers = section::Numbers {
        form: form.section_form(),
        shaft_radius: d / 2.0,
        radius: r,
        depth: t1,
        width: f,
        face_depth: t2,
        room: seat.length,
        shoulder_radius: seat.shoulder_diameter / 2.0,
    };
    // A number the table gave is changed by changing the size.
    let named = |key: &'static str| if given(key) { key } else { "size" };
    let made = section::section(&numbers).map_err(|why| section_refusal(why, &numbers, &named))?;
    // Where a number given is not the size's, the groove is no longer that size.
    let same = |given: Option<f64>, table: f64| given.is_none_or(|v| (v - table).abs() <= 1e-9);
    let as_table = size.filter(|k| {
        same(radius, k.radius)
            && same(depth, k.depth)
            && (!form.section_form().has_floor() || same(width, k.width))
            && (!form.section_form().has_face_depth() || same(face_depth, k.face_depth))
    });
    let designation = as_table.map(|k| format!("{} - {} {}", n.designation.prefix(), form.letter(), k.label()));
    let mating_chamfer = as_table.map(|k| k.mating_chamfer(form));
    if made.rise > 0.0 {
        let rise = show_mm(made.rise);
        warnings.push(match mating_chamfer {
            Some(a) => format!(
                "the groove's round rises {rise} mm above the shaft on the shoulder's face: the hub needs a chamfer of at least {} mm there ({}, table 3)",
                show_mm(a),
                sizes::STANDARD
            ),
            None => format!(
                "the groove's round rises {rise} mm above the shaft on the shoulder's face: the hub needs a chamfer larger than that there"
            ),
        });
    }
    Ok(GroovePlan {
        size,
        designation,
        form,
        load: if n.size.is_some() { size.map_or(n.load, |k| k.load) } else { n.load },
        radius: r,
        depth: t1,
        section: made,
        mating_chamfer,
        warnings,
    })
}

/// A refusal of solidcore's section in this app's words: the parameter to change (`named` gives `size` for a
/// number the table gave), and what is wrong.
fn section_refusal(why: Refusal, n: &section::Numbers, named: &dyn Fn(&'static str) -> &'static str) -> GrooveRefusal {
    let mm = show_mm;
    match why {
        Refusal::Number(Quantity::ShaftRadius | Quantity::Room) => GrooveRefusal { key: None, words: "the shaft's round face has no size".into() },
        Refusal::Number(Quantity::ShoulderRadius) => {
            refused("edge", "`edge`: the edge picked is not at a shoulder: nothing stands over the shaft past it".into())
        }
        Refusal::Number(q) => {
            let key = named(match q {
                Quantity::Radius => "radius",
                Quantity::Depth => "depth",
                Quantity::Width => "width",
                _ => "face_depth",
            });
            refused(key, format!("`{key}` must be more than 0 mm"))
        }
        Refusal::TooDeep => {
            let key = named("depth");
            refused(key, format!("`{key}` takes the groove to the shaft's axis: it must be less than the shaft's radius, {} mm", mm(n.shaft_radius)))
        }
        Refusal::WidthTooShort { least } => {
            let key = named("width");
            refused(
                key,
                format!("`{key}` must be at least {} mm, for the runout to reach the floor before the round, not {}", mm(least), mm(n.width)),
            )
        }
        Refusal::FaceDepthTooSmall { least } => {
            let key = named("face_depth");
            refused(
                key,
                format!("`{key}` must be more than {} mm, for the round to meet the flank inside the shoulder, not {}", mm(least), mm(n.face_depth)),
            )
        }
        Refusal::FaceDepthTooLarge { most } => {
            let key = named("face_depth");
            refused(
                key,
                format!("`{key}` must be less than {} mm, to leave positive groove width along the shaft, not {}", mm(most), mm(n.face_depth)),
            )
        }
        Refusal::DepthTooSmall { least } => {
            let key = named("depth");
            refused(
                key,
                format!(
                    "`{key}` must be more than {} mm, for the round to meet the runout under the shaft's surface, not {}",
                    mm(least),
                    mm(n.depth)
                ),
            )
        }
        Refusal::WiderThanFace { width, room } => {
            let key = if n.form.has_floor() { named("width") } else { named("radius") };
            refused(
                key,
                format!(
                    "`{key}` makes the groove {} mm wide along the shaft, more than its round face, {} mm long: give a smaller groove",
                    mm(width),
                    mm(room)
                ),
            )
        }
        Refusal::ShoulderTooLow { needs, has } => {
            let key = named("radius");
            refused(
                key,
                format!(
                    "`{key}` makes the groove reach {} mm above the shaft on the shoulder's face, and the shoulder stands {} mm above it: give a smaller groove, or make the shoulder at least {} mm high",
                    mm(needs),
                    mm(has),
                    mm(needs)
                ),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 30 mm shaft at a 40 mm shoulder, its round face 40 mm long.
    fn shaft() -> SeatSize {
        SeatSize { diameter: 30.0, length: 40.0, shoulder_diameter: 40.0 }
    }

    fn numbers(form: GrooveForm) -> GrooveNumbers {
        GrooveNumbers {
            form,
            load: GrooveLoad::Normal,
            designation: GrooveDesignation::Din509,
            size: None,
            radius: None,
            depth: None,
            width: None,
            face_depth: None,
            seat: shaft(),
        }
    }

    fn planned(n: &GrooveNumbers) -> GroovePlan {
        plan(n).unwrap_or_else(|r| panic!("{r}"))
    }

    fn refusal(n: &GrooveNumbers) -> GrooveRefusal {
        match plan(n) {
            Err(r) => r,
            Ok(p) => panic!("expected a refusal, got {p:?}"),
        }
    }

    fn check(n: GrooveNumbers, key: &str, words: &str) {
        let r = refusal(&n);
        assert_eq!((r.key.as_deref(), r.words.as_str()), (Some(key), words), "{n:?}");
    }

    /// With no size given, the size is the one the diameter takes, in the column asked for: E 0.8 x 0.3 on a 30 mm
    /// shaft, with the round rising r - t1 above it and the hub's chamfer of table 3 in the warning.
    #[test]
    fn a_shaft_takes_the_size_of_its_diameter() {
        let p = planned(&numbers(GrooveForm::E));
        assert_eq!(p.size.map(|k| k.name), Some("0.8x0.3"));
        assert_eq!(p.designation.as_deref(), Some("DIN 509 - E 0.8 x 0.3"));
        assert_eq!((p.radius, p.depth, p.section.width), (0.8, 0.3, 2.5));
        assert!((p.section.rise - 0.5).abs() < 1e-9, "{}", p.section.rise);
        assert_eq!(p.mating_chamfer, Some(0.6));
        let rise = "the groove's round rises 0.5 mm above the shaft on the shoulder's face: the hub needs a chamfer of at least 0.6 mm there (ISO 18388:2016, table 3)";
        assert_eq!(p.warnings, [rise]);
        let fatigue = planned(&GrooveNumbers { load: GrooveLoad::Fatigue, ..numbers(GrooveForm::F) });
        assert_eq!(fatigue.size.map(|k| k.name), Some("1.2x0.2"));
        assert_eq!(fatigue.load, GrooveLoad::Fatigue);
        let iso = planned(&GrooveNumbers { designation: GrooveDesignation::Iso18388, ..numbers(GrooveForm::F) });
        assert_eq!(iso.designation.as_deref(), Some("ISO 18388 - F 0.8 x 0.3"));
        assert!(iso.warnings.is_empty(), "F 0.8 x 0.3 stays under the shaft's surface: {:?}", iso.warnings);
        let small = planned(&GrooveNumbers { seat: SeatSize { diameter: 16.0, ..shaft() }, ..numbers(GrooveForm::E) });
        assert_eq!(small.size.map(|k| k.name), Some("0.4x0.2"));
    }

    /// The issue's example: F 0.6 x 0.3 is a series 2 size, built with a warning naming the series 1 one; a size
    /// named off its diameters is built with a warning naming the right one.
    #[test]
    fn a_named_size_stays_with_a_warning_where_it_is_not_the_preferred_one() {
        let p = planned(&GrooveNumbers { size: Some("F 0.6 x 0.3".into()), ..numbers(GrooveForm::F) });
        assert_eq!(p.designation.as_deref(), Some("DIN 509 - F 0.6 x 0.3"));
        assert_eq!(p.warnings, ["0.6 x 0.3 has a series 2 radius: ISO 18388:2016 prefers the series 1 radius, 0.8 x 0.3 for this shaft"]);
        for name in ["0.6x0.3", "0.6 x 0.3", "f 0,6 X 0,3", "DIN 509 - F 0.6 x 0.3"] {
            let again = planned(&GrooveNumbers { size: Some(name.into()), ..numbers(GrooveForm::F) });
            assert_eq!(again.size.map(|k| k.name), Some("0.6x0.3"), "{name}");
        }
        let off = planned(&GrooveNumbers { size: Some("0.8x0.3".into()), seat: SeatSize { diameter: 16.0, ..shaft() }, ..numbers(GrooveForm::E) });
        assert_eq!(off.size.map(|k| k.name), Some("0.8x0.3"));
        let named = "a 0.8 x 0.3 groove is for shafts over 18 mm and up to 80 mm, and this one is 16 mm across: the size for it is 0.4 x 0.2";
        assert_eq!(off.warnings[0], named);
        let huge = planned(&GrooveNumbers {
            size: Some("1.2x0.4".into()),
            seat: SeatSize { diameter: 300.0, length: 50.0, shoulder_diameter: 320.0 },
            ..numbers(GrooveForm::F)
        });
        assert!(huge.warnings.iter().all(|w| !w.contains("is for shafts")), "no upper diameter: {:?}", huge.warnings);
    }

    /// Numbers given instead of the size's are used; all of them given, no size is taken and the groove has no
    /// designation, but it is still made, even on a diameter the table has no size for.
    #[test]
    fn numbers_given_replace_the_sizes() {
        let deeper = planned(&GrooveNumbers { depth: Some(0.4), ..numbers(GrooveForm::E) });
        assert_eq!((deeper.size.map(|k| k.name), deeper.depth, deeper.designation), (Some("0.8x0.3"), 0.4, None));
        let custom = GrooveNumbers { radius: Some(0.5), depth: Some(0.25), width: Some(2.0), face_depth: Some(0.15), ..numbers(GrooveForm::F) };
        let p = planned(&GrooveNumbers { seat: SeatSize { diameter: 1.0, length: 5.0, shoulder_diameter: 6.0 }, ..custom.clone() });
        assert_eq!((p.size, p.designation, p.mating_chamfer), (None, None, None));
        let tiny = GrooveNumbers { seat: SeatSize { diameter: 1.0, length: 5.0, shoulder_diameter: 6.0 }, ..numbers(GrooveForm::F) };
        check(
            tiny,
            "radius",
            "`radius`: ISO 18388:2016 has no form F size for a shaft 1 mm across under normal loads (its sizes are for shafts over 1.6 mm): give `radius`, `depth`, `width` and `face_depth`",
        );
        let g = GrooveNumbers { seat: SeatSize { diameter: 20.0, ..shaft() }, ..numbers(GrooveForm::G) };
        check(
            g,
            "radius",
            "`radius`: ISO 18388:2016 has no form G size for a shaft 20 mm across under normal loads (its sizes are for shafts over 3 mm and up to 18 mm): give `radius`, `depth` and `face_depth`",
        );
        let h = GrooveNumbers {
            load: GrooveLoad::Fatigue,
            seat: SeatSize { diameter: 60.0, length: 40.0, shoulder_diameter: 80.0 },
            ..numbers(GrooveForm::H)
        };
        assert_eq!(refusal(&h).key.as_deref(), Some("radius"));
        let g_fatigue = GrooveNumbers { load: GrooveLoad::Fatigue, seat: SeatSize { diameter: 12.0, ..shaft() }, ..numbers(GrooveForm::G) };
        assert!(refusal(&g_fatigue).words.contains("it has none of form G for higher fatigue loads"), "{}", refusal(&g_fatigue).words);
    }

    /// Each refusal names the parameter to change; a number the table gave names the size.
    #[test]
    fn a_refusal_names_the_parameter_to_change() {
        check(
            GrooveNumbers { width: Some(2.0), ..numbers(GrooveForm::G) },
            "width",
            "`width` is for forms E and F: form G takes its width from the insert's shape; leave it out",
        );
        check(
            GrooveNumbers { face_depth: Some(0.2), ..numbers(GrooveForm::E) },
            "face_depth",
            "`face_depth` is for forms F, G and H: form E does not cut into the shoulder's face; leave it out",
        );
        check(
            GrooveNumbers { size: Some("7x7".into()), ..numbers(GrooveForm::E) },
            "size",
            "`size`: form E has no 7 x 7 size; its sizes are 0.2x0.1, 0.4x0.2, 0.6x0.2, 0.6x0.3, 0.8x0.3, 1x0.4, 1.2x0.4, 1x0.2, 1.2x0.2, 1.6x0.3, 2.5x0.4 and 4x0.5",
        );
        check(
            GrooveNumbers { size: Some("large".into()), ..numbers(GrooveForm::E) },
            "size",
            "`size` must be auto or an ISO 18388:2016 size such as 0.8x0.3 or E 0.8 x 0.3, not \"large\"",
        );
        check(
            GrooveNumbers { size: Some("G 0.4 x 0.2".into()), ..numbers(GrooveForm::F) },
            "size",
            "`size` names form G, and `form` is F: give the same letter, or none",
        );
        check(
            GrooveNumbers { size: Some("0.8x0.3".into()), ..numbers(GrooveForm::G) },
            "size",
            "`size`: form G has no 0.8 x 0.3 size; its sizes are 0.4x0.2",
        );
        check(
            GrooveNumbers { width: Some(1.0), ..numbers(GrooveForm::E) },
            "width",
            "`width` must be at least 1.919615 mm, for the runout to reach the floor before the round, not 1",
        );
        let low = SeatSize { diameter: 30.0, length: 40.0, shoulder_diameter: 30.9 };
        check(
            GrooveNumbers { seat: low, ..numbers(GrooveForm::E) },
            "size",
            "`size` makes the groove reach 0.5 mm above the shaft on the shoulder's face, and the shoulder stands 0.45 mm above it: give a smaller groove, or make the shoulder at least 0.5 mm high",
        );
        check(
            GrooveNumbers { seat: SeatSize { length: 2.0, ..shaft() }, ..numbers(GrooveForm::E) },
            "size",
            "`size` makes the groove 2.5 mm wide along the shaft, more than its round face, 2 mm long: give a smaller groove",
        );
        check(
            GrooveNumbers { depth: Some(15.0), ..numbers(GrooveForm::E) },
            "depth",
            "`depth` takes the groove to the shaft's axis: it must be less than the shaft's radius, 15 mm",
        );
        check(
            GrooveNumbers {
                radius: Some(0.4),
                depth: Some(0.2),
                face_depth: Some(2.0),
                seat: SeatSize { diameter: 30.0, length: 40.0, shoulder_diameter: 50.0 },
                ..numbers(GrooveForm::G)
            },
            "face_depth",
            "`face_depth` must be less than 1.095885 mm, to leave positive groove width along the shaft, not 2",
        );
        // The shoulder exactly as high as the round reaches is enough.
        let just = SeatSize { diameter: 30.0, length: 40.0, shoulder_diameter: 31.0 };
        assert!(plan(&GrooveNumbers { seat: just, ..numbers(GrooveForm::E) }).is_ok());
    }

    /// Numbers that are not numbers, are not above zero or are too large are refused by name, never built.
    #[test]
    fn hostile_numbers_are_refused_by_name() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -2.0, 0.0, 1e9] {
            for (key, n) in [
                ("radius", GrooveNumbers { radius: Some(bad), ..numbers(GrooveForm::F) }),
                ("depth", GrooveNumbers { depth: Some(bad), ..numbers(GrooveForm::F) }),
                ("width", GrooveNumbers { width: Some(bad), ..numbers(GrooveForm::F) }),
                ("face_depth", GrooveNumbers { face_depth: Some(bad), ..numbers(GrooveForm::F) }),
            ] {
                let r = refusal(&n);
                assert_eq!(r.key.as_deref(), Some(key), "{bad}: {}", r.words);
                assert!(r.words.starts_with(&format!("`{key}`")), "{}", r.words);
            }
            let lost = refusal(&GrooveNumbers { seat: SeatSize { diameter: bad, ..shaft() }, ..numbers(GrooveForm::E) });
            if !(bad.is_finite() && bad > 0.0) {
                assert_eq!(lost.words, "the shaft's round face or its shoulder has no size");
            }
        }
    }

    /// The form's letters and keywords, as a design saves them.
    #[test]
    fn the_keywords_save_as_their_names() {
        let saved = |v: serde_json::Value| v.as_str().unwrap_or_default().to_string();
        assert_eq!(saved(serde_json::json!(GrooveForm::F)), "F");
        assert_eq!(saved(serde_json::json!(GrooveLoad::Fatigue)), "fatigue");
        assert_eq!(saved(serde_json::json!(GrooveStandard::Iso18388_2016)), "iso_18388_2016");
        assert_eq!(saved(serde_json::json!(GrooveDesignation::Din509)), "din_509");
        assert_eq!(saved(serde_json::json!(GrooveDesignation::Iso18388)), "iso_18388");
        assert_eq!(GrooveStandard::Iso18388_2016.name(), "ISO 18388:2016");
    }
}
