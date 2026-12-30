//! The design rules of a wire harness: whether it can be built, fits, and lasts.
//!
//! The distances and angles come from [`cad_geom::harness_drc`]; here are the rules and limits.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::Aabb3;
use cad_geom::harness_bundle::packed_bundle_od;
use cad_geom::harness_drc::{Tube, direction_angle, exit_pad_tilt, on_one_face};
use cad_geom::harness_route::certify_bend_radius;
use cad_geom::path::PathSpan;
use cad_values::Vec3;

use crate::bundle::{BundleLay, ConductorSpec, CoveringSpec, bundle_sizing};
use crate::harness::{ClipKind, Harness, HarnessError, HarnessNode, HarnessSegment, NodeKind};
use crate::netlist::{ConnectorMeta, RoutedWire, UnroutedReason, lookup_terminal_awg_od, resolve_terminal_mpn_for_gauge};
use crate::wire_table::ampacity_a;

/// How far a tube's chords may stray from its centreline (mm).
const TUBE_TOLERANCE_MM: f64 = 0.05;
/// How near a bundle's ends its connector or clip may bring it to other things (mm).
const SEAT_MM: f64 = 14.0;
/// How near two bundles' ends are when they lead to one place (mm).
const SAME_PLACE_MM: f64 = 16.0;
/// How far into a keepout or out of the envelope is still let pass (mm).
const ZONE_SLACK_MM: f64 = 0.5;
/// The thinnest gauge that counts as power.
const POWER_AWG: u8 = 12;
/// The thickest gauge that counts as signal whatever its cable is called.
const SIGNAL_AWG: u8 = 24;
/// The gauge from which a bundle is too heavy for plastic ties.
const HEAVY_AWG: u8 = 10;

/// A design rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DrcRule {
    /// Every segment bends no tighter than its bundle allows.
    BendRadius,
    /// No bundle bends so tightly that its inside folds over.
    SelfIntersection,
    /// Bundles fit their clips.
    ClipFill,
    /// A segment that flexes is gripped on both sides.
    StrainRelief,
    /// Mated contacts are plated alike.
    PlatingMismatch,
    /// Mated connectors are in one place.
    MateDistance,
    /// Mated connectors face each other.
    MateAxis,
    /// One wire goes in a cavity.
    DoubleCrimp,
    /// Wires run straight out of a connector before they bend.
    ShortStub,
    /// A branch by a connector does not turn sharply.
    ShortBreakout,
    /// A ring lug lies flat on its pad.
    RingLug,
    /// Contacts take the gauge of their wires.
    ContactGauge,
    /// Contacts take the insulation of their wires.
    ContactInsulation,
    /// Wires carry their current.
    Overcurrent,
    /// Bundles are held often enough.
    UnsupportedSpan,
    /// Signal bundles keep away from power bundles beside them.
    EmiSeparation,
    /// Bundles do not run into each other.
    BundleClash,
    /// Bundles stay out of keepouts.
    Keepout,
    /// Bundles stay inside the envelope.
    Envelope,
    /// Every connector a wire goes to is placed.
    UnplacedConnector,
    /// Every wire has a way through the harness.
    UnroutedWire,
    /// Clips have room beside each other.
    ClipCrowding,
    /// No wire doubles back where two segments meet.
    Hairpin,
    /// The clip suits the bundle.
    ClipSuitability,
    /// A branch breakout has a nearby clip or port to retain it.
    UnrestrainedBreakout,
    /// A covered bundle's outer diameter accounts for its covering's wall thickness.
    SheathInflation,
}

impl DrcRule {
    /// Its identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BendRadius => "bend_radius",
            Self::SelfIntersection => "self_intersection",
            Self::ClipFill => "clip_fill",
            Self::StrainRelief => "strain_relief",
            Self::PlatingMismatch => "plating_mismatch",
            Self::MateDistance => "mate_distance",
            Self::MateAxis => "mate_axis",
            Self::DoubleCrimp => "double_crimp",
            Self::ShortStub => "short_stub",
            Self::ShortBreakout => "short_breakout",
            Self::RingLug => "ring_lug",
            Self::ContactGauge => "contact_gauge",
            Self::ContactInsulation => "contact_insulation",
            Self::Overcurrent => "overcurrent",
            Self::UnsupportedSpan => "unsupported_span",
            Self::EmiSeparation => "emi_separation",
            Self::BundleClash => "bundle_clash",
            Self::Keepout => "keepout",
            Self::Envelope => "envelope",
            Self::UnplacedConnector => "unplaced_connector",
            Self::UnroutedWire => "unrouted_wire",
            Self::ClipCrowding => "clip_crowding",
            Self::Hairpin => "hairpin",
            Self::ClipSuitability => "clip_suitability",
            Self::UnrestrainedBreakout => "unrestrained_breakout",
            Self::SheathInflation => "sheath_inflation",
        }
    }

    /// Whether breaking it is only worth a look.
    pub fn is_advice(self) -> bool {
        self == Self::ClipSuitability
    }
}

/// A place where the harness breaks a rule.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    /// The rule.
    pub rule: DrcRule,
    /// The IDs of what breaks it: segments, connectors, clips, wires or zones.
    pub items: Vec<String>,
    /// What was measured, in the rule's unit: mm, degrees, A, AWG or a count.
    pub measured: f64,
    /// What the rule allows.
    pub limit: f64,
    /// Where, if it is in one place.
    pub at: Option<Vec3>,
    /// What is wrong, in a sentence.
    pub message: String,
}

/// What the rules found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrcReport {
    /// Every finding.
    pub findings: Vec<Finding>,
}

impl DrcReport {
    /// Whether nothing but advice was found.
    pub fn passed(&self) -> bool {
        self.findings.iter().all(|f| f.rule.is_advice())
    }

    /// The findings of one rule.
    pub fn of(&self, rule: DrcRule) -> impl Iterator<Item = &Finding> {
        self.findings.iter().filter(move |f| f.rule == rule)
    }
}

/// What a connector's contacts take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactLimits {
    /// The thickest wire, as the smallest AWG number.
    pub awg_min: u8,
    /// The thinnest wire, as the largest AWG number.
    pub awg_max: u8,
    /// The thickest insulation (mm).
    pub max_insulation_od_mm: Option<f64>,
}

/// A box bundles stay out of.
#[derive(Clone, Debug, PartialEq)]
pub struct Keepout {
    /// Its name.
    pub name: String,
    /// The box (mm).
    pub bounds: Aabb3,
    /// Why nothing may go there.
    pub reason: Option<String>,
}

/// A clip as it is mounted.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPlacement {
    /// Its tag.
    pub tag: String,
    /// Where it holds the bundle (mm).
    pub origin: Vec3,
    /// The normal of the face it is mounted on, where known.
    pub normal: Option<Vec3>,
    /// The part it is mounted on, where known.
    pub frame_body: Option<String>,
    /// The hardware.
    pub kind: ClipKind,
    /// The diameter of the bundle it holds (mm).
    pub bundle_od_mm: f64,
}

/// The limits of the rules.
#[derive(Clone, Debug, PartialEq)]
pub struct DrcOptions {
    /// The rules not to check.
    pub skip: BTreeSet<DrcRule>,
    /// How far apart mated connectors may be (mm).
    pub max_mate_distance_mm: f64,
    /// How far from facing each other they may be (degrees).
    pub max_mate_angle_deg: f64,
    /// How much of a clip's aperture a bundle may take, by diameter.
    pub max_clip_fill: f64,
    /// How far a bundle may run between supports (mm).
    pub max_unsupported_mm: f64,
    /// How far a heavy bundle may, with wires of 10 AWG or thicker (mm).
    pub max_unsupported_heavy_mm: f64,
    /// How far a branch close to a connector may turn (degrees).
    pub max_breakout_turn_deg: f64,
    /// The gap between a power bundle and a signal bundle beside it (mm).
    pub min_emi_gap_mm: f64,
    /// How far they may run closer than that (mm).
    pub max_emi_run_mm: f64,
    /// The gap between any two bundles (mm).
    pub min_bundle_gap_mm: f64,
    /// The spacing of P-clamps on one face (mm).
    pub clamp_spacing_mm: f64,
    /// How far a branch breakout may stand from its nearest clip or port (mm); 0 disables the check.
    pub max_breakout_retention_mm: f64,
}

impl Default for DrcOptions {
    fn default() -> Self {
        DrcOptions {
            skip: BTreeSet::new(),
            max_mate_distance_mm: 25.0,
            max_mate_angle_deg: 15.0,
            max_clip_fill: 1.0,
            max_unsupported_mm: 150.0,
            max_unsupported_heavy_mm: 120.0,
            max_breakout_turn_deg: 45.0,
            min_emi_gap_mm: 10.0,
            max_emi_run_mm: 50.0,
            min_bundle_gap_mm: 1.5,
            clamp_spacing_mm: 26.0,
            max_breakout_retention_mm: 80.0,
        }
    }
}

