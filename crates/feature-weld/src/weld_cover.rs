//! A weld against what a document covers (#24180 W72): point by point whether it fits, is outside, or
//! cannot be told. Only what the user typed from the document is compared; no range is derived, and
//! nothing says a procedure is qualified.
use crate::symbol_drawing::MIN_DIMENSION_MM;
use crate::weld::WeldSettings;
use crate::weld_build::part_size::{at_joint, has_no_wall_behind, outside_diameter, whole};
use crate::weld_procedure::{Cover, Limits};
use solidcraft_kernel::Body;

/// How a weld stands to one point of a [`Cover`], the worst last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// The document covers it.
    Fits,
    /// The document or the weld does not say, or only a person can tell.
    NotChecked,
    /// The document does not cover it.
    Outside,
}

/// A part a weld joins, as far as it is known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    /// Its body's name.
    pub name: String,
    /// The material the user gave it.
    pub material: Option<String>,
    /// Its thickness where the weld joins it, a pipe's wall, mm; `None` where that is not known for
    /// certain.
    pub thickness_mm: Option<f64>,
    /// A pipe's outside diameter, mm; `None` for any other part.
    pub outside_diameter_mm: Option<f64>,
    /// Whether it is known to be no pipe and no hollow section, whose smaller side ISO 9606-1 counts as a diameter
    /// (Table 7, a).
    pub plate: bool,
}

impl Part {
    /// The part `body`: its thickness only where it has the same one everywhere. Where a weld joins it is
    /// read with [`Part::at_joint`].
    pub fn of(name: &str, body: &Body, material: Option<&str>) -> Self {
        let (thickness_mm, outside_diameter_mm) = (whole(body), outside_diameter(body));
        let plate = outside_diameter_mm.is_none() && has_no_wall_behind(body);
        Self { name: name.to_owned(), material: material.map(str::to_owned), thickness_mm, outside_diameter_mm, plate }
    }

    /// The part, `body`, with its thickness where `weld` joins it: at the weld's picks on it, or, of a
    /// part only the bead touches, nearest the picks on the others. `None` where it cannot be read there
    /// for certain.
    pub fn at_joint(self, body: &Body, weld: &WeldSettings) -> Self {
        let on = |own: bool| -> Vec<[f64; 3]> {
            let picks = weld.picks.values().flatten().filter(|pick| !own || pick.body.as_ref() == Some(&self.name));
            picks.filter_map(|pick| pick.face.or(pick.edge).or(pick.point)).collect()
        };
        let mut points = on(true);
        if points.is_empty() {
            points = on(false);
        }
        let thickness_mm = at_joint(body, &points, self.thickness_mm);
        Self { thickness_mm, ..self }
    }
}

/// One point compared.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    /// The field of [`Cover`] it is about, or another of the document's.
    pub on: &'static str,
    /// How the weld stands to it.
    pub fit: Fit,
    /// What the weld has there: `135`, `Base: 8 mm`; a part's name alone where that is not known.
    pub found: Vec<String>,
    /// The size, mm, that each text of `found` ends in, in their order; empty where the point is about no size.
    pub sizes: Vec<Option<f64>>,
}

impl Point {
    /// Its sizes, which [`Cover::compare`] writes in mm, in `unit`, `mm_per_unit` long: to a thousandth of a
    /// millimetre or finer.
    pub fn in_unit(mut self, unit: &str, mm_per_unit: f64) -> Self {
        if unit == "mm" {
            return self;
        }
        let places = 3 + [5.0, 50.0, 500.0].iter().filter(|longer| mm_per_unit > **longer).count();
        for (text, mm) in self.found.iter_mut().zip(&self.sizes) {
            // (after the last colon: a part's own name may hold one)
            if let (Some(mm), Some((name, _))) = (mm, text.rsplit_once(": ")) {
                let size = format!("{:.places$}", mm / mm_per_unit);
                *text = format!("{name}: {} {unit}", size.trim_end_matches('0').trim_end_matches('.'));
            }
        }
        self
    }
}

/// How a weld stands to a whole document: as at its worst point.
pub fn worst(points: &[Point]) -> Fit {
    points.iter().map(|point| point.fit).max().unwrap_or(Fit::NotChecked)
}

/// Where ISO 15609-1:2019 asks a procedure for the point `on`. None for the weld type: 4.4.2 asks for a
/// sketch of the joint or a reference to one, which no command compares.
pub fn clause(on: &str) -> Option<&'static str> {
    Some(match on {
        "processes" => "ISO 15609-1:2019 4.4.1",
        "positions" => "ISO 15609-1:2019 4.4.3",
        "materials" => "ISO 15609-1:2019 4.3.1",
        "thickness_mm" | "outside_diameter_mm" => "ISO 15609-1:2019 4.3.2",
        _ => return None,
    })
}

