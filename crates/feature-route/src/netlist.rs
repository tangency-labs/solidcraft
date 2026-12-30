//! Logical harness netlist, connector/cable metadata, shortest-path wire routing on a 3D graph,
//! BOM rollup, and factory-standard From-To wire cut-list generation.

use std::collections::{BTreeMap, BTreeSet};

use crate::bundle::{ConductorSpec, CoveringKind, CoveringSpec};
use crate::wire_table::{CutWire, InsulationType, WireGauge, WireSpoolRow, copper_mass_g_per_m, strip_length_mm, wire_spools};

/// Contact surface plating for Tin↔Gold parity DRC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContactPlating {
    /// Tin or Matte-Tin plating (must not mate with Gold).
    Tin,
    /// Gold flash or selective Gold plating (must not mate with Tin).
    Gold,
    /// Silver plating (high-current contacts).
    Silver,
    /// Nickel plating.
    Nickel,
}

impl ContactPlating {
    /// Parse plating name (case-insensitive).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tin" | "sn" | "matte_tin" | "matte-tin" => Some(Self::Tin),
            "gold" | "au" | "selective_gold" | "gold_flash" => Some(Self::Gold),
            "silver" | "ag" => Some(Self::Silver),
            "nickel" | "ni" => Some(Self::Nickel),
            _ => None,
        }
    }

    /// Display label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Tin => "Tin",
            Self::Gold => "Gold",
            Self::Silver => "Silver",
            Self::Nickel => "Nickel",
        }
    }

    /// True if pairing `self` with `other` causes galvanic fretting corrosion (Tin ↔ Gold).
    pub const fn mismatches(self, other: Self) -> bool {
        matches!((self, other), (Self::Tin, Self::Gold) | (Self::Gold, Self::Tin))
    }
}

/// Electrical and catalog metadata for a connector (shared by WireViz and `HarnessPort`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectorMeta {
    /// Human-readable connector family/description, e.g. `"Molex Mini-Fit BMI 8P Receptacle"`.
    pub connector_type: String,
    /// Gender / subtype, e.g. `"female"`, `"male"`, `"M8 Ring"`.
    pub subtype: Option<String>,
    /// Manufacturer name, e.g. `"Molex"`.
    pub manufacturer: String,
    /// Manufacturer part number, e.g. `"15-06-0080"`.
    pub mpn: String,
    /// Optional crimp terminal / contact MPN for From-To tables and BOM.
    pub terminal_mpn: Option<String>,
    /// Cavity / pin count.
    pub pincount: u32,
    /// Pin labels in 1-based pin order (`pin 1` = index 0).
    pub pinlabels: Vec<String>,
    /// Housing color code (IEC 60757 or text).
    pub color: Option<String>,
    /// Contact plating (used for Tin↔Gold parity DRC).
    pub plating: Option<ContactPlating>,
    /// Free-form engineering notes.
    pub notes: String,
}

impl ConnectorMeta {
    /// Pin label for a 1-based pin number, falling back to `"Pin N"`.
    pub fn pin_label(&self, pin: u32) -> String {
        if pin >= 1
            && let Some(lbl) = self.pinlabels.get((pin - 1) as usize)
            && !lbl.is_empty()
        {
            return lbl.clone();
        }
        format!("Pin {pin}")
    }

    /// Whether it is bolted to a stud: its type, part number or subtype says ring, stud or lug.
    /// "Lug" counts only as a word, so a plug is none.
    pub fn is_ring_lug(&self) -> bool {
        let text = format!("{} {} {}", self.connector_type, self.mpn, self.subtype.as_deref().unwrap_or("")).to_ascii_lowercase();
        text.contains("stud") || text.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| matches!(word, "ring" | "rings" | "lug" | "lugs"))
    }
}

/// Logical connector entry in the harness netlist.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogicalConnector {
    /// Reference designator (WireViz key), e.g. `"J_BAY_BMI_BASE"`.
    pub refdes: String,
    /// Catalog and pinout metadata.
    pub meta: ConnectorMeta,
}

/// One conductor inside a logical cable/loom.
#[derive(Clone, Debug, PartialEq)]
pub struct LogicalWire {
    /// 1-based wire index within its parent cable.
    pub index: u32,
    /// IEC 60757 color code (e.g. `"RD"`).
    pub color: String,
    /// Conductor gauge (inherited from cable unless overridden).
    pub gauge: WireGauge,
    /// Insulation class.
    pub insulation: InsulationType,
    /// Optional explicit jacket OD (mm).
    pub od_override_mm: Option<f64>,
    /// Whether this conductor is shielded.
    pub shielded: bool,
}

/// Logical cable or multi-conductor loom imported from WireViz or authored natively.
#[derive(Clone, Debug, PartialEq)]
pub struct LogicalCable {
    /// Cable designator (WireViz key), e.g. `"W_UMB_SIG"`.
    pub id: String,
    /// Nominal conductor gauge.
    pub gauge: WireGauge,
    /// Insulation type (inferred from `cable_type` if not set).
    pub insulation: InsulationType,
    /// WireViz `length` in metres if declared in YAML.
    pub declared_length_m: Option<f64>,
    /// Conductor count.
    pub wirecount: u32,
    /// Per-wire definitions (length `wirecount`).
    pub wires: Vec<LogicalWire>,
    /// Whether the cable carries an overall shield.
    pub shield: bool,
    /// Free-form cable construction type, e.g. `"Ultra-Flex 680-Strand Silicone (DYNAMIC)"`.
    pub cable_type: String,
    /// Optional manufacturer part number.
    pub mpn: String,
    /// Free-form engineering notes.
    pub notes: String,
}

impl LogicalCable {
    /// True if the cable description marks it as crossing a dynamic/flexing zone.
    pub fn is_marked_dynamic(&self) -> bool {
        let up = self.cable_type.to_ascii_uppercase();
        let notes_up = self.notes.to_ascii_uppercase();
        up.contains("DYNAMIC") || notes_up.contains("DYNAMIC") || notes_up.contains("FOLD")
    }
}

/// A pin-to-pin wired connection `[from_refdes:from_pin, cable_id:wire_index, to_refdes:to_pin]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetConnection {
    /// Source connector refdes.
    pub from_refdes: String,
    /// Source 1-based pin number.
    pub from_pin: u32,
    /// Cable identifier.
    pub cable_id: String,
    /// 1-based wire index inside `cable_id`.
    pub wire_index: u32,
    /// Destination connector refdes.
    pub to_refdes: String,
    /// Destination 1-based pin number.
    pub to_pin: u32,
}

