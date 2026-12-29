//! Saved cable routes: ordered anchors on parts, kept as the parts see them, with the bends
//! the cable may round past. The engine resolves them against the assembly's placements and
//! checks them along a motion; this crate holds only what a design saves.

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
pub use solidcraft_feature_route::shape::lengths_for_cut;
use solidcraft_feature_route::shape::{MAX_SEGMENTS, Rigid3, Shape, SpanShape, moved_shape};

use crate::Document;

/// One anchor of a saved cable route: a point on a part, in that part's own frame.
///
/// The anchor keeps the exact placement it sits on — the occurrence path, one instance of
/// each, so two placed copies of one subassembly never stand for each other — and the
/// component that path's leaf is expected to place. A part deleted, suppressed, reparented
/// or replaced leaves the anchor broken, named by its index, until it is re-attached; the
/// route is never silently shortened or re-bound to another copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteAnchor {
    /// The occurrence path the point sits on, root to leaf, one instance of each. Empty: a
    /// point of the root itself.
    pub occurrence: Vec<u64>,
    /// The component the path's leaf is expected to place. A relink or a replacement that
    /// changes it breaks the anchor rather than moving the point.
    pub component: u64,
    /// The point in that component's own frame, in mm.
    pub point: Vec3,
    /// The bend radius this anchor's corner allows, in mm. A saved rounded corner needs its
    /// own radius: a route's minimum bend radius is a check, not a corner rounding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Whether the cable may round past this corner at its radius, instead of passing
    /// through it. Only a corner between two anchors can be true; the ends never are.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub round: bool,
    /// The direction the cable must have at this anchor, travelling from the route's first
    /// anchor towards its last (a clip's or gland's axis), in the component's own frame: it
    /// turns with the part. Unit length. `None`: the cable takes whatever direction bends it
    /// least. Read only where the route holds lengths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Vec3>,
    /// Whether the cable slides through this anchor (a ring or guide), so length can move
    /// between the spans on either side, instead of being tied there. Only a corner between two
    /// spans can slide. Read only where the route holds lengths.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub slides: bool,
    /// A flat cable's face normal at this anchor, in the component's own frame: it turns with
    /// the part. Unit length. Read only on a route with a ribbon [`RouteSection`]
    /// (`format/pending/route-ribbon-section.rs`). `None`: the ribbon's face is held elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<Vec3>,
    /// The linked sources the anchor was made against: for every link that keeps a
    /// component the occurrence path places, the link's component and the source
    /// fingerprint as the document last read it. A link gone, a fingerprint changed, or a
    /// link that did not keep the path then and does now breaks the anchor — the part under
    /// the point has been re-sourced, and re-attaching it accepts the new source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<RouteSource>,
}

/// One linked source an anchor was made against. This guards a component frame, not a
/// particular face on one of its bodies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteSource {
    /// The component the link belongs to (the linked subassembly, not the parts inside it).
    pub link: u64,
    /// The source fingerprint the link last read (`DesignLink::file_sha256`).
    pub fingerprint: Option<String>,
    /// A configured link can change what it reads without changing the source file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration_identity: Option<u64>,
    /// A native file saved without its own linked bodies may read a changed dependency even
    /// when its authored file did not change. Pin the exact imported payload as well. The
    /// native import's digest is cached, and the payload does not move with the host's joints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub records_sha256: Option<String>,
    /// The linked source is a STEP file linked directly, whose payload the Import feature
    /// keeps as its text: the source file is the payload, so the fingerprint above pins both
    /// and no separate payload digest exists. False for every other source, whose exact
    /// payload `records_sha256` must pin.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub payload_is_file: bool,
}

impl RouteSource {
    /// The identity can be checked without relying on an unknown source or payload: the
    /// fingerprint plus the pinned payload, or — for a directly linked STEP file — the
    /// fingerprint alone, because the file is the payload.
    pub fn is_known(&self) -> bool {
        self.fingerprint.as_ref().is_some_and(|f| !f.is_empty()) && (self.records_sha256.is_some() || self.payload_is_file)
    }
}

/// A saved cable route: an ordered list of anchors on parts, with the bends the cable may
/// round past. `route.check` walks it along a motion and reports what the motion asks of it;
/// the viewport draws its centreline at the pose the world shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CableRoute {
    pub id: u64,
    pub name: String,
    pub anchors: Vec<RouteAnchor>,
    /// The cable's outside diameter, in mm. `None`: not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub od: Option<f64>,
    /// The minimum bend radius to check, in mm. It changes neither the route's corners nor
    /// the shape solved from its lengths. `None`: no saved target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_bend_radius: Option<f64>,
    /// The cable's length on each span, in mm, one a span in order: what a cable cut to length
    /// and tied at the anchors holds as the parts move (across a sliding anchor, only the sum
    /// of its two spans is held). `None`: the route is a path, not a cable of a set length, and
    /// no shape is solved for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lengths: Option<Vec<f64>>,
    /// The cable's cross-section when it is not round: a flat cable's width and thickness
    /// (`format/pending/route-ribbon-section.rs`). `None`: a round cable of [`Self::od`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<RouteSection>,
    /// The installation the user accepted (`route.accept`): the cable's solved shape where the
    /// parts were placed when it was accepted (`format/v86/route-accepted-shape.rs`), kept
    /// so a later solve follows the cable the user installed instead of starting cold — a fold
    /// with two mirror shapes comes up on whichever side the solver lands. `None`: none was
    /// accepted, or the route was edited past it (its anchors or lengths changed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted: Option<AcceptedInstallation>,
    /// The rounded-edge support the cable was installed against (`route.create`'s `guide`,
    /// the parameters `route.check` reads), kept so solving, accepting and the Cable body
    /// keep the cable around the corner as the parts move — pushed, never pulled. `None`:
    /// the cable is solved free of supports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support: Option<RouteSupport>,
}

