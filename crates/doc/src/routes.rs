//! Saved cable routes: ordered anchors on parts, kept as the parts see them, with the bends
//! the cable may round past. The engine resolves them against the assembly's placements and
//! checks them along a motion; this crate holds only what a design saves.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::harness_drc::point_distance;
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_feature_route::bundle::{BundleLay, ConductorSpec, CoveringKind, CoveringSpec, SheathSpec, bundle_sizing};
use solidcraft_feature_route::netlist::{
    ConnectorMate, ConnectorMeta, ContactPlating, HarnessMetadata, HarnessNetlist, LogicalCable, LogicalConnector, LogicalWire, NetConnection,
    SegmentEdge, WireAssignment, assign_wires_to_segments,
};
use solidcraft_feature_route::wire_table::{InsulationType, WireGauge};
use solidcraft_feature_route::wireviz::MAX_PINS;

use crate::Document;
use crate::ports::AnchorOn;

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
    /// The port or clip the anchor sits on (`format/pending/ports-and-clips.rs`), whose part and
    /// point it has wherever that is moved ([`Document::anchor_now`]). The fields above are then
    /// where it was when the anchor was made. `None`: a point of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<crate::ports::AnchorOn>,
    /// The bend radius this anchor's corner allows, in mm. `None`: the route's own, or none.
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

/// Where a branch route starts on its parent route (`format/pending/route-branches.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RouteBranch {
    /// The parent route's id ([`CableRoute::id`]).
    pub route: u64,
    /// The anchor index on the parent route where this branch starts (0 first, in the parent's
    /// effective anchor list).
    pub anchor: usize,
}

/// How a route's inherited start anchor resolves from [`CableRoute::from`].
#[derive(Clone, Debug, PartialEq)]
pub enum BranchStart {
    /// Standalone route (no parent).
    None,
    /// Resolved to the parent's anchor, with corner/span flags cleared so it acts as the
    /// branch's start end.
    Anchor(RouteAnchor),
    /// The parent route is missing, forms a cycle, or has no anchor at the requested index.
    Broken,
}

/// A saved cable route: an ordered list of anchors on parts, with the bends the cable may
/// round past. `route.check` walks it along a motion and reports what the motion asks of it;
/// the viewport draws its centreline at the pose the world shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CableRoute {
    pub id: u64,
    pub name: String,
    pub anchors: Vec<RouteAnchor>,
    /// The parent route and anchor this branch starts from (`format/pending/route-branches.rs`).
    /// `None`: a standalone route (or trunk). When `Some`, anchor 0 of this route follows that
    /// parent anchor whenever the parent or assembly moves, and `anchors` lists the branch's own
    /// anchors after the split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<RouteBranch>,
    /// The cable's outside diameter, in mm. `None`: not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub od: Option<f64>,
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
    /// Explicit conductors carried by this route (`format/pending/harness-bundles.rs`). Empty on
    /// single-tube routes or routes whose conductors come from [`Document::route_netlist`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wires: Vec<RouteWire>,
    /// How a multi-conductor bundle's strands run along the route (`parallel`, `twisted`,
    /// `braided`, or `auto`). Omitted when not set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lay: Option<RouteLay>,
    /// Optional peelable outer sheath/sleeving covering the bundle (`format/pending/harness-bundles.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheath: Option<RouteSheath>,
    /// Whether this route crosses a moving/flexing joint (triggers strain-relief & dynamic bend
    /// checks). Omitted when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_dynamic: bool,
    /// Optional explicit minimum bend-radius factor in bundle outer diameters (e.g. `5.0` for
    /// heavy-gauge power or `3.0` for tight static harnesses). Defaults to `6.0` when `is_dynamic`,
    /// else `4.0`. Omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_bend_factor: Option<f64>,
    /// How a round route without fixed lengths lays its centreline (`straight` or `spline`,
    /// `format/pending/harness-bundles.rs`). Omitted when unset (auto: smooth C¹ tangent spline on
    /// harness routes with ports, clips, conductors or a sheath that do not round corners
    /// explicitly; straight+fillets otherwise).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<RouteCurve>,
}

/// How a round route without fixed lengths lays its centreline between anchors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteCurve {
    /// Straight spans between anchors with circular-arc fillets at rounded corners.
    Straight,
    /// Smooth C¹ cubic Hermite / Bézier spline honouring port exit directions, straight stubs,
    /// clip axes, and G1 branch tangents.
    Spline,
}

/// One route of the tree a smooth cable is laid from ([`Document::route_spline_reads`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SplineRead {
    route: CableRoute,
    /// Its anchors as they read now; none where the split it branches from is gone.
    anchors: Vec<RouteAnchor>,
    /// For each anchor on a port or clip, the straight length there and a port's exit.
    held: Vec<Option<(Option<f64>, Option<Vec3>)>>,
}

impl SplineRead {
    /// The occurrences its anchors sit on.
    pub(crate) fn occurrences(self) -> impl Iterator<Item = Vec<u64>> {
        self.anchors.into_iter().map(|a| a.occurrence).filter(|path| !path.is_empty())
    }
}

/// One conductor explicitly carried by a [`CableRoute`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteWire {
    /// Wire identifier (e.g. `"W1:1"`).
    pub id: String,
    /// Conductor gauge (e.g. `"20 AWG"`, `"0.5 mm2"`).
    pub gauge: String,
    /// Optional insulation class (e.g. `"silicone"`, `"ptfe"`, `"pvc"`, `"txl"`, `"cat6a"`, `"coax"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insulation: Option<String>,
    /// IEC 60757 color code (e.g. `"RD"`, `"BK"`, `"YE"`, `"GN"`).
    #[serde(default = "default_wire_color")]
    pub color: String,
    /// Optional explicit jacket outer diameter, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub od_mm: Option<f64>,
    /// Whether this conductor has its own shield.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shielded: bool,
    /// Optional 1-based pin index at the route's start port (for pin fan-out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_pin: Option<u32>,
    /// Optional 1-based pin index at the route's end port (for pin fan-out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_pin: Option<u32>,
}

fn default_wire_color() -> String {
    "BK".to_string()
}

impl RouteWire {
    /// Convert to [`ConductorSpec`] for bundle sizing and geometry layout.
    pub fn to_conductor_spec(&self) -> ConductorSpec {
        let gauge = WireGauge::parse(&self.gauge).unwrap_or_default();
        let insulation = self.insulation.as_deref().map(InsulationType::infer_from_description).unwrap_or(InsulationType::Silicone);
        ConductorSpec { wire_id: self.id.clone(), gauge, insulation, od_override_mm: self.od_mm, shielded: self.shielded, color: self.color.clone() }
    }
}

/// How conductors run along a multi-conductor bundle.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RouteLay {
    /// Infer lay from cable names and conductor count.
    Auto,
    /// Conductors stay side by side.
    Parallel,
    /// Helical twist; `pitch_mm` defaults to 26 mm (pair) / 64 mm (bundle).
    Twisted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pitch_mm: Option<f64>,
    },
    /// Woven braid; `pitch_mm` defaults to 54 mm.
    Braided {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pitch_mm: Option<f64>,
    },
}