/// A direct zero-wire connector-to-connector mate (`[A: [1-8], ===, B: [1-8]]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectorMate {
    /// First connector refdes.
    pub a_refdes: String,
    /// Mated pin numbers on connector A.
    pub a_pins: Vec<u32>,
    /// Second connector refdes.
    pub b_refdes: String,
    /// Mated pin numbers on connector B.
    pub b_pins: Vec<u32>,
}

/// Harness document metadata (synced with WireViz `metadata`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HarnessMetadata {
    /// Drawing / harness title.
    pub title: String,
    /// Part number, e.g. `"HARN-005"`.
    pub pn: String,
    /// Revision letter or number, e.g. `"G"`.
    pub revision: String,
    /// Author string.
    pub author: String,
    /// Date string.
    pub date: String,
    /// Engineering notes.
    pub notes: String,
}

/// Complete logical harness netlist stored on a SolidCraft `Document`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HarnessNetlist {
    /// Harness-level metadata.
    pub metadata: HarnessMetadata,
    /// Connectors keyed by refdes (BTreeMap for deterministic ordering).
    pub connectors: BTreeMap<String, LogicalConnector>,
    /// Cables keyed by cable ID.
    pub cables: BTreeMap<String, LogicalCable>,
    /// Pin-to-pin wired connections.
    pub connections: Vec<NetConnection>,
    /// Direct connector-to-connector mates (`===`).
    pub mates: Vec<ConnectorMate>,
}

impl HarnessNetlist {
    /// True when the netlist has no connectors, cables, connections, or mates.
    pub fn is_empty(&self) -> bool {
        self.connectors.is_empty() && self.cables.is_empty() && self.connections.is_empty() && self.mates.is_empty()
    }

    /// Merge `other` into `self` (updating existing connectors/cables by key and replacing connections
    /// if `replace` is true or deduplicating otherwise).
    pub fn merge(&mut self, other: HarnessNetlist, replace: bool) {
        if replace {
            *self = other;
            return;
        }
        if !other.metadata.title.is_empty() {
            self.metadata.title = other.metadata.title;
        }
        if !other.metadata.pn.is_empty() {
            self.metadata.pn = other.metadata.pn;
        }
        if !other.metadata.revision.is_empty() {
            self.metadata.revision = other.metadata.revision;
        }
        if !other.metadata.author.is_empty() {
            self.metadata.author = other.metadata.author;
        }
        if !other.metadata.date.is_empty() {
            self.metadata.date = other.metadata.date;
        }
        if !other.metadata.notes.is_empty() {
            self.metadata.notes = other.metadata.notes;
        }
        for (k, v) in other.connectors {
            self.connectors.insert(k, v);
        }
        for (k, v) in other.cables {
            self.cables.insert(k, v);
        }
        for conn in other.connections {
            if !self.connections.contains(&conn) {
                self.connections.push(conn);
            }
        }
        for mate in other.mates {
            if !self.mates.contains(&mate) {
                self.mates.push(mate);
            }
        }
    }

    /// Count how many wires in the netlist touch `refdes`.
    pub fn bound_wire_count(&self, refdes: &str) -> usize {
        self.connections.iter().filter(|c| c.from_refdes == refdes || c.to_refdes == refdes).count()
    }
}

/// Routing result for one logical wire over a 3D harness graph.
#[derive(Clone, Debug, PartialEq)]
pub struct RoutedWire {
    /// The underlying pin-to-pin connection.
    pub connection: NetConnection,
    /// Ordered segment IDs traversed from `from_refdes` to `to_refdes`.
    pub segment_ids: Vec<String>,
    /// Wire color code.
    pub color: String,
    /// Wire gauge.
    pub gauge: WireGauge,
    /// Wire insulation.
    pub insulation: InsulationType,
    /// Optional OD override (mm).
    pub od_override_mm: Option<f64>,
    /// Shielded flag.
    pub shielded: bool,
}

impl RoutedWire {
    /// Its id, `cable:index`.
    pub fn wire_id(&self) -> String {
        format!("{}:{}", self.connection.cable_id, self.connection.wire_index)
    }

    /// It as a conductor of a bundle.
    pub fn conductor(&self) -> ConductorSpec {
        ConductorSpec {
            wire_id: self.wire_id(),
            gauge: self.gauge,
            insulation: self.insulation,
            od_override_mm: self.od_override_mm,
            shielded: self.shielded,
            color: self.color.clone(),
        }
    }
}

/// A segment of a harness as a way for wires, between two of its nodes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SegmentEdge {
    /// Segment ID.
    pub segment_id: String,
    /// The nodes at its ends.
    pub nodes: [String; 2],
    /// Its length (mm).
    pub length_mm: f64,
}

/// The segments of the shortest way between two nodes, in order. `None` where no way joins them.
pub fn shortest_segment_path(edges: &[SegmentEdge], start_node: &str, goal_node: &str) -> Option<Vec<String>> {
    // The bits of floats that are not negative sort as the floats do.
    let key = |length: f64| length.max(0.0).to_bits();
    let mut beside: BTreeMap<&str, Vec<(&str, &SegmentEdge)>> = BTreeMap::new();
    for edge in edges {
        let [a, b] = &edge.nodes;
        beside.entry(a).or_default().push((b, edge));
        beside.entry(b).or_default().push((a, edge));
    }
    let mut reached: BTreeMap<&str, (f64, Option<(&str, &str)>)> = BTreeMap::from([(start_node, (0.0, None))]);
    let mut open = BTreeSet::from([(key(0.0), start_node)]);
    while let Some((at, node)) = open.pop_first() {
        if node == goal_node {
            break;
        }
        for &(next, edge) in beside.get(node).into_iter().flatten() {
            let length = f64::from_bits(at) + edge.length_mm.max(0.0);
            let known = reached.get(next).map(|(length, _)| *length);
            if known.is_none_or(|known| length < known) {
                if let Some(known) = known {
                    open.remove(&(key(known), next));
                }
                reached.insert(next, (length, Some((node, edge.segment_id.as_str()))));
                open.insert((key(length), next));
            }
        }
    }
    let mut path = Vec::new();
    let mut from = reached.get(goal_node)?.1;
    while let Some((node, segment)) = from {
        path.push(segment.to_string());
        from = reached.get(node)?.1;
    }
    path.reverse();
    Some(path)
}

/// Why a wire has no way through the harness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnroutedReason {
    /// The connector it starts at is not placed.
    FromNotPlaced,
    /// The connector it ends at is not placed.
    ToNotPlaced,
    /// No segments join its two connectors.
    NoWay,
}

