//! Persistent curve references for a generated Form: a parametric pipe along them, their
//! profile extruded or revolved, or several profiles lofted. The sculpted cage remains editable.
use super::{NamedEdge, SupportRef, pipe_network::Network};
use crate::{AxisRef, BodyName, DocError, Document, ModelBody, ModelState, Result, SketchId, SolvedSketch, kernel};
use cad_geom::cage_profile::{MAX_SOURCE_POINTS, Piece, Sampled, ends_meeting, out_of_reach};
use kernel::api::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_feature_forms::{
    Cage,
    pipe_network::{BuiltPipe, PathEdge, PipeSettings},
    profile_extrusion::ExtrudeSettings,
    profile_loft::{self, LoftSettings},
    profile_revolution::{RevolveSettings, TurnAxis},
};
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

/// How far, in mm, a chord between two samples of a profile lies from its curve at most.
const PROFILE_TOLERANCE: f64 = 0.001;
/// What the chords of a profile's curve are cut to. They come out as far from the curve as they
/// are allowed, and the cage is fitted through points on them: a quarter keeps it well within
/// [`PROFILE_TOLERANCE`].
const SAMPLE_TOLERANCE: f64 = PROFILE_TOLERANCE / 4.0;

fn invalid(message: impl Into<String>) -> DocError {
    DocError::Invalid(message.into())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PipeSource {
    Sketch { sketch: SketchId, curves: Vec<String> },
    Edges { body: BodyName, edges: Vec<NamedEdge> },
}
/// What a Form's source curves make when they are not the path of a round pipe. The source is
/// then one profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Generator {
    /// The closed profile extruded along the normal of its plane (Form Extrude).
    Extrude(ExtrudeSettings),
    /// The open or closed profile turned about an axis in its plane (Form Revolve).
    Revolve(Revolve),
    /// The closed profile lofted through further closed sections (Form Loft).
    Loft(Loft),
}
/// The sections a loft goes through after the Form's own source, and how.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loft {
    /// The second to the last section in loft order; the first is the Form's source. Each is
    /// one closed flat loop, referenced and followed as the source is.
    pub sections: Vec<PipeSource>,
    /// The rails, at most 8: each one open run of curves that touches every section, and that
    /// the loft follows between the sections. Referenced and followed as the sections are. A
    /// loft without rails saves none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rails: Vec<PipeSource>,
    pub settings: LoftSettings,
}
/// A turn of the profile and the axis it turns about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revolve {
    /// The axis as a solid Revolve has its own, in the frame of the Form author's component and
    /// found again on each evaluation. A profile drawn in a sketch plane takes an axis in that
    /// plane, and a positive angle turns it to the side the plane's normal points to, whichever
    /// way the axis points. A profile of CAD edges or 3D sketch curves has no such plane: it
    /// takes any axis but a line or an axis of its own sketch, and turns right-handed about it.
    pub axis: AxisRef,
    pub settings: RevolveSettings,
}
/// The model a generated Form reads its source in.
#[derive(Clone, Copy)]
pub struct SourceModel<'a> {
    /// The design, which a revolve's axis is found in.
    pub doc: &'a Document,
    /// The component the Form is authored in.
    pub component: u64,
    /// The model before the Form, in that component's frame.
    pub state: &'a ModelState,
    /// The values the features are evaluated with, which the origin of a stated axis is read
    /// with: the design's own when none are given.
    pub values: Option<&'a BTreeMap<String, crate::expr::Value>>,
    /// The same model before it was moved into that frame, each body in its own component's
    /// frame, where an edge of one placement of a component (`GeoRef::PlacedEdge`) is found and
    /// then placed by that placement: in `state` the body stands there already. `state` itself
    /// when it was not moved.
    pub unframed: &'a ModelState,
}
impl<'a> SourceModel<'a> {
    /// `state`, in the frame of `component`, moved there from `unframed`, read with the values
    /// of `doc`.
    pub fn new(doc: &'a Document, component: u64, state: &'a ModelState, unframed: &'a ModelState) -> Self {
        Self { doc, component, state, values: None, unframed }
    }
}
/// The words a tool has for the profile it reads.
struct ProfileWords {
    tool: &'static str,
    /// What it calls a profile.
    part: &'static str,
    /// What its profile is.
    one: &'static str,
}
const EXTRUDED: ProfileWords = ProfileWords { tool: "Form Extrude", part: "profile", one: "one closed loop" };
const REVOLVED: ProfileWords = ProfileWords { tool: "Form Revolve", part: "profile", one: "one chain of curves" };
const LOFTED: ProfileWords = ProfileWords { tool: "Form Loft", part: "section", one: "one closed loop" };
const RAILED: ProfileWords = ProfileWords { tool: "Form Loft", part: "rail", one: "one open curve" };
/// The source of a Form generated from sketch curves or CAD edges. Saved by hand (its
/// `Serialize`): a Form with a generator saves no pipe settings. Read through `PipeRecord`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "PipeRecord")]
pub struct Pipe {
    pub source: PipeSource,
    /// The pipe's diameter, density and overrides. A generator does not read them and saves
    /// none, so such a Form reads the defaults.
    pub settings: PipeSettings,
    /// Regenerate from the source until the user sculpts this cage. The path
    /// association and overrides remain available for an explicit regeneration.
    pub follow_path: bool,
    /// Absent for a pipe.
    pub generator: Option<Generator>,
}
/// A [`Pipe`] as a design has it: a pipe's record has its settings, and only one with a
/// generator may leave them out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PipeRecord {
    source: PipeSource,
    settings: Option<PipeSettings>,
    follow_path: bool,
    generator: Option<Generator>,
}
impl TryFrom<PipeRecord> for Pipe {
    type Error = &'static str;
    fn try_from(record: PipeRecord) -> std::result::Result<Self, Self::Error> {
        let PipeRecord { source, settings, follow_path, generator } = record;
        let settings = match settings {
            Some(settings) => settings,
            None if generator.is_some() => PipeSettings::default(),
            None => return Err("missing field `settings`"),
        };
        Ok(Self { source, settings, follow_path, generator })
    }
}
impl Serialize for Pipe {
    /// The source, the pipe settings unless a generator makes the cage, whether the cage follows
    /// the source, and the generator when there is one.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut out = serializer.serialize_struct("Pipe", 3)?;
        out.serialize_field("source", &self.source)?;
        match &self.generator {
            None => out.serialize_field("settings", &self.settings)?,
            Some(_) => out.skip_field("settings")?,
        }
        out.serialize_field("follow_path", &self.follow_path)?;
        match &self.generator {
            Some(generator) => out.serialize_field("generator", generator)?,
            None => out.skip_field("generator")?,
        }
        out.end()
    }
}
impl Pipe {
    pub fn validate(&self) -> Result<()> {
        self.source.validate()?;
        match &self.generator {
            Some(Generator::Extrude(settings)) => settings.validate().map_err(|e| invalid(e.to_string())),
            Some(Generator::Revolve(revolve)) => revolve.settings.validate().map_err(|e| invalid(e.to_string())),
            Some(Generator::Loft(loft)) => {
                profile_loft::check_sections(loft.sections.len() + 1).map_err(|e| invalid(e.to_string()))?;
                for section in &loft.sections {
                    section.validate()?;
                }
                profile_loft::check_rails(loft.rails.len()).map_err(|e| invalid(e.to_string()))?;
                for rail in &loft.rails {
                    rail.validate()?;
                }
                loft.settings.validate().map_err(|e| invalid(e.to_string()))
            }
            None => self.settings.validate().map_err(|e| invalid(e.to_string())),
        }
    }
    /// The Form's source and, for a loft, the further sections in loft order: every section of
    /// a loft, and the one source of any other Form.
    pub fn sections(&self) -> impl Iterator<Item = &PipeSource> {
        let sections = match &self.generator {
            Some(Generator::Loft(loft)) => loft.sections.as_slice(),
            _ => &[],
        };
        std::iter::once(&self.source).chain(sections)
    }
    /// The rails of a loft, in their order: none for any other Form.
    pub fn rails(&self) -> &[PipeSource] {
        match &self.generator {
            Some(Generator::Loft(loft)) => loft.rails.as_slice(),
            _ => &[],
        }
    }
    /// The curves the Form is made from: its source and, for a loft, the further sections in
    /// loft order ([`Self::sections`]) and then its rails ([`Self::rails`]).
    pub fn sources(&self) -> impl Iterator<Item = &PipeSource> {
        self.sections().chain(self.rails())
    }
    /// Whether both are made from the same sources in the same order ([`PipeSource::same`]):
    /// for a loft, every section and every rail.
    pub fn same_sources(&self, other: &Self) -> bool {
        let same = |a: &PipeSource, b: &PipeSource| a.same(b);
        self.sections().count() == other.sections().count()
            && self.sections().zip(other.sections()).all(|(a, b)| same(a, b))
            && self.rails().len() == other.rails().len()
            && self.rails().iter().zip(other.rails()).all(|(a, b)| same(a, b))
    }
    /// [`Self::sources`], to change.
    pub fn sources_mut(&mut self) -> impl Iterator<Item = &mut PipeSource> {
        let (sections, rails) = match &mut self.generator {
            Some(Generator::Loft(loft)) => (loft.sections.as_mut_slice(), loft.rails.as_mut_slice()),
            _ => (&mut [][..], &mut [][..]),
        };
        std::iter::once(&mut self.source).chain(sections).chain(rails)
    }
    pub fn rebuild(&self, model: &SourceModel<'_>) -> Result<BuiltPipe> {
        Ok(self.rebuild_about(model)?.0)
    }
    /// [`Self::rebuild`], and the line a revolve turned its profile about: a point of it and its
    /// direction in the frame of `model`.
    pub fn rebuild_about(&self, model: &SourceModel<'_>) -> Result<(BuiltPipe, Option<(Vec3, Vec3)>)> {
        self.validate()?;
        let state = model.state;
        match &self.generator {
            Some(Generator::Extrude(settings)) => {
                let (network, pieces, tolerance) = self.source.profile(state)?;
                let toward = self.source.plane_normal(state);
                let cage = settings.build(network.edges(), network.chains(), &pieces, tolerance, toward).map_err(|e| invalid(e.to_string()))?;
                Ok((BuiltPipe { cage, segments: Vec::new() }, None))
            }
            Some(Generator::Revolve(Revolve { axis, settings })) => {
                let (network, pieces, tolerance) = self.source.profile_as(state, &REVOLVED)?;
                let drawn = self.source.drawn_in(state);
                let (origin, direction) = crate::eval::form_revolve_axis(model, drawn, axis)?;
                let about = TurnAxis { origin, direction, toward: drawn.map(|sketch| sketch.plane.normal()) };
                let cage = settings.build(network.edges(), network.chains(), &pieces, tolerance, &about).map_err(|e| invalid(e.to_string()))?;
                Ok((BuiltPipe { cage, segments: Vec::new() }, Some((origin, direction))))
            }
            Some(Generator::Loft(loft)) => {
                // Each section is read as an extrusion reads its profile; the loft, not a sketch
                // plane, says which way round each one runs.
                let mut read = Vec::new();
                for (index, source) in self.sections().enumerate() {
                    let section = source.profile_as(state, &LOFTED).map_err(|e| invalid(format!("section {}: {e}", index + 1)))?;
                    read.push(section);
                }
                // A rail is read the same way, and is one open run of curves.
                let mut along = Vec::new();
                for (index, source) in loft.rails.iter().enumerate() {
                    let rail = source.profile_as(state, &RAILED).map_err(|e| invalid(format!("rail {}: {e}", index + 1)))?;
                    along.push(rail);
                }
                type Read = (Network, BTreeMap<String, Vec<Piece>>, f64);
                fn prepared((network, pieces, tolerance): &Read) -> profile_loft::Section<'_> {
                    profile_loft::Section { edges: network.edges(), chains: network.chains(), pieces, tolerance: *tolerance }
                }
                let sections: Vec<profile_loft::Section<'_>> = read.iter().map(prepared).collect();
                let rails: Vec<profile_loft::Section<'_>> = along.iter().map(prepared).collect();
                let cage = loft.settings.build_along(&sections, &rails).map_err(|e| invalid(e.to_string()))?;
                Ok((BuiltPipe { cage, segments: Vec::new() }, None))
            }
            None => Ok((self.source.network(state)?.build(&self.settings).map_err(|e| invalid(e.to_string()))?, None)),
        }
    }
    /// The axis a revolve turns the profile about.
    pub fn axis(&self) -> Option<&AxisRef> {
        match &self.generator {
            Some(Generator::Revolve(revolve)) => Some(&revolve.axis),
            _ => None,
        }
    }
    /// [`Self::axis`], to change.
    pub fn axis_mut(&mut self) -> Option<&mut AxisRef> {
        match &mut self.generator {
            Some(Generator::Revolve(revolve)) => Some(&mut revolve.axis),
            _ => None,
        }
    }
    /// Carries the picks the record has through `matrix`: those of its sources' edges, and of an
    /// edge or face a revolve turns about. Any other axis is given in the Form author's
    /// component, where it stays.
    pub fn transform_picks(&mut self, matrix: &crate::Mat) {
        for source in self.sources_mut() {
            source.transform_picks(matrix);
        }
        if let Some(axis @ AxisRef::Model { .. }) = self.axis_mut() {
            axis.transform_geometry(matrix);
        }
    }
    /// Whether a paste that copies the features `ids` (by their ids) and the bodies `bodies` (by
    /// the names the model shows) copies everything the record is rebuilt from: its sources
    /// ([`Self::sources`], every section and rail of a loft), and the sketch, construction axis or body a
    /// revolve's axis is on. A line stated in numbers, X, Y or Z and a line or axis of the
    /// profile's own sketch belong to the Form's component. An edge or face picked without a
    /// name is not known to be on a copy.
    pub fn inputs_copied(&self, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>) -> bool {
        let sources = self.sources().all(|source| match source {
            PipeSource::Sketch { sketch, .. } => ids.contains_key(&sketch.0),
            PipeSource::Edges { body, .. } => bodies.contains_key(body.as_ref()),
        });
        let axis = match self.axis() {
            Some(AxisRef::SketchLine { sketch: Some(owner), .. }) => ids.contains_key(owner),
            Some(AxisRef::Construction { feature }) => ids.contains_key(&feature.0),
            Some(AxisRef::Model { geo }) => model_axis_copied(geo, ids, bodies),
            Some(AxisRef::SketchLine { sketch: None, .. } | AxisRef::SketchAxis { .. } | AxisRef::World { .. } | AxisRef::Line { .. }) | None => true,
        };
        sources && axis
    }
    pub fn recompute(&self, cage: &Cage, model: &SourceModel<'_>) -> Result<Cage> {
        self.validate()?;
        if self.follow_path {
            Ok(self.rebuild(model)?.cage)
        } else {
            cage.validate().map_err(|e| invalid(e.to_string()))?;
            Ok(cage.clone())
        }
    }
}
/// Whether the edge, face, line or axis `geo` that a revolve turns about is on what a paste
/// copies, as [`Pipe::inputs_copied`] asks: an edge or face whose name the paste remaps, a body
/// or feature it copies. An origin datum, X, Y and Z belong to the Form's component; anything
/// else, and an edge or face picked without a name, is not known to be on a copy.
fn model_axis_copied(geo: &crate::construct::GeoRef, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>) -> bool {
    use crate::construct::GeoRef;
    match geo {
        GeoRef::Edge { name: Some(name), .. } | GeoRef::Face { name: Some(name), .. } => crate::remap_topology(name, ids, bodies) != *name,
        GeoRef::PlacedEdge { body, .. } => bodies.contains_key(body.as_ref()),
        GeoRef::Axis { feature } => ids.contains_key(&feature.0),
        GeoRef::SketchCurve { sketch, .. } => ids.contains_key(sketch),
        GeoRef::Datum { .. } | GeoRef::Origin | GeoRef::World { .. } => true,
        _ => false,
    }
}
impl PipeSource {
    /// Whether both name the same path, wherever the picks of its edges are.
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Edges { body: a, edges: m }, Self::Edges { body: b, edges: n }) => {
                a == b && m.iter().map(|e| &e.name).eq(n.iter().map(|e| &e.name))
            }
            _ => self == other,
        }
    }
    pub fn transform_picks(&mut self, matrix: &crate::Mat) {
        if let Self::Edges { edges, .. } = self {
            for edge in edges {
                edge.pick = crate::apply_point(matrix, edge.pick);
            }
        }
    }
    pub fn from_sketch(sketch: &SolvedSketch, curves: &[String]) -> Result<Self> {
        let curves = if curves.is_empty() {
            sketch
                .sketch
                .curves
                .iter()
                .filter(|c| !c.construction)
                .map(|c| c.id.clone())
                .chain(sketch.sketch.wires.iter().filter(|w| w.pts.len() > 1).map(|w| w.id.clone()))
                .collect()
        } else {
            curves.to_vec()
        };
        let source = Self::Sketch { sketch: sketch.feature.into(), curves };
        source.validate()?;
        Ok(source)
    }
    pub fn from_edges(body: &ModelBody, indices: &[usize]) -> Result<Self> {
        let SupportRef::Wire { body, edges } = SupportRef::wire(body, indices)? else {
            return Err(invalid("expected path edges"));
        };
        let source = Self::Edges { body, edges };
        source.validate()?;
        Ok(source)
    }
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Sketch { sketch, curves } => {
                if curves.len() > 128 {
                    return Err(invalid(
                        "a Form takes at most 128 sketch curves as its source: draw a run of short lines as one spline through its points",
                    ));
                }
                if sketch.0 == 0
                    || curves.is_empty()
                    || curves.iter().any(|id| id.is_empty() || id.len() > 1024 || id.contains('\0'))
                    || curves.iter().collect::<BTreeSet<_>>().len() != curves.len()
                {
                    return Err(invalid("a Form's sketch source needs 1..128 distinct bounded curve identities"));
                }
                Ok(())
            }
            Self::Edges { body, edges } => {
                if edges.len() > 128 {
                    return Err(invalid("select at most 128 edges as the source of a Form"));
                }
                SupportRef::Wire { body: body.clone(), edges: edges.clone() }.validate()
            }
        }
    }
    /// The normal of the source sketch's plane in `state`. CAD edges have no plane of their own.
    fn plane_normal(&self, state: &ModelState) -> Option<kernel::api::Vec3> {
        match self {
            Self::Sketch { sketch, .. } => state.sketches.iter().find(|s| s.feature == sketch.0).map(|solved| solved.plane.normal()),
            Self::Edges { .. } => None,
        }
    }
    /// The sketch in `state` whose plane every curve of the source is drawn in. CAD edges and
    /// the 3D curves of a sketch have no such plane.
    fn drawn_in<'a>(&self, state: &'a ModelState) -> Option<&'a SolvedSketch> {
        let Self::Sketch { sketch, curves } = self else { return None };
        let solved = state.sketch(sketch.0)?;
        curves.iter().all(|id| solved.sketch.curve_index(id).is_some()).then_some(solved)
    }
    /// `state` is already in the Form author's component frame. WireSpace and
    /// sketch plane placement are resolved by the standard state-frame adapter.
    pub fn network(&self, state: &ModelState) -> Result<Network> {
        self.validate()?;
        let mut source = Vec::new();
        let mut points_used = 0;
        match self {
            Self::Sketch { sketch, curves } => {
                let solved = state.sketches.iter().find(|s| s.feature == sketch.0).ok_or_else(|| invalid("the pipe source sketch is missing"))?;
                for id in curves {
                    let points = if let Some(ci) = solved.sketch.curve_index(id) {
                        solved.sketch.polyline(ci).into_iter().map(|p| solved.plane.to_world(p)).collect::<Vec<_>>()
                    } else if let Some(wi) = solved.sketch.wire_index(id) {
                        let wire = solved.sketch.wires.get(wi).ok_or_else(|| invalid("the pipe source wire is missing"))?;
                        if wire.pts.len() > 32_768 - points_used {
                            return Err(invalid("pipe path sampling budget exceeded"));
                        }
                        wire.pts.clone()
                    } else {
                        return Err(invalid(format!("pipe source curve `{id}` is missing")));
                    };
                    points_used += points.len();
                    if points_used > 32_768 {
                        return Err(invalid("pipe path sampling budget exceeded"));
                    }
                    source.push(PathEdge { key: format!("s{}:{id}", sketch.0), points });
                }
            }
            Self::Edges { body, edges } => {
                let body = state.body(body).ok_or_else(|| invalid("the pipe source body is missing"))?;
                let mut used = BTreeSet::new();
                for named in edges {
                    let hit = crate::naming::locate_edge(body, &named.name, named.pick).map_err(invalid)?;
                    if !used.insert(hit.edge) {
                        return Err(invalid("pipe path references resolve to the same edge"));
                    }
                    let curve = kernel::edge_geometry(&body.body, &[hit.edge])?
                        .into_iter()
                        .next()
                        .ok_or_else(|| invalid("the pipe edge has no exact curve"))?;
                    let points = curve.path_samples(0.001, 32_768 - points_used)?;
                    points_used += points.len();
                    source.push(PathEdge { key: named.name.clone(), points });
                }
            }
        }
        Network::new(source).map_err(|e| invalid(e.to_string()))
    }
    /// The source as the profile of a Form Extrude: its curves joined as [`Self::network`] joins
    /// them, the smooth pieces of each under its key, and how far the chords between their points
    /// lie from the curves at the most. A pipe's path is read from a sketch's display points; a
    /// profile is sampled from each curve's exact form, and it has a corner only where two pieces
    /// meet. A curve without an exact form here is refused by name. `state` is in the Form
    /// author's component frame.
    pub fn profile(&self, state: &ModelState) -> Result<(Network, BTreeMap<String, Vec<Piece>>, f64)> {
        self.profile_as(state, &EXTRUDED)
    }
    /// [`Self::profile`] in the words of the tool that reads it.
    fn profile_as(&self, state: &ModelState, words: &ProfileWords) -> Result<(Network, BTreeMap<String, Vec<Piece>>, f64)> {
        let ProfileWords { tool, part, one } = *words;
        self.validate()?;
        let mut read = Vec::<(String, Sampled)>::new();
        // The points the curves read so far leave of the most a source has.
        let mut room = MAX_SOURCE_POINTS;
        // Takes the curve `name` under its key, unless it is out of reach or has no length.
        let mut take = |room: &mut usize, key: String, name: &str, sampled: Option<Sampled>| {
            let sampled = sampled.filter(|sampled| sampled.points.len() <= *room).ok_or_else(|| too_fine(part))?;
            if out_of_reach(sampled.points.iter().copied()) {
                return Err(too_far(name, words));
            }
            if sampled.is_short() {
                return Err(invalid(format!("the {part}'s curve `{name}` has no length")));
            }
            *room -= sampled.points.len();
            read.push((key, sampled));
            Ok(())
        };
        match self {
            Self::Sketch { sketch, curves } => {
                let solved =
                    state.sketches.iter().find(|s| s.feature == sketch.0).ok_or_else(|| invalid(format!("the {part}'s sketch is missing")))?;
                for id in curves {
                    let key = format!("s{}:{id}", sketch.0);
                    let sampled = if let Some(ci) = solved.sketch.curve_index(id) {
                        let freeform = solved.sketch.curves.get(ci).is_some_and(|curve| curve.kind.is_freeform());
                        let segs = if freeform { solved.sketch.exact_segs(ci) } else { Some(solved.sketch.segs(ci)) };
                        let segs = segs.ok_or_else(|| {
                            invalid(format!(
                                "{tool} has no exact form of the {part}'s curve `{id}` to follow: \
                                 draw it as a spline through points, or as a control point spline of at most degree 9 without weights"
                            ))
                        })?;
                        if out_of_reach(segs.iter().flat_map(|seg| [seg.point_at(0.0), seg.point_at(1.0)]).map(|point| solved.plane.to_world(point)))
                        {
                            return Err(too_far(id, words));
                        }
                        Sampled::on_plane(&segs, &solved.plane, SAMPLE_TOLERANCE, room)
                    } else if let Some(wire) = solved.sketch.wire_index(id).and_then(|wi| solved.sketch.wires.get(wi)) {
                        match crate::eval::wire_path(wire)? {
                            Some(spans) => along(id, &spans, room, words)?,
                            // Two points are the line between them.
                            None if wire.pts.len() <= 2 => Some(Sampled { points: wire.pts.clone(), ..Sampled::default() }),
                            None => {
                                return Err(invalid(format!(
                                    "{tool} has no exact form of the 3D sketch curve `{id}`, which is known only as its points: \
                                     draw the {part}, or select the edges of a body"
                                )));
                            }
                        }
                    } else {
                        return Err(invalid(format!("the {part}'s curve `{id}` is missing from its sketch")));
                    };
                    take(&mut room, key, id, sampled)?;
                }
            }
            Self::Edges { body, edges } => {
                let body = state.body(body).ok_or_else(|| invalid(format!("the body of the {part}'s edges is missing")))?;
                let mut used = BTreeSet::new();
                for named in edges {
                    let hit = crate::naming::locate_edge(body, &named.name, named.pick).map_err(invalid)?;
                    if !used.insert(hit.edge) {
                        return Err(invalid(format!("two of the {part}'s edges resolve to the same edge of the body")));
                    }
                    let spans = kernel::edge_path(&body.body, hit.edge)
                        .map_err(|e| invalid(format!("{tool} has no exact curve of an edge of the {part} to follow: {e}")))?;
                    let sampled = along(&named.name, &spans, room, words)?;
                    take(&mut room, named.name.clone(), &named.name, sampled)?;
                }
            }
        }
        // A profile is one loop, or one chain: two ends of its curves meet in a point, and no more.
        let meeting = ends_meeting(read.iter().map(|(_, sampled)| sampled));
        if meeting > 2 {
            return Err(invalid(format!(
                "a {tool} {part} is {one}, and {meeting} ends of these curves meet in one point: select the curves of one outline"
            )));
        }
        let tolerance = read.iter().map(|(_, sampled)| sampled.tolerance).fold(0.0, f64::max);
        let mut source = Vec::new();
        let mut pieces = BTreeMap::new();
        for (key, sampled) in read {
            pieces.insert(key.clone(), sampled.pieces);
            source.push(PathEdge { key, points: sampled.points });
        }
        let network = Network::new(source).map_err(|e| invalid(format!("the {part}'s curves do not join into a path: {e}")))?;
        Ok((network, pieces, tolerance))
    }
    /// The source as rails of a Form Loft: one source for each separate run that its curves or
    /// edges join into, in the order in which the source names the first curve of each. A source
    /// of one run is itself. `state` is in the Form author's component frame.
    pub fn rail_runs(&self, state: &ModelState) -> Result<Vec<Self>> {
        let (network, _, _) = self.profile_as(state, &RAILED)?;
        if network.chains().len() < 2 {
            return Ok(vec![self.clone()]);
        }
        // Where the source names the curve or edge with a network key: a sketch curve's key is
        // `s<sketch>:<curve>`, an edge's its name.
        let keys: Vec<String> = match self {
            Self::Sketch { sketch, curves } => curves.iter().map(|id| format!("s{}:{id}", sketch.0)).collect(),
            Self::Edges { edges, .. } => edges.iter().map(|edge| edge.name.clone()).collect(),
        };
        let mut runs = Vec::new();
        for chain in network.chains() {
            let mut named: Vec<usize> = chain
                .edges
                .iter()
                .filter_map(|&(edge, _)| network.edges().get(edge))
                .filter_map(|edge| keys.iter().position(|key| *key == edge.key))
                .collect();
            named.sort_unstable();
            runs.push(named);
        }
        runs.sort();
        let of = |named: Vec<usize>| match self {
            Self::Sketch { sketch, curves } => {
                Self::Sketch { sketch: *sketch, curves: named.into_iter().filter_map(|at| curves.get(at).cloned()).collect() }
            }
            Self::Edges { body, edges } => {
                Self::Edges { body: body.clone(), edges: named.into_iter().filter_map(|at| edges.get(at).cloned()).collect() }
            }
        };
        let runs: Vec<Self> = runs.into_iter().map(of).collect();
        for run in &runs {
            run.validate()?;
        }
        Ok(runs)
    }
    pub(crate) fn remap_names(&mut self, features: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>) {
        if let Self::Edges { edges, .. } = self {
            for edge in edges {
                edge.name = crate::remap_topology(&edge.name, features, bodies);
            }
        }
    }
}
/// The curve `name` of `spans` sampled into at most `room` points, when its spans end in reach.
/// The tool of `words` reads it.
fn along(name: &str, spans: &[kernel::PathSeg], room: usize, words: &ProfileWords) -> Result<Option<Sampled>> {
    if out_of_reach(spans.iter().flat_map(|span| [span.start(), span.end()])) {
        return Err(too_far(name, words));
    }
    Ok(Sampled::along(spans, SAMPLE_TOLERANCE, room))
}
fn too_far(name: &str, words: &ProfileWords) -> DocError {
    let ProfileWords { tool, part, .. } = *words;
    invalid(format!("the {part}'s curve `{name}` lies further than 100000 mm from the origin, and {tool} takes curves within that"))
}
/// A profile that takes more points than a source has to stay within the tolerance.
fn too_fine(part: &str) -> DocError {
    invalid(format!("the {part} takes more than 32768 points to follow within 0.001 mm: use fewer or smaller curves"))
}
impl crate::walk::Walk for PipeSource {
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(crate::walk::RefItem<'a>)) {
        match self {
            Self::Sketch { sketch, .. } => f(crate::walk::Ref::Sketch(sketch)),
            Self::Edges { body, .. } => f(crate::walk::Ref::Body(body)),
        }
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::RefItemMut<'a>)) {
        match self {
            Self::Sketch { sketch, .. } => f(crate::walk::Ref::Sketch(sketch)),
            Self::Edges { body, .. } => f(crate::walk::Ref::Body(body)),
        }
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(crate::walk::GeoItem<'a>)) {
        if let Self::Edges { edges, .. } = self {
            for edge in edges {
                f(crate::walk::Geo::Pos(&edge.pick));
            }
        }
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::GeoItemMut<'a>)) {
        if let Self::Edges { edges, .. } = self {
            for edge in edges {
                f(crate::walk::Geo::Pos(&mut edge.pick));
            }
        }
    }
}
/// A pipe record has what its sources have, and what the axis of a revolve has as a solid
/// Revolve's axis has it: the expressions of a stated origin, what it names and its geometry.
impl crate::walk::Walk for Pipe {
    fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(crate::walk::ExprItem<'a>)) {
        if let Some(axis) = self.axis() {
            axis.walk_exprs(f);
        }
    }
    fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::ExprItemMut<'a>)) {
        if let Some(axis) = self.axis_mut() {
            axis.walk_exprs_mut(f);
        }
    }
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(crate::walk::RefItem<'a>)) {
        for source in self.sources() {
            source.walk_refs(f);
        }
        if let Some(axis) = self.axis() {
            axis.walk_refs(f);
        }
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::RefItemMut<'a>)) {
        self.source.walk_refs_mut(f);
        match &mut self.generator {
            Some(Generator::Revolve(revolve)) => revolve.axis.walk_refs_mut(f),
            Some(Generator::Loft(loft)) => loft.sections.iter_mut().chain(&mut loft.rails).for_each(|source| source.walk_refs_mut(f)),
            Some(Generator::Extrude(_)) | None => {}
        }
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(crate::walk::GeoItem<'a>)) {
        for source in self.sources() {
            source.walk_geometry(f);
        }
        if let Some(axis) = self.axis() {
            axis.walk_geometry(f);
        }
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::GeoItemMut<'a>)) {
        self.source.walk_geometry_mut(f);
        match &mut self.generator {
            Some(Generator::Revolve(revolve)) => revolve.axis.walk_geometry_mut(f),
            Some(Generator::Loft(loft)) => loft.sections.iter_mut().chain(&mut loft.rails).for_each(|source| source.walk_geometry_mut(f)),
            Some(Generator::Extrude(_)) | None => {}
        }
    }
}