/// What the rules need to know besides the harness.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrcContext {
    /// What contacts take, by reference designator. The rest are looked up by terminal part number.
    pub contacts: BTreeMap<String, ContactLimits>,
    /// The continuous current of wires, by wire ID (`cable:index`), in A.
    pub loads_a: BTreeMap<String, f64>,
    /// Where no bundle may go.
    pub keepouts: Vec<Keepout>,
    /// The box all of them stay in.
    pub envelope: Option<Aabb3>,
    /// The clips as mounted.
    pub clips: Vec<ClipPlacement>,
    /// The limits.
    pub options: DrcOptions,
}

/// Checks a harness against the rules.
///
/// # Errors
///
/// A harness that does not hold together ([`Harness::check`]), a centreline that cannot be
/// measured, or a limit, load or zone that is not a usable number: a rule that could not be
/// checked never passes for one that was kept.
pub fn check_harness(harness: &Harness, context: &DrcContext) -> Result<DrcReport, HarnessError> {
    harness.check()?;
    check_context(harness, context)?;
    let mut tubes = Vec::with_capacity(harness.segments.len());
    for segment in &harness.segments {
        let tube = Tube::new(&segment.spans, 0.5 * segment.sizing.bundle_od_mm, TUBE_TOLERANCE_MM);
        tubes.push(tube.map_err(|e| on_segment(segment, &e))?);
    }
    let mut check = Check { harness, context, tubes, findings: Vec::new() };
    check.bends()?;
    check.clip_fill()?;
    check.strain_relief();
    check.mates();
    check.cavities();
    check.port_exits();
    check.ring_lugs();
    check.wires();
    check.supports();
    check.emi();
    check.clashes();
    check.zones();
    check.completeness();
    check.clip_crowding();
    check.hairpins();
    check.clip_suitability();
    check.breakout_retention();
    check.sheath_inflation();
    let mut findings = check.findings;
    findings.sort_by_key(|f| f.rule);
    Ok(DrcReport { findings })
}

fn on_segment(segment: &HarnessSegment, error: &HarnessError) -> HarnessError {
    HarnessError::new("harness rules", format!("segment `{}`: {error}", segment.id))
}

fn check_context(harness: &Harness, context: &DrcContext) -> Result<(), HarnessError> {
    let refuse = |reason: String| Err(HarnessError::new("harness rules", reason));
    let o = &context.options;
    let limits = [
        ("mate distance", o.max_mate_distance_mm),
        ("mate angle", o.max_mate_angle_deg),
        ("clip fill", o.max_clip_fill),
        ("unsupported length", o.max_unsupported_mm),
        ("heavy unsupported length", o.max_unsupported_heavy_mm),
        ("breakout turn", o.max_breakout_turn_deg),
        ("EMI gap", o.min_emi_gap_mm),
        ("EMI run", o.max_emi_run_mm),
        ("bundle gap", o.min_bundle_gap_mm),
        ("clamp spacing", o.clamp_spacing_mm),
        ("breakout retention", o.max_breakout_retention_mm),
    ];
    let unusable = |value: f64| !(value.is_finite() && value >= 0.0);
    if let Some((name, value)) = limits.into_iter().find(|(_, value)| unusable(*value)) {
        return refuse(format!("the limit for {name} is {value}"));
    }
    let wires: BTreeSet<String> = harness.netlist.connections.iter().map(|c| format!("{}:{}", c.cable_id, c.wire_index)).collect();
    for (wire, load) in &context.loads_a {
        if unusable(*load) {
            return refuse(format!("the load of wire `{wire}` is {load}"));
        }
        if !wires.contains(wire) {
            return refuse(format!("there is a load for wire `{wire}`, which the netlist does not connect"));
        }
    }
    if let Some((refdes, _)) = context.contacts.iter().find(|(_, c)| c.max_insulation_od_mm.is_some_and(unusable) || c.awg_min > c.awg_max) {
        return refuse(format!("what the contacts of `{refdes}` take is not a range"));
    }
    let envelope = context.envelope.iter().map(|b| ("the envelope", b));
    let zones = context.keepouts.iter().map(|k| (k.name.as_str(), &k.bounds));
    for (name, bounds) in zones.chain(envelope) {
        if bounds.is_empty() || !bounds.min.is_finite() || !bounds.max.is_finite() {
            return refuse(format!("`{name}` is not a box"));
        }
    }
    match context.clips.iter().find(|c| !c.origin.is_finite() || unusable(c.bundle_od_mm)) {
        Some(clip) => refuse(format!("clip `{}` has no finite place or bundle diameter", clip.tag)),
        None => Ok(()),
    }
}

struct Check<'a> {
    harness: &'a Harness,
    context: &'a DrcContext,
    /// The bundles, one for each segment.
    tubes: Vec<Tube>,
    findings: Vec<Finding>,
}

impl<'a> Check<'a> {
    fn on(&self, rule: DrcRule) -> bool {
        !self.context.options.skip.contains(&rule)
    }

    fn find(&mut self, rule: DrcRule, items: &[&str], (measured, limit): (f64, f64), at: Option<Vec3>, message: String) {
        if self.on(rule) {
            let items = items.iter().map(|&item| item.to_owned()).collect();
            self.findings.push(Finding { rule, items, measured, limit, at, message });
        }
    }

