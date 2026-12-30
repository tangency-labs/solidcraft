//! A wire harness laid through a machine: its nodes, the segments between them, its clips and
//! the wires through it. The design rules, the nailboard and the build guide all read this.

use std::collections::{BTreeMap, BTreeSet};

pub use cad_geom::harness_bundle::HarnessError;
use cad_geom::path::PathSpan;
use cad_values::Vec3;

use crate::bundle::{BundleSizing, CoveringSpec, required_bend_radius_mm};
use crate::netlist::{HarnessNetlist, SegmentEdge, WireAssignment, assign_wires_to_segments};

/// Clip hardware.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClipKind {
    /// A cushioned metal P-clamp on an M4 bolt.
    #[default]
    PClamp,
    /// A saddle printed with the part, closed by a zip tie.
    PrintedSaddle,
    /// A cable tie on a fir-tree stud pushed into a hole.
    FirTree,
    /// A zip tie through two slots in sheet metal.
    ZipTieBridge,
    /// A rubber grommet in a panel hole.
    Grommet,
}

impl ClipKind {
    /// Its identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PClamp => "p_clamp",
            Self::PrintedSaddle => "printed_saddle",
            Self::FirTree => "fir_tree",
            Self::ZipTieBridge => "zip_tie_bridge",
            Self::Grommet => "grommet",
        }
    }

    /// The kind an identifier or common name stands for, whatever its case.
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
            "p_clamp" | "pclamp" | "adel" => Some(Self::PClamp),
            "printed_saddle" | "saddle" | "comb" | "printed_comb" => Some(Self::PrintedSaddle),
            "fir_tree" | "firtree" | "push_mount" => Some(Self::FirTree),
            "zip_tie_bridge" | "ziptie_bridge" | "zip_tie" | "tie_bridge" => Some(Self::ZipTieBridge),
            "grommet" | "edge_guard" | "bushing" => Some(Self::Grommet),
            _ => None,
        }
    }

    /// Its name in a parts table.
    pub fn display_label(self) -> &'static str {
        match self {
            Self::PClamp => "P-Clamp (M4 Bolted)",
            Self::PrintedSaddle => "Integral Printed Saddle + Zip-Tie",
            Self::FirTree => "Ø6.5 mm Fir-Tree Tie",
            Self::ZipTieBridge => "Dual-Slot Zip-Tie Bridge",
            Self::Grommet => "EPDM Snap-In Grommet",
        }
    }

    /// Whether a bolt holds it.
    pub fn is_bolted(self) -> bool {
        self == Self::PClamp
    }
}

/// A clip a segment runs through.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipStation {
    /// The clip's tag.
    pub tag: String,
    /// How far along the segment it is (mm).
    pub station_mm: f64,
    /// The thickest bundle it holds (mm), where known.
    pub max_bundle_od_mm: Option<f64>,
    /// Whether it grips the bundle, and does not only guide it.
    pub is_strain_relief: bool,
}

/// What is at a node of the harness.
#[derive(Clone, Debug, PartialEq)]
pub enum NodeKind {
    /// A connector.
    Port {
        /// Its reference designator.
        refdes: String,
        /// The direction its wires leave in.
        exit: Vec3,
        /// How far they run straight (mm).
        stub_mm: f64,
        /// The normal of the pad it sits on, where known.
        pad_normal: Option<Vec3>,
    },
    /// A clip.
    Clip {
        /// Its tag.
        tag: String,
        /// The thickest bundle it holds (mm), where known.
        max_bundle_od_mm: Option<f64>,
        /// Whether it grips the bundle, and does not only guide it.
        is_strain_relief: bool,
    },
    /// Where the harness branches.
    Branch,
    /// A point it is led through.
    Waypoint,
}

/// A node of the harness.
#[derive(Clone, Debug, PartialEq)]
pub struct HarnessNode {
    /// Its ID.
    pub id: String,
    /// Where it is (mm).
    pub position: Vec3,
    /// What is there.
    pub kind: NodeKind,
}

/// A stretch of bundle between two nodes.
#[derive(Clone, Debug, PartialEq)]
pub struct HarnessSegment {
    /// Its ID.
    pub id: String,
    /// The node it starts at.
    pub from_node: String,
    /// The node it ends at.
    pub to_node: String,
    /// Its centreline (mm).
    pub spans: Vec<PathSpan>,
    /// The length of that (mm).
    pub length_mm: f64,
    /// How thick and heavy it is.
    pub sizing: BundleSizing,
    /// Its covering.
    pub covering: Option<CoveringSpec>,
    /// Whether it flexes in use.
    pub is_dynamic: bool,
    /// The least radius its centreline may bend to (mm).
    pub required_bend_radius_mm: f64,
    /// The clips along it, its end nodes aside.
    pub clips: Vec<ClipStation>,
}

