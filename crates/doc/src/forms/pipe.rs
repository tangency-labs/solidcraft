//! Persistent curve references for a generated Form: a parametric pipe along them, or their
//! profile extruded or revolved. The sculpted cage remains editable.
use super::{NamedEdge, SupportRef, pipe_network::Network};
use crate::{BodyName, DocError, ModelBody, ModelState, Result, SketchId, SolvedSketch, kernel};
use cad_geom::cage_profile::{MAX_SOURCE_POINTS, Piece, REACH, Sampled, ends_meeting, out_of_reach, stated_axis, straight_axis};
use kernel::api::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_feature_forms::{
    Cage,
    pipe_network::{BuiltPipe, PathEdge, PipeSettings},
    profile_extrusion::ExtrudeSettings,
    profile_revolution::RevolveSettings,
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
}
/// A turn of the profile and the axis it turns about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revolve {
    pub axis: RevolveAxis,
    pub settings: RevolveSettings,
}
/// The axis of a Form Revolve.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RevolveAxis {
    /// One straight sketch line or CAD edge, from its start toward its end. The turn follows it
    /// as it follows the profile.
    Curve(PipeSource),
    /// A stated line, saved in world coordinates as the picks of edges are.
    Line { origin: Vec3, direction: Vec3 },
}
/// The words a tool has for the profile it reads.
struct ProfileWords {
    tool: &'static str,
    /// What its profile is.
    one: &'static str,
}
const EXTRUDED: ProfileWords = ProfileWords { tool: "Form Extrude", one: "one closed loop" };
const REVOLVED: ProfileWords = ProfileWords { tool: "Form Revolve", one: "one chain of curves" };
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
            Some(Generator::Revolve(revolve)) => {
                revolve.axis.validate()?;
                revolve.settings.validate().map_err(|e| invalid(e.to_string()))
            }
            None => self.settings.validate().map_err(|e| invalid(e.to_string())),
        }
    }
    pub fn rebuild(&self, state: &ModelState) -> Result<BuiltPipe> {
        self.validate()?;
        match &self.generator {
            Some(Generator::Extrude(settings)) => {
                let (network, pieces, tolerance) = self.source.profile(state)?;
                let toward = self.source.plane_normal(state);
                let cage = settings.build(network.edges(), network.chains(), &pieces, tolerance, toward).map_err(|e| invalid(e.to_string()))?;
                Ok(BuiltPipe { cage, segments: Vec::new() })
            }
            Some(Generator::Revolve(Revolve { axis, settings })) => {
                let (origin, direction) = axis.line(state)?;
                let (network, pieces, tolerance) = self.source.profile_as(state, &REVOLVED)?;
                let cage =
                    settings.build(network.edges(), network.chains(), &pieces, tolerance, origin, direction).map_err(|e| invalid(e.to_string()))?;
                Ok(BuiltPipe { cage, segments: Vec::new() })
            }
            None => self.source.network(state)?.build(&self.settings).map_err(|e| invalid(e.to_string())),
        }
    }
    /// The Form's source and every further source its generator follows: a revolve's axis, when
    /// that is a sketch line or an edge.
    pub fn sources(&self) -> impl Iterator<Item = &PipeSource> {
        let axis = match &self.generator {
            Some(Generator::Revolve(Revolve { axis: RevolveAxis::Curve(axis), .. })) => Some(axis),
            _ => None,
        };
        std::iter::once(&self.source).chain(axis)
    }
    /// [`Self::sources`], to change.
    pub fn sources_mut(&mut self) -> impl Iterator<Item = &mut PipeSource> {
        let axis = match &mut self.generator {
            Some(Generator::Revolve(Revolve { axis: RevolveAxis::Curve(axis), .. })) => Some(axis),
            _ => None,
        };
        std::iter::once(&mut self.source).chain(axis)
    }
    /// Carries what the record has in coordinates through `matrix`: the picks of every source's
    /// edges and a stated axis.
    pub fn transform_picks(&mut self, matrix: &crate::Mat) {
        self.source.transform_picks(matrix);
        if let Some(Generator::Revolve(revolve)) = &mut self.generator {
            revolve.axis.transform_picks(matrix);
        }
    }
    pub(crate) fn remap_names(&mut self, features: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>) {
        for source in self.sources_mut() {
            source.remap_names(features, bodies);
        }
    }
    pub fn recompute(&self, cage: &Cage, state: &ModelState) -> Result<Cage> {
        self.validate()?;
        if self.follow_path {
            Ok(self.rebuild(state)?.cage)
        } else {
            cage.validate().map_err(|e| invalid(e.to_string()))?;
            Ok(cage.clone())
        }
    }
}
impl RevolveAxis {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Curve(source) => {
                source.validate()?;
                let one = match source {
                    PipeSource::Sketch { curves, .. } => curves.len() == 1,
                    PipeSource::Edges { edges, .. } => edges.len() == 1,
                };
                if one { Ok(()) } else { Err(invalid("a revolve axis is one sketch line or one straight edge")) }
            }
            Self::Line { origin, direction } => {
                let long = direction.len();
                let stated = origin.is_finite() && origin.len() <= REACH && direction.is_finite() && (1e-9..=1e9).contains(&long);
                if stated { Ok(()) } else { Err(invalid("a revolve axis needs a finite point and a direction")) }
            }
        }
    }
    /// A point of the axis and its unit direction in `state`, which is in the Form author's
    /// component frame.
    pub fn line(&self, state: &ModelState) -> Result<(Vec3, Vec3)> {
        self.validate()?;
        match self {
            Self::Curve(source) => {
                let network = source.network(state).map_err(|error| match error {
                    DocError::Invalid(message) => invalid(format!("the revolve axis: {message}")),
                    other => other,
                })?;
                let [edge] = network.edges() else {
                    return Err(invalid("a revolve axis is one sketch line or one straight edge"));
                };
                straight_axis(&edge.points).ok_or_else(|| invalid("the revolve axis must be a straight line or edge"))
            }
            Self::Line { origin, direction } => {
                stated_axis(*origin, *direction).ok_or_else(|| invalid("a revolve axis needs a finite point and a direction"))
            }
        }
    }
    /// Whether both name the same axis, wherever the pick of its edge is.
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Curve(a), Self::Curve(b)) => a.same(b),
            _ => self == other,
        }
    }
    pub fn transform_picks(&mut self, matrix: &crate::Mat) {
        match self {
            Self::Curve(source) => source.transform_picks(matrix),
            Self::Line { origin, direction } => {
                *origin = crate::apply_point(matrix, *origin);
                *direction = crate::apply_vector(matrix, *direction);
            }
        }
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
        let ProfileWords { tool, one } = *words;
        self.validate()?;
        let mut read = Vec::<(String, Sampled)>::new();
        // The points the curves read so far leave of the most a source has.
        let mut room = MAX_SOURCE_POINTS;
        // Takes the curve `name` under its key, unless it is out of reach or has no length.
        let mut take = |room: &mut usize, key: String, name: &str, sampled: Option<Sampled>| {
            let sampled = sampled.filter(|sampled| sampled.points.len() <= *room).ok_or_else(too_fine)?;
            if out_of_reach(sampled.points.iter().copied()) {
                return Err(too_far(name, tool));
            }
            if sampled.is_short() {
                return Err(invalid(format!("the profile's curve `{name}` has no length")));
            }
            *room -= sampled.points.len();
            read.push((key, sampled));
            Ok(())
        };
        match self {
            Self::Sketch { sketch, curves } => {
                let solved = state.sketches.iter().find(|s| s.feature == sketch.0).ok_or_else(|| invalid("the profile's sketch is missing"))?;
                for id in curves {
                    let key = format!("s{}:{id}", sketch.0);
                    let sampled = if let Some(ci) = solved.sketch.curve_index(id) {
                        let freeform = solved.sketch.curves.get(ci).is_some_and(|curve| curve.kind.is_freeform());
                        let segs = if freeform { solved.sketch.exact_segs(ci) } else { Some(solved.sketch.segs(ci)) };
                        let segs = segs.ok_or_else(|| {
                            invalid(format!(
                                "{tool} has no exact form of the profile's curve `{id}` to follow: \
                                 draw it as a spline through points, or as a control point spline of at most degree 9 without weights"
                            ))
                        })?;
                        if out_of_reach(segs.iter().flat_map(|seg| [seg.point_at(0.0), seg.point_at(1.0)]).map(|point| solved.plane.to_world(point)))
                        {
                            return Err(too_far(id, tool));
                        }
                        Sampled::on_plane(&segs, &solved.plane, SAMPLE_TOLERANCE, room)
                    } else if let Some(wire) = solved.sketch.wire_index(id).and_then(|wi| solved.sketch.wires.get(wi)) {
                        match crate::eval::wire_path(wire)? {
                            Some(spans) => along(id, &spans, room, tool)?,
                            // Two points are the line between them.
                            None if wire.pts.len() <= 2 => Some(Sampled { points: wire.pts.clone(), ..Sampled::default() }),
                            None => {
                                return Err(invalid(format!(
                                    "{tool} has no exact form of the 3D sketch curve `{id}`, which is known only as its points: \
                                     draw the profile, or select the edges of a body"
                                )));
                            }
                        }
                    } else {
                        return Err(invalid(format!("the profile's curve `{id}` is missing from its sketch")));
                    };
                    take(&mut room, key, id, sampled)?;
                }
            }
            Self::Edges { body, edges } => {
                let body = state.body(body).ok_or_else(|| invalid("the body of the profile's edges is missing"))?;
                let mut used = BTreeSet::new();
                for named in edges {
                    let hit = crate::naming::locate_edge(body, &named.name, named.pick).map_err(invalid)?;
                    if !used.insert(hit.edge) {
                        return Err(invalid("two of the profile's edges resolve to the same edge of the body"));
                    }
                    let spans = kernel::edge_path(&body.body, hit.edge)
                        .map_err(|e| invalid(format!("{tool} has no exact curve of an edge of the profile to follow: {e}")))?;
                    let sampled = along(&named.name, &spans, room, tool)?;
                    take(&mut room, named.name.clone(), &named.name, sampled)?;
                }
            }
        }
        // A profile is one loop, or one chain: two ends of its curves meet in a point, and no more.
        let meeting = ends_meeting(read.iter().map(|(_, sampled)| sampled));
        if meeting > 2 {
            return Err(invalid(format!(
                "a {tool} profile is {one}, and {meeting} ends of these curves meet in one point: select the curves of one outline"
            )));
        }
        let tolerance = read.iter().map(|(_, sampled)| sampled.tolerance).fold(0.0, f64::max);
        let mut source = Vec::new();
        let mut pieces = BTreeMap::new();
        for (key, sampled) in read {
            pieces.insert(key.clone(), sampled.pieces);
            source.push(PathEdge { key, points: sampled.points });
        }
        let network = Network::new(source).map_err(|e| invalid(format!("the profile's curves do not join into a path: {e}")))?;
        Ok((network, pieces, tolerance))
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
/// `tool` reads it.
fn along(name: &str, spans: &[kernel::PathSeg], room: usize, tool: &str) -> Result<Option<Sampled>> {
    if out_of_reach(spans.iter().flat_map(|span| [span.start(), span.end()])) {
        return Err(too_far(name, tool));
    }
    Ok(Sampled::along(spans, SAMPLE_TOLERANCE, room))
}
fn too_far(name: &str, tool: &str) -> DocError {
    invalid(format!("the profile's curve `{name}` lies further than 100000 mm from the origin, and {tool} takes curves within that"))
}
/// A profile that takes more points than a source has to stay within the tolerance.
fn too_fine() -> DocError {
    invalid("the profile takes more than 32768 points to follow within 0.001 mm: use fewer or smaller curves")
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
/// A pipe record names what every one of its sources names, and has their coordinates and those
/// of a stated axis.
impl crate::walk::Walk for Pipe {
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(crate::walk::RefItem<'a>)) {
        for source in self.sources() {
            source.walk_refs(f);
        }
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::RefItemMut<'a>)) {
        for source in self.sources_mut() {
            source.walk_refs_mut(f);
        }
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(crate::walk::GeoItem<'a>)) {
        for source in self.sources() {
            source.walk_geometry(f);
        }
        if let Some(Generator::Revolve(Revolve { axis: RevolveAxis::Line { origin, direction }, .. })) = &self.generator {
            f(crate::walk::Geo::Pos(origin));
            f(crate::walk::Geo::Dir(direction));
        }
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::GeoItemMut<'a>)) {
        self.source.walk_geometry_mut(f);
        match &mut self.generator {
            Some(Generator::Revolve(Revolve { axis: RevolveAxis::Curve(axis), .. })) => axis.walk_geometry_mut(f),
            Some(Generator::Revolve(Revolve { axis: RevolveAxis::Line { origin, direction }, .. })) => {
                f(crate::walk::Geo::Pos(origin));
                f(crate::walk::Geo::Dir(direction));
            }
            Some(Generator::Extrude(_)) | None => {}
        }
    }
}