    /// The wires through a segment.
    fn through(&self, segment: &HarnessSegment) -> &'a [RoutedWire] {
        self.harness.assignment.per_segment.get(&segment.id).map_or(&[], Vec::as_slice)
    }

    fn thickest_awg(&self, segment: &HarnessSegment) -> Option<u8> {
        self.through(segment).iter().map(|w| w.gauge.nearest_awg()).min()
    }

    fn ports(&self) -> Vec<Port<'a>> {
        let port = |node: &'a HarnessNode| match &node.kind {
            NodeKind::Port { refdes, exit, stub_mm, pad_normal } => {
                let meta = self.harness.netlist.connectors.get(refdes).map(|c| &c.meta);
                Some(Port { node, refdes, exit: *exit, stub_mm: *stub_mm, pad_normal: *pad_normal, meta })
            }
            _ => None,
        };
        self.harness.nodes.iter().filter_map(port).collect()
    }

    fn bends(&mut self) -> Result<(), HarnessError> {
        if !self.on(DrcRule::BendRadius) && !self.on(DrcRule::SelfIntersection) {
            return Ok(());
        }
        for segment in &self.harness.segments {
            let bend = certify_bend_radius(&segment.spans).map_err(|e| on_segment(segment, &e))?;
            let (id, od) = (segment.id.as_str(), segment.sizing.bundle_od_mm);
            let radius = bend.certified_radius;
            let needed = segment.required_bend_radius_mm.max(0.5 * od + 0.5);
            if radius <= 0.5 * od {
                let message = format!("segment `{id}` bends to R {radius:.2} mm, within its own {od:.2} mm bundle, so its inside folds over");
                self.find(DrcRule::SelfIntersection, &[id], (radius, 0.5 * od), Some(bend.at), message);
            }
            if radius < needed - 1e-6 {
                let message =
                    format!("segment `{id}` violates bend radius: certified R_min={radius:.2} mm < required {needed:.2} mm (OD={od:.2} mm)");
                self.find(DrcRule::BendRadius, &[id], (radius, needed), Some(bend.at), message);
            }
        }
        Ok(())
    }

    /// The bundle through a clip at a node: its wires, whichever segments they come and go by.
    fn od_at_node(&self, node: &HarnessNode) -> Result<f64, HarnessError> {
        let mut wires: BTreeMap<String, ConductorSpec> = BTreeMap::new();
        let mut covering: Option<&CoveringSpec> = None;
        let mut widest = 0.0_f64;
        for segment in self.harness.segments_at(&node.id) {
            widest = widest.max(segment.sizing.bundle_od_mm);
            wires.extend(self.through(segment).iter().map(|w| (w.wire_id(), w.conductor())));
            let wall = |c: Option<&CoveringSpec>| c.map_or(0.0, CoveringSpec::effective_wall_mm);
            if wall(segment.covering.as_ref()) > wall(covering) {
                covering = segment.covering.as_ref();
            }
        }
        let cables: BTreeSet<&str> = wires.keys().filter_map(|id| id.rsplit_once(':')).map(|(cable, _)| cable).collect();
        let kinds = cables.iter().filter_map(|id| self.harness.netlist.cables.get(*id)).map(|cable| cable.cable_type.as_str());
        let hints: Vec<&str> = cables.iter().copied().chain(kinds).collect();
        let lay = BundleLay::Auto.resolve(wires.len(), &hints, covering.is_some());
        let wires: Vec<ConductorSpec> = wires.into_values().collect();
        let packed = if wires.is_empty() { 0.0 } else { bundle_sizing(&wires, lay, covering, None)?.bundle_od_mm };
        Ok(widest.max(packed))
    }

    fn clip_fill(&mut self) -> Result<(), HarnessError> {
        if !self.on(DrcRule::ClipFill) {
            return Ok(());
        }
        /// A clip's aperture, where it is, and the diameters through it.
        #[derive(Default)]
        struct Fill {
            aperture: Option<f64>,
            at: Option<Vec3>,
            ods: Vec<f64>,
            segments: BTreeSet<String>,
        }
        let mut clips: BTreeMap<&str, Fill> = BTreeMap::new();
        let narrower = |a: Option<f64>, b: Option<f64>| match (a, b.filter(|od| od.is_finite() && *od > 0.0)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let harness = self.harness;
        for node in &harness.nodes {
            let NodeKind::Clip { tag, max_bundle_od_mm, .. } = &node.kind else { continue };
            let od = self.od_at_node(node)?;
            let fill = clips.entry(tag).or_default();
            fill.aperture = narrower(fill.aperture, *max_bundle_od_mm);
            fill.at = Some(node.position);
            fill.segments.extend(harness.segments_at(&node.id).map(|s| s.id.clone()));
            if od > 0.0 {
                fill.ods.push(od);
            }
        }
        for segment in &harness.segments {
            for clip in &segment.clips {
                let fill = clips.entry(&clip.tag).or_default();
                fill.aperture = narrower(fill.aperture, clip.max_bundle_od_mm);
                fill.at = fill.at.or_else(|| segment.point_at(clip.station_mm));
                if fill.segments.insert(segment.id.clone()) {
                    fill.ods.push(segment.sizing.bundle_od_mm);
                }
            }
        }
        for (tag, fill) in clips {
            let Some(aperture) = fill.aperture else { continue };
            let radii: Vec<f64> = fill.ods.iter().map(|od| 0.5 * od).collect();
            let od = if radii.is_empty() { 0.0 } else { packed_bundle_od(&radii, 0.0)? };
            let limit = self.context.options.max_clip_fill;
            if od / aperture > limit + 1e-6 {
                let message = format!("clip `{tag}` holds Ø{od:.2} mm of bundle in an aperture of Ø{aperture:.2} mm");
                self.find(DrcRule::ClipFill, &[tag], (od / aperture, limit), fill.at, message);
            }
        }
        Ok(())
    }

    /// Where a segment is gripped, from its start.
    fn grips(&self, segment: &HarnessSegment) -> Vec<f64> {
        let gripped = |id: &str| self.harness.node(id).is_some_and(|n| matches!(n.kind, NodeKind::Clip { is_strain_relief: true, .. }));
        let mut at: Vec<f64> = segment.clips.iter().filter(|c| c.is_strain_relief).map(|c| c.station_mm).collect();
        at.extend(gripped(&segment.from_node).then_some(0.0));
        at.extend(gripped(&segment.to_node).then_some(segment.length_mm));
        at.sort_by(f64::total_cmp);
        at.dedup_by(|a, b| (*a - *b).abs() < 1.0);
        at
    }

    fn strain_relief(&mut self) {
        for segment in self.harness.segments.iter().filter(|s| s.is_dynamic) {
            let grips = self.grips(segment);
            // One in each half, however many there are.
            let middle = 0.5 * segment.length_mm;
            let (missing, held) = match grips.as_slice() {
                [] => ("either side", 0.0),
                [first, ..] if *first > middle => ("its start", 1.0),
                [_] => ("its end", 1.0),
                [.., last] if *last < middle => ("its end", 1.0),
                _ => continue,
            };
            let id = segment.id.as_str();
            let message = format!("segment `{id}` flexes but has no strain-relief clip on {missing}, so the flexing reaches its contacts");
            self.find(DrcRule::StrainRelief, &[id], (held, 2.0), None, message);
        }
    }

    fn mates(&mut self) {
        let ports: BTreeMap<&str, Port<'a>> = self.ports().into_iter().map(|p| (p.refdes, p)).collect();
        let options = &self.context.options;
        for mate in &self.harness.netlist.mates {
            let (a, b) = (mate.a_refdes.as_str(), mate.b_refdes.as_str());
            let plating = |refdes: &str| self.harness.netlist.connectors.get(refdes).and_then(|c| c.meta.plating);
            if let (Some(p), Some(q)) = (plating(a), plating(b))
                && p.mismatches(q)
            {
                let message = format!("`{a}` has {} contacts and its mate `{b}` {}, which corrode together", p.label(), q.label());
                self.find(DrcRule::PlatingMismatch, &[a, b], (1.0, 0.0), ports.get(a).map(|p| p.node.position), message);
            }
            let (Some(p), Some(q)) = (ports.get(a), ports.get(b)) else { continue };
            let apart = distance(p.node.position, q.node.position);
            if apart > options.max_mate_distance_mm {
                let message = format!("`{a}` and its mate `{b}` are {apart:.1} mm apart");
                self.find(DrcRule::MateDistance, &[a, b], (apart, options.max_mate_distance_mm), Some(q.node.position), message);
            }
            let off = direction_angle(p.exit, -q.exit).map_or(180.0, f64::to_degrees);
            if off > options.max_mate_angle_deg {
                let message = format!("`{a}` and its mate `{b}` are {off:.1}° from facing each other");
                self.find(DrcRule::MateAxis, &[a, b], (off, options.max_mate_angle_deg), Some(q.node.position), message);
            }
        }
    }

    fn cavities(&mut self) {
        let mut cavities: BTreeMap<(&str, u32), BTreeSet<String>> = BTreeMap::new();
        for c in &self.harness.netlist.connections {
            let wire = format!("{}:{}", c.cable_id, c.wire_index);
            cavities.entry((&c.from_refdes, c.from_pin)).or_default().insert(wire.clone());
            cavities.entry((&c.to_refdes, c.to_pin)).or_default().insert(wire);
        }
        for ((refdes, pin), wires) in cavities.into_iter().filter(|(_, wires)| wires.len() > 1) {
            let named = wires.iter().map(String::as_str).collect::<Vec<_>>().join(", ");
            let message = format!("{} wires ({named}) share cavity `{refdes}:{pin}`; give each its own or splice them", wires.len());
            self.find(DrcRule::DoubleCrimp, &[refdes], (wires.len() as f64, 1.0), None, message);
        }
    }

    fn port_exits(&mut self) {
        let harness = self.harness;
        for port in self.ports() {
            let (id, refdes) = (port.node.id.as_str(), port.refdes);
            for segment in harness.segments_at(id) {
                let od = segment.sizing.bundle_od_mm;
                let many = segment.sizing.wire_count >= 4 || port.meta.is_some_and(|m| m.pincount >= 4);
                let straight = (0.5 * od).clamp(4.0, 10.0);
                if many && port.stub_mm < straight - 1e-6 {
                    let message =
                        format!("`{refdes}` lets its wires bend {:.1} mm from the housing; they need {straight:.1} mm straight", port.stub_mm);
                    self.find(DrcRule::ShortStub, &[refdes, &segment.id], (port.stub_mm, straight), Some(port.node.position), message);
                }
                let Some(junction) = segment.far_node(id).and_then(|far| harness.node(far)).filter(|n| n.kind == NodeKind::Branch) else {
                    continue;
                };
                if segment.length_mm >= (1.5 * od).max(if many { 14.0 } else { 8.0 }) {
                    continue;
                }
                let Some(back) = segment.leaving(&junction.id) else { continue };
                let turn = |s: &HarnessSegment| s.leaving(&junction.id).and_then(|on| direction_angle(-back, on)).map(f64::to_degrees);
                let worst = harness.segments_at(&junction.id).filter(|s| s.id != segment.id).filter_map(turn).fold(0.0, f64::max);
                let limit = self.context.options.max_breakout_turn_deg;
                if worst > limit {
                    let message =
                        format!("the harness turns {worst:.0}° only {:.1} mm from `{refdes}`, which pulls on its contacts", segment.length_mm);
                    self.find(DrcRule::ShortBreakout, &[refdes, &junction.id], (worst, limit), Some(junction.position), message);
                }
            }
        }
    }

    fn ring_lugs(&mut self) {
        for port in self.ports() {
            let Some(meta) = port.meta.filter(|m| m.is_ring_lug()) else { continue };
            // Without its pad, the stud is taken to be upright unless the connector says otherwise.
            let (normal, limit) = match port.pad_normal {
                Some(normal) => (normal, 10.0),
                None => match stud_axis(meta) {
                    Some(axis) => (axis, 45.0),
                    None => continue,
                },
            };
            let tilt = exit_pad_tilt(port.exit, normal).map_or(90.0, f64::to_degrees);
            if tilt > limit {
                let refdes = port.refdes;
                let message = format!("the wire of ring lug `{refdes}` leaves {tilt:.0}° out of the plane of its pad; a lug lies flat");
                self.find(DrcRule::RingLug, &[refdes], (tilt, limit), Some(port.node.position), message);
            }
        }
    }

    fn contact_limits(&self, refdes: &str, wire: &RoutedWire) -> Option<ContactLimits> {
        let given = self.context.contacts.get(refdes).copied();
        let terminal = self.harness.netlist.connectors.get(refdes).and_then(|c| c.meta.terminal_mpn.as_deref()).and_then(|terminal| {
            let mpn = resolve_terminal_mpn_for_gauge(terminal, wire.gauge, wire.conductor().od_mm());
            let (awg_min, awg_max, od) = lookup_terminal_awg_od(&mpn)?;
            Some(ContactLimits { awg_min, awg_max, max_insulation_od_mm: od.map(|(_, most)| most) })
        });
        // What the port says and what its terminal takes both hold.
        let (Some(a), Some(b)) = (given, terminal) else { return given.or(terminal) };
        let (awg_min, awg_max) = (a.awg_min.max(b.awg_min), a.awg_max.min(b.awg_max));
        let awg = wire.gauge.nearest_awg();
        // Where no gauge suits both, the one the wire does not suit is what it is held to.
        let gauges = match awg_min <= awg_max {
            true => (awg_min, awg_max),
            false if (a.awg_min..=a.awg_max).contains(&awg) => (b.awg_min, b.awg_max),
            false => (a.awg_min, a.awg_max),
        };
        let max_insulation_od_mm = [a, b].into_iter().filter_map(|l| l.max_insulation_od_mm).reduce(f64::min);
        Some(ContactLimits { awg_min: gauges.0, awg_max: gauges.1, max_insulation_od_mm })
    }

    fn wires(&mut self) {
        let harness = self.harness;
        for wire in &harness.assignment.routed {
            let (id, gauge) = (wire.wire_id(), wire.gauge.display_label());
            let (awg, od) = (wire.gauge.nearest_awg(), wire.conductor().od_mm());
            for refdes in [wire.connection.from_refdes.as_str(), wire.connection.to_refdes.as_str()] {
                let Some(limits) = self.contact_limits(refdes, wire) else { continue };
                if awg < limits.awg_min || awg > limits.awg_max {
                    let limit = if awg < limits.awg_min { limits.awg_min } else { limits.awg_max };
                    let message = format!("wire `{id}` is {gauge}, and the contacts of `{refdes}` take {}–{} AWG", limits.awg_min, limits.awg_max);
                    self.find(DrcRule::ContactGauge, &[&id, refdes], (f64::from(awg), f64::from(limit)), None, message);
                }
                if let Some(most) = limits.max_insulation_od_mm
                    && od > most + 1e-6
                {
                    let message = format!("wire `{id}` is Ø{od:.2} mm, and the contacts of `{refdes}` take Ø{most:.2} mm");
                    self.find(DrcRule::ContactInsulation, &[&id, refdes], (od, most), None, message);
                }
            }
            let (load, rated) = (self.context.loads_a.get(&id).copied().unwrap_or(0.0), ampacity_a(wire.gauge));
            if load > rated {
                let message = format!("wire `{id}` carries {load:.1} A, and {gauge} in a bundle is good for {rated:.1} A");
                self.find(DrcRule::Overcurrent, &[&id], (load, rated), None, message);
            }
        }
    }

    fn supports(&mut self) {
        for segment in self.harness.segments.iter().filter(|s| !s.is_dynamic) {
            let heavy = self.thickest_awg(segment).is_some_and(|awg| awg <= HEAVY_AWG);
            let options = &self.context.options;
            let limit = if heavy { options.max_unsupported_heavy_mm } else { options.max_unsupported_mm };
            let mut held: Vec<f64> = segment.clips.iter().map(|c| c.station_mm).chain([0.0, segment.length_mm]).collect();
            held.sort_by(f64::total_cmp);
            for pair in held.windows(2) {
                let &[from, to] = pair else { continue };
                if to - from > limit + 1e-6 {
                    let (id, run) = (segment.id.as_str(), to - from);
                    let message = format!("segment `{id}` runs {run:.0} mm without a clip, from {from:.0} mm to {to:.0} mm along it");
                    self.find(DrcRule::UnsupportedSpan, &[id], (run, limit), segment.point_at(0.5 * (from + to)), message);
                }
            }
        }
    }

    fn emi(&mut self) {
        if !self.on(DrcRule::EmiSeparation) {
            return;
        }
        let harness = self.harness;
        let is_power = |s: &HarnessSegment| self.thickest_awg(s).is_some_and(|awg| awg <= POWER_AWG);
        let is_signal = |s: &HarnessSegment| !is_power(s) && self.through(s).iter().any(is_signal_wire);
        let (gap, run) = (self.context.options.min_emi_gap_mm, self.context.options.max_emi_run_mm);
        let mut found = Vec::new();
        for (signal, tube) in harness.segments.iter().zip(&self.tubes).filter(|(s, _)| is_signal(s)) {
            for (power, other) in harness.segments.iter().zip(&self.tubes).filter(|(s, _)| is_power(s)) {
                if let Some(beside) = tube.side_by_side(other, gap, 45.0_f64.to_radians()).filter(|b| b.length > run + 1e-6) {
                    found.push((signal, power, beside));
                }
            }
        }
        for (signal, power, beside) in found {
            let (s, p, near) = (signal.id.as_str(), power.id.as_str(), beside.nearest.gap.max(0.0));
            let message = format!(
                "signal segment `{s}` runs {:.0} mm beside power segment `{p}`, as near as {near:.1} mm; keep {gap:.1} mm or cross it square",
                beside.length
            );
            self.find(DrcRule::EmiSeparation, &[s, p], (near, gap), Some(beside.nearest.at), message);
        }
    }

    fn clashes(&mut self) {
        if !self.on(DrcRule::BundleClash) {
            return;
        }
        let harness = self.harness;
        let limit = self.context.options.min_bundle_gap_mm;
        let ends = |s: &HarnessSegment| [Some(0.0), Some(s.length_mm)].map(|at| at.and_then(|at| s.point_at(at)));
        let holds: Vec<Vec<(Hold<'_>, f64)>> = harness.segments.iter().map(|s| self.holds(s)).collect();
        let mut found = Vec::new();
        for (i, ((a, tube), held)) in harness.segments.iter().zip(&self.tubes).zip(&holds).enumerate() {
            for ((b, other), held_other) in harness.segments.iter().zip(&self.tubes).zip(&holds).skip(i + 1) {
                // Where both lead to one place, they may touch there.
                let (mut free_a, mut free_b) = (Vec::new(), Vec::new());
                let seat = |length: f64, at_end: bool| if at_end { [length - SEAT_MM, length] } else { [0.0, SEAT_MM] };
                for (end_a, p) in [false, true].into_iter().zip(ends(a)) {
                    for (end_b, q) in [false, true].into_iter().zip(ends(b)) {
                        if p.zip(q).is_some_and(|(p, q)| distance(p, q) < SAME_PLACE_MM) {
                            free_a.push(seat(tube.length(), end_a));
                            free_b.push(seat(other.length(), end_b));
                        }
                    }
                }
                // What holds both: they touch there until they have parted, and all the way between
                // two such places if one is a clip, which ties them side by side.
                let mut shared: Vec<(f64, f64, bool)> = held
                    .iter()
                    .flat_map(|(hold, at)| held_other.iter().filter(move |(other, _)| hold == other).map(move |(_, to)| (*at, *to, hold.is_clip())))
                    .collect();
                shared.sort_by(|p, q| p.0.total_cmp(&q.0));
                let most = SEAT_MM + 4.0 * (0.5 * (a.sizing.bundle_od_mm + b.sizing.bundle_od_mm) + limit);
                for (at, to, _) in &shared {
                    let [back, on] = tube.held_together(*at, other, *to, limit, most);
                    free_a.push([at - back, at + on]);
                    let [back, on] = other.held_together(*to, tube, *at, limit, most);
                    free_b.push([to - back, to + on]);
                }
                for pair in shared.windows(2) {
                    let &[(a_from, b_from, clip), (a_to, b_to, clip_too)] = pair else { continue };
                    if clip || clip_too {
                        free_a.push([a_from, a_to]);
                        free_b.push([b_from.min(b_to), b_from.max(b_to)]);
                    }
                }
                let (mine, theirs) = (outside(tube, free_a), outside(other, free_b));
                let nearest = mine
                    .iter()
                    .flat_map(|x| theirs.iter().filter_map(move |y| x.approach(y, limit)))
                    .filter(|near| near.gap < limit - 1e-6)
                    .min_by(|x, y| x.gap.total_cmp(&y.gap));
                if let Some(near) = nearest {
                    found.push((a, b, near));
                }
            }
        }
        for (a, b, near) in found {
            let (a, b) = (a.id.as_str(), b.id.as_str());
            let message = if near.gap < -0.05 {
                format!("segments `{a}` and `{b}` run {:.1} mm into each other", -near.gap)
            } else {
                format!("segments `{a}` and `{b}` pass {:.1} mm apart; keep {limit:.1} mm", near.gap.max(0.0))
            };
            self.find(DrcRule::BundleClash, &[a, b], (near.gap, limit), Some(near.at), message);
        }
    }

    /// What holds a segment, and how far along it.
    fn holds(&self, segment: &'a HarnessSegment) -> Vec<(Hold<'a>, f64)> {
        let at_node = |id: &'a str| match self.harness.node(id).map(|n| &n.kind) {
            Some(NodeKind::Clip { tag, .. }) => Hold::Clip(tag),
            _ => Hold::Node(id),
        };
        let ends = [(at_node(&segment.from_node), 0.0), (at_node(&segment.to_node), segment.length_mm)];
        segment.clips.iter().map(|c| (Hold::Clip(&c.tag), c.station_mm)).chain(ends).collect()
    }

    fn zones(&mut self) {
        let context = self.context;
        let mut found = Vec::new();
        for (segment, tube) in self.harness.segments.iter().zip(&self.tubes) {
            let id = segment.id.as_str();
            // A connector or a clip may stand in a zone, and the bundle has to get to it; a junction may not.
            let seat = |node: &str| {
                let seated = self.harness.node(node).is_some_and(|n| matches!(n.kind, NodeKind::Port { .. } | NodeKind::Clip { .. }));
                if seated { SEAT_MM } else { 0.0 }
            };
            let free = tube.without_ends(seat(&segment.from_node), seat(&segment.to_node));
            for zone in &context.keepouts {
                let Some(near) = free.as_ref().and_then(|t| t.box_approach(&zone.bounds)).filter(|a| a.gap < -ZONE_SLACK_MM) else { continue };
                let why = zone.reason.as_deref().map_or(String::new(), |reason| format!(" ({reason})"));
                let message = format!("segment `{id}` goes {:.1} mm into keepout `{}`{why}", -near.gap, zone.name);
                found.push((DrcRule::Keepout, vec![id, zone.name.as_str()], near, message));
            }
            if let Some(near) = context.envelope.as_ref().and_then(|b| tube.wall_approach(b)).filter(|a| a.gap < -ZONE_SLACK_MM) {
                let message = format!("segment `{id}` sticks {:.1} mm out of the envelope", -near.gap);
                found.push((DrcRule::Envelope, vec![id], near, message));
            }
        }
        for (rule, items, near, message) in found {
            self.find(rule, &items, (-near.gap, ZONE_SLACK_MM), Some(near.at), message);
        }
    }

    fn completeness(&mut self) {
        let placed: BTreeSet<&str> = self.ports().iter().map(|p| p.refdes).collect();
        let harness = self.harness;
        let wired = harness.netlist.connections.iter().flat_map(|c| [c.from_refdes.as_str(), c.to_refdes.as_str()]);
        let unplaced: BTreeSet<&str> = wired.filter(|refdes| !placed.contains(refdes)).collect();
        for refdes in unplaced {
            self.find(DrcRule::UnplacedConnector, &[refdes], (0.0, 1.0), None, format!("connector `{refdes}` is wired but not placed"));
        }
        for wire in &harness.assignment.unrouted {
            let c = &wire.connection;
            let id = format!("{}:{}", c.cable_id, c.wire_index);
            let why = match wire.reason {
                UnroutedReason::FromNotPlaced => format!("`{}` is not placed", c.from_refdes),
                UnroutedReason::ToNotPlaced => format!("`{}` is not placed", c.to_refdes),
                UnroutedReason::NoWay => format!("no segments join `{}` and `{}`", c.from_refdes, c.to_refdes),
            };
            self.find(DrcRule::UnroutedWire, &[&id], (0.0, 1.0), None, format!("wire `{id}` has no way through the harness: {why}"));
        }
    }

    fn clip_crowding(&mut self) {
        let clips = &self.context.clips;
        for (i, a) in clips.iter().enumerate() {
            for b in clips.iter().skip(i + 1).filter(|b| b.tag != a.tag) {
                let spacing = self.spacing(a).max(self.spacing(b));
                let one_part = a.frame_body.is_some() && a.frame_body == b.frame_body;
                let one_face = a.normal.zip(b.normal).is_some_and(|(n, m)| on_one_face((a.origin, n), (b.origin, m), 32.0_f64.to_radians(), 15.0));
                let bolted = a.kind.is_bolted() || b.kind.is_bolted();
                let limit = if one_part || one_face { spacing } else { (0.7 * spacing).max(if bolted { 16.0 } else { 10.0 }) };
                let apart = distance(a.origin, b.origin);
                if apart < limit - 1e-6 {
                    let message = format!("clips `{}` and `{}` are {apart:.1} mm apart and need {limit:.1} mm for their hardware", a.tag, b.tag);
                    self.find(DrcRule::ClipCrowding, &[&a.tag, &b.tag], (apart, limit), Some(b.origin), message);
                }
            }
        }
    }

    /// The room a clip takes on its face, tool and all (mm).
    fn spacing(&self, clip: &ClipPlacement) -> f64 {
        match clip.kind {
            ClipKind::PClamp => self.context.options.clamp_spacing_mm,
            ClipKind::PrintedSaddle => 11.0,
            ClipKind::FirTree => 14.0,
            ClipKind::ZipTieBridge => 12.0,
            ClipKind::Grommet => (clip.bundle_od_mm.max(4.0) + 8.0).max(12.0),
        }
    }

    fn hairpins(&mut self) {
        /// The sharpest a wire may turn from one segment to the next (degrees).
        const LIMIT: f64 = 104.5;
        let harness = self.harness;
        let segments: BTreeMap<&str, &HarnessSegment> = harness.segments.iter().map(|s| (s.id.as_str(), s)).collect();
        let nodes: BTreeMap<&str, &str> = self.ports().iter().map(|p| (p.refdes, p.node.id.as_str())).collect();
        let mut seen: BTreeSet<[&str; 3]> = BTreeSet::new();
        for wire in &harness.assignment.routed {
            let Some(&(mut at)) = nodes.get(wire.connection.from_refdes.as_str()) else { continue };
            for pair in wire.segment_ids.windows(2) {
                let [Some(&a), Some(&b)] = [pair.first(), pair.last()].map(|id| id.and_then(|id| segments.get(id.as_str()))) else { break };
                let Some(node) = a.far_node(at) else { break };
                at = node;
                let (first, second) = if a.id <= b.id { (&a.id, &b.id) } else { (&b.id, &a.id) };
                if !seen.insert([node, first, second]) {
                    continue;
                }
                let (Some(back), Some(on)) = (a.leaving(node), b.leaving(node)) else { continue };
                let turn = direction_angle(-back, on).map_or(0.0, f64::to_degrees);
                if turn > LIMIT {
                    let message = format!("wires turn {turn:.0}° at `{node}`, back from `{}` into `{}`", a.id, b.id);
                    self.find(DrcRule::Hairpin, &[node, &a.id, &b.id], (turn, LIMIT), harness.node(node).map(|n| n.position), message);
                }
            }
        }
    }

    fn clip_suitability(&mut self) {
        let ties: BTreeMap<&str, &ClipPlacement> =
            self.context.clips.iter().filter(|c| matches!(c.kind, ClipKind::FirTree | ClipKind::ZipTieBridge)).map(|c| (c.tag.as_str(), c)).collect();
        for segment in &self.harness.segments {
            let heavy = self.thickest_awg(segment).filter(|awg| *awg <= HEAVY_AWG);
            for clip in &segment.clips {
                let Some(tie) = ties.get(clip.tag.as_str()) else { continue };
                let what = match heavy {
                    Some(awg) => format!("holds {awg} AWG wire"),
                    None if segment.is_dynamic && clip.is_strain_relief => "is the strain relief of a bundle that flexes".into(),
                    None => continue,
                };
                let message = format!("clip `{}` ({}) {what}; a P-clamp is safer", clip.tag, tie.kind.display_label());
                self.find(DrcRule::ClipSuitability, &[&clip.tag, &segment.id], (1.0, 0.0), Some(tie.origin), message);
            }
        }
    }

    fn breakout_retention(&mut self) {
        let limit = self.context.options.max_breakout_retention_mm;
        if !self.on(DrcRule::UnrestrainedBreakout) || limit <= 0.0 {
            return;
        }
        let mut found = Vec::new();
        for node in self.harness.nodes.iter().filter(|n| n.kind == NodeKind::Branch) {
            let incident: Vec<&HarnessSegment> = self.harness.segments_at(&node.id).collect();
            if incident.len() < 3 {
                continue;
            }
            let mut nearest = f64::INFINITY;
            let loose = incident.iter().map(|seg| seg.length_mm).fold(0.0, f64::max);
            for seg in incident {
                let from_here = seg.from_node == node.id;
                for clip in &seg.clips {
                    let d = if from_here { clip.station_mm } else { seg.length_mm - clip.station_mm };
                    nearest = nearest.min(d.max(0.0));
                }
                if let Some(far_id) = seg.far_node(&node.id)
                    && let Some(far) = self.harness.node(far_id)
                    && matches!(far.kind, NodeKind::Clip { .. } | NodeKind::Port { .. })
                {
                    nearest = nearest.min(seg.length_mm);
                }
            }
            if nearest > limit + 1e-6 {
                found.push((node.id.as_str(), node.position, nearest, loose));
            }
        }
        for (id, at, nearest, loose) in found {
            let message = if nearest.is_finite() {
                format!("branch breakout `{id}` has no clip or port within {limit:.0} mm (nearest is {nearest:.0} mm away)")
            } else {
                format!("branch breakout `{id}` has no clip or port on any branch: hold one within {limit:.0} mm")
            };
            // With nothing to measure to, the longest branch runs loose for all its length.
            let measured = if nearest.is_finite() { nearest } else { loose.max(limit) };
            self.find(DrcRule::UnrestrainedBreakout, &[id], (measured, limit), Some(at), message);
        }
    }

    fn sheath_inflation(&mut self) {
        if !self.on(DrcRule::SheathInflation) {
            return;
        }
        for segment in &self.harness.segments {
            let Some(covering) = &segment.covering else { continue };
            let min_od = segment.sizing.core_od_mm + 2.0 * covering.effective_wall_mm();
            if segment.sizing.bundle_od_mm + 0.05 < min_od {
                let id = segment.id.as_str();
                let message = format!(
                    "segment `{id}` has bundle OD Ø{:.2} mm, smaller than its Ø{:.2} mm core + {} covering (needs Ø{min_od:.2} mm)",
                    segment.sizing.bundle_od_mm,
                    segment.sizing.core_od_mm,
                    covering.kind.label()
                );
                self.find(DrcRule::SheathInflation, &[id], (segment.sizing.bundle_od_mm, min_od), segment.point_at(0.5 * segment.length_mm), message);
            }
        }
    }
}