impl RouteLay {
    pub fn to_bundle_lay(self) -> BundleLay {
        match self {
            RouteLay::Auto => BundleLay::Auto,
            RouteLay::Parallel => BundleLay::Parallel,
            RouteLay::Twisted { pitch_mm } => BundleLay::Twisted { pitch_mm },
            RouteLay::Braided { pitch_mm } => BundleLay::Braided { pitch_mm },
        }
    }
}

/// Outer covering/sleeving kind for a bundle sheath.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SheathKind {
    #[default]
    PetBraid,
    CorrugatedLoom,
    Heatshrink,
    Tape,
    PvcSleeve,
    Custom,
}

impl SheathKind {
    pub fn to_covering_kind(self) -> CoveringKind {
        match self {
            SheathKind::PetBraid => CoveringKind::PetBraid,
            SheathKind::CorrugatedLoom => CoveringKind::CorrugatedLoom,
            SheathKind::Heatshrink => CoveringKind::Heatshrink,
            SheathKind::Tape => CoveringKind::Tape,
            SheathKind::PvcSleeve => CoveringKind::PvcSleeve,
            SheathKind::Custom => CoveringKind::Custom,
        }
    }
}

/// Outer protective sheath / sleeving specification on a [`CableRoute`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RouteSheath {
    #[serde(default)]
    pub kind: SheathKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mpn: Option<String>,
    /// Lengths left bare at the start and end of the route, in mm.
    #[serde(default, skip_serializing_if = "is_zero_pair")]
    pub bare_ends_mm: [f64; 2],
    /// Peeled inspection windows along the route (`[from_mm, to_mm]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows_mm: Vec<[f64; 2]>,
    /// Length of heat-shrink end cuffs at each sleeve boundary, in mm (0 for none).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub cuff_mm: f64,
}

fn is_zero_pair(v: &[f64; 2]) -> bool {
    v[0] == 0.0 && v[1] == 0.0
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

impl RouteSheath {
    pub fn to_covering_spec(&self) -> CoveringSpec {
        CoveringSpec { kind: self.kind.to_covering_kind(), wall_mm: self.wall_mm, color: self.color.clone(), mpn: self.mpn.clone() }
    }

    pub fn to_sheath_spec(&self) -> SheathSpec {
        SheathSpec { covering: self.to_covering_spec(), bare_ends_mm: self.bare_ends_mm, windows_mm: self.windows_mm.clone(), cuff_mm: self.cuff_mm }
    }
}

/// Contact plating saved in [`SavedNetlist`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedContactPlating {
    Tin,
    Gold,
    Silver,
    Nickel,
}

impl SavedContactPlating {
    pub fn to_feature(self) -> ContactPlating {
        match self {
            SavedContactPlating::Tin => ContactPlating::Tin,
            SavedContactPlating::Gold => ContactPlating::Gold,
            SavedContactPlating::Silver => ContactPlating::Silver,
            SavedContactPlating::Nickel => ContactPlating::Nickel,
        }
    }

    pub fn from_feature(p: ContactPlating) -> Self {
        match p {
            ContactPlating::Tin => SavedContactPlating::Tin,
            ContactPlating::Gold => SavedContactPlating::Gold,
            ContactPlating::Silver => SavedContactPlating::Silver,
            ContactPlating::Nickel => SavedContactPlating::Nickel,
        }
    }
}

/// Harness document metadata saved on [`SavedNetlist`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedHarnessMetadata {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pn: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub revision: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub date: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl SavedHarnessMetadata {
    pub fn is_empty(&self) -> bool {
        self.title.is_empty()
            && self.pn.is_empty()
            && self.revision.is_empty()
            && self.author.is_empty()
            && self.date.is_empty()
            && self.notes.is_empty()
    }
}

/// Logical connector saved in [`SavedNetlist`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedLogicalConnector {
    pub refdes: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub connector_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub manufacturer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mpn: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_mpn: Option<String>,
    #[serde(default)]
    pub pincount: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinlabels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plating: Option<SavedContactPlating>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// One wire inside a [`SavedLogicalCable`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedLogicalWire {
    pub index: u32,
    #[serde(default = "default_wire_color")]
    pub color: String,
    pub gauge: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insulation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub od_override_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shielded: bool,
}

/// Logical cable saved in [`SavedNetlist`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedLogicalCable {
    pub id: String,
    pub gauge: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insulation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_length_m: Option<f64>,
    #[serde(default)]
    pub wirecount: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wires: Vec<SavedLogicalWire>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shield: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cable_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mpn: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// Pin-to-pin wired connection saved in [`SavedNetlist`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedNetConnection {
    pub from_refdes: String,
    pub from_pin: u32,
    pub cable_id: String,
    pub wire_index: u32,
    pub to_refdes: String,
    pub to_pin: u32,
}

/// Direct connector-to-connector mate (`===`) saved in [`SavedNetlist`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedConnectorMate {
    pub a_refdes: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub a_pins: Vec<u32>,
    pub b_refdes: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub b_pins: Vec<u32>,
}

/// Saved logical wire-harness netlist on [`Document`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedNetlist {
    #[serde(default, skip_serializing_if = "SavedHarnessMetadata::is_empty")]
    pub metadata: SavedHarnessMetadata,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub connectors: BTreeMap<String, SavedLogicalConnector>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cables: BTreeMap<String, SavedLogicalCable>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<SavedNetConnection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mates: Vec<SavedConnectorMate>,
}

impl SavedNetlist {
    pub fn is_empty(&self) -> bool {
        self.metadata.is_empty() && self.connectors.is_empty() && self.cables.is_empty() && self.connections.is_empty() && self.mates.is_empty()
    }

    pub fn to_feature_netlist(&self) -> HarnessNetlist {
        let metadata = HarnessMetadata {
            title: self.metadata.title.clone(),
            pn: self.metadata.pn.clone(),
            revision: self.metadata.revision.clone(),
            author: self.metadata.author.clone(),
            date: self.metadata.date.clone(),
            notes: self.metadata.notes.clone(),
        };
        let connectors = self
            .connectors
            .iter()
            .map(|(k, c)| {
                (
                    k.clone(),
                    LogicalConnector {
                        refdes: c.refdes.clone(),
                        meta: ConnectorMeta {
                            connector_type: c.connector_type.clone(),
                            subtype: c.subtype.clone(),
                            manufacturer: c.manufacturer.clone(),
                            mpn: c.mpn.clone(),
                            terminal_mpn: c.terminal_mpn.clone(),
                            pincount: c.pincount,
                            pinlabels: c.pinlabels.clone(),
                            color: c.color.clone(),
                            plating: c.plating.map(SavedContactPlating::to_feature),
                            notes: c.notes.clone(),
                        },
                    },
                )
            })
            .collect();
        let cables = self
            .cables
            .iter()
            .map(|(k, c)| {
                let gauge = WireGauge::parse(&c.gauge).unwrap_or_default();
                let insulation = c
                    .insulation
                    .as_deref()
                    .map(InsulationType::infer_from_description)
                    .unwrap_or_else(|| InsulationType::infer_from_description(&c.cable_type));
                let wires: Vec<LogicalWire> = if c.wires.is_empty() {
                    (1..=c.wirecount.clamp(1, MAX_PINS))
                        .map(|index| LogicalWire { index, color: "BK".into(), gauge, insulation, od_override_mm: None, shielded: c.shield })
                        .collect()
                } else {
                    c.wires
                        .iter()
                        .map(|w| LogicalWire {
                            index: w.index,
                            color: w.color.clone(),
                            gauge: WireGauge::parse(&w.gauge).unwrap_or(gauge),
                            insulation: w.insulation.as_deref().map(InsulationType::infer_from_description).unwrap_or(insulation),
                            od_override_mm: w.od_override_mm,
                            shielded: w.shielded || c.shield,
                        })
                        .collect()
                };
                (
                    k.clone(),
                    LogicalCable {
                        id: c.id.clone(),
                        gauge,
                        insulation,
                        declared_length_m: c.declared_length_m,
                        wirecount: c.wirecount.max(u32::try_from(wires.len()).unwrap_or(u32::MAX)),
                        wires,
                        shield: c.shield,
                        cable_type: c.cable_type.clone(),
                        mpn: c.mpn.clone(),
                        notes: c.notes.clone(),
                    },
                )
            })
            .collect();
        let connections = self
            .connections
            .iter()
            .map(|c| NetConnection {
                from_refdes: c.from_refdes.clone(),
                from_pin: c.from_pin,
                cable_id: c.cable_id.clone(),
                wire_index: c.wire_index,
                to_refdes: c.to_refdes.clone(),
                to_pin: c.to_pin,
            })
            .collect();
        let mates = self
            .mates
            .iter()
            .map(|m| ConnectorMate { a_refdes: m.a_refdes.clone(), a_pins: m.a_pins.clone(), b_refdes: m.b_refdes.clone(), b_pins: m.b_pins.clone() })
            .collect();
        HarnessNetlist { metadata, connectors, cables, connections, mates }
    }