/// The point `on` from what the weld has there, where the document says something of it (`said`).
fn point(on: &'static str, said: bool, found: Vec<(String, Fit)>) -> Point {
    let fit = found.iter().map(|(_, fit)| *fit).max().filter(|_| said).unwrap_or(Fit::NotChecked);
    Point { on, fit, found: found.into_iter().map(|(text, _)| text).collect(), sizes: Vec::new() }
}

/// Whether `list` has `is`.
fn in_list(list: &[String], is: &str) -> Fit {
    if list.iter().any(|own| own == is) { Fit::Fits } else { Fit::Outside }
}

/// The number of an ISO 4063 process without its variant: `135` of `135-D`.
fn number(process: &str) -> &str {
    process.split_once('-').map_or(process, |(number, _)| number)
}

/// How `process` stands to the `covered` ones: each process of a weld in several by itself. The same
/// number with another variant, a group's number (`13` of `135`) and one of several a document names
/// together are for a person to tell.
fn process_fit(covered: &[String], process: &str) -> Fit {
    if in_list(covered, process) == Fit::Fits {
        return Fit::Fits;
    }
    let near = |a: &str, b: &str| number(a).starts_with(number(b)) || number(b).starts_with(number(a));
    let one = |one: &str| match in_list(covered, one) {
        Fit::Outside if covered.iter().flat_map(|own| own.split('+')).any(|own| near(own, one)) => Fit::NotChecked,
        fit => fit,
    };
    process.split('+').map(one).max().unwrap_or(Fit::NotChecked)
}

impl Limits {
    /// Whether `size` lies in the range, its ends included.
    fn holds(self, size: f64) -> bool {
        self.min.is_none_or(|min| size >= min - MIN_DIMENSION_MM) && self.max.is_none_or(|max| size <= max + MIN_DIMENSION_MM)
    }
}

/// The size of a part against `range`, with its text: to the millionth of a millimetre a weld's sizes
/// are kept to.
fn sized(name: &str, size: Option<f64>, range: Option<Limits>) -> (String, Fit) {
    let Some(size) = size else { return (name.to_owned(), Fit::NotChecked) };
    let fit = match range {
        Some(range) if range.holds(size) => Fit::Fits,
        Some(_) => Fit::Outside,
        None => Fit::NotChecked,
    };
    (format!("{name}: {} mm", (size * 1e6).round() / 1e6), fit)
}

impl Cover {
    /// `weld`, which joins `parts`, against this cover, point by point. A material that is not listed
    /// by its name is not outside: it may be of the group the document covers (ISO 15609-1:2019 4.3.1).
    pub fn compare(&self, weld: &WeldSettings, parts: &[Part]) -> Vec<Point> {
        let process = weld.process.iter().map(|own| (own.clone(), process_fit(&self.processes, own))).collect();
        let position = weld.position.iter().map(|own| (own.clone(), in_list(&self.positions, own))).collect();
        let other = weld.other_side.as_ref().filter(|_| weld.both_sides).map(|other| &other.weld_type).filter(|other| **other != weld.weld_type);
        let kinds = std::iter::once(&weld.weld_type).chain(other).map(|kind| (kind.clone(), in_list(&self.weld_kinds, kind))).collect();
        let material = |part: &Part| match &part.material {
            Some(own) if self.materials.iter().any(|listed| listed.eq_ignore_ascii_case(own)) => (format!("{}: {own}", part.name), Fit::Fits),
            Some(own) => (format!("{}: {own}", part.name), Fit::NotChecked),
            None => (part.name.clone(), Fit::NotChecked),
        };
        let sizes = parts.iter().map(|p| p.thickness_mm).collect();
        let thickness = parts.iter().map(|p| sized(&p.name, p.thickness_mm, self.thickness_mm)).collect();
        let mut points = vec![
            point("processes", !self.processes.is_empty(), process),
            point("weld_kinds", !self.weld_kinds.is_empty(), kinds),
            point("positions", !self.positions.is_empty(), position),
            point("materials", !self.materials.is_empty(), parts.iter().map(material).collect()),
            Point { sizes, ..point("thickness_mm", self.thickness_mm.is_some(), thickness) },
        ];
        // the range is one of pipes (4.3.2): nothing to tell where none is given and no part is a pipe
        let pipes = parts.iter().filter(|p| p.outside_diameter_mm.is_some() || p.thickness_mm.is_none());
        let sizes = pipes.clone().map(|p| p.outside_diameter_mm).collect();
        let pipes: Vec<_> = pipes.map(|p| sized(&p.name, p.outside_diameter_mm, self.outside_diameter_mm)).collect();
        if self.outside_diameter_mm.is_some() || parts.iter().any(|p| p.outside_diameter_mm.is_some()) {
            points.push(Point { sizes, ..point("outside_diameter_mm", self.outside_diameter_mm.is_some(), pipes) });
        }
        points
    }
}

#[cfg(test)]
#[path = "weld_cover_tests.rs"]
mod tests;