/// A wire with no way through the harness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnroutedWire {
    /// The wire.
    pub connection: NetConnection,
    /// Why.
    pub reason: UnroutedReason,
}

/// The ways of a netlist's wires through a harness.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WireAssignment {
    /// The wires that have one, in the netlist's order.
    pub routed: Vec<RoutedWire>,
    /// Those through each segment, by segment ID.
    pub per_segment: BTreeMap<String, Vec<RoutedWire>>,
    /// The wires that have none.
    pub unrouted: Vec<UnroutedWire>,
}

impl WireAssignment {
    /// The ways that run through `segments` alone; a wire that needs another has none.
    pub fn within(mut self, segments: &BTreeSet<String>) -> WireAssignment {
        let here = |wire: &RoutedWire| wire.segment_ids.iter().all(|id| segments.contains(id));
        let (routed, cut): (Vec<_>, Vec<_>) = self.routed.into_iter().partition(here);
        self.unrouted.extend(cut.into_iter().map(|wire| UnroutedWire { connection: wire.connection, reason: UnroutedReason::NoWay }));
        for wires in self.per_segment.values_mut() {
            wires.retain(here);
        }
        self.per_segment.retain(|_, wires| !wires.is_empty());
        WireAssignment { routed, ..self }
    }
}

/// Finds the way of each wire, or of those of `cable_filter`'s cables, through the harness: the
/// shortest from connector to connector. `port_nodes` has the node of each placed connector.
pub fn assign_wires_to_segments(
    netlist: &HarnessNetlist,
    port_nodes: &BTreeMap<String, String>,
    edges: &[SegmentEdge],
    cable_filter: Option<&[String]>,
) -> WireAssignment {
    let mut out = WireAssignment::default();
    for conn in netlist.connections.iter().filter(|c| cable_filter.is_none_or(|f| f.contains(&c.cable_id))) {
        let way = match (port_nodes.get(&conn.from_refdes), port_nodes.get(&conn.to_refdes)) {
            (None, _) => Err(UnroutedReason::FromNotPlaced),
            (_, None) => Err(UnroutedReason::ToNotPlaced),
            (Some(from), Some(to)) => shortest_segment_path(edges, from, to).ok_or(UnroutedReason::NoWay),
        };
        let segment_ids = match way {
            Ok(ids) => ids,
            Err(reason) => {
                out.unrouted.push(UnroutedWire { connection: conn.clone(), reason });
                continue;
            }
        };
        let cable = netlist.cables.get(&conn.cable_id);
        let wire = cable.and_then(|c| c.wires.iter().find(|w| w.index == conn.wire_index));
        let routed = RoutedWire {
            connection: conn.clone(),
            segment_ids,
            color: wire.map_or_else(|| "BK".to_string(), |w| w.color.clone()),
            gauge: wire.map(|w| w.gauge).or_else(|| cable.map(|c| c.gauge)).unwrap_or_default(),
            insulation: wire.map(|w| w.insulation).or_else(|| cable.map(|c| c.insulation)).unwrap_or_default(),
            od_override_mm: wire.and_then(|w| w.od_override_mm),
            shielded: wire.is_some_and(|w| w.shielded) || cable.is_some_and(|c| c.shield),
        };
        for id in &routed.segment_ids {
            out.per_segment.entry(id.clone()).or_default().push(routed.clone());
        }
        out.routed.push(routed);
    }
    out
}

/// One row of a factory-standard From-To wire cut list (compatible with Komax / Schleuniger / PCBWay).
#[derive(Clone, Debug, PartialEq)]
pub struct FromToRow {
    /// Unique wire identifier, e.g. `"W_UMB_SIG:1"`.
    pub wire_id: String,
    /// Parent cable / loom ID.
    pub cable_id: String,
    /// Source connector refdes.
    pub from_refdes: String,
    /// Source 1-based pin number.
    pub from_pin: u32,
    /// Source pin signal name.
    pub from_pin_label: String,
    /// Source crimp terminal MPN (if known).
    pub from_terminal_mpn: String,
    /// Destination connector refdes.
    pub to_refdes: String,
    /// Destination 1-based pin number.
    pub to_pin: u32,
    /// Destination pin signal name.
    pub to_pin_label: String,
    /// Destination crimp terminal MPN (if known).
    pub to_terminal_mpn: String,
    /// Wire gauge display label, e.g. `"22 AWG"`.
    pub gauge: String,
    /// IEC 60757 color code, e.g. `"RD"`.
    pub color: String,
    /// Recommended UL wire style.
    pub ul_style: String,
    /// Raw 3D arc length summed across traversed segments (mm).
    pub measured_3d_mm: f64,
    /// Final cut length including slack and internal connector strip allowances, rounded up (mm).
    pub cut_length_mm: f64,
    /// Strip length at End A (mm).
    pub strip_a_mm: f64,
    /// Strip length at End B (mm).
    pub strip_b_mm: f64,
    /// Whether conductor is shielded.
    pub shielded: bool,
    /// Wire label text printed on sleeve/flag at both ends.
    pub label_text: String,
}

/// Connector BOM rollup row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BomConnectorRow {
    /// Reference designator.
    pub refdes: String,
    /// Connector type / description.
    pub connector_type: String,
    /// Manufacturer.
    pub manufacturer: String,
    /// Manufacturer part number.
    pub mpn: String,
    /// Crimp terminal MPN (if specified).
    pub terminal_mpn: String,
    /// Total cavities.
    pub pincount: u32,
    /// Populated wire terminations on this connector.
    pub populated_pins: u32,
    /// Contact plating label if specified.
    pub plating: String,
}

/// Covering / sleeving BOM rollup row.
#[derive(Clone, Debug, PartialEq)]
pub struct BomCoveringRow {
    /// Segment ID covered.
    pub segment_id: String,
    /// Covering type label.
    pub covering_kind: String,
    /// Optional color.
    pub color: String,
    /// Optional MPN.
    pub mpn: String,
    /// Required nominal sleeve ID (mm, sized slightly over core OD).
    pub nominal_id_mm: f64,
    /// Cut length of sleeving (mm).
    pub cut_length_mm: f64,
}