    pub fn from_feature_netlist(net: &HarnessNetlist) -> Self {
        let ins_word = |i: InsulationType| -> String {
            match i {
                InsulationType::Silicone => "silicone",
                InsulationType::Ptfe => "ptfe",
                InsulationType::Ul1007Pvc => "ul1007",
                InsulationType::Ul1061Pvc => "ul1061",
                InsulationType::Txl => "txl",
                InsulationType::Cat6A => "cat6a",
                InsulationType::Coax => "coax",
                InsulationType::Generic => "generic",
            }
            .to_string()
        };
        let metadata = SavedHarnessMetadata {
            title: net.metadata.title.clone(),
            pn: net.metadata.pn.clone(),
            revision: net.metadata.revision.clone(),
            author: net.metadata.author.clone(),
            date: net.metadata.date.clone(),
            notes: net.metadata.notes.clone(),
        };
        let connectors = net
            .connectors
            .iter()
            .map(|(k, c)| {
                (
                    k.clone(),
                    SavedLogicalConnector {
                        refdes: c.refdes.clone(),
                        connector_type: c.meta.connector_type.clone(),
                        subtype: c.meta.subtype.clone(),
                        manufacturer: c.meta.manufacturer.clone(),
                        mpn: c.meta.mpn.clone(),
                        terminal_mpn: c.meta.terminal_mpn.clone(),
                        pincount: c.meta.pincount,
                        pinlabels: c.meta.pinlabels.clone(),
                        color: c.meta.color.clone(),
                        plating: c.meta.plating.map(SavedContactPlating::from_feature),
                        notes: c.meta.notes.clone(),
                    },
                )
            })
            .collect();
        let cables = net
            .cables
            .iter()
            .map(|(k, c)| {
                (
                    k.clone(),
                    SavedLogicalCable {
                        id: c.id.clone(),
                        gauge: c.gauge.exact_label(),
                        insulation: Some(ins_word(c.insulation)),
                        declared_length_m: c.declared_length_m,
                        wirecount: c.wirecount,
                        wires: c
                            .wires
                            .iter()
                            .map(|w| SavedLogicalWire {
                                index: w.index,
                                color: w.color.clone(),
                                gauge: w.gauge.exact_label(),
                                insulation: Some(ins_word(w.insulation)),
                                od_override_mm: w.od_override_mm,
                                shielded: w.shielded,
                            })
                            .collect(),
                        shield: c.shield,
                        cable_type: c.cable_type.clone(),
                        mpn: c.mpn.clone(),
                        notes: c.notes.clone(),
                    },
                )
            })
            .collect();
        let connections = net
            .connections
            .iter()
            .map(|c| SavedNetConnection {
                from_refdes: c.from_refdes.clone(),
                from_pin: c.from_pin,
                cable_id: c.cable_id.clone(),
                wire_index: c.wire_index,
                to_refdes: c.to_refdes.clone(),
                to_pin: c.to_pin,
            })
            .collect();
        let mates = net
            .mates
            .iter()
            .map(|m| SavedConnectorMate {
                a_refdes: m.a_refdes.clone(),
                a_pins: m.a_pins.clone(),
                b_refdes: m.b_refdes.clone(),
                b_pins: m.b_pins.clone(),
            })
            .collect();
        SavedNetlist { metadata, connectors, cables, connections, mates }
    }
}

/// Which way each wire of the saved netlist runs through all of the design's routes
/// ([`Document::route_wiring`]).
#[derive(Clone, Debug)]
pub struct RouteWiring {
    pub netlist: HarnessNetlist,
    pub assignment: WireAssignment,
    /// The segments the routes are made of, as ways for wires.
    pub edges: Vec<SegmentEdge>,
    /// The route of each segment, and the anchors it runs between.
    pub segments: BTreeMap<String, (u64, usize, usize)>,
}

/// Active conductors assigned to one sub-span `(start_anchor..=end_anchor)` of a [`CableRoute`].
#[derive(Clone, Debug, PartialEq)]
pub struct RouteSpanConductors {
    pub segment_id: String,
    pub start_anchor: usize,
    pub end_anchor: usize,
    pub conductors: Vec<ConductorSpec>,
    pub from_pins: Vec<Option<u32>>,
    pub to_pins: Vec<Option<u32>>,
    pub cable_hints: Vec<String>,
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
    /// The saved installation as the shape solver's seed: its centrelines stood up as a shape.
    /// `None` where a saved span's points do not make a centreline (two points a segment apart
    /// coincide): the caller solves cold and says so.
    pub fn seed(&self) -> Option<solidcraft_feature_route::shape::Shape> {
        let spans = self
            .spans
            .iter()
            .map(|span| solidcraft_feature_route::shape::SpanShape::from_points(span.length_mm, span.points.clone()))
            .collect::<Option<Vec<_>>>()?;
        Some(solidcraft_feature_route::shape::Shape { spans, energy: 0.0, iterations: 0, taut: false })
    }
}

/// How near two anchor points on one part must be, in mm, to be one place: an anchor read back
/// from `route.list` in world coordinates and given again rounds far less than this.
const SAME_ANCHOR: f64 = 1e-6;

