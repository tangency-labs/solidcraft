//! Annotations as they are drawn, beside the records they show (CAx-IF recommended practice for
//! PMI 4.1, §8.2 to §9.3.1, a public document):
//! - each annotation is one `DRAUGHTING_CALLOUT` of `TESSELLATED_ANNOTATION_OCCURRENCE`s, one for
//!   each plane it has marks on, the symbol's or the text's first;
//! - an occurrence's marks are a `TESSELLATED_GEOMETRIC_SET` named by the kind of annotation and
//!   placed as a `REPOSITIONED_TESSELLATED_ITEM`: a `TESSELLATED_CURVE_SET` and a
//!   `COMPLEX_TRIANGULATED_SURFACE_SET` on coordinates whose third number is 0;
//! - the callout lies on an `ANNOTATION_PLANE`, whose x is the reading direction and whose normal
//!   points to the reader, and every plane is an item of the file's global `DRAUGHTING_MODEL`;
//! - a `DRAUGHTING_MODEL_ITEM_ASSOCIATION` links it to the datum feature, tolerance or dimension it
//!   shows, and one more to each shape aspect of the faces and edges it is about;
//! - what it says is written as text too, the `equivalent unicode string` of its
//!   `pmi validation property`.
//!
//! Tessellated coordinates are plain numbers, so a `TESSELLATED_SHAPE_REPRESENTATION` that holds the
//! sets gives them their unit. Edition 1 needs it as an entity of its own. The later editions may
//! make the draughting model one instead, but take this form too, so every edition writes the same.

use std::collections::BTreeMap;

use cad_geom::plane_geom::PlaneGeom;
use solidcore_record::{Plane, Vec2, Vec3};

use super::{Lines, PmiCallout, PmiItem, PmiMarks, PmiShown, invalid, r, real, refs, string};
use crate::Result;

/// What a record's drawing is linked to.
pub(super) struct Record {
    /// The datum feature, tolerance or dimension.
    pub record: u64,
    /// The shape aspects of the faces and edges it is on, where it isn't one itself.
    pub aspects: Vec<u64>,
}

/// The records written, each list in the order of its list in [`super::StepPmi`].
#[derive(Default)]
pub(super) struct Written {
    pub datums: Vec<Record>,
    pub tolerances: Vec<Record>,
    pub dimensions: Vec<Record>,
}

impl Written {
    fn shown(&self, shows: PmiShown) -> Option<&Record> {
        match shows {
            PmiShown::Datum(i) => self.datums.get(i),
            PmiShown::Tolerance(i) => self.tolerances.get(i),
            PmiShown::Dimension(i) => self.dimensions.get(i),
        }
    }
}

/// A coordinate of a drawing, to a millionth of a millimetre: enough for what is only looked at.
fn drawn(v: f64) -> String {
    // Adding 0 leaves no negative zero.
    real((v * 1e6).round() / 1e6 + 0.0)
}

/// The points of a set, each once, and their places counted from 1 as Part 21 lists count.
#[derive(Default)]
struct Points {
    place: BTreeMap<(String, String), usize>,
    text: Vec<String>,
}

impl Points {
    fn index(&mut self, p: Vec2) -> usize {
        let (x, y) = (drawn(p.x), drawn(p.y));
        let next = self.text.len() + 1;
        let index = *self.place.entry((x.clone(), y.clone())).or_insert(next);
        if index == next {
            self.text.push(format!("({x},{y},0.)"));
        }
        index
    }