impl HarnessSegment {
    /// A static segment without clips. It may bend to `min_bend_factor` outer diameters, or less
    /// tightly where its covering needs that.
    ///
    /// # Errors
    ///
    /// A centreline with no spans or no finite length, or a bundle with no diameter.
    pub fn new(
        id: impl Into<String>,
        [from_node, to_node]: [&str; 2],
        spans: Vec<PathSpan>,
        sizing: BundleSizing,
        covering: Option<CoveringSpec>,
        min_bend_factor: f64,
    ) -> Result<HarnessSegment, HarnessError> {
        let id = id.into();
        let refuse = |reason: &str| HarnessError::new("harness segment", format!("`{id}` {reason}"));
        let length_mm: f64 = spans.iter().map(|span| span.length().unwrap_or(f64::NAN)).sum();
        if !(length_mm.is_finite() && length_mm > 0.0) {
            return Err(refuse("has no length"));
        }
        if !(sizing.bundle_od_mm.is_finite() && sizing.bundle_od_mm > 0.0) {
            return Err(refuse("has no diameter"));
        }
        let required_bend_radius_mm = required_bend_radius_mm(sizing.bundle_od_mm, covering.as_ref(), min_bend_factor, None);
        Ok(HarnessSegment {
            id,
            from_node: from_node.into(),
            to_node: to_node.into(),
            spans,
            length_mm,
            sizing,
            covering,
            is_dynamic: false,
            required_bend_radius_mm,
            clips: Vec::new(),
        })
    }

    /// The direction it leaves one of its end nodes in.
    pub fn leaving(&self, node: &str) -> Option<Vec3> {
        if self.from_node == node {
            self.spans.first()?.tangents().map(|(start, _)| start)
        } else if self.to_node == node {
            self.spans.last()?.tangents().map(|(_, end)| -end)
        } else {
            None
        }
    }

    /// Its other end node.
    pub fn far_node(&self, node: &str) -> Option<&str> {
        if self.from_node == node {
            Some(&self.to_node)
        } else if self.to_node == node {
            Some(&self.from_node)
        } else {
            None
        }
    }

    /// The point `station_mm` along it.
    pub fn point_at(&self, station_mm: f64) -> Option<Vec3> {
        let mut left = station_mm.clamp(0.0, self.length_mm);
        for (i, span) in self.spans.iter().enumerate() {
            let length = span.length()?;
            if left <= length || i + 1 == self.spans.len() {
                let fraction = if length > 0.0 { (left / length).min(1.0) } else { 0.0 };
                return span.along(fraction).map(|(point, _)| point);
            }
            left -= length;
        }
        None
    }
}

/// A harness.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Harness {
    /// Its nodes.
    pub nodes: Vec<HarnessNode>,
    /// The segments between them.
    pub segments: Vec<HarnessSegment>,
    /// Its connectors and wires.
    pub netlist: HarnessNetlist,
    /// The way of each wire through the segments.
    pub assignment: WireAssignment,
}

impl Harness {
    /// The harness, with the way of each of the netlist's wires found through it.
    ///
    /// # Errors
    ///
    /// What [`Harness::check`] refuses.
    pub fn new(nodes: Vec<HarnessNode>, segments: Vec<HarnessSegment>, netlist: HarnessNetlist) -> Result<Harness, HarnessError> {
        let ports = port_nodes(&nodes);
        let assignment = assign_wires_to_segments(&netlist, &ports, &segment_edges(&segments), None);
        Harness { nodes, segments, netlist, assignment }.checked()
    }

    /// The harness, its wires on the ways `assignment` found them through all of a design. A wire
    /// whose way runs through a segment that is not among `segments` has none here.
    ///
    /// # Errors
    ///
    /// What [`Harness::check`] refuses.
    pub fn assigned(
        nodes: Vec<HarnessNode>,
        segments: Vec<HarnessSegment>,
        netlist: HarnessNetlist,
        assignment: WireAssignment,
    ) -> Result<Harness, HarnessError> {
        let here: BTreeSet<String> = segments.iter().map(|s| s.id.clone()).collect();
        let assignment = assignment.within(&here);
        Harness { nodes, segments, netlist, assignment }.checked()
    }

    fn checked(self) -> Result<Harness, HarnessError> {
        self.check()?;
        Ok(self)
    }