/// Where the anchor a branch starts from stands once its parent's effective anchors change from
/// `old` to `new`, so an anchor added, taken out or reordered before it does not move the branch
/// to another place. `inherited` says whether anchor 0 came from the parent's own parent, before
/// and after.
///
/// The branch stays with its place. Where no anchor is there any more, but the parent has as many
/// anchors as before and the one now at `split` is new, the split point itself was moved and the
/// branch goes with it. `None`: the split was taken out, or could be one of several anchors.
pub fn moved_split(old: &[RouteAnchor], new: &[RouteAnchor], inherited: (bool, bool), split: usize) -> Option<usize> {
    if split == 0 && inherited == (true, true) {
        return Some(0);
    }
    let same = |a: &RouteAnchor, b: &RouteAnchor| {
        a.occurrence == b.occurrence && a.component == b.component && point_distance(a.point, b.point) <= SAME_ANCHOR
    };
    let start = old.get(split)?;
    let places = |anchors: &[RouteAnchor]| -> Vec<usize> { (0..anchors.len()).filter(|&i| anchors.get(i).is_some_and(|a| same(a, start))).collect() };
    let (before, after) = (places(old), places(new));
    if after.is_empty() {
        let moved = new.get(split).is_some_and(|a| !old.iter().any(|o| same(o, a)));
        return (moved && old.len() == new.len() && inherited.0 == inherited.1).then_some(split);
    }
    // A route may pass one place more than once: the split is the same pass of it as before.
    if before.len() == after.len() {
        return after.get(before.iter().position(|&i| i == split)?).copied();
    }
    after.contains(&split).then_some(split)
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

    /// The saved route with id `id`, if present.
    pub fn cable_route(&self, id: u64) -> Option<&CableRoute> {
        self.cable_routes.iter().find(|r| r.id == id)
    }

    /// Direct child routes that branch off route `id`.
    pub fn route_branch_children(&self, id: u64) -> Vec<&CableRoute> {
        self.cable_routes.iter().filter(|r| r.from.is_some_and(|b| b.route == id)).collect()
    }

    /// Whether making route `route_id` branch from `parent_id` would branch from itself or form a
    /// cycle in the branch graph.
    pub fn route_branch_creates_cycle(&self, route_id: u64, parent_id: u64) -> bool {
        if parent_id == route_id {
            return true;
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut cur = parent_id;
        while seen.insert(cur) {
            if cur == route_id {
                return true;
            }
            let Some(next) = self.cable_route(cur).and_then(|r| r.from.map(|b| b.route)) else {
                return false;
            };
            cur = next;
        }
        true
    }

    /// How many effective anchors `route` has, including its inherited start anchor when it
    /// branches from a parent route.
    pub fn route_effective_anchor_count(&self, route: &CableRoute) -> usize {
        route.anchors.len().saturating_add(usize::from(route.from.is_some()))
    }

    /// Resolve `branch` to its canonical `(route_id, anchor_index)` where the anchor actually
    /// lives (walking past any parent whose own anchor 0 is inherited from an earlier route).
    /// `None` if a parent is missing, forms a cycle, or the anchor index is out of range.
    pub fn route_resolved_split(&self, mut branch: RouteBranch) -> Option<(u64, usize)> {
        let mut seen = std::collections::BTreeSet::new();
        loop {
            if !seen.insert(branch.route) {
                return None;
            }
            let parent = self.cable_route(branch.route)?;
            match parent.from {
                Some(up) if branch.anchor == 0 => branch = up,
                Some(_) => {
                    let own_index = branch.anchor.checked_sub(1)?;
                    parent.anchors.get(own_index)?;
                    return Some((parent.id, branch.anchor));
                }
                None => {
                    parent.anchors.get(branch.anchor)?;
                    return Some((parent.id, branch.anchor));
                }
            }
        }
    }

    /// The anchor `branch` starts from as its owning route reads it ([`Self::anchor_now`]),
    /// corner and span flags included (a split past a rounded or sliding corner is not at a fixed
    /// length along the parent). `None` where [`Self::route_resolved_split`] is.
    pub fn route_split_anchor(&self, branch: RouteBranch) -> Option<RouteAnchor> {
        let (id, index) = self.route_resolved_split(branch)?;
        let owner = self.cable_route(id)?;
        let own = index.checked_sub(usize::from(owner.from.is_some()))?;
        Some(self.anchor_now(owner.anchors.get(own)?, index == 0, own + 1 == owner.anchors.len()))
    }

    /// Resolve a prospective [`RouteBranch`] to the parent anchor it inherits, with corner/span
    /// flags cleared so it acts as a branch's start end: it keeps the parent anchor's part, point
    /// and linked sources, and stays on its port or clip. `None` if a parent is missing, forms a cycle, or the anchor index is
    /// out of range.
    pub fn route_branch_anchor(&self, branch: RouteBranch) -> Option<RouteAnchor> {
        let anchor = self.route_split_anchor(branch)?;
        Some(RouteAnchor { radius: None, round: false, direction: None, slides: false, normal: None, ..anchor })
    }

    /// Where each branch that starts from `route` stands once the route's effective anchors are
    /// `new`, the first of them inherited where `inherited` ([`moved_split`]).
    pub fn route_moved_splits(&self, route: &CableRoute, new: &[RouteAnchor], inherited: bool) -> Vec<(&CableRoute, Option<usize>)> {
        let children = self.route_branch_children(route.id);
        if children.is_empty() {
            return Vec::new();
        }
        let old = self.route_effective_anchors(route).unwrap_or_else(|| {
            // An inherited start that cannot be read is no place, but the anchors after it are.
            let unread = route.anchors.first().map(|a| RouteAnchor { point: Vec3::new(f64::NAN, f64::NAN, f64::NAN), ..a.clone() });
            unread.into_iter().chain(route.anchors.iter().cloned()).collect()
        });
        let inherited = (route.from.is_some(), inherited);
        children.into_iter().map(|child| (child, child.from.and_then(|b| moved_split(&old, new, inherited, b.anchor)))).collect()
    }

    /// Resolve the inherited start anchor of `route` from its `from` parent chain.
    pub fn route_start_anchor(&self, route: &CableRoute) -> BranchStart {
        let Some(branch) = route.from else {
            return BranchStart::None;
        };
        if self.route_branch_creates_cycle(route.id, branch.route) {
            return BranchStart::Broken;
        }
        match self.route_branch_anchor(branch) {
            Some(anchor) => BranchStart::Anchor(anchor),
            None => BranchStart::Broken,
        }
    }

    /// The full ordered anchors of `route`: its inherited start anchor (when it is a branch)
    /// followed by its own anchors, each as it reads now ([`Self::anchor_now`]). `None` when `route.from` is broken.
    pub fn route_effective_anchors(&self, route: &CableRoute) -> Option<Vec<RouteAnchor>> {
        let start = match self.route_start_anchor(route) {
            BranchStart::None => None,
            BranchStart::Anchor(start) => Some(start),
            BranchStart::Broken => return None,
        };
        let (inherited, last) = (usize::from(start.is_some()), route.anchors.len());
        let own = route.anchors.iter().enumerate().map(|(i, a)| self.anchor_now(a, i + inherited == 0, i + 1 == last));
        Some(start.into_iter().chain(own).collect())
    }

    /// Ancestor chain of `route`, closest parent first: `[(parent_id, split_anchor), ...]`,
    /// cycle-safe. Empty for standalone routes.
    pub fn route_ancestors(&self, route: &CableRoute) -> Vec<(u64, usize)> {
        let mut out = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        seen.insert(route.id);
        let mut next = route.from;
        while let Some(branch) = next {
            if !seen.insert(branch.route) {
                break;
            }
            out.push((branch.route, branch.anchor));
            next = self.cable_route(branch.route).and_then(|r| r.from);
        }
        out
    }

    /// Every descendant route id branching directly or indirectly off `id`, in breadth-first
    /// document order, cycle-safe.
    pub fn route_descendants(&self, id: u64) -> Vec<u64> {
        let mut out = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        seen.insert(id);
        let mut queue = std::collections::VecDeque::new();
        queue.push_back(id);
        while let Some(parent) = queue.pop_front() {
            for child in self.route_branch_children(parent) {
                if seen.insert(child.id) {
                    out.push(child.id);
                    queue.push_back(child.id);
                }
            }
        }
        out
    }

    /// Every route joined to `route` by branch splits, itself among them: the route the whole tree
    /// starts from first, then its descendants ([`Self::route_descendants`]).
    pub fn route_tree(&self, route: &CableRoute) -> Vec<u64> {
        let root = self.route_ancestors(route).last().map_or(route.id, |&(id, _)| id);
        let mut out = vec![root];
        out.extend(self.route_descendants(root));
        if !out.contains(&route.id) {
            out.push(route.id);
        }
        out
    }

    /// What the smooth path of `route` is laid from: each route of its tree
    /// ([`Self::route_tree`]), its anchors as they read now, and what the port or clip each sits
    /// on gives a spline there.
    pub fn route_spline_reads(&self, route: &CableRoute) -> Vec<SplineRead> {
        self.route_tree(route)
            .into_iter()
            .filter_map(|id| self.cable_route(id))
            .map(|r| {
                let anchors = self.route_effective_anchors(r).unwrap_or_default();
                let held = anchors
                    .iter()
                    .map(|a| match a.on? {
                        AnchorOn::Port(id) => self.port(id).map(|p| (p.stub_length_mm, Some(p.exit_dir))),
                        AnchorOn::Clip { id, .. } => self.route_clip(id).map(|c| (Some(c.width_mm), None)),
                    })
                    .collect();
                SplineRead { route: r.clone(), anchors, held }
            })
            .collect()
    }

    /// Interior anchor indices on `route` where a child branch splits off or an interior anchor
    /// sits on a saved connector port, sorted in ascending order.
    pub fn route_split_indices(&self, route: &CableRoute) -> Vec<usize> {
        let Some(effective) = self.route_effective_anchors(route) else { return Vec::new() };
        let last = effective.len().saturating_sub(1);
        let mut splits: BTreeSet<usize> = BTreeSet::new();
        for (i, a) in effective.iter().enumerate() {
            if i > 0 && i < last && matches!(a.on, Some(AnchorOn::Port(_))) {
                splits.insert(i);
            }
        }
        for other in &self.cable_routes {
            if let Some(from) = other.from
                && let Some((owner_id, anchor_idx)) = self.route_resolved_split(from)
                && owner_id == route.id
                && anchor_idx > 0
                && anchor_idx < last
            {
                splits.insert(anchor_idx);
            }
        }
        splits.into_iter().collect()
    }

    /// Canonical graph node ID for effective anchor `index` of `route` (unifying shared port,
    /// clip and branch split nodes across the harness).
    pub fn route_anchor_node_id(&self, route: &CableRoute, effective: &[RouteAnchor], index: usize) -> String {
        if let Some(a) = effective.get(index) {
            match a.on {
                Some(AnchorOn::Port(pid)) => return format!("port:{pid}"),
                Some(AnchorOn::Clip { id, .. }) => return format!("clip:{id}"),
                None => {}
            }
        }
        if index == 0
            && let Some(from) = route.from
            && let Some((parent_id, parent_idx)) = self.route_resolved_split(from)
        {
            if let Some(parent) = self.cable_route(parent_id)
                && let Some(parent_eff) = self.route_effective_anchors(parent)
            {
                return self.route_anchor_node_id(parent, &parent_eff, parent_idx);
            }
            return format!("r{parent_id}_a{parent_idx}");
        }
        format!("r{}_a{index}", route.id)
    }

    /// Build the logical routing graph (`port_nodes` and `SegmentEdge`s) across all healthy
    /// saved routes in the design, splitting any route at its interior branch/port anchors.
    #[allow(clippy::type_complexity)]
    pub fn route_graph_edges(&self) -> (BTreeMap<String, String>, Vec<SegmentEdge>, BTreeMap<String, (u64, usize, usize)>) {
        let mut port_nodes: BTreeMap<String, String> = BTreeMap::new();
        for port in &self.ports {
            port_nodes.insert(port.name.clone(), format!("port:{}", port.id));
        }
        let mut edges = Vec::new();
        let mut seg_map = BTreeMap::new();
        let anchor_world = |a: &RouteAnchor| -> Vec3 {
            if a.occurrence.is_empty() {
                a.point
            } else {
                self.placement_frame(&a.occurrence).map(|m| crate::apply_point(&m, a.point)).unwrap_or(a.point)
            }
        };
        for route in &self.cable_routes {
            let Some(effective) = self.route_effective_anchors(route) else { continue };
            if effective.len() < 2 {
                continue;
            }
            let last = effective.len() - 1;
            let mut cuts = vec![0usize];
            cuts.extend(self.route_split_indices(route));
            cuts.push(last);
            cuts.dedup();
            let multi = cuts.len() > 2;
            let pts: Vec<Vec3> = effective.iter().map(anchor_world).collect();
            for (k, pair) in cuts.windows(2).enumerate() {
                let [start, end] = [pair[0], pair[1]];
                let length_mm: f64 =
                    pts[start..=end].windows(2).map(|w| cad_geom::path::PathSpan::Line { a: w[0], b: w[1] }.length().unwrap_or(0.0)).sum();
                let seg_id = if multi { format!("R{}_{}", route.id, k) } else { format!("R{}", route.id) };
                let from_node = self.route_anchor_node_id(route, &effective, start);
                let to_node = self.route_anchor_node_id(route, &effective, end);
                edges.push(SegmentEdge { segment_id: seg_id.clone(), nodes: [from_node, to_node], length_mm: length_mm.max(1.0) });
                seg_map.insert(seg_id, (route.id, start, end));
            }
        }
        (port_nodes, edges, seg_map)
    }

    /// The way of each wire of [`Document::route_netlist`] through every healthy saved route: what
    /// the cables' bodies, the bill of materials, the checks and the exports all go by. `None`
    /// without a netlist.
    pub fn route_wiring(&self) -> Option<RouteWiring> {
        if self.route_netlist.is_empty() {
            return None;
        }
        let netlist = self.route_netlist.to_feature_netlist();
        let (port_nodes, edges, segments) = self.route_graph_edges();
        let assignment = assign_wires_to_segments(&netlist, &port_nodes, &edges, None);
        Some(RouteWiring { netlist, assignment, edges, segments })
    }

    /// Resolve the active conductors passing through each sub-span of `route`: explicit
    /// [`CableRoute::wires`] when present, otherwise shortest-path wire assignment from
    /// [`Document::route_netlist`].
    pub fn route_span_conductors(&self, route: &CableRoute) -> Vec<RouteSpanConductors> {
        let Some(effective) = self.route_effective_anchors(route) else { return Vec::new() };
        if effective.len() < 2 {
            return Vec::new();
        }
        let last = effective.len() - 1;
        if !route.wires.is_empty() {
            let conductors = route.wires.iter().map(RouteWire::to_conductor_spec).collect();
            let from_pins = route.wires.iter().map(|w| w.from_pin).collect();
            let to_pins = route.wires.iter().map(|w| w.to_pin).collect();
            let cable_hints = route.wires.iter().map(|w| w.id.clone()).collect();
            return vec![RouteSpanConductors {
                segment_id: format!("R{}", route.id),
                start_anchor: 0,
                end_anchor: last,
                conductors,
                from_pins,
                to_pins,
                cable_hints,
            }];
        }
        let Some(RouteWiring { netlist, assignment, segments, .. }) = self.route_wiring() else { return Vec::new() };
        let port_name_at = |idx: usize| -> Option<&str> {
            match effective.get(idx)?.on? {
                AnchorOn::Port(pid) => self.port(pid).map(|p| p.name.as_str()),
                _ => None,
            }
        };
        let mut out = Vec::new();
        for (seg_id, (rid, start, end)) in segments {
            if rid != route.id {
                continue;
            }
            let Some(routed) = assignment.per_segment.get(&seg_id) else { continue };
            if routed.is_empty() {
                continue;
            }
            let start_port = port_name_at(start);
            let end_port = port_name_at(end);
            let mut conductors = Vec::with_capacity(routed.len());
            let mut from_pins = Vec::with_capacity(routed.len());
            let mut to_pins = Vec::with_capacity(routed.len());
            let mut cable_hints = Vec::with_capacity(routed.len());
            for rw in routed {
                conductors.push(rw.conductor());
                let fp = start_port.and_then(|p| {
                    if rw.connection.from_refdes == p {
                        Some(rw.connection.from_pin)
                    } else if rw.connection.to_refdes == p {
                        Some(rw.connection.to_pin)
                    } else {
                        None
                    }
                });
                let tp = end_port.and_then(|p| {
                    if rw.connection.to_refdes == p {
                        Some(rw.connection.to_pin)
                    } else if rw.connection.from_refdes == p {
                        Some(rw.connection.from_pin)
                    } else {
                        None
                    }
                });
                from_pins.push(fp);
                to_pins.push(tp);
                cable_hints.push(rw.connection.cable_id.clone());
                if let Some(cable) = netlist.cables.get(&rw.connection.cable_id)
                    && !cable.cable_type.is_empty()
                {
                    cable_hints.push(cable.cable_type.clone());
                }
            }
            out.push(RouteSpanConductors { segment_id: seg_id, start_anchor: start, end_anchor: end, conductors, from_pins, to_pins, cable_hints });
        }
        out.sort_by_key(|s| s.start_anchor);
        out
    }

    /// Effective outer diameter of `route` (mm), auto-sized from its active conductors and sheath
    /// covering when conductors are present, or falling back to `route.od` (+ sheath wall).
    /// Returns `None` for ribbon routes or unsized routes with no conductors.
    pub fn effective_route_od(&self, route: &CableRoute) -> Option<f64> {
        if route.section.is_some() {
            return None;
        }
        let covering = route.sheath.as_ref().map(RouteSheath::to_covering_spec);
        let spans = self.route_span_conductors(route);
        if !spans.is_empty() {
            let mut max_od = 0.0_f64;
            for span in &spans {
                let hints: Vec<&str> = span.cable_hints.iter().map(String::as_str).collect();
                let lay = route.lay.map_or(BundleLay::Auto, RouteLay::to_bundle_lay).resolve(span.conductors.len(), &hints, covering.is_some());
                if let Ok(sizing) = bundle_sizing(&span.conductors, lay, covering.as_ref(), route.od) {
                    max_od = max_od.max(sizing.bundle_od_mm);
                }
            }
            if max_od > 0.0 {
                return Some(max_od);
            }
        }
        route.od.filter(|d| d.is_finite() && *d > 0.0).map(|od| od + 2.0 * covering.as_ref().map_or(0.0, CoveringSpec::effective_wall_mm))
    }

    /// The corner radius a Cable feature of this design asks for along route `route`.
    pub fn cable_corner_radius(&self, route: u64) -> Option<f64> {
        self.features.iter().filter(|f| !f.suppressed).find_map(|f| match f.kind {
            crate::FeatureKind::CableBody { route: id, corner_radius } if id == route => corner_radius,
            _ => None,
        })
    }

    /// Whether `route` lays its centreline as a smooth C¹ tangent-clamped cubic spline rather than
    /// straight segments with circular-arc corner fillets. Set lengths and a ribbon section have
    /// shapes of their own, whatever its `curve`; where the route names no `curve`, a Cable feature
    /// that gives it a corner radius asks for corners to round.
    pub fn route_uses_spline(&self, route: &CableRoute, anchors: &[RouteAnchor]) -> bool {
        if route.lengths.is_some() || route.section.is_some() {
            return false;
        }
        match route.curve {
            Some(RouteCurve::Spline) => true,
            Some(RouteCurve::Straight) => false,
            None => {
                if anchors.iter().any(|a| a.round) || self.cable_corner_radius(route.id).is_some() {
                    return false;
                }
                // A `direction` alone does not: routes had them, unread without lengths, before
                // there were splines, and keep the shape they had.
                anchors.iter().any(|a| a.on.is_some())
                    || !route.wires.is_empty()
                    || route.sheath.is_some()
                    || !self.route_span_conductors(route).is_empty()
            }
        }
    }

    /// Whether a Cable feature ([`crate::FeatureKind::CableBody`]) of this design follows a route
    /// (or any ancestor route it branches from) that differs in `other` (changed, added or gone,
    /// or on a port or clip that holds it elsewhere, or whose netlist changed), or a Clip feature
    /// ([`crate::FeatureKind::RouteClip`]) a clip that differs: their bodies are built from
    /// these, so such an edit changes the model.
    pub fn cable_body_reads_changed_route(&self, other: &Document) -> bool {
        // Which wires run through a cable is worked out from the netlist over all the routes and
        // ports, joined where they pass one clip; without one, the wires a route lists itself leave
        // the ports its anchors sit on.
        let wired = !(self.route_netlist.is_empty() && other.route_netlist.is_empty());
        let wiring_changed = wired
            && (self.route_netlist != other.route_netlist
                || self.cable_routes != other.cable_routes
                || self.ports != other.ports
                || self.route_clips != other.route_clips);
        let ports = |d: &Document, id: u64| -> Vec<Option<crate::ports::Port>> {
            let Some(r) = d.cable_route(id).filter(|r| !r.wires.is_empty() || r.sheath.is_some()) else { return Vec::new() };
            let anchors = d.route_effective_anchors(r).unwrap_or_default();
            anchors.iter().filter_map(|a| if let Some(AnchorOn::Port(pid)) = a.on { Some(d.port(pid).cloned()) } else { None }).collect()
        };
        let spline = |d: &Document, id: u64| -> Option<Vec<SplineRead>> {
            let r = d.cable_route(id)?;
            d.route_uses_spline(r, &d.route_effective_anchors(r)?).then(|| d.route_spline_reads(r))
        };
        let chain = |d: &Document, id: u64| -> (Vec<CableRoute>, Option<Vec<RouteAnchor>>) {
            let Some(r) = d.cable_route(id) else { return (Vec::new(), None) };
            let mut out = vec![r.clone()];
            for (parent_id, _) in d.route_ancestors(r) {
                if let Some(p) = d.cable_route(parent_id) {
                    out.push(p.clone());
                }
            }
            (out, d.route_effective_anchors(r))
        };
        self.features.iter().chain(&other.features).any(|f| match f.kind {
            crate::FeatureKind::CableBody { route: id, .. } => {
                wiring_changed || chain(self, id) != chain(other, id) || ports(self, id) != ports(other, id) || spline(self, id) != spline(other, id)
            }
            crate::FeatureKind::RouteClip { clip: id } => self.route_clip(id) != other.route_clip(id),
            _ => false,
        })
    }

    /// Whether `other` is this design but for its routes, ports, clips and netlist, with no body
    /// built from what differs.
    pub fn differs_only_in_routes(&self, other: &Document) -> bool {
        let same = self.cable_routes == other.cable_routes
            && self.ports == other.ports
            && self.route_clips == other.route_clips
            && self.route_netlist == other.route_netlist;
        if same && self.next_id == other.next_id {
            return false; // Nothing differs: the pointer check in the caller covers this.
        }
        if self.cable_body_reads_changed_route(other) {
            return false; // A cable's body is built from the route: the model changes with it.
        }
        let mut normalized = other.clone();
        normalized.copy_routes_from(self);
        normalized.next_id = self.next_id;
        normalized == *self
    }

    /// Takes the routes of `from`, with the ports, clips and netlist they run between.
    pub fn copy_routes_from(&mut self, from: &Document) {
        self.cable_routes.clone_from(&from.cable_routes);
        self.ports.clone_from(&from.ports);
        self.route_clips.clone_from(&from.route_clips);
        self.route_netlist.clone_from(&from.route_netlist);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f64, y: f64) -> RouteAnchor {
        RouteAnchor {
            occurrence: vec![],
            component: 0,
            point: Vec3::new(x, y, 0.0),
            on: None,
            radius: None,
            round: false,
            direction: None,
            slides: false,
            normal: None,
            sources: Vec::new(),
        }
    }

    fn route(id: u64, name: &str, from: Option<RouteBranch>, anchors: Vec<RouteAnchor>) -> CableRoute {
        CableRoute {
            id,
            name: name.into(),
            anchors,
            from,
            od: Some(4.0),
            lengths: None,
            section: None,
            accepted: None,
            wires: Vec::new(),
            lay: None,
            sheath: None,
            is_dynamic: false,
            min_bend_factor: None,
            curve: None,
        }
    }

    #[test]
    fn branch_resolution_follows_parent_strips_corner_flags_and_detects_cycles() {
        let mut doc = Document::new("Harness");
        let mut split = pt(120.0, 0.0);
        split.round = true;
        split.radius = Some(10.0);
        split.slides = true;
        split.direction = Some(Vec3::X);
        doc.cable_routes.push(route(1, "Trunk", None, vec![pt(0.0, 0.0), split, pt(200.0, 0.0)]));
        doc.cable_routes.push(route(2, "BranchA", Some(RouteBranch { route: 1, anchor: 1 }), vec![pt(120.0, 60.0)]));
        doc.cable_routes.push(route(3, "SubBranch", Some(RouteBranch { route: 2, anchor: 1 }), vec![pt(160.0, 60.0)]));
        doc.cable_routes.push(route(4, "AtZero", Some(RouteBranch { route: 2, anchor: 0 }), vec![pt(120.0, -40.0)]));

        let b_a = doc.cable_route(2).unwrap();
        let eff_a = doc.route_effective_anchors(b_a).unwrap();
        assert_eq!(eff_a.len(), 2);
        assert_eq!(eff_a[0].point, Vec3::new(120.0, 0.0, 0.0));
        assert!(doc.route_split_anchor(b_a.from.unwrap()).is_some_and(|a| a.round && a.slides), "the split as the trunk keeps it");
        assert!(!eff_a[0].round && !eff_a[0].slides && eff_a[0].radius.is_none() && eff_a[0].direction.is_none());
        assert_eq!(eff_a[1].point, Vec3::new(120.0, 60.0, 0.0));

        let sub = doc.cable_route(3).unwrap();
        let eff_sub = doc.route_effective_anchors(sub).unwrap();
        assert_eq!(eff_sub.len(), 2);
        assert_eq!(eff_sub[0].point, Vec3::new(120.0, 60.0, 0.0));
        assert_eq!(doc.route_ancestors(sub), vec![(2, 1), (1, 1)]);

        // A branch from anchor 0 of a branch resolves to the canonical trunk split.
        assert_eq!(doc.route_resolved_split(RouteBranch { route: 2, anchor: 0 }), Some((1, 1)));
        let at_zero = doc.cable_route(4).unwrap();
        assert_eq!(doc.route_effective_anchors(at_zero).unwrap()[0].point, Vec3::new(120.0, 0.0, 0.0));

        // Cycle checks: self, direct descendant, indirect descendant.
        assert!(doc.route_branch_creates_cycle(1, 1));
        assert!(doc.route_branch_creates_cycle(1, 2));
        assert!(doc.route_branch_creates_cycle(1, 3));
        assert!(!doc.route_branch_creates_cycle(3, 1));
        assert_eq!(doc.route_descendants(1), vec![2, 3, 4]);

        // Standalone route omits `from` from JSON completely.
        let trunk_json = serde_json::to_value(doc.cable_route(1).unwrap()).unwrap();
        assert!(trunk_json.get("from").is_none(), "{trunk_json}");
        let branch_json = serde_json::to_value(b_a).unwrap();
        assert_eq!(branch_json["from"], serde_json::json!({"route": 1, "anchor": 1}));
    }

    #[test]
    fn cable_body_reads_changed_route_detects_ancestor_edits() {
        let mut doc = Document::new("Harness");
        doc.cable_routes.push(route(1, "Trunk", None, vec![pt(0.0, 0.0), pt(120.0, 0.0)]));
        doc.cable_routes.push(route(2, "Branch", Some(RouteBranch { route: 1, anchor: 1 }), vec![pt(120.0, 60.0)]));
        doc.add_feature(crate::FeatureKind::CableBody { route: 2, corner_radius: None }, Some("BranchBody")).unwrap();
        let mut edited = doc.clone();
        edited.cable_routes[0].anchors[1].point = Vec3::new(140.0, 0.0, 0.0);
        assert!(doc.cable_body_reads_changed_route(&edited));
        assert!(!doc.differs_only_in_routes(&edited));
    }

    /// Which wires run through a cable follows from the whole harness, so with a netlist any
    /// route or port that changes may change its body, as its rebuild key says.
    #[test]
    fn cable_body_reads_changed_route_detects_wiring_edits() {
        let mut doc = Document::new("Harness");
        doc.cable_routes.push(route(1, "Trunk", None, vec![pt(0.0, 0.0), pt(120.0, 0.0)]));
        doc.cable_routes.push(route(2, "Other", None, vec![pt(0.0, 50.0), pt(120.0, 50.0)]));
        doc.add_feature(crate::FeatureKind::CableBody { route: 1, corner_radius: None }, Some("TrunkBody")).unwrap();
        let mut moved = doc.clone();
        moved.cable_routes[1].anchors[1].point = Vec3::new(120.0, 80.0, 0.0);
        assert!(!doc.cable_body_reads_changed_route(&moved), "without a netlist another route is no part of it");

        let saved = serde_json::json!({"id": "W1", "gauge": "20 AWG", "wirecount": u32::MAX});
        let cable: SavedLogicalCable = serde_json::from_value(saved).unwrap();
        for d in [&mut doc, &mut moved] {
            d.route_netlist.cables.insert("W1".into(), cable.clone());
        }
        assert!(doc.cable_body_reads_changed_route(&moved));
        assert!(!doc.differs_only_in_routes(&moved));
        // Two routes may meet at a clip: moving it can send a wire another way.
        let mut clipped = doc.clone();
        let saved = serde_json::json!({
            "id": 9, "name": "CL_9", "occurrence": [], "component": 0, "point": Vec3::ZERO, "axis": Vec3::X,
            "kind": "p_clamp", "bore_id_mm": 6.0, "width_mm": 10.0,
        });
        clipped.route_clips.push(serde_json::from_value(saved).unwrap());
        let mut shifted = clipped.clone();
        shifted.route_clips[0].point.x += 5.0;
        assert!(clipped.cable_body_reads_changed_route(&shifted));
        // A count no file may ask memory for is cut to the most a cable can have.
        assert_eq!(doc.route_netlist.to_feature_netlist().cables["W1"].wires.len(), MAX_PINS as usize);
    }

    /// A smooth trunk passes its split along the way all the cables there make together, so its
    /// body turns on its branches as they do on it; one laid straight does not.
    #[test]
    fn a_smooth_trunk_reads_the_branches_on_it() {
        let trunk = |curve| {
            let mut doc = Document::new("Harness");
            doc.cable_routes.push(CableRoute { curve, ..route(1, "Trunk", None, vec![pt(0.0, 0.0), pt(60.0, 0.0), pt(120.0, 0.0)]) });
            doc.cable_routes.push(route(2, "Branch", Some(RouteBranch { route: 1, anchor: 1 }), vec![pt(90.0, 60.0)]));
            doc.cable_routes.push(route(3, "Other", None, vec![pt(0.0, 90.0), pt(60.0, 90.0)]));
            doc.add_feature(crate::FeatureKind::CableBody { route: 1, corner_radius: None }, None).unwrap();
            doc
        };
        let turned_by = |doc: &Document, id: u64| {
            let mut edited = doc.clone();
            edited.cable_routes.iter_mut().find(|r| r.id == id).unwrap().anchors.last_mut().unwrap().point.y += 9.0;
            doc.cable_body_reads_changed_route(&edited)
        };
        let smooth = trunk(Some(RouteCurve::Spline));
        assert_eq!(smooth.route_tree(&smooth.cable_routes[1]), [1, 2]);
        assert!(turned_by(&smooth, 2) && !turned_by(&smooth, 3));
        assert!(!turned_by(&trunk(None), 2));
    }

    /// Unless it says, a cable is laid smooth where it is part of a harness: on a port or a clip,
    /// of its own wires or in a sheath. An anchor's direction alone was saved before there were
    /// smooth routes, and leaves the cable as it was.
    #[test]
    fn a_direction_alone_leaves_a_route_straight() {
        let mut doc = Document::new("Harness");
        doc.cable_routes.push(route(1, "Lead", None, vec![pt(0.0, 0.0), pt(60.0, 0.0), pt(60.0, 60.0)]));
        doc.cable_routes[0].anchors[0].direction = Some(Vec3::Z);
        let spline = |route: &CableRoute| doc.route_uses_spline(route, &route.anchors);
        let plain = &doc.cable_routes[0];
        assert!(!spline(plain));
        assert!(spline(&CableRoute { curve: Some(RouteCurve::Spline), ..plain.clone() }));
        let mut held = plain.clone();
        held.anchors[0].on = Some(AnchorOn::Port(1));
        assert!(spline(&held));
        assert!(!spline(&CableRoute { curve: Some(RouteCurve::Straight), ..held.clone() }));
        assert!(!spline(&CableRoute { lengths: Some(vec![60.0, 60.0]), ..held.clone() }));
        held.anchors[1].round = true;
        assert!(!spline(&held), "it rounds its corners itself");

        // A Cable feature's own corner radius asks for corners; a route that says is smooth.
        held.anchors[1].round = false;
        let mut doc = doc.clone();
        doc.add_feature(crate::FeatureKind::CableBody { route: 1, corner_radius: Some(12.0) }, None).unwrap();
        assert!(!doc.route_uses_spline(&held, &held.anchors));
        assert!(doc.route_uses_spline(&CableRoute { curve: Some(RouteCurve::Spline), ..held.clone() }, &held.anchors));
        doc.features.last_mut().unwrap().suppressed = true;
        assert!(doc.route_uses_spline(&held, &held.anchors));
    }

    /// A branch stays with the place it starts from through each kind of parent edit, moves with
    /// a split point that was moved, and is not guessed at where the split was taken out.
    #[test]
    fn a_split_stays_with_its_place_when_the_parent_anchors_change() {
        let (a, b, c, d) = (pt(0.0, 0.0), pt(50.0, 0.0), pt(100.0, 0.0), pt(75.0, 9.0));
        let on = |list: &[&RouteAnchor]| list.iter().map(|&x| x.clone()).collect::<Vec<_>>();
        let old = on(&[&a, &b, &c]);
        let own = (false, false);
        assert_eq!(moved_split(&old, &on(&[&a, &d, &b, &c]), own, 1), Some(2), "one added before it");
        assert_eq!(moved_split(&old, &on(&[&b, &c]), own, 1), Some(0), "the one before it taken out");
        assert_eq!(moved_split(&old, &on(&[&c, &b, &a]), own, 2), Some(0), "reversed");
        assert_eq!(moved_split(&old, &on(&[&a, &d, &c]), own, 1), Some(1), "the split itself moved");
        assert_eq!(moved_split(&old, &on(&[&a, &c]), own, 1), None, "taken out");
        assert_eq!(moved_split(&old, &on(&[&a, &c, &d]), own, 1), None, "taken out, and another added at the end");
        // The parent attached to a parent of its own, and detached again.
        assert_eq!(moved_split(&old, &on(&[&d, &a, &b, &c]), (false, true), 1), Some(2));
        assert_eq!(moved_split(&on(&[&d, &a, &b]), &on(&[&a, &b]), (true, false), 2), Some(1));
        assert_eq!(moved_split(&on(&[&d, &a]), &on(&[&c, &a]), (true, true), 0), Some(0), "the inherited start, wherever it is");
        // A loop through one place twice: the same pass of it.
        assert_eq!(moved_split(&on(&[&a, &b, &a]), &on(&[&a, &d, &b, &a]), own, 2), Some(3));
        assert_eq!(moved_split(&old, &on(&[&b, &a, &b]), own, 1), None, "two could be it");
        // The same numbers on another part are another place.
        let other = RouteAnchor { occurrence: vec![7], component: 2, ..b.clone() };
        assert_eq!(moved_split(&old, &on(&[&a, &c, &other]), own, 1), None);
        assert_eq!(moved_split(&old, &old, own, 9), None);
    }
}