/// Complete harness BOM + From-To cut list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HarnessBom {
    /// Harness name.
    pub harness_name: String,
    /// From-To wire cut list.
    pub wires: Vec<FromToRow>,
    /// Aggregated wire spool purchasing list.
    pub wire_spools: Vec<WireSpoolRow>,
    /// Connector BOM list.
    pub connectors: Vec<BomConnectorRow>,
    /// Sleeving / covering BOM list.
    pub coverings: Vec<BomCoveringRow>,
    /// Per-cable longest-wire cut length in metres (used by `harness.wireviz.sync`).
    pub cable_cut_lengths_m: BTreeMap<String, f64>,
    /// Per-cable longest-wire measured 3D length in metres.
    pub cable_measured_3d_m: BTreeMap<String, f64>,
    /// Total copper mass (grams).
    pub total_copper_mass_g: f64,
    /// Total harness mass including insulation & sleeving (grams).
    pub total_harness_mass_g: f64,
}

/// Round `mm` up to the next multiple of `increment_mm` (if `increment_mm > 0`), but not for a
/// rounding error past one.
pub fn round_up_mm(mm: f64, increment_mm: f64) -> f64 {
    if !mm.is_finite() || mm <= 0.0 {
        return 0.0;
    }
    if !increment_mm.is_finite() || increment_mm <= 0.0 {
        return mm;
    }
    (mm / increment_mm - 1e-9).ceil() * increment_mm
}

/// Input per-segment summary needed to roll up a [`HarnessBom`].
#[derive(Clone, Debug)]
pub struct BomSegmentInput {
    /// Segment identifier.
    pub segment_id: String,
    /// Exact 3D arc length (mm).
    pub arc_length_mm: f64,
    /// Slack fraction, e.g. `0.05` for 5%.
    pub slack_fraction: f64,
    /// Extra service-loop length (mm).
    pub extra_length_mm: f64,
    /// Uncovered bundle core OD (mm).
    pub core_od_mm: f64,
    /// Final bundle OD (mm).
    pub bundle_od_mm: f64,
    /// Optional covering.
    pub covering: Option<CoveringSpec>,
    /// How much of it the covering is on (mm): less than all of it where its ends are bare or it
    /// has windows, more where cuffs go over the covering. `None` for all of it.
    pub covered_length_mm: Option<f64>,
}

/// Determine recommended conductor strip length (mm) for a specific connector family and gauge.
fn connector_strip_length_mm(conn: Option<&LogicalConnector>, gauge: WireGauge) -> f64 {
    if let Some(c) = conn {
        let low = format!("{} {} {}", c.meta.connector_type, c.meta.mpn, c.meta.terminal_mpn.as_deref().unwrap_or("")).to_ascii_lowercase();
        if low.contains("0690700000")
            || low.contains("h0,5/14")
            || low.contains("xb4")
            || low.contains("screw")
            || low.contains("ferrule")
            || low.contains("terminal block")
        {
            return 10.0;
        }
        if low.contains("xt60")
            || low.contains("xt30")
            || low.contains("xt90")
            || low.contains("pp3-002")
            || low.contains("barrel")
            || low.contains("solder")
        {
            return 5.0;
        }
        if low.contains("jst") || low.contains("phr") || low.contains("sph-002t") {
            return 2.2;
        }
        if low.contains("micro-fit")
            || low.contains("43025")
            || low.contains("43030")
            || low.contains("5264")
            || low.contains("50-37")
            || low.contains("08-70-1040")
        {
            return 2.8;
        }
        if low.contains("mini-fit") || low.contains("39-01") || low.contains("15-06") || low.contains("39-00") {
            return 3.2;
        }
    }
    strip_length_mm(gauge)
}

/// Parse an inline AWG gauge or range such as `(16AWG)`, `18-24AWG`, or `18–24 awg`.
fn parse_inline_awg_range(part: &str) -> Option<(u8, u8)> {
    let low = part.to_ascii_lowercase();
    let idx = low.find("awg")?;
    let before = low.get(..idx)?.trim_end();
    let tail_start = before
        .rfind(|c: char| !(c.is_ascii_digit() || c == '-' || c == '–' || c == '—'))
        .map_or(0, |pos| pos + before.get(pos..).and_then(|s| s.chars().next()).map_or(1, char::len_utf8));
    let token = before.get(tail_start..)?.trim();
    if token.is_empty() {
        return None;
    }
    let normalized = token.replace(['–', '—'], "-");
    if let Some((a, b)) = normalized.split_once('-') {
        let lo = a.trim().parse::<u8>().ok()?;
        let hi = b.trim().parse::<u8>().ok()?;
        if lo <= 36 && hi <= 36 {
            return Some((lo.min(hi), lo.max(hi)));
        }
        return None;
    }
    let single = normalized.parse::<u8>().ok()?;
    (single <= 36).then_some((single, single))
}

/// Resolve compact dual-gauge descriptors such as `"DIN46228-16/14AWG"` to one gauge-specific label.
fn resolve_compact_dual_awg(trimmed: &str, awg: u8) -> Option<String> {
    let len = trimmed.len();
    if len < 6 {
        return None;
    }
    let suffix = trimmed.get(len - 3..)?;
    if !suffix.eq_ignore_ascii_case("awg") {
        return None;
    }
    let body = trimmed.get(..len - 3)?;
    let sep_pos = body.rfind(['-', '_', ' '])?;
    let prefix = body.get(..=sep_pos)?;
    let gauge_pair = body.get(sep_pos + 1..)?;
    let (a_str, b_str) = gauge_pair.split_once('/')?;
    let a = a_str.trim().parse::<u8>().ok()?;
    let b = b_str.trim().parse::<u8>().ok()?;
    if a > 36 || b > 36 {
        return None;
    }
    let chosen = if awg == a {
        a
    } else if awg == b {
        b
    } else if awg.abs_diff(a) <= awg.abs_diff(b) {
        a
    } else {
        b
    };
    Some(format!("{prefix}{chosen}{suffix}"))
}