    /// Whether it holds together.
    ///
    /// # Errors
    ///
    /// Two nodes, segments or placed connectors of one name, a segment to a node that is not
    /// there, a place that is not finite, or a clip that is not on its segment.
    pub fn check(&self) -> Result<(), HarnessError> {
        let refuse = |reason: String| Err(HarnessError::new("harness", reason));
        let (mut nodes, mut ports, mut segments) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for node in &self.nodes {
            if !nodes.insert(node.id.as_str()) {
                return refuse(format!("two nodes are named `{}`", node.id));
            }
            if !node.position.is_finite() {
                return refuse(format!("node `{}` has no finite place", node.id));
            }
            if let NodeKind::Port { refdes, exit, stub_mm, .. } = &node.kind {
                if !ports.insert(refdes.as_str()) {
                    return refuse(format!("connector `{refdes}` is placed twice"));
                }
                if !(exit.is_finite() && *exit != Vec3::ZERO && stub_mm.is_finite()) {
                    return refuse(format!("connector `{refdes}` has no exit direction or straight length"));
                }
            }
        }
        for segment in &self.segments {
            if !segments.insert(segment.id.as_str()) {
                return refuse(format!("two segments are named `{}`", segment.id));
            }
            for end in [&segment.from_node, &segment.to_node] {
                if !nodes.contains(end.as_str()) {
                    return refuse(format!("segment `{}` ends at `{end}`, which is no node", segment.id));
                }
            }
            if !(segment.length_mm.is_finite() && segment.length_mm > 0.0 && segment.sizing.bundle_od_mm > 0.0) {
                return refuse(format!("segment `{}` has no length or no diameter", segment.id));
            }
            if !(segment.sizing.bundle_od_mm.is_finite() && segment.required_bend_radius_mm.is_finite()) {
                return refuse(format!("segment `{}` has no finite diameter or bend radius", segment.id));
            }
            let on = -1e-3..=segment.length_mm + 1e-3;
            if let Some(clip) = segment.clips.iter().find(|c| !on.contains(&c.station_mm)) {
                return refuse(format!("clip `{}` is not on segment `{}`", clip.tag, segment.id));
            }
        }
        Ok(())
    }

    /// A node by its ID.
    pub fn node(&self, id: &str) -> Option<&HarnessNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// The segments that end at a node.
    pub fn segments_at<'a>(&'a self, node: &'a str) -> impl Iterator<Item = &'a HarnessSegment> {
        self.segments.iter().filter(move |s| s.from_node == node || s.to_node == node)
    }
}

/// The node of each placed connector, by reference designator.
pub fn port_nodes(nodes: &[HarnessNode]) -> BTreeMap<String, String> {
    let port = |n: &HarnessNode| match &n.kind {
        NodeKind::Port { refdes, .. } => Some((refdes.clone(), n.id.clone())),
        _ => None,
    };
    nodes.iter().filter_map(port).collect()
}

/// The segments as the edges wires are routed along.
pub fn segment_edges(segments: &[HarnessSegment]) -> Vec<SegmentEdge> {
    let edge = |s: &HarnessSegment| SegmentEdge { segment_id: s.id.clone(), nodes: [s.from_node.clone(), s.to_node.clone()], length_mm: s.length_mm };
    segments.iter().map(edge).collect()
}

/// The hole or slots a clip needs in the part it is fixed to.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipMountingHole {
    /// The clip's tag.
    pub clip_tag: String,
    /// The part.
    pub frame_body: String,
    /// The point of the part's face under the clip (mm).
    pub surface_point_mm: Vec3,
    /// The middle of the hole, or of the two slots (mm).
    pub hole_mm: Vec3,
    /// The outward normal of the face there.
    pub surface_normal: Vec3,
    /// How far the bundle's centreline stands off the face (mm).
    pub clip_offset_mm: f64,
    /// The hole's diameter (mm); 0 for slots.
    pub hole_diameter_mm: f64,
    /// Whether the hole is far enough from the part's edges.
    pub edge_margin_ok: bool,
    /// The hardware.
    pub clip_kind: ClipKind,
    /// The length and width of each slot (mm).
    pub slot_size_mm: Option<[f64; 2]>,
}

/// Harnesses to test with.
#[cfg(test)]
pub(crate) mod samples {
    use super::*;
    use crate::bundle::BundleSizing;
    use crate::netlist::{LogicalCable, LogicalConnector, LogicalWire, NetConnection};
    use crate::wire_table::{InsulationType, WireGauge};

    pub fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    pub fn od(bundle_od_mm: f64) -> BundleSizing {
        BundleSizing { wire_count: 1, core_od_mm: bundle_od_mm, bundle_od_mm, ..BundleSizing::default() }
    }