impl CableRoute {
    /// Compare and fingerprint the same inputs without copying installed centrelines. Keep
    /// the field order and omissions of a route with no bend target for existing model caches.
    pub(crate) fn body_inputs(&self) -> impl PartialEq + Serialize + '_ {
        #[derive(PartialEq, Serialize)]
        struct Inputs<'a> {
            id: &'a u64,
            name: &'a str,
            anchors: &'a [RouteAnchor],
            #[serde(skip_serializing_if = "Option::is_none")]
            od: &'a Option<f64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            lengths: &'a Option<Vec<f64>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            section: &'a Option<RouteSection>,
            #[serde(skip_serializing_if = "Option::is_none")]
            accepted: &'a Option<AcceptedInstallation>,
            #[serde(skip_serializing_if = "Option::is_none")]
            support: &'a Option<RouteSupport>,
        }
        let Self { id, name, anchors, od, min_bend_radius: _, lengths, section, accepted, support } = self;
        Inputs { id, name, anchors, od, lengths, section, accepted, support }
    }
}

/// A saved route's rounded-edge support: the guide its cable was installed against. The
/// parameters are kept as the part they sit on sees them — the exact instance path, the
/// component it expects at the leaf, the point and directions in that component's own
/// frame, and the linked sources the support was made against — so a part deleted,
/// suppressed, reparented or replaced leaves the support broken and named, and the cable is
/// never silently bent by a stale corner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteSupport {
    pub occurrence: Vec<u64>,
    pub component: u64,
    /// The edge's point before rounding, in the occurrence's own frame.
    pub point: Vec3,
    /// Across the edge from the support towards the far side, in the occurrence's own frame.
    pub along: Vec3,
    /// Out of the support face, in the occurrence's own frame.
    pub normal: Vec3,
    /// The corner's rounding, in mm.
    pub radius: f64,
    pub sources: Vec<RouteSource>,
}

/// A cable's cross-section that is not round.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RouteSection {
    /// A flat cable (a ribbon, such as a flat flexible cable): `width` across its face and
    /// `thickness` through it, in mm. It bends over its face; a bend in its own plane
    /// (edgewise) is what `route.check` flags, and it twists between the anchors that hold its
    /// face ([`RouteAnchor::normal`]).
    Ribbon { width: f64, thickness: f64 },
}

/// The installation a route's user accepted, as it stood where it was accepted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "InstallationRecord")]
pub struct AcceptedInstallation {
    /// Each span's centreline, in world mm at the accepted pose: its length and its points,
    /// one a segment end.
    pub spans: Vec<AcceptedSpan>,
    /// Each anchor's world point at the accepted pose, in route order: the record of where the
    /// parts were placed when the user accepted the installation.
    pub anchors: Vec<Vec3>,
    /// Each anchor's world direction there, where it had one: the record of how the cable left
    /// and arrived.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub directions: Vec<Option<Vec3>>,
    /// The first anchor's part's world x and y axes at acceptance. Its origin is the first
    /// saved anchor. Older installations have no axes and keep their world-space seed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_axes: Option<[Vec3; 2]>,
}

#[derive(Deserialize)]
struct InstallationRecord {
    spans: Vec<AcceptedSpan>,
    anchors: Vec<Vec3>,
    #[serde(default)]
    directions: Vec<Option<Vec3>>,
    first_axes: Option<[Vec3; 2]>,
}

impl TryFrom<InstallationRecord> for AcceptedInstallation {
    type Error = &'static str;

    fn try_from(record: InstallationRecord) -> Result<Self, Self::Error> {
        let InstallationRecord { spans, anchors, directions, first_axes } = record;
        let saved = Self { spans, anchors, directions, first_axes };
        if first_axes.is_some() && saved.first_frame().is_none() {
            return Err("the cable installation needs a first anchor and two perpendicular unit axes");
        }
        Ok(saved)
    }
}

/// One span of an accepted installation's centreline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AcceptedSpan {
    /// The span's length, in mm.
    pub length_mm: f64,
    /// The span's points, one a segment end, in world mm at the accepted pose.
    pub points: Vec<Vec3>,
}