/// Resolve gauge- and OD-qualified multi-option terminal MPNs
/// (e.g. `"39-00-0078 (16AWG) | 39-00-0039 (18-24AWG)"`, `"43030-0001+0038"`,
/// `"39-00-0039+0047"`, `"0191930109 / 0191930082"`, or `"DIN46228-16/14AWG"`)
/// to a single terminal MPN matching `gauge` and `wire_od_mm` for per-wire From-To BOM/CSV rows.
pub fn resolve_terminal_mpn_for_gauge(raw: &str, gauge: WireGauge, wire_od_mm: f64) -> String {
    let trimmed = raw.trim();
    let awg = gauge.nearest_awg();
    if let Some(compact) = resolve_compact_dual_awg(trimmed, awg) {
        return compact;
    }

    let (raw_parts, expand_plus): (Vec<&str>, bool) = if trimmed.contains(';') {
        (trimmed.split(';').collect(), false)
    } else if trimmed.contains('|') {
        (trimmed.split('|').collect(), false)
    } else if trimmed.contains(" / ") {
        (trimmed.split(" / ").collect(), false)
    } else if trimmed.contains('+') {
        (trimmed.split('+').collect(), true)
    } else {
        return trimmed.to_string();
    };

    let mut candidates: Vec<(usize, String, &str)> = Vec::with_capacity(raw_parts.len());
    let mut first_prefix: Option<(&str, usize)> = None;
    for (idx, raw_part) in raw_parts.into_iter().enumerate() {
        let p = raw_part.trim();
        if p.is_empty() {
            continue;
        }
        let token = p.split_whitespace().next().unwrap_or(p);
        let expanded = if expand_plus {
            if idx == 0 {
                if let Some(dash) = token.rfind('-') {
                    first_prefix = Some((token.get(..=dash).unwrap_or(""), token.len().saturating_sub(dash + 1)));
                }
                token.to_string()
            } else if !token.contains('-')
                && let Some((prefix, suf_len)) = first_prefix
                && token.len() <= suf_len
            {
                format!("{prefix}{token}")
            } else {
                token.to_string()
            }
        } else {
            token.to_string()
        };
        candidates.push((idx, expanded, p));
    }

    let Some((_, first_mpn, _)) = candidates.first() else {
        return trimmed.to_string();
    };

    let mut best: Option<(bool, u8, usize, &str)> = None;
    for (idx, mpn, raw_part) in &candidates {
        let known = lookup_terminal_awg_od(mpn);
        // The gauges written beside a part number go before the known ones; what insulation it takes stays.
        let spec = match parse_inline_awg_range(raw_part) {
            Some((lo, hi)) => Some((lo, hi, known.and_then(|(_, _, od)| od))),
            None => known,
        };
        if let Some((awg_min, awg_max, od_range)) = spec
            && awg >= awg_min
            && awg <= awg_max
        {
            let od_fits = match od_range {
                None => true,
                Some((lo, hi)) => wire_od_mm.is_finite() && wire_od_mm >= lo - 1e-6 && wire_od_mm <= hi + 1e-6,
            };
            let span = awg_max.saturating_sub(awg_min);
            let better = match best {
                None => true,
                Some((best_od, best_span, best_idx, _)) => {
                    (od_fits && !best_od) || (od_fits == best_od && span < best_span) || (od_fits == best_od && span == best_span && *idx < best_idx)
                }
            };
            if better {
                best = Some((od_fits, span, *idx, mpn.as_str()));
            }
        }
    }

    best.map_or_else(|| first_mpn.clone(), |(_, _, _, mpn)| mpn.to_string())
}

/// Known standalone crimp-terminal AWG & optional insulation OD ranges (sorted by MPN).
/// Sources: Molex Micro-Fit 3.0 / Mini-Fit Jr. / VersaKrimp datasheets.
const KNOWN_TERMINAL_SPECS: &[(&str, u8, u8, Option<(f64, f64)>)] = &[
    ("0191930080", 14, 16, None),
    ("0191930082", 14, 16, None),
    ("0191930106", 10, 12, None),
    ("0191930109", 10, 12, None),
    ("0191930200", 8, 8, None),
    ("0191930202", 8, 8, None),
    ("39-00-0038", 18, 24, Some((1.30, 3.10))),
    ("39-00-0039", 18, 24, Some((1.30, 3.10))),
    ("39-00-0040", 18, 24, Some((1.30, 3.10))),
    ("39-00-0041", 18, 24, Some((1.30, 3.10))),
    ("39-00-0046", 22, 28, Some((0.90, 1.80))),
    ("39-00-0047", 22, 28, Some((0.90, 1.80))),
    ("39-00-0048", 22, 28, Some((0.90, 1.80))),
    ("39-00-0049", 22, 28, Some((0.90, 1.80))),
    ("39-00-0077", 16, 16, Some((1.80, 3.10))),
    ("39-00-0078", 16, 16, Some((1.80, 3.10))),
    ("39-00-0079", 16, 16, Some((1.80, 3.10))),
    ("39-00-0080", 16, 16, Some((1.80, 3.10))),
    ("43030-0001", 20, 24, Some((1.42, 1.85))),
    ("43030-0004", 26, 30, Some((0.0, 1.27))),
    ("43030-0007", 18, 18, Some((0.0, 1.85))),
    ("43030-0038", 18, 18, Some((0.0, 1.85))),
    ("43031-0001", 20, 24, Some((1.42, 1.85))),
    ("43031-0004", 26, 30, Some((0.0, 1.27))),
    ("43031-0007", 18, 18, Some((0.0, 1.85))),
    ("43031-0038", 18, 18, Some((0.0, 1.85))),
];

/// `(awg_min, awg_max, insulation od range in mm)` of a known crimp terminal.
pub fn lookup_terminal_awg_od(mpn: &str) -> Option<(u8, u8, Option<(f64, f64)>)> {
    let needle = mpn.trim();
    KNOWN_TERMINAL_SPECS.iter().find(|(known, ..)| known.eq_ignore_ascii_case(needle)).map(|&(_, lo, hi, od)| (lo, hi, od))
}

/// Build a complete [`HarnessBom`] + factory From-To table from routed wires and segment lengths.
pub fn build_harness_bom(
    harness_name: &str,
    netlist: &HarnessNetlist,
    routed_wires: &[RoutedWire],
    segments: &[BomSegmentInput],
    port_internal_mm: &BTreeMap<String, f64>,
    round_increment_mm: f64,
) -> HarnessBom {
    build_harness_bom_with_wire_lengths(harness_name, netlist, routed_wires, segments, port_internal_mm, round_increment_mm, &BTreeMap::new())
}