    /// `points` as one strip of the list, counting those that fall together with the one before
    /// once; none when fewer than `least` are left.
    fn strip(&mut self, points: &[Vec2], least: usize) -> Option<String> {
        let mut strip: Vec<usize> = points.iter().map(|p| self.index(*p)).collect();
        strip.dedup();
        (strip.len() >= least).then(|| format!("({})", strip.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")))
    }

    fn write(self, out: &mut Lines) -> (u64, usize) {
        (out.add(&format!("COORDINATES_LIST('',{},({}))", self.text.len(), self.text.join(","))), self.text.len())
    }
}

fn placement(out: &mut Lines, plane: &Plane) -> Result<u64> {
    let normal = plane.normal();
    let sound = |v: Vec3| [v.x, v.y, v.z].iter().all(|c| c.is_finite());
    if ![plane.origin, plane.x, normal].into_iter().all(sound) {
        return Err(invalid("the plane of a drawn annotation has no place"));
    }
    let triple = |v: Vec3| format!("({},{},{})", real(v.x), real(v.y), real(v.z));
    let origin = out.add(&format!("CARTESIAN_POINT('',{})", triple(plane.origin)));
    let axis = out.add(&format!("DIRECTION('',{})", triple(normal)));
    let x = out.add(&format!("DIRECTION('',{})", triple(plane.x)));
    Ok(out.add(&format!("AXIS2_PLACEMENT_3D('',{},{},{})", r(origin), r(axis), r(x))))
}

/// The set of `marks`, named `kind`, and its placement.
fn set(out: &mut Lines, kind: &str, marks: &PmiMarks) -> Result<(u64, u64)> {
    let finite = |p: &Vec2| p.x.is_finite() && p.y.is_finite();
    if !(marks.lines.iter().flatten().all(finite) && marks.areas.iter().flatten().all(finite)) {
        return Err(invalid("a drawn annotation has a point that is no number"));
    }
    let kind = string(kind);
    let mut children = Vec::new();
    let mut points = Points::default();
    let strips: Vec<String> = marks.lines.iter().filter_map(|line| points.strip(line, 2)).collect();
    if !strips.is_empty() {
        let (coordinates, _) = points.write(out);
        children.push(out.add(&format!("TESSELLATED_CURVE_SET({kind},{},({}))", r(coordinates), strips.join(","))));
    }
    let mut points = Points::default();
    let triangles: Vec<String> = marks.areas.iter().filter_map(|t| points.strip(t, 3)).collect();
    if !triangles.is_empty() {
        let (coordinates, count) = points.write(out);
        let triangles = triangles.join(",");
        children.push(out.add(&format!("COMPLEX_TRIANGULATED_SURFACE_SET({kind},{},{count},((0.,0.,1.)),(),({triangles}),())", r(coordinates))));
    }
    if children.is_empty() {
        return Err(invalid("a drawn annotation has nothing to show"));
    }
    let place = placement(out, &marks.plane)?;
    let set = out.add(&format!(
        "(GEOMETRIC_REPRESENTATION_ITEM()REPOSITIONED_TESSELLATED_ITEM({})REPRESENTATION_ITEM({kind})TESSELLATED_GEOMETRIC_SET({})TESSELLATED_ITEM())",
        r(place),
        refs(&children)
    ));
    Ok((set, place))
}

/// The styles of the drawings: black lines of each width, black areas, and the planes' own.
struct Styles {
    colour: u64,
    font: u64,
    surface: u64,
    plane: u64,
    lines: BTreeMap<String, u64>,
}

impl Styles {
    fn new(out: &mut Lines) -> Styles {
        let colour = out.add("DRAUGHTING_PRE_DEFINED_COLOUR('black')");
        let fill = out.add(&format!("FILL_AREA_STYLE_COLOUR('',{})", r(colour)));
        let areas = out.add(&format!("FILL_AREA_STYLE('',({}))", r(fill)));
        let on_surface = out.add(&format!("SURFACE_STYLE_FILL_AREA({})", r(areas)));
        let side = out.add(&format!("SURFACE_SIDE_STYLE('',({}))", r(on_surface)));
        let surface = out.add(&format!("SURFACE_STYLE_USAGE(.BOTH.,{})", r(side)));
        let font = out.add("DRAUGHTING_PRE_DEFINED_CURVE_FONT('continuous')");
        let plane = out.add(&format!("PRESENTATION_STYLE_ASSIGNMENT(({}))", r(areas)));
        Styles { colour, font, surface, plane, lines: BTreeMap::new() }
    }

    /// The style of marks whose lines are `width` mm wide.
    fn of(&mut self, out: &mut Lines, width: f64) -> Result<u64> {
        if !(width.is_finite() && width > 0.0) {
            return Err(invalid(format!("{width} is not the width of a line")));
        }
        let (font, colour, surface) = (self.font, self.colour, self.surface);
        Ok(*self.lines.entry(real(width)).or_insert_with_key(|width| {
            let line = out.add(&format!("CURVE_STYLE('',{},POSITIVE_LENGTH_MEASURE({width}),{})", r(font), r(colour)));
            out.add(&format!("PRESENTATION_STYLE_ASSIGNMENT(({},{}))", r(line), r(surface)))
        }))
    }
}

/// Writes `callouts` and links each to its record of `written`, or to the shape aspect `on` makes
/// of the items of one that shows none.
pub(super) fn write(
    out: &mut Lines,
    callouts: &[PmiCallout],
    written: &Written,
    context: u64,
    on: impl Fn(&mut Lines, &[PmiItem]) -> Result<u64>,
) -> Result<()> {
    let mut styles = Styles::new(out);
    let (mut planes, mut sets) = (Vec::new(), Vec::new());
    // Each callout with its record and aspects: linked once the model they are linked through is there.
    let mut drawn = Vec::new();
    for c in callouts {
        let name = string(&c.name);
        let style = styles.of(out, c.width_mm)?;
        let mut occurrences = Vec::new();
        let mut place = None;
        for marks in &c.marks {
            let (set, at) = set(out, &c.kind, marks)?;
            place.get_or_insert(at);
            sets.push(set);
            occurrences.push(out.add(&format!("TESSELLATED_ANNOTATION_OCCURRENCE({name},({}),{})", r(style), r(set))));
        }
        let place = place.ok_or_else(|| invalid(format!("the drawing of `{}` has no marks", c.name)))?;
        let callout = out.add(&format!("DRAUGHTING_CALLOUT({name},{})", refs(&occurrences)));
        let plane = out.add(&format!("PLANE('',{})", r(place)));
        planes.push(out.add(&format!("ANNOTATION_PLANE({name},({}),{},({}))", r(styles.plane), r(plane), r(callout))));
        let links = match c.shows {
            Some(shows) => {
                let to = written.shown(shows).ok_or_else(|| invalid(format!("the drawing of `{}` shows a record that is not written", c.name)))?;
                (Some(to.record), to.aspects.clone())
            }
            None if c.items.is_empty() => (None, Vec::new()),
            None => (None, vec![on(out, &c.items)?]),
        };
        drawn.push((c, callout, links));
    }
    out.add(&format!("TESSELLATED_SHAPE_REPRESENTATION('',{},{})", refs(&sets), r(context)));
    let model = out.add(&format!("DRAUGHTING_MODEL('',{},{})", refs(&planes), r(context)));
    for (c, callout, (record, aspects)) in drawn {
        if let Some(record) = record {
            out.add(&format!(
                "DRAUGHTING_MODEL_ITEM_ASSOCIATION('PMI representation to presentation link','',{},{},{})",
                r(record),
                r(model),
                r(callout)
            ));
        }
        for aspect in aspects {
            out.add(&format!("DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',{},{},{})", r(aspect), r(model), r(callout)));
        }
        if !c.text.is_empty() {
            let item = out.add(&format!("CHARACTERIZED_ITEM_WITHIN_REPRESENTATION('','',{},{})", r(callout), r(model)));
            let property = out.add(&format!("PROPERTY_DEFINITION('pmi validation property','',{})", r(item)));
            let text = out.add(&format!("DESCRIPTIVE_REPRESENTATION_ITEM('equivalent unicode string',{})", string(&c.text)));
            let representation = out.add(&format!("REPRESENTATION('',({}),{})", r(text), r(context)));
            out.add(&format!("PROPERTY_DEFINITION_REPRESENTATION({},{})", r(property), r(representation)));
        }
    }
    Ok(())
}