impl AcceptedInstallation {
    /// Bound the work before copying any stations. A solve can add one rounding segment
    /// and one extra endpoint per span to the route's segment budget.
    pub(crate) fn fits_seed_budget(&self) -> bool {
        let count = self.spans.len();
        count <= MAX_SEGMENTS && self.spans.iter().fold(0usize, |n, s| n.saturating_add(s.points.len())) <= MAX_SEGMENTS + 2 * count
    }

    pub(crate) fn first_frame(&self) -> Option<Rigid3> {
        let [x, y] = self.first_axes?;
        Rigid3::frame(*self.anchors.first()?, x, y)
    }

    /// The original world shape, including for measuring displacement from the installation.
    /// `None` for a broken centreline: the caller solves cold and says so. Consecutive
    /// points may coincide only on a zero-length span, where they must all coincide.
    pub fn seed(&self) -> Option<Shape> {
        if !self.fits_seed_budget() {
            return None;
        }
        let spans = self.spans.iter().map(|span| SpanShape::from_points(span.length_mm, span.points.clone())).collect::<Option<Vec<_>>>()?;
        Some(Shape { spans, energy: 0.0, iterations: 0, taut: false })
    }

    /// Carry the seed and its tangents with the first anchor's part before solving for
    /// relative movement. Keep the original points when either frame is unknown or unchanged.
    pub fn seed_at(&self, frame: Option<Rigid3>) -> Option<Shape> {
        let seed = self.seed()?;
        match (self.first_frame(), frame) {
            (Some(then), Some(now)) if then != now => Some(moved_shape(&seed, &then.inverse().then(&now))),
            _ => Some(seed),
        }
    }
}

impl Document {
    /// The linked sources an occurrence path is made against: for every link that keeps a
    /// component the path places — a linked component itself, or a part inside one — the
    /// link's component and the source fingerprint as this document last read it. An anchor
    /// made against these breaks when the document's set differs: a link gone, a source
    /// re-read, or a link that kept none of the path then and keeps some of it now.
    pub fn route_sources(&self, path: &[u64]) -> Vec<RouteSource> {
        let mut out: Vec<RouteSource> = Vec::new();
        for &occurrence in path {
            let Some(component) = self.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.component) else {
                continue; // A path that no longer resolves is the anchor's own break.
            };
            // The path may place the linked component itself, whose own link keeps it (its
            // tree lists only the parts inside it), or a part a link keeps.
            let link = if self.links.contains_key(&component) {
                component
            } else {
                let Some(link) = self.link_keeping_component(component) else { continue };
                link
            };
            if out.iter().any(|source| source.link == link) {
                continue;
            }
            let Some(source) = self.links.get(&link) else { continue };
            // The exact payload the link last read: the native import's records, or — for a
            // directly linked STEP file, which the Import feature keeps as its text — the
            // source file itself, which the fingerprint already pins.
            let (records_sha256, payload_is_file) = self.feature(source.feature).map_or((None, false), |feature| match &feature.kind {
                crate::FeatureKind::Import { records: Some(records), .. } => {
                    (solidcraft_kernel::records_digest(records).ok().map(|digest| digest.sha256.clone()), false)
                }
                crate::FeatureKind::Import { records: None, step, .. } if !step.is_empty() && source.step_names.is_some() => (None, true),
                _ => (None, false),
            });
            out.push(RouteSource {
                link,
                fingerprint: source.file_sha256.clone(),
                configuration: source.configuration,
                configuration_identity: source.configuration_identity,
                records_sha256,
                payload_is_file,
            });
        }
        out
    }

    /// Whether a Cable feature ([`crate::FeatureKind::CableBody`]) of this design follows a route
    /// that differs in `other` (changed, added or gone). A change to the bend check alone
    /// cannot move a part or change a cable body.
    pub fn cable_body_reads_changed_route(&self, other: &Document) -> bool {
        self.features.iter().chain(&other.features).any(|f| match f.kind {
            crate::FeatureKind::CableBody { route: id, .. } => {
                self.cable_routes.iter().find(|r| r.id == id).map(CableRoute::body_inputs)
                    != other.cable_routes.iter().find(|r| r.id == id).map(CableRoute::body_inputs)
            }
            _ => false,
        })
    }

    /// Whether `self` and `other` differ only in the saved cable routes and the shared id
    /// counter: a route-only edit, or a net-zero one (a route created and deleted again
    /// leaves the routes as they were and only the counter moved). Motion playback keeps
    /// its pre-study baseline across such an edit (with the edit carried in); any other
    /// difference still discards it.
    pub fn differs_only_in_routes(&self, other: &Document) -> bool {
        if self.cable_routes == other.cable_routes && self.next_id == other.next_id {
            return false; // Nothing differs: the pointer check in the caller covers this.
        }
        if self.cable_body_reads_changed_route(other) {
            return false; // A cable's body is built from the route: the model changes with it.
        }
        let mut normalized = other.clone();
        normalized.cable_routes.clone_from(&self.cable_routes);
        normalized.next_id = self.next_id;
        normalized == *self
    }
}