/// Build a complete [`HarnessBom`] using per-conductor evaluated 3D arc lengths when available,
/// falling back to summed segment centerline lengths if a wire's arc length is absent.
pub fn build_harness_bom_with_wire_lengths(
    harness_name: &str,
    netlist: &HarnessNetlist,
    routed_wires: &[RoutedWire],
    segments: &[BomSegmentInput],
    port_internal_mm: &BTreeMap<String, f64>,
    round_increment_mm: f64,
    wire_arc_lengths_mm: &BTreeMap<String, f64>,
) -> HarnessBom {
    let seg_map: BTreeMap<&str, &BomSegmentInput> = segments.iter().map(|s| (s.segment_id.as_str(), s)).collect();
    let mut wires = Vec::with_capacity(routed_wires.len());
    let mut cable_cut_lengths_m: BTreeMap<String, f64> = BTreeMap::new();
    let mut cable_measured_3d_m: BTreeMap<String, f64> = BTreeMap::new();
    let mut total_copper_mass_g = 0.0_f64;
    let mut total_harness_mass_g = 0.0_f64;
    let mut populated_by_refdes: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut cut_wires: Vec<CutWire> = Vec::with_capacity(routed_wires.len());

    for rw in routed_wires {
        let mut seg_measured_3d = 0.0_f64;
        let mut seg_slack_only = 0.0_f64;
        let mut seg_extra = 0.0_f64;
        for seg_id in &rw.segment_ids {
            if let Some(s) = seg_map.get(seg_id.as_str()) {
                seg_measured_3d += s.arc_length_mm;
                seg_slack_only += s.arc_length_mm * s.slack_fraction.max(0.0);
                seg_extra += s.extra_length_mm.max(0.0);
            }
        }
        let wire_id = rw.wire_id();
        let (measured_3d, with_slack) = match wire_arc_lengths_mm.get(&wire_id).copied() {
            Some(len) if len.is_finite() && len > 0.0 => {
                let eff_slack_frac = if seg_measured_3d > 1e-6 { seg_slack_only / seg_measured_3d } else { 0.0 };
                (len, len * (1.0 + eff_slack_frac) + seg_extra)
            }
            _ => (seg_measured_3d, seg_measured_3d + seg_slack_only + seg_extra),
        };
        let int_a = port_internal_mm.get(&rw.connection.from_refdes).copied().unwrap_or(10.0);
        let int_b = port_internal_mm.get(&rw.connection.to_refdes).copied().unwrap_or(10.0);
        let raw_cut = with_slack + int_a.max(0.0) + int_b.max(0.0);
        let cut_mm = round_up_mm(raw_cut, round_increment_mm);

        let conductor = rw.conductor();
        let wire_od = conductor.od_mm();

        let from_conn = netlist.connectors.get(&rw.connection.from_refdes);
        let to_conn = netlist.connectors.get(&rw.connection.to_refdes);
        let from_pin_label = from_conn.map(|c| c.meta.pin_label(rw.connection.from_pin)).unwrap_or_else(|| format!("Pin {}", rw.connection.from_pin));
        let to_pin_label = to_conn.map(|c| c.meta.pin_label(rw.connection.to_pin)).unwrap_or_else(|| format!("Pin {}", rw.connection.to_pin));
        let from_terminal_mpn =
            from_conn.and_then(|c| c.meta.terminal_mpn.as_deref()).map(|s| resolve_terminal_mpn_for_gauge(s, rw.gauge, wire_od)).unwrap_or_default();
        let to_terminal_mpn =
            to_conn.and_then(|c| c.meta.terminal_mpn.as_deref()).map(|s| resolve_terminal_mpn_for_gauge(s, rw.gauge, wire_od)).unwrap_or_default();

        let strip_a = connector_strip_length_mm(from_conn, rw.gauge);
        let strip_b = connector_strip_length_mm(to_conn, rw.gauge);
        let gauge_str = rw.gauge.display_label();
        let ul_style = rw.insulation.recommended_ul_style().to_string();
        let label_text =
            format!("{} ({}:{} -> {}:{})", wire_id, rw.connection.from_refdes, rw.connection.from_pin, rw.connection.to_refdes, rw.connection.to_pin);

        let cut_m = cut_mm / 1000.0;
        let meas_m = measured_3d / 1000.0;
        total_copper_mass_g += copper_mass_g_per_m(rw.gauge) * cut_m;
        total_harness_mass_g += conductor.mass_g_per_m() * cut_m;

        cable_cut_lengths_m.entry(rw.connection.cable_id.clone()).and_modify(|v| *v = v.max(cut_m)).or_insert(cut_m);
        cable_measured_3d_m.entry(rw.connection.cable_id.clone()).and_modify(|v| *v = v.max(meas_m)).or_insert(meas_m);

        populated_by_refdes.entry(rw.connection.from_refdes.clone()).or_default().insert(rw.connection.from_pin);
        populated_by_refdes.entry(rw.connection.to_refdes.clone()).or_default().insert(rw.connection.to_pin);

        cut_wires.push(CutWire { gauge: rw.gauge, insulation: rw.insulation, color: rw.color.clone(), cut_length_mm: cut_mm });

        wires.push(FromToRow {
            wire_id,
            cable_id: rw.connection.cable_id.clone(),
            from_refdes: rw.connection.from_refdes.clone(),
            from_pin: rw.connection.from_pin,
            from_pin_label,
            from_terminal_mpn,
            to_refdes: rw.connection.to_refdes.clone(),
            to_pin: rw.connection.to_pin,
            to_pin_label,
            to_terminal_mpn,
            gauge: gauge_str,
            color: rw.color.clone(),
            ul_style,
            measured_3d_mm: measured_3d,
            cut_length_mm: cut_mm,
            strip_a_mm: strip_a,
            strip_b_mm: strip_b,
            shielded: rw.shielded,
            label_text,
        });
    }

    // Include only connectors actually populated by wires in THIS harness (or fallback to port map if netlist has no routed wires).
    let mut connector_refdes: BTreeSet<String> = populated_by_refdes.keys().cloned().collect();
    if connector_refdes.is_empty() {
        for r in port_internal_mm.keys() {
            connector_refdes.insert(r.clone());
        }
    }
    let connectors: Vec<BomConnectorRow> = connector_refdes
        .into_iter()
        .map(|refdes| {
            let pop = populated_by_refdes.get(&refdes).map_or(0, BTreeSet::len) as u32;
            if let Some(c) = netlist.connectors.get(&refdes) {
                BomConnectorRow {
                    refdes,
                    connector_type: c.meta.connector_type.clone(),
                    manufacturer: c.meta.manufacturer.clone(),
                    mpn: c.meta.mpn.clone(),
                    terminal_mpn: c.meta.terminal_mpn.clone().unwrap_or_default(),
                    pincount: c.meta.pincount.max(pop),
                    populated_pins: pop,
                    plating: c.meta.plating.map(|p| p.label().to_string()).unwrap_or_default(),
                }
            } else {
                BomConnectorRow {
                    refdes,
                    connector_type: String::new(),
                    manufacturer: String::new(),
                    mpn: String::new(),
                    terminal_mpn: String::new(),
                    pincount: pop,
                    populated_pins: pop,
                    plating: String::new(),
                }
            }
        })
        .collect();

    let mut coverings = Vec::new();
    for s in segments {
        if let Some(ref cov) = s.covering {
            let covered = s.covered_length_mm.unwrap_or(s.arc_length_mm);
            if covered <= 0.0 {
                continue;
            }
            let cut_mm = round_up_mm(covered * (1.0 + s.slack_fraction.max(0.0)), round_increment_mm);
            total_harness_mass_g += cov.kind.mass_g_per_m_per_mm_od() * s.bundle_od_mm * (cut_mm / 1000.0);
            let min_id = if matches!(cov.kind, CoveringKind::CorrugatedLoom) { 6.0 } else { 4.0 };
            coverings.push(BomCoveringRow {
                segment_id: s.segment_id.clone(),
                covering_kind: cov.kind.label().to_string(),
                color: cov.color.clone().unwrap_or_else(|| "BK".to_string()),
                mpn: cov.mpn.clone().unwrap_or_default(),
                nominal_id_mm: (s.core_od_mm * 1.25 + 1.0).ceil().max(min_id),
                cut_length_mm: cut_mm,
            });
        }
    }

    HarnessBom {
        harness_name: harness_name.to_string(),
        wires,
        wire_spools: wire_spools(&cut_wires),
        connectors,
        coverings,
        cable_cut_lengths_m,
        cable_measured_3d_m,
        total_copper_mass_g,
        total_harness_mass_g,
    }
}