    pub fn port(id: &str, position: Vec3, exit: Vec3) -> HarnessNode {
        let kind = NodeKind::Port { refdes: format!("J_{id}"), exit, stub_mm: 10.0, pad_normal: None };
        HarnessNode { id: id.into(), position, kind }
    }

    pub fn node(id: &str, position: Vec3, kind: NodeKind) -> HarnessNode {
        HarnessNode { id: id.into(), position, kind }
    }

    /// A straight segment between two nodes.
    pub fn straight(id: &str, from: &HarnessNode, to: &HarnessNode, od_mm: f64) -> HarnessSegment {
        let spans = vec![PathSpan::Line { a: from.position, b: to.position }];
        HarnessSegment::new(id, [&from.id, &to.id], spans, od(od_mm), None, 4.0).unwrap()
    }

    /// One wire per `(cable, gauge, from, to)`, on pin 1 of both connectors.
    pub fn netlist(wires: &[(&str, u8, &str, &str)]) -> HarnessNetlist {
        let mut net = HarnessNetlist::default();
        for &(cable, awg, from, to) in wires {
            for refdes in [from, to] {
                let mut connector = LogicalConnector { refdes: refdes.into(), ..LogicalConnector::default() };
                connector.meta.pincount = 2;
                net.connectors.entry(refdes.into()).or_insert(connector);
            }
            let (gauge, insulation) = (WireGauge::Awg(awg), InsulationType::Silicone);
            let wire = LogicalWire { index: 1, color: "RD".into(), gauge, insulation, od_override_mm: None, shielded: false };
            net.cables.insert(
                cable.into(),
                LogicalCable {
                    id: cable.into(),
                    gauge,
                    insulation,
                    declared_length_m: None,
                    wirecount: 1,
                    wires: vec![wire],
                    shield: false,
                    cable_type: String::new(),
                    mpn: String::new(),
                    notes: String::new(),
                },
            );
            net.connections.push(NetConnection {
                from_refdes: from.into(),
                from_pin: 1,
                cable_id: cable.into(),
                wire_index: 1,
                to_refdes: to.into(),
                to_pin: 1,
            });
        }
        net
    }
}

#[cfg(test)]
mod tests {
    use super::samples::*;
    use super::*;

    #[test]
    fn a_harness_finds_the_way_of_its_wires() {
        let (a, b) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), port("B", v(100.0, 0.0, 0.0), -Vec3::X));
        let run = straight("S", &a, &b, 4.0);
        assert_eq!(run.leaving("B"), Some(-Vec3::X));
        assert_eq!(run.point_at(25.0), Some(v(25.0, 0.0, 0.0)));
        let harness = Harness::new(vec![a, b], vec![run], netlist(&[("W1", 20, "J_A", "J_B")])).unwrap();
        assert_eq!(harness.assignment.routed[0].segment_ids, ["S"]);
        assert!(harness.assignment.unrouted.is_empty());
    }

    #[test]
    fn a_harness_that_does_not_hold_together_is_refused() {
        let (a, b) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), port("B", v(100.0, 0.0, 0.0), -Vec3::X));
        let run = straight("S", &a, &b, 4.0);
        let refused = |nodes: Vec<HarnessNode>, segments: Vec<HarnessSegment>, why: &str| {
            let error = Harness::new(nodes, segments, HarnessNetlist::default()).unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
        };
        refused(vec![a.clone(), a.clone()], vec![], "two nodes are named `A`");
        refused(vec![a.clone()], vec![run.clone()], "which is no node");
        refused(vec![a.clone(), b.clone()], vec![run.clone(), run.clone()], "two segments");
        for station_mm in [101.0, -1.0, f64::NAN] {
            let mut clipped = run.clone();
            clipped.clips.push(ClipStation { tag: "C".into(), station_mm, max_bundle_od_mm: None, is_strain_relief: false });
            refused(vec![a.clone(), b.clone()], vec![clipped], "clip `C` is not on");
        }
    }

    #[test]
    fn clip_kinds_read_back() {
        for kind in [ClipKind::PClamp, ClipKind::PrintedSaddle, ClipKind::FirTree, ClipKind::ZipTieBridge, ClipKind::Grommet] {
            assert_eq!(ClipKind::parse_str(kind.as_str()), Some(kind));
        }
        assert_eq!(ClipKind::parse_str(" Fir-Tree "), Some(ClipKind::FirTree));
        assert_eq!(ClipKind::parse_str("tape"), None);
    }
}