/// A placed connector.
struct Port<'a> {
    node: &'a HarnessNode,
    refdes: &'a str,
    exit: Vec3,
    stub_mm: f64,
    pad_normal: Option<Vec3>,
    meta: Option<&'a ConnectorMeta>,
}

/// What two segments can both be held by.
#[derive(Clone, Copy, PartialEq)]
enum Hold<'a> {
    Node(&'a str),
    Clip(&'a str),
}

impl Hold<'_> {
    fn is_clip(self) -> bool {
        matches!(self, Hold::Clip(_))
    }
}

/// The pieces of a tube outside the stretches `free`, each from and to along it.
fn outside(tube: &Tube, mut free: Vec<[f64; 2]>) -> Vec<Tube> {
    let length = tube.length();
    free.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out = Vec::new();
    let mut from = 0.0_f64;
    for [start, end] in free.into_iter().chain([[length, length]]) {
        if start > from + 1e-9 {
            out.extend(tube.without_ends(from, length - start.min(length)));
        }
        from = from.max(end);
    }
    out
}

fn distance(a: Vec3, b: Vec3) -> f64 {
    PathSpan::Line { a, b }.length().unwrap_or(f64::INFINITY)
}

/// The way a lug's stud stands: up, unless the connector's texts have a `stud_axis:` of `x`, `y`
/// or `z`. `None` where they say it is mounted from the side but not which.
fn stud_axis(meta: &ConnectorMeta) -> Option<Vec3> {
    let subtype = meta.subtype.as_deref().unwrap_or("");
    let text = format!("{} {} {subtype} {}", meta.connector_type, meta.mpn, meta.notes).to_ascii_lowercase();
    for (letter, axis) in [("x", Vec3::X), ("y", Vec3::Y), ("z", Vec3::Z)] {
        if text.contains(&format!("stud_axis:{letter}")) || text.contains(&format!("stud_axis:-{letter}")) {
            return Some(axis);
        }
    }
    let text = text.replace(['_', '-'], " ");
    let sideways = ["side mount", "side stud", "horizontal stud"].iter().any(|hint| text.contains(hint));
    (!sideways).then_some(Vec3::Z)
}