/// Escape a CSV field per RFC 4180.
fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

/// Format the From-To wire cut list as RFC 4180 CSV (directly importable by cable houses & cut-strip machines).
pub fn format_from_to_csv(bom: &HarnessBom) -> String {
    let mut out = String::from(
        "wire_id,cable_id,from_refdes,from_pin,from_pin_label,from_terminal_mpn,to_refdes,to_pin,to_pin_label,to_terminal_mpn,gauge,color,ul_style,measured_3d_mm,cut_length_mm,strip_a_mm,strip_b_mm,shielded,label_text\n",
    );
    for w in &bom.wires {
        let fields = [
            csv_escape(&w.wire_id),
            csv_escape(&w.cable_id),
            csv_escape(&w.from_refdes),
            w.from_pin.to_string(),
            csv_escape(&w.from_pin_label),
            csv_escape(&w.from_terminal_mpn),
            csv_escape(&w.to_refdes),
            w.to_pin.to_string(),
            csv_escape(&w.to_pin_label),
            csv_escape(&w.to_terminal_mpn),
            csv_escape(&w.gauge),
            csv_escape(&w.color),
            csv_escape(&w.ul_style),
            format!("{:.1}", w.measured_3d_mm),
            format!("{:.1}", w.cut_length_mm),
            format!("{:.1}", w.strip_a_mm),
            format!("{:.1}", w.strip_b_mm),
            w.shielded.to_string(),
            csv_escape(&w.label_text),
        ];
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(id: &str, a: &str, b: &str, length_mm: f64) -> SegmentEdge {
        SegmentEdge { segment_id: id.into(), nodes: [a.into(), b.into()], length_mm }
    }

    fn connection(from: &str, wire_index: u32, to: &str) -> NetConnection {
        NetConnection { from_refdes: from.into(), from_pin: 1, cable_id: "W1".into(), wire_index, to_refdes: to.into(), to_pin: 1 }
    }

    #[test]
    fn a_wire_takes_the_shortest_way_not_the_fewest_segments() {
        let mut edges = vec![edge("a", "pdb", "split", 50.0), edge("b", "split", "bmi", 60.0), edge("c", "split", "spine", 70.0)];
        assert_eq!(shortest_segment_path(&edges, "pdb", "spine").unwrap(), ["a", "c"]);
        assert_eq!(shortest_segment_path(&edges, "bmi", "spine").unwrap(), ["b", "c"]);
        assert!(shortest_segment_path(&edges, "pdb", "pdb").unwrap().is_empty());
        assert_eq!(shortest_segment_path(&edges, "pdb", "nowhere"), None);
        edges.push(edge("d", "pdb", "spine", 300.0));
        assert_eq!(shortest_segment_path(&edges, "pdb", "spine").unwrap(), ["a", "c"]);
        edges.push(edge("e", "pdb", "spine", 100.0));
        assert_eq!(shortest_segment_path(&edges, "pdb", "spine").unwrap(), ["e"]);
    }

    #[test]
    fn a_wire_without_a_way_is_reported() {
        let net = HarnessNetlist {
            connections: vec![connection("J1", 1, "J2"), connection("J1", 2, "J3"), connection("J9", 3, "J1"), connection("J1", 4, "J9")],
            ..HarnessNetlist::default()
        };
        let ports = ["J1", "J2", "J3"].map(|r| (r.to_string(), r.to_lowercase())).into();
        let out = assign_wires_to_segments(&net, &ports, &[edge("s", "j1", "j2", 10.0)], None);
        assert_eq!(out.routed.len(), 1);
        assert_eq!(out.per_segment["s"], out.routed);
        let reasons: Vec<_> = out.unrouted.iter().map(|u| (u.connection.wire_index, u.reason)).collect();
        assert_eq!(reasons, [(2, UnroutedReason::NoWay), (3, UnroutedReason::FromNotPlaced), (4, UnroutedReason::ToNotPlaced)]);
        assert!(assign_wires_to_segments(&net, &ports, &[], Some(&["W2".into()])).unrouted.is_empty());
    }

    #[test]
    fn a_plug_is_no_ring_lug() {
        let lug = |kind: &str| ConnectorMeta { connector_type: kind.into(), ..ConnectorMeta::default() }.is_ring_lug();
        assert!(lug("M8 Ring Terminal") && lug("copper lug 25mm2") && lug("Battery stud"));
        assert!(!lug("Molex plug") && !lug("Spring clamp"));
    }

    #[test]
    fn tin_gold_plating_mismatch_detected() {
        assert!(ContactPlating::Tin.mismatches(ContactPlating::Gold));
        assert!(ContactPlating::Gold.mismatches(ContactPlating::Tin));
        assert!(!ContactPlating::Tin.mismatches(ContactPlating::Tin));
        assert!(!ContactPlating::Gold.mismatches(ContactPlating::Gold));
    }

    #[test]
    fn resolve_terminal_mpn_handles_combined_specs() {
        use crate::wire_table::jacket_od_mm;
        let od18_ptfe = jacket_od_mm(WireGauge::Awg(18), InsulationType::Ptfe);
        let od22_ptfe = jacket_od_mm(WireGauge::Awg(22), InsulationType::Ptfe);
        let od24_ptfe = jacket_od_mm(WireGauge::Awg(24), InsulationType::Ptfe);

        assert_eq!(resolve_terminal_mpn_for_gauge("43030-0001+0038", WireGauge::Awg(18), od18_ptfe), "43030-0038");
        assert_eq!(resolve_terminal_mpn_for_gauge("43030-0001+0038", WireGauge::Awg(22), od22_ptfe), "43030-0001");

        assert_eq!(resolve_terminal_mpn_for_gauge("39-00-0039+0047", WireGauge::Awg(18), od18_ptfe), "39-00-0039");
        assert_eq!(resolve_terminal_mpn_for_gauge("39-00-0039+0047", WireGauge::Awg(22), od22_ptfe), "39-00-0047");
        assert_eq!(resolve_terminal_mpn_for_gauge("39-00-0039+0047", WireGauge::Awg(24), od24_ptfe), "39-00-0047");

        assert_eq!(resolve_terminal_mpn_for_gauge("0191930109 / 0191930082", WireGauge::Awg(10), 3.9), "0191930109");
        assert_eq!(resolve_terminal_mpn_for_gauge("0191930109 / 0191930082", WireGauge::Awg(16), 2.05), "0191930082");

        assert_eq!(resolve_terminal_mpn_for_gauge("DIN46228-16/14AWG", WireGauge::Awg(14), 2.55), "DIN46228-14AWG");
        assert_eq!(resolve_terminal_mpn_for_gauge("DIN46228-16/14AWG", WireGauge::Awg(16), 2.05), "DIN46228-16AWG");

        assert_eq!(resolve_terminal_mpn_for_gauge("39-00-0078 (16AWG) | 39-00-0039 (18-24AWG)", WireGauge::Awg(16), 2.05), "39-00-0078");
        assert_eq!(resolve_terminal_mpn_for_gauge("39-00-0078 (16AWG) | 39-00-0039 (18-24AWG)", WireGauge::Awg(20), 1.65), "39-00-0039");

        // Both take 22 AWG, but the first takes insulation of at most 1.85 mm: gauges written beside
        // a part number do not hide what is known of it.
        assert_eq!(resolve_terminal_mpn_for_gauge("39-00-0047 (22-28AWG) | 39-00-0039 (18-24AWG)", WireGauge::Awg(22), 2.0), "39-00-0039");

        assert_eq!(resolve_terminal_mpn_for_gauge("H0,5/14", WireGauge::Awg(20), 1.35), "H0,5/14");
        assert_eq!(resolve_terminal_mpn_for_gauge("SPH-002T-P0.5S", WireGauge::Awg(26), 0.88), "SPH-002T-P0.5S");
    }

    #[test]
    fn bom_uses_individual_wire_arc_lengths_with_fallback() {
        let mut net = HarnessNetlist::default();
        net.connectors.insert(
            "J1".into(),
            LogicalConnector { refdes: "J1".into(), meta: ConnectorMeta { terminal_mpn: Some("43030-0001+0038".into()), ..Default::default() } },
        );
        net.connectors.insert("J2".into(), LogicalConnector { refdes: "J2".into(), meta: ConnectorMeta::default() });
        let rw = RoutedWire {
            connection: NetConnection {
                from_refdes: "J1".into(),
                from_pin: 1,
                cable_id: "W1".into(),
                wire_index: 1,
                to_refdes: "J2".into(),
                to_pin: 1,
            },
            segment_ids: vec!["S1".into()],
            color: "RD".into(),
            gauge: WireGauge::Awg(18),
            insulation: InsulationType::Ptfe,
            od_override_mm: None,
            shielded: false,
        };
        let segs = vec![BomSegmentInput {
            segment_id: "S1".into(),
            arc_length_mm: 100.0,
            slack_fraction: 0.10,
            extra_length_mm: 5.0,
            core_od_mm: 2.0,
            bundle_od_mm: 2.0,
            covering: None,
            covered_length_mm: None,
        }];
        let mut port_int = BTreeMap::new();
        port_int.insert("J1".into(), 10.0);
        port_int.insert("J2".into(), 10.0);

        let mut wire_lens = BTreeMap::new();
        wire_lens.insert("W1:1".into(), 120.0);
        let bom_ind = build_harness_bom_with_wire_lengths("H", &net, std::slice::from_ref(&rw), &segs, &port_int, 5.0, &wire_lens);
        assert_eq!(bom_ind.wires.len(), 1);
        assert!((bom_ind.wires[0].measured_3d_mm - 120.0).abs() < 1e-9);
        assert!((bom_ind.wires[0].cut_length_mm - 160.0).abs() < 1e-9); // 120 * 1.10 + 5 + 10 + 10 = 157 -> 160
        assert_eq!(bom_ind.wires[0].from_terminal_mpn, "43030-0038");

        let bom_fb = build_harness_bom("H", &net, std::slice::from_ref(&rw), &segs, &port_int, 5.0);
        assert!((bom_fb.wires[0].measured_3d_mm - 100.0).abs() < 1e-9);
        assert!((bom_fb.wires[0].cut_length_mm - 135.0).abs() < 1e-9); // 100 * 1.10 + 5 + 10 + 10 = 135

        // A shield makes a wire thicker, for its terminal, and heavier.
        let bare = RoutedWire { gauge: WireGauge::Awg(22), od_override_mm: Some(1.25), ..rw };
        let shielded = RoutedWire { shielded: true, ..bare.clone() };
        net.connectors.get_mut("J1").unwrap().meta.terminal_mpn = Some("39-00-0039+0047".into());
        let of = |rw: &RoutedWire| {
            let bom = build_harness_bom("H", &net, std::slice::from_ref(rw), &segs, &port_int, 5.0);
            (bom.wires[0].from_terminal_mpn.clone(), bom.total_harness_mass_g)
        };
        let ((thin, light), (thick, heavy)) = (of(&bare), of(&shielded));
        assert_eq!((thin.as_str(), thick.as_str()), ("39-00-0047", "39-00-0039"));
        let more = shielded.conductor().mass_g_per_m() - bare.conductor().mass_g_per_m();
        assert!(more > 0.0 && (heavy - light - more * 0.135).abs() < 1e-9);

        // A covering is cut as long as it is on: not where the ends are bare.
        let covering = CoveringSpec { kind: CoveringKind::PetBraid, wall_mm: None, color: None, mpn: None };
        let cut = |covered| {
            let part = BomSegmentInput { covering: Some(covering.clone()), covered_length_mm: covered, slack_fraction: 0.0, ..segs[0].clone() };
            build_harness_bom("H", &net, &[], &[part], &port_int, 5.0).coverings.iter().map(|c| c.cut_length_mm).collect::<Vec<_>>()
        };
        assert_eq!((cut(None), cut(Some(60.0)), cut(Some(0.0))), (vec![100.0], vec![60.0], vec![]));
    }
}