/// Whether a wire carries signals: it is thin, or a word of its cable's name begins like a bus.
fn is_signal_wire(wire: &RoutedWire) -> bool {
    const BUSES: [&str; 10] = ["can", "usb", "eth", "hall", "tdm", "mic", "i2c", "uart", "lidar", "dxl"];
    let cable = wire.connection.cable_id.to_ascii_lowercase();
    let mut words = cable.split(|c: char| !c.is_ascii_alphanumeric());
    wire.gauge.nearest_awg() >= SIGNAL_AWG || words.any(|word| BUSES.iter().any(|bus| word.starts_with(bus)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::ClipStation;
    use crate::harness::samples::*;
    use crate::netlist::{ConnectorMate, ContactPlating, HarnessNetlist};

    fn check(harness: &Harness, context: &DrcContext) -> DrcReport {
        check_harness(harness, context).unwrap()
    }

    fn rules(harness: &Harness, context: &DrcContext) -> Vec<DrcRule> {
        check(harness, context).findings.iter().map(|f| f.rule).collect()
    }

    /// A 100 mm run between `J_A` and `J_B` along X, with one wire.
    fn run(awg: u8) -> Harness {
        let (a, b) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), port("B", v(100.0, 0.0, 0.0), -Vec3::X));
        let segments = vec![straight("S", &a, &b, 4.0)];
        Harness::new(vec![a, b], segments, netlist(&[("W1", awg, "J_A", "J_B")])).unwrap()
    }

    /// [`run`], and a second run `away` from it with a wire of its own.
    fn two_runs(first: (&str, u8), second: (&str, u8), from: Vec3, to: Vec3) -> Harness {
        let (a, b) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), port("B", v(100.0, 0.0, 0.0), -Vec3::X));
        let (c, d) = (port("C", from, Vec3::X), port("D", to, -Vec3::X));
        let segments = vec![straight("S", &a, &b, 4.0), straight("T", &c, &d, 4.0)];
        let wires = netlist(&[(first.0, first.1, "J_A", "J_B"), (second.0, second.1, "J_C", "J_D")]);
        Harness::new(vec![a, b, c, d], segments, wires).unwrap()
    }

    fn clip(tag: &str, station_mm: f64, is_strain_relief: bool) -> ClipStation {
        ClipStation { tag: tag.into(), station_mm, max_bundle_od_mm: None, is_strain_relief }
    }

    #[test]
    fn a_sound_harness_passes() {
        let report = check(&run(20), &DrcContext::default());
        assert_eq!(report.findings, []);
        assert!(report.passed());
    }

    #[test]
    fn a_tight_bend_is_found_where_it_is() {
        let mut harness = run(20);
        let turn = std::f64::consts::FRAC_PI_2;
        let mut bend = |radius: f64| {
            harness.segments[0].spans = vec![PathSpan::Arc { a: v(0.0, 0.0, 0.0), center: v(0.0, radius, 0.0), axis: Vec3::Z, angle: turn }];
            harness.segments[0].length_mm = radius * turn;
            harness.segments[0].required_bend_radius_mm = 16.0;
            harness.nodes[1].position = v(radius, radius, 0.0);
            check(&harness, &DrcContext::default())
        };
        assert_eq!(bend(20.0).of(DrcRule::BendRadius).count(), 0);
        let report = bend(10.0);
        let found = report.of(DrcRule::BendRadius).next().unwrap();
        assert!((found.measured - 10.0).abs() < 1e-3 && found.limit == 16.0, "{found:?}");
        assert_eq!(report.of(DrcRule::SelfIntersection).count(), 0);
        assert_eq!(bend(1.5).of(DrcRule::SelfIntersection).count(), 1);
    }

    #[test]
    fn contacts_and_wires_are_held_to_their_ratings() {
        let harness = run(20);
        let limits = |awg_min, awg_max, od| ContactLimits { awg_min, awg_max, max_insulation_od_mm: Some(od) };
        let with = |limits| rules(&harness, &DrcContext { contacts: [("J_A".to_owned(), limits)].into(), ..DrcContext::default() });
        assert_eq!(with(limits(18, 22, 9.0)), []);
        assert_eq!(with(limits(22, 28, 9.0)), [DrcRule::ContactGauge]);
        assert_eq!(with(limits(18, 22, 0.5)), [DrcRule::ContactInsulation]);
        // What a port says does not put its terminal's own limits out: this one takes 26–30 AWG.
        let mut crimped = run(20);
        crimped.netlist.connectors.get_mut("J_A").unwrap().meta.terminal_mpn = Some("43030-0004".into());
        let of = |awg_min, awg_max, od| {
            let context = DrcContext { contacts: [("J_A".to_owned(), limits(awg_min, awg_max, od))].into(), ..DrcContext::default() };
            check(&crimped, &context).findings.into_iter().map(|f| (f.rule, f.limit)).collect::<Vec<_>>()
        };
        assert_eq!(of(0, 36, 9.0), [(DrcRule::ContactGauge, 26.0), (DrcRule::ContactInsulation, 1.27)]);
        assert_eq!(of(0, 36, 0.5), [(DrcRule::ContactGauge, 26.0), (DrcRule::ContactInsulation, 0.5)]);
        assert_eq!(of(18, 22, 9.0).first(), Some(&(DrcRule::ContactGauge, 26.0)));
        let load = |amps| rules(&harness, &DrcContext { loads_a: [("W1:1".to_owned(), amps)].into(), ..DrcContext::default() });
        let rated = ampacity_a(crate::wire_table::WireGauge::Awg(20));
        assert_eq!(load(rated), []);
        assert_eq!(load(rated + 0.1), [DrcRule::Overcurrent]);
    }

    #[test]
    fn two_wires_do_not_share_a_cavity() {
        let (a, b) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), port("B", v(100.0, 0.0, 0.0), -Vec3::X));
        let segments = vec![straight("S", &a, &b, 4.0)];
        let harness = Harness::new(vec![a, b], segments, netlist(&[("W1", 20, "J_A", "J_B"), ("W2", 20, "J_A", "J_B")])).unwrap();
        let report = check(&harness, &DrcContext::default());
        assert_eq!(report.of(DrcRule::DoubleCrimp).count(), 2);
        assert!(report.findings[0].message.contains("W1:1, W2:1"));
    }

    #[test]
    fn mates_match_in_plating_and_place() {
        let mut harness = run(20);
        harness.netlist.mates.push(ConnectorMate { a_refdes: "J_A".into(), a_pins: vec![1], b_refdes: "J_B".into(), b_pins: vec![1] });
        assert_eq!(rules(&harness, &DrcContext::default()), [DrcRule::MateDistance]);
        let place = |harness: &mut Harness, exit| {
            let NodeKind::Port { exit: b, .. } = &mut harness.nodes[1].kind else { panic!() };
            *b = exit;
        };
        place(&mut harness, Vec3::Y);
        let wide = DrcContext { options: DrcOptions { max_mate_distance_mm: 200.0, ..DrcOptions::default() }, ..DrcContext::default() };
        assert_eq!(rules(&harness, &wide), [DrcRule::MateAxis]);
        place(&mut harness, -Vec3::X);
        for (refdes, plating) in [("J_A", ContactPlating::Tin), ("J_B", ContactPlating::Gold)] {
            harness.netlist.connectors.get_mut(refdes).unwrap().meta.plating = Some(plating);
        }
        assert_eq!(rules(&harness, &wide), [DrcRule::PlatingMismatch]);
    }

    #[test]
    fn a_ring_lug_lies_flat_on_its_pad() {
        let mut harness = run(8);
        harness.netlist.connectors.get_mut("J_A").unwrap().meta.connector_type = "M5 ring lug".into();
        assert!(!rules(&harness, &DrcContext::default()).contains(&DrcRule::RingLug));
        let pad = |harness: &mut Harness, normal| {
            let NodeKind::Port { pad_normal, .. } = &mut harness.nodes[0].kind else { panic!() };
            *pad_normal = normal;
        };
        pad(&mut harness, Some(Vec3::X));
        let report = check(&harness, &DrcContext::default());
        assert!((report.of(DrcRule::RingLug).next().unwrap().measured - 90.0).abs() < 1e-9);
        // Without a pad the connector's own texts say how its stud stands.
        pad(&mut harness, None);
        let notes = |harness: &mut Harness, text: &str| {
            harness.netlist.connectors.get_mut("J_A").unwrap().meta.notes = text.into();
            check(harness, &DrcContext::default()).of(DrcRule::RingLug).count()
        };
        assert_eq!(notes(&mut harness, "stud_axis:-x"), 1);
        assert_eq!(notes(&mut harness, "side-mount"), 0);
    }

    #[test]
    fn a_flexing_segment_is_gripped_on_both_sides() {
        let mut harness = run(20);
        harness.segments[0].is_dynamic = true;
        let mut with = |clips: &[ClipStation]| {
            harness.segments[0].clips = clips.to_vec();
            let report = check(&harness, &DrcContext::default());
            report.findings.first().map(|f| f.message.clone()).unwrap_or_default()
        };
        assert!(with(&[]).contains("either side"));
        assert!(with(&[clip("C1", 10.0, true), clip("C2", 90.0, false)]).contains("its end"));
        assert!(with(&[clip("C2", 90.0, true)]).contains("its start"));
        assert_eq!(with(&[clip("C1", 10.0, true), clip("C2", 90.0, true)]), "");
        // Two on one side hold nothing on the other.
        assert!(with(&[clip("C1", 10.0, true), clip("C2", 40.0, true)]).contains("its end"));
        assert!(with(&[clip("C1", 60.0, true), clip("C2", 90.0, true)]).contains("its start"));
    }

    #[test]
    fn a_long_run_is_held_and_fits_its_clips() {
        let (a, b) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), port("B", v(300.0, 0.0, 0.0), -Vec3::X));
        let segments = vec![straight("S", &a, &b, 4.0)];
        let mut harness = Harness::new(vec![a, b], segments, netlist(&[("W1", 20, "J_A", "J_B")])).unwrap();
        harness.segments[0].clips = vec![clip("C1", 100.0, false)];
        let report = check(&harness, &DrcContext::default());
        assert_eq!((report.findings.len(), report.findings[0].measured, report.findings[0].at), (1, 200.0, Some(v(200.0, 0.0, 0.0))));
        harness.segments[0].clips = vec![clip("C1", 150.0, false)];
        assert_eq!(rules(&harness, &DrcContext::default()), []);
        harness.segments[0].clips[0].max_bundle_od_mm = Some(3.0);
        assert_eq!(rules(&harness, &DrcContext::default()), [DrcRule::ClipFill]);
        harness.segments[0].clips[0].max_bundle_od_mm = Some(4.0);
        assert_eq!(rules(&harness, &DrcContext::default()), []);
    }

    #[test]
    fn signals_keep_away_from_power_beside_them_but_may_cross_it() {
        let beside = |y| two_runs(("BATTERY", 10), ("CAN_BUS", 22), v(0.0, y, 0.0), v(100.0, y, 0.0));
        let report = check(&beside(8.0), &DrcContext::default());
        let found: Vec<_> = report.of(DrcRule::EmiSeparation).collect();
        assert_eq!((found.len(), found[0].items.as_slice()), (1, ["T".to_owned(), "S".to_owned()].as_slice()));
        assert!((found[0].measured - 4.0).abs() < 0.2, "{found:?}");
        assert_eq!(rules(&beside(16.0), &DrcContext::default()), []);
        let across = two_runs(("BATTERY", 10), ("CAN_BUS", 22), v(50.0, -50.0, 8.0), v(50.0, 50.0, 8.0));
        assert_eq!(rules(&across, &DrcContext::default()), []);
        // Neither of these is a bus: `scan` and `american` only have `can` in them.
        let named = two_runs(("BATTERY", 10), ("SCAN_AMERICAN", 20), v(0.0, 8.0, 0.0), v(100.0, 8.0, 0.0));
        assert_eq!(rules(&named, &DrcContext::default()), []);
    }

    #[test]
    fn bundles_keep_out_of_each_other_and_of_zones() {
        let across = |z| two_runs(("W1", 20), ("W2", 20), v(50.0, -50.0, z), v(50.0, 50.0, z));
        let report = check(&across(2.0), &DrcContext::default());
        assert_eq!(report.findings.len(), 1);
        assert!(report.findings[0].message.contains("2.0 mm into each other"), "{:?}", report.findings);
        assert_eq!(rules(&across(5.0), &DrcContext::default()), [DrcRule::BundleClash]);
        assert_eq!(rules(&across(6.0), &DrcContext::default()), []);

        let zone = |min, max| vec![Keepout { name: "motor".into(), bounds: Aabb3 { min, max }, reason: Some("hot".into()) }];
        let mut context = DrcContext { keepouts: zone(v(40.0, 0.0, -9.0), v(60.0, 9.0, 9.0)), ..DrcContext::default() };
        assert!(check(&run(20), &context).findings[0].message.contains("keepout `motor` (hot)"));
        // Its connectors may stand in one.
        context.keepouts = zone(v(-9.0, -9.0, -9.0), v(10.0, 9.0, 9.0));
        assert_eq!(rules(&run(20), &context), []);
        context.envelope = Some(Aabb3 { min: v(-9.0, -9.0, -9.0), max: v(90.0, 9.0, 9.0) });
        let report = check(&run(20), &context);
        assert_eq!(report.findings[0].rule, DrcRule::Envelope);
        assert!((report.findings[0].measured - 10.0).abs() < 2.1, "{:?}", report.findings);
    }

    #[test]
    fn a_junction_in_a_zone_is_not_a_connector_in_one() {
        let (a, j) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), node("J", v(60.0, 0.0, 0.0), NodeKind::Branch));
        let b = port("B", v(120.0, 0.0, 0.0), -Vec3::X);
        let segments = vec![straight("S", &a, &j, 4.0), straight("T", &j, &b, 4.0)];
        let harness = Harness::new(vec![a, j, b], segments, netlist(&[("W1", 20, "J_A", "J_B")])).unwrap();
        let bounds = Aabb3 { min: v(55.0, -9.0, -9.0), max: v(65.0, 9.0, 9.0) };
        let keepouts = vec![Keepout { name: "motor".into(), bounds, reason: None }];
        assert_eq!(rules(&harness, &DrcContext { keepouts, ..DrcContext::default() }), [DrcRule::Keepout; 2]);
    }

    #[test]
    fn bundles_that_share_a_place_clash_away_from_it() {
        let clashes = |harness: &Harness| check(harness, &DrcContext::default()).of(DrcRule::BundleClash).count();
        // Crossing 10 mm apart in one clip, they are tied there; crossing again 60 mm on, they clash.
        let mut crossed = two_runs(("W1", 20), ("W2", 20), v(0.0, 0.0, 3.0), v(100.0, 0.0, 3.0));
        for segment in &mut crossed.segments {
            segment.clips = vec![clip("C1", 20.0, false)];
        }
        let arch = |z: f64| {
            let corners = [v(0.0, 0.0, 30.0), v(20.0, 0.0, 4.0), v(50.0, 0.0, 30.0), v(80.0, 0.0, z), v(100.0, 0.0, 30.0)];
            corners.windows(2).map(|w| PathSpan::Line { a: w[0], b: w[1] }).collect::<Vec<_>>()
        };
        let mut with = |z: f64| {
            let spans = arch(z);
            let lengths: Vec<f64> = spans.iter().map(|s| s.length().unwrap()).collect();
            crossed.segments[1].length_mm = lengths.iter().sum();
            crossed.segments[1].clips[0].station_mm = lengths[0];
            crossed.segments[1].spans = spans;
            clashes(&crossed)
        };
        assert_eq!(with(20.0), 0);
        assert_eq!(with(2.0), 1);
        // Tied together at two clips, they lie side by side between them.
        let mut tied = two_runs(("W1", 20), ("W2", 20), v(0.0, 40.0, 0.0), v(100.0, 40.0, 0.0));
        let corners = [v(0.0, 40.0, 0.0), v(20.0, 4.0, 0.0), v(80.0, 4.0, 0.0), v(100.0, 40.0, 0.0)];
        tied.segments[1].spans = corners.windows(2).map(|w| PathSpan::Line { a: w[0], b: w[1] }).collect();
        let slope = tied.segments[1].spans[0].length().unwrap();
        tied.segments[1].length_mm = 60.0 + 2.0 * slope;
        assert_eq!(clashes(&tied), 1);
        tied.segments[0].clips = vec![clip("C1", 20.0, false), clip("C2", 80.0, false)];
        tied.segments[1].clips = vec![clip("C1", slope, false), clip("C2", slope + 60.0, false)];
        assert_eq!(clashes(&tied), 0);

        // Two branches of one junction that come together again further on.
        let (j, b, c) =
            (node("J", v(0.0, 0.0, 0.0), NodeKind::Branch), port("B", v(100.0, 0.0, 0.0), -Vec3::X), port("C", v(100.0, 2.0, 0.0), -Vec3::X));
        let bow = |y: f64| {
            let corners = [v(0.0, 0.0, 0.0), v(50.0, y, 0.0), v(100.0, 2.0, 0.0)];
            let mut bowed = straight("T", &j, &c, 4.0);
            bowed.spans = corners.windows(2).map(|w| PathSpan::Line { a: w[0], b: w[1] }).collect();
            bowed.length_mm = bowed.spans.iter().map(|s| s.length().unwrap()).sum();
            Harness::new(vec![j.clone(), b.clone(), c.clone()], vec![straight("S", &j, &b, 4.0), bowed], netlist(&[("W1", 20, "J_B", "J_C")]))
                .unwrap()
        };
        assert_eq!(clashes(&bow(60.0)), 0);
        assert_eq!(clashes(&bow(3.0)), 1);
    }

    #[test]
    fn what_is_missing_is_found() {
        let (a, b) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), port("B", v(100.0, 0.0, 0.0), -Vec3::X));
        let wires = netlist(&[("W1", 20, "J_A", "J_B"), ("W2", 20, "J_X", "J_Y")]);
        let report = check(&Harness::new(vec![a, b], vec![], wires).unwrap(), &DrcContext::default());
        assert_eq!(report.of(DrcRule::UnplacedConnector).count(), 2);
        let unrouted: Vec<_> = report.of(DrcRule::UnroutedWire).map(|f| f.message.as_str()).collect();
        assert!(unrouted[0].contains("no segments join") && unrouted[1].contains("is not placed"), "{unrouted:?}");
    }

    #[test]
    fn a_junction_does_not_send_wires_back() {
        let (a, j) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), node("J", v(60.0, 0.0, 0.0), NodeKind::Branch));
        let at = |b: Vec3| {
            let b = port("B", b, Vec3::X);
            let segments = vec![straight("S", &a, &j, 4.0), straight("T", &j, &b, 4.0)];
            Harness::new(vec![a.clone(), j.clone(), b], segments, netlist(&[("W1", 20, "J_A", "J_B")])).unwrap()
        };
        assert_eq!(rules(&at(v(60.0, 60.0, 0.0)), &DrcContext::default()), []);
        assert_eq!(rules(&at(v(10.0, 20.0, 0.0)), &DrcContext::default()), [DrcRule::Hairpin]);
    }

    #[test]
    fn a_connector_has_straight_wires_before_a_turn() {
        let (a, j) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), node("J", v(6.0, 0.0, 0.0), NodeKind::Branch));
        let b = port("B", v(6.0, 60.0, 0.0), -Vec3::Y);
        let segments = vec![straight("S", &a, &j, 4.0), straight("T", &j, &b, 4.0)];
        let mut harness = Harness::new(vec![a, j, b], segments, netlist(&[("W1", 20, "J_A", "J_B")])).unwrap();
        assert_eq!(rules(&harness, &DrcContext::default()), [DrcRule::ShortBreakout]);
        harness.netlist.connectors.get_mut("J_B").unwrap().meta.pincount = 6;
        let NodeKind::Port { stub_mm, .. } = &mut harness.nodes[2].kind else { panic!() };
        *stub_mm = 2.0;
        assert_eq!(rules(&harness, &DrcContext::default()), [DrcRule::ShortStub, DrcRule::ShortBreakout]);
    }

    #[test]
    fn clips_have_room_and_suit_what_they_hold() {
        let at = |tag: &str, x: f64, kind| ClipPlacement {
            tag: tag.into(),
            origin: v(x, 0.0, 0.0),
            normal: Some(Vec3::Z),
            frame_body: None,
            kind,
            bundle_od_mm: 4.0,
        };
        let mut harness = run(8);
        harness.segments[0].clips = vec![clip("C1", 40.0, false), clip("C2", 60.0, false)];
        let with = |kind| DrcContext { clips: vec![at("C1", 40.0, kind), at("C2", 60.0, kind)], ..DrcContext::default() };
        assert_eq!(rules(&harness, &with(ClipKind::PClamp)), [DrcRule::ClipCrowding]);
        let report = check(&harness, &with(ClipKind::FirTree));
        assert_eq!(report.of(DrcRule::ClipSuitability).count(), 2);
        assert!(report.passed());
        // On faces that look different ways they may be closer.
        let mut turned = with(ClipKind::PClamp);
        turned.clips[1].normal = Some(Vec3::Y);
        assert_eq!(rules(&harness, &turned), []);
    }

    #[test]
    fn a_breakout_is_held_near_where_it_splits() {
        let (split, a) = (node("M", v(0.0, 0.0, 0.0), NodeKind::Branch), node("A", v(-200.0, 0.0, 0.0), NodeKind::Waypoint));
        let (b, c) = (node("B", v(150.0, 0.0, 0.0), NodeKind::Waypoint), node("C", v(0.0, 120.0, 0.0), NodeKind::Waypoint));
        let segments = vec![straight("S", &a, &split, 4.0), straight("T", &split, &b, 4.0), straight("U", &split, &c, 4.0)];
        let mut harness = Harness::new(vec![split, a, b, c], segments, HarnessNetlist::default()).unwrap();
        let loose = |harness: &Harness| {
            let report = check(harness, &DrcContext::default());
            report.of(DrcRule::UnrestrainedBreakout).map(|f| (f.measured, f.message.clone())).next()
        };
        // Nothing holds it at all: the longest branch is what hangs loose.
        let (measured, message) = loose(&harness).unwrap();
        assert!(measured == 200.0 && message.contains("on any branch"), "{measured} {message}");
        harness.segments[0].clips = vec![clip("C1", 80.0, false)];
        let (measured, message) = loose(&harness).unwrap();
        assert!((measured - 120.0).abs() < 1e-9 && message.contains("120 mm away"), "{measured} {message}");
        harness.segments[1].clips = vec![clip("C2", 60.0, false)];
        assert_eq!(loose(&harness), None);
    }

    #[test]
    fn a_rule_can_be_left_out() {
        let options = DrcOptions { skip: [DrcRule::BundleClash].into(), ..DrcOptions::default() };
        let context = DrcContext { options, ..DrcContext::default() };
        let across = two_runs(("W1", 20), ("W2", 20), v(50.0, -50.0, 2.0), v(50.0, 50.0, 2.0));
        assert_eq!(rules(&across, &context), []);
    }

    #[test]
    fn limits_that_cannot_be_checked_are_refused() {
        let refused = |context: DrcContext, why: &str| {
            let error = check_harness(&run(20), &context).unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
        };
        let options = DrcOptions { min_emi_gap_mm: f64::NAN, ..DrcOptions::default() };
        refused(DrcContext { options, ..DrcContext::default() }, "the limit for EMI gap is NaN");
        refused(DrcContext { loads_a: [("W1:1".to_owned(), f64::NAN)].into(), ..DrcContext::default() }, "the load of wire");
        refused(DrcContext { loads_a: [("W9:1".to_owned(), 1.0)].into(), ..DrcContext::default() }, "does not connect");
        refused(DrcContext { envelope: Some(Aabb3::EMPTY), ..DrcContext::default() }, "the envelope");
        let contacts = ContactLimits { awg_min: 18, awg_max: 22, max_insulation_od_mm: Some(f64::NAN) };
        refused(DrcContext { contacts: [("J_A".to_owned(), contacts)].into(), ..DrcContext::default() }, "not a range");
        let mut harness = run(20);
        harness.netlist = HarnessNetlist::default();
        harness.segments[0].length_mm = f64::NAN;
        assert!(check_harness(&harness, &DrcContext::default()).is_err());
    }
}
