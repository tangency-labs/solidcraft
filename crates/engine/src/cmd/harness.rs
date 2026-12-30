//! Wire-harness engine commands (`route.netlist.*`, `route.auto`, `route.relax`, `route.bom`,
//! `route.wireviz.*`, `route.nailboard.export`, `route.guide.export`) and shared DRC / BOM
//! builders wired into `route.check`.
//!
//! All disk access goes through [`solidcraft_io::vfs`] (`cargo xtask raw-files`) and all 3D
//! geometry/vector math lives in `cad_geom` / `solidcraft_feature_route` (`cargo xtask app-geometry`).

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::Aabb3;
use serde_json::{Value, json};
use solidcraft_doc::FeatureKind;
use solidcraft_doc::ports::{AnchorOn, ClipKind as DocClipKind, PortKind};
use solidcraft_doc::routes::{
    CableRoute, RouteAnchor, RouteLay, SavedConnectorMate, SavedContactPlating, SavedHarnessMetadata, SavedLogicalCable, SavedLogicalConnector,
    SavedLogicalWire, SavedNetConnection, SavedNetlist,
};
use solidcraft_feature_route::Sharp;
use solidcraft_feature_route::auto_route::{
    AutoRouteRequest, BoxObstacles, ClipGate, Hold, PortExit, RelaxNode, RelaxOptions, RelaxSegment, RouteEnd, RouteSettings, find_route,
    relax_harness,
};
use solidcraft_feature_route::build_guide::{BuildGuideContext, build_guide};
use solidcraft_feature_route::bundle::{BundleLay, BundleSizing, ConductorSpec, bundle_sizing, required_bend_radius_mm};
use solidcraft_feature_route::drc::{ClipPlacement, ContactLimits, DrcContext, DrcOptions, DrcRule, Keepout, check_harness};
use solidcraft_feature_route::harness::{ClipKind as RouteClipKind, ClipStation, Harness, HarnessNode, HarnessSegment, NodeKind};
use solidcraft_feature_route::nailboard::{NailboardOptions, SheetOptions, SheetSize, flatten_harness, nailboard_sheet, nailboard_warnings};
use solidcraft_feature_route::netlist::{
    BomSegmentInput, HarnessBom, HarnessNetlist, LogicalCable, LogicalConnector, LogicalWire, NetConnection, build_harness_bom_with_wire_lengths,
};
use solidcraft_feature_route::wire_table::{InsulationType, WireGauge};
use solidcraft_feature_route::wireviz::{MAX_PINS, MAX_WIREVIZ_BYTES, parse_wireviz_yaml, sync_wireviz_lengths};

use crate::params::bad;
use crate::schema::harness::{
    BomConnectorRowOut, BomCoveringRowOut, BomSpoolRowOut, BomWireRowOut, BuildGuideFormat, ContactPlatingParam, HarnessMetadataParam,
    KeepoutZoneParam, NailboardFormat, NailboardSheetSize, NetlistCableParam, NetlistConnectionParam, NetlistConnectorParam, NetlistMateParam,
    NetlistWireParam, RelaxedLugInfo, RelaxedRouteSummary, RouteAutoParams, RouteAutoResult, RouteBomParams, RouteBomResult, RouteGuideExportParams,
    RouteGuideExportResult, RouteNailboardExportParams, RouteNailboardExportResult, RouteNetlistGetParams, RouteNetlistGot, RouteNetlistSetParams,
    RouteNetlistSummary, RouteRelaxParams, RouteRelaxResult, RouteWirevizImportParams, RouteWirevizImportResult, RouteWirevizSyncParams,
    RouteWirevizSyncResult, WirevizSyncDiffOut, WirevizWarningOut,
};
use crate::schema::route_check::{RouteDrcClearanceHit, RouteDrcFinding, RouteDrcParams, RouteDrcReport, RouteDrcUnchecked};
use crate::{Result, Session, Vec3};

use super::ports::{clip_index, port_index};
use super::route_check::radius;
use super::routes::{
    CableJunctions, Host, anchor_at, carried_splits, combine_effective_anchors, exact_anchor_path, one_place_each, parse_lay, parse_sheath,
    parse_wires, placeless, route_id, shown_direction, turned,
};

pub(super) const NETLIST_SET_DOC: &str = "metadata?, connectors?, cables?, connections?, mates?, replace?: bool (default false), clear?: bool \
    → {connectors, cables, connections, mates}: sets, merges or clears the design's saved wire-harness netlist. One undo step";
pub(super) const NETLIST_GET_DOC: &str =
    "→ {metadata, connectors, cables, connections, mates}: reads the design's saved wire-harness netlist. Read-only";
pub(super) const AUTO_DOC: &str = "from: {port} | {occurrence, point, direction?}, to: {port} | {occurrence, point, direction?}, clips?: [clip id|name…], \
    route?: existing route to update, name?, od?, wires?, lay?, sheath?, is_dynamic?, clearance_mm? (default 3), min_bend_factor? (default 4, or 6 when dynamic), \
    keepout_zones?, bounds?, ignore_bodies?, wall_weight?, grid_step_mm?, body?: true → routes around solid obstacles in the design while honouring \
    port exits, stubs, clips, clearance and bend radius, saving or updating the route (and optional Cable body). One undo step";
pub(super) const RELAX_DOC: &str = "routes?: [route id|name…] (default: all saved routes), clearance_mm? (default 2), max_shift_mm? (default 18), \
    max_iterations? (default 25), clock_lugs? (default true), emi_separation_mm?, keepout_zones?, bounds?, ignore_bodies? → eases free waypoints, \
    junctions and ring-lug exits around obstacles, neighbouring bundles and bend limits. One undo step";
pub(super) const BOM_DOC: &str = "routes?: [route id|name…], name?, slack_fraction? (default 0.05), round_mm? (default 5), path?: CSV output path \
    → structured wire-harness BOM, From-To cut list, wire spools, connectors, coverings and copper/total mass (optionally exported as CSV)";
pub(super) const WIREVIZ_IMPORT_DOC: &str = "path?: WireViz YAML file path, yaml?: inline WireViz YAML text (give one, not both), replace?: bool \
    → parses WireViz YAML into the design's saved netlist (`route_netlist`). One undo step";
pub(super) const WIREVIZ_SYNC_DOC: &str = "path?: WireViz YAML file path, yaml?: inline YAML (give one, not both), routes?, slack_fraction?, \
    round_mm?, dry_run?: bool (default false) → writes measured 3D / cut lengths back into WireViz YAML in-place while preserving comments";
pub(super) const NAILBOARD_EXPORT_DOC: &str = "path?: .svg or .pdf path (omit to return SVG inline), format?: svg|pdf, routes?, scale? (default 1), \
    sheet_size?: auto|a3|a2|a1|a0, fold_width_mm?, branch_margin_mm?, wire_table?, connector_table?, shop_notes? → exports a 1:1 flattened harness nailboard";
pub(super) const GUIDE_EXPORT_DOC: &str = "path?: .md or .html path (omit to return inline), format?: markdown|html, routes?, nailboard_file?, \
    extra_notes? → exports a step-by-step wire-harness assembly, bench test and installation build guide";

pub(super) fn auto_makes_body(p: &Value) -> bool {
    p.get("body").and_then(Value::as_bool).unwrap_or(false)
}

fn doc_clip_kind_to_route(kind: DocClipKind) -> RouteClipKind {
    match kind {
        DocClipKind::PClamp => RouteClipKind::PClamp,
        DocClipKind::PrintedSaddle => RouteClipKind::PrintedSaddle,
        DocClipKind::FirTree => RouteClipKind::FirTree,
        DocClipKind::Grommet => RouteClipKind::Grommet,
        DocClipKind::CableTie => RouteClipKind::ZipTieBridge,
    }
}

fn parse_box(zone: &KeepoutZoneParam, label: &str, cmd: &str) -> Result<Aabb3> {
    let min = Vec3::from(zone.min);
    let max = Vec3::from(zone.max);
    if !min.is_finite() || !max.is_finite() {
        return Err(bad(cmd, format!("`{label}` bounds must be finite [x, y, z] coordinates")));
    }
    if zone.min[0] >= zone.max[0] || zone.min[1] >= zone.max[1] || zone.min[2] >= zone.max[2] {
        return Err(bad(cmd, format!("`{label}` must have min < max on all three axes")));
    }
    Ok(Aabb3 { min, max })
}

fn parse_drc_rule(name: &str) -> Option<DrcRule> {
    let key = name.trim().to_ascii_lowercase();
    [
        DrcRule::BendRadius,
        DrcRule::SelfIntersection,
        DrcRule::ClipFill,
        DrcRule::StrainRelief,
        DrcRule::PlatingMismatch,
        DrcRule::MateDistance,
        DrcRule::MateAxis,
        DrcRule::DoubleCrimp,
        DrcRule::ShortStub,
        DrcRule::ShortBreakout,
        DrcRule::RingLug,
        DrcRule::ContactGauge,
        DrcRule::ContactInsulation,
        DrcRule::Overcurrent,
        DrcRule::UnsupportedSpan,
        DrcRule::EmiSeparation,
        DrcRule::BundleClash,
        DrcRule::Keepout,
        DrcRule::Envelope,
        DrcRule::UnplacedConnector,
        DrcRule::UnroutedWire,
        DrcRule::ClipCrowding,
        DrcRule::Hairpin,
        DrcRule::ClipSuitability,
        DrcRule::UnrestrainedBreakout,
        DrcRule::SheathInflation,
    ]
    .into_iter()
    .find(|r| r.as_str() == key)
}

/// Resolve an optional list of route ids/names; empty means every saved route in the design.
fn select_routes(s: &Session, keys: &[Value], cmd: &str) -> Result<Vec<u64>> {
    if keys.is_empty() {
        return Ok(s.doc.cable_routes.iter().map(|r| r.id).collect());
    }
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        let id = route_id(s, key, cmd)?;
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

/// Build `BoxObstacles` from all solid bodies in `s.world_state()` excluding cable bodies,
/// referenced clip bodies, and any explicitly ignored body names.
fn model_obstacles(s: &Session, ignore_bodies: &[String], ignore_clips: &BTreeSet<u64>, cmd: &str) -> Result<(BoxObstacles, Aabb3)> {
    let st = s.world_state()?;
    if let Some(unknown) = ignore_bodies.iter().find(|name| !st.bodies.iter().any(|b| b.name == **name)) {
        return Err(bad(cmd, format!("no body is named `{unknown}` in `ignore_bodies`")));
    }
    let ignore: BTreeSet<&str> = ignore_bodies.iter().map(String::as_str).collect();
    let mut boxes = Vec::new();
    let mut overall = Aabb3::EMPTY;
    for b in &st.bodies {
        if ignore.contains(b.name.as_str()) || b.envelope {
            continue;
        }
        match s.doc.feature(b.feature).map(|f| &f.kind) {
            Some(FeatureKind::CableBody { .. }) => continue,
            Some(FeatureKind::RouteClip { clip }) if ignore_clips.contains(clip) => continue,
            _ => {}
        }
        let bb = b.body.exact_bounds().unwrap_or_else(|_| b.outline_bounds());
        if !bb.is_empty() && bb.min.is_finite() && bb.max.is_finite() {
            overall = overall.union(&bb);
            boxes.push(bb);
        }
    }
    Ok((BoxObstacles { boxes }, overall))
}

/// A design's routes as a `feature-route` [`Harness`], with what its BOM, checks and drawings read
/// beside it.
pub(super) struct BuiltHarness {
    pub harness: Harness,
    /// The length of each wire's own path, turns and fans and all, by its id; none for a wire
    /// that cannot be laid in every bundle it runs through.
    pub wire_lengths_mm: BTreeMap<String, f64>,
    pub bom_segments: Vec<BomSegmentInput>,
    pub clip_placements: Vec<ClipPlacement>,
    pub clip_kinds: BTreeMap<String, RouteClipKind>,
    pub contact_limits: BTreeMap<String, ContactLimits>,
    pub port_internal_mm: BTreeMap<String, f64>,
    /// The selected routes left out, each with why it cannot be laid.
    pub unlaid: Vec<(String, String)>,
}

/// Convert the design's selected routes, ports, clips and netlist into a [`BuiltHarness`] at the
/// current pose (`shown == false` reads placed model poses; `shown == true` reads shown viewport
/// poses).
pub(super) fn build_document_harness(s: &Session, route_ids: &[u64], shown: bool, slack_fraction: f64, cmd: &str) -> Result<BuiltHarness> {
    let doc = &s.doc;
    let selected: BTreeSet<u64> = route_ids.iter().copied().collect();
    let mut netlist: HarnessNetlist = doc.route_netlist.to_feature_netlist();
    let mut nodes: BTreeMap<String, HarnessNode> = BTreeMap::new();
    let mut segments: Vec<HarnessSegment> = Vec::new();
    let mut bom_segments: Vec<BomSegmentInput> = Vec::new();
    let mut clip_placements: BTreeMap<String, ClipPlacement> = BTreeMap::new();
    let mut clip_kinds: BTreeMap<String, RouteClipKind> = BTreeMap::new();
    let mut contact_limits: BTreeMap<String, ContactLimits> = BTreeMap::new();
    let mut port_internal_mm: BTreeMap<String, f64> = BTreeMap::new();
    let mut unlaid: Vec<(String, String)> = Vec::new();
    // The length of each conductor in each segment, by the segment's and the wire's ids.
    let mut conductor_mm: BTreeMap<(String, String), f64> = BTreeMap::new();

    // Register all healthy saved ports as nodes and populate contact limits / connector metadata.
    for port in &doc.ports {
        let bare = RouteAnchor {
            occurrence: port.occurrence.clone(),
            component: port.component,
            point: port.point,
            on: Some(AnchorOn::Port(port.id)),
            sources: port.sources.clone(),
            ..placeless()
        };
        let Ok(pos) = anchor_at(s, &bare, shown) else { continue };
        let world_dir = |d: Vec3| -> Option<Vec3> {
            if port.occurrence.is_empty() {
                Some(d)
            } else if shown {
                shown_direction(s, &port.occurrence, d)
            } else {
                s.occurrence_placement(&port.occurrence).ok().map(|p| turned(&p.world, d))
            }
        };
        let exit = world_dir(port.exit_dir).unwrap_or(port.exit_dir);
        let pad_normal = port.pad_normal.and_then(world_dir);
        let node_id = format!("port:{}", port.id);
        nodes.insert(
            node_id.clone(),
            HarnessNode { id: node_id, position: pos, kind: NodeKind::Port { refdes: port.name.clone(), exit, stub_mm: port.stub_mm(), pad_normal } },
        );
        if let Some(depth) = port.depth_mm {
            port_internal_mm.insert(port.name.clone(), depth.max(0.0));
        }
        if let Some(max_od) = port.max_wire_od_mm {
            contact_limits.insert(port.name.clone(), ContactLimits { awg_min: 0, awg_max: 36, max_insulation_od_mm: Some(max_od) });
        }
        let entry = netlist
            .connectors
            .entry(port.name.clone())
            .or_insert_with(|| LogicalConnector { refdes: port.name.clone(), ..LogicalConnector::default() });
        if entry.meta.pincount == 0
            && let Some(pc) = port.pin_count
        {
            entry.meta.pincount = pc;
        }
        if entry.meta.connector_type.is_empty() {
            if port.kind == PortKind::Lug {
                entry.meta.connector_type = "Ring Lug".into();
            } else if let Some(cat) = &port.catalog_id {
                entry.meta.connector_type = cat.clone();
            }
        }
        if entry.meta.plating.is_none()
            && let Some(plating) = port.plating.as_deref().and_then(solidcraft_feature_route::netlist::ContactPlating::parse)
        {
            entry.meta.plating = Some(plating);
        }
    }

    // Without a saved netlist, the wires a route lists itself stand for one, so the BOM, the checks
    // and the drawings read them too.
    let synthesize_explicit = netlist.connections.is_empty();
    let split_nodes: BTreeSet<(u64, usize)> = doc.cable_routes.iter().filter_map(|r| r.from.and_then(|f| doc.route_resolved_split(f))).collect();
    let mat_of = |occ: &[u64]| -> Option<solidcraft_doc::Mat> {
        if occ.is_empty() {
            Some(solidcraft_doc::IDENTITY)
        } else if shown {
            s.shown_occurrence_placement(occ).ok().map(|p| p.world)
        } else {
            s.occurrence_placement(occ).ok().map(|p| p.world)
        }
    };
    let branch_tangents = solidcraft_doc::document_branch_tangents(doc, &mat_of);

    for route in doc.cable_routes.iter().filter(|r| selected.contains(&r.id)) {
        let Some(effective) = doc.route_effective_anchors(route).filter(|e| e.len() >= 2) else {
            unlaid.push((route.name.clone(), "the route it branches from cannot be read".into()));
            continue;
        };
        let pts: Vec<Vec3> = match effective.iter().map(|a| anchor_at(s, a, shown)).collect::<std::result::Result<Vec<_>, _>>() {
            Ok(pts) => pts,
            Err(broken) => {
                unlaid.push((route.name.clone(), format!("an anchor is broken: {}", broken.word())));
                continue;
            }
        };
        let placed: Vec<(Vec3, Option<Vec3>)> = effective
            .iter()
            .zip(&pts)
            .map(|(a, &p)| {
                let dir = a.direction.and_then(|d| {
                    if a.occurrence.is_empty() {
                        Some(d)
                    } else if shown {
                        shown_direction(s, &a.occurrence, d)
                    } else {
                        s.occurrence_placement(&a.occurrence).ok().map(|pl| turned(&pl.world, d))
                    }
                });
                (p, dir)
            })
            .collect();
        let last = effective.len() - 1;
        let mut cuts = vec![0usize];
        cuts.extend(doc.route_split_indices(route));
        cuts.push(last);
        cuts.dedup();
        let multi = cuts.len() > 2;
        let span_conductors = doc.route_span_conductors(route);
        let covering = route.sheath.as_ref().map(|sh| sh.to_covering_spec());
        // The route's cable, laid once as its Cable feature lays it (as the anchors alone say where it
        // has none) and cut at its splits. A route that cannot be laid is left out and says why: a
        // line in its place would have lengths the cable does not.
        let has_body = doc.features.iter().any(|f| !f.suppressed && matches!(f.kind, FeatureKind::CableBody { route: rid, .. } if rid == route.id));
        let corner = if has_body {
            solidcraft_doc::route_body_corner(doc, route, &effective, &span_conductors, doc.cable_corner_radius(route.id))
        } else {
            None
        };
        let laid = solidcraft_doc::evaluate_route(doc, route, &effective, &placed, &branch_tangents, &mat_of, corner, Sharp::Kept).and_then(|path| {
            let mut parts = Vec::with_capacity(cuts.len());
            for (k, pair) in cuts.windows(2).enumerate() {
                let &[start_i, end_i] = pair else { continue };
                let Some((from, to)) = path.stations(start_i, end_i) else { continue };
                // Anchors at one point have no cable between them.
                if to - from > 1e-6 {
                    parts.push((k, start_i, end_i, from, to, path.between(start_i, end_i)?));
                }
            }
            Ok((path, parts))
        });
        let (path, parts) = match laid {
            Ok(laid) => laid,
            Err(why) => {
                unlaid.push((route.name.clone(), why.to_string()));
                continue;
            }
        };
        let seg_id_of = |k: usize| if multi { format!("R{}_{}", route.id, k) } else { format!("R{}", route.id) };
        let sheath = route.sheath.as_ref().map(|sh| sh.to_sheath_spec());
        // The length of each conductor in each of the route's parts, turns and fans and all. A
        // bundle whose conductors cannot be laid has its centreline's.
        let places = solidcraft_doc::route_split_places(doc, route, &mat_of);
        for span in &span_conductors {
            let Ok(bundle) = solidcraft_doc::laid_route_span(doc, route, &effective, &path, span, &places, &mat_of) else { continue };
            let Some((span_from, span_to)) = path.stations(span.start_anchor, span.end_anchor) else { continue };
            for (i, (spec, wire)) in span.conductors.iter().zip(&bundle.wires).enumerate() {
                let wire_id = if route.wires.is_empty() { spec.wire_id.clone() } else { format!("{}:{}", route.name, i + 1) };
                for &(k, start_i, end_i, from, to, _) in &parts {
                    if span.start_anchor <= start_i && span.end_anchor >= end_i {
                        let share = (to - from) / (span_to - span_from);
                        conductor_mm.insert((seg_id_of(k), wire_id.clone()), wire.length_mm * share);
                    }
                }
            }
        }

        for (k, start_i, end_i, from_mm, to_mm, spans) in parts {
            let seg_id = seg_id_of(k);
            let from_id = doc.route_anchor_node_id(route, &effective, start_i);
            let to_id = doc.route_anchor_node_id(route, &effective, end_i);

            for (idx, nid) in [(start_i, from_id.as_str()), (end_i, to_id.as_str())] {
                if nodes.contains_key(nid) {
                    continue;
                }
                let kind = match effective[idx].on {
                    Some(AnchorOn::Clip { id, .. }) => match doc.route_clip(id) {
                        Some(clip) => NodeKind::Clip {
                            tag: clip.name.clone(),
                            max_bundle_od_mm: Some(clip.bore_id_mm),
                            is_strain_relief: clip.is_strain_relief,
                        },
                        None => NodeKind::Waypoint,
                    },
                    _ if split_nodes.contains(&(route.id, idx)) || (idx == 0 && route.from.is_some()) => NodeKind::Branch,
                    _ => NodeKind::Waypoint,
                };
                nodes.insert(nid.to_string(), HarnessNode { id: nid.to_string(), position: pts[idx], kind });
            }

            // The wires a route lists itself run its whole length, past every branch split.
            let active = span_conductors.iter().find(|sp| sp.start_anchor <= start_i && sp.end_anchor >= end_i);
            let active_conds: &[ConductorSpec] = active.map_or(&[], |sp| &sp.conductors);
            let hints: Vec<&str> = active.into_iter().flat_map(|sp| &sp.cable_hints).map(String::as_str).collect();
            let lay = route.lay.map_or(BundleLay::Auto, RouteLay::to_bundle_lay).resolve(active_conds.len(), &hints, covering.is_some());
            let sizing: BundleSizing = bundle_sizing(active_conds, lay, covering.as_ref(), route.od).unwrap_or(BundleSizing {
                wire_count: active_conds.len(),
                core_od_mm: route.od.unwrap_or(4.0),
                bundle_od_mm: route.od.unwrap_or(4.0),
                copper_mass_g_per_m: 0.0,
                total_mass_g_per_m: 0.0,
            });
            let min_bend_factor = route.min_bend_factor.unwrap_or(default_bend_factor(route.is_dynamic));
            let mut seg = HarnessSegment::new(seg_id.clone(), [&from_id, &to_id], spans, sizing, covering.clone(), min_bend_factor)
                .map_err(|e| bad(cmd, e.to_string()))?;
            seg.is_dynamic = route.is_dynamic;

            // Record intermediate clips along this sub-span as ClipStations + ClipPlacements.
            for idx in start_i..=end_i {
                let station_mm = path.anchor_stations.get(idx).map_or(0.0, |at| at - from_mm);
                if let Some(AnchorOn::Clip { id, .. }) = effective[idx].on
                    && let Some(clip) = doc.route_clip(id)
                {
                    let ckind = doc_clip_kind_to_route(clip.kind);
                    clip_kinds.insert(clip.name.clone(), ckind);
                    let normal = clip.mount_normal.and_then(|n| {
                        if clip.occurrence.is_empty() {
                            Some(n)
                        } else if shown {
                            shown_direction(s, &clip.occurrence, n)
                        } else {
                            s.occurrence_placement(&clip.occurrence).ok().map(|p| turned(&p.world, n))
                        }
                    });
                    let frame_body = clip.occurrence.last().and_then(|oid| doc.occurrences.iter().find(|o| o.id == *oid).map(|o| o.name.clone()));
                    clip_placements.entry(clip.name.clone()).and_modify(|p| p.bundle_od_mm = p.bundle_od_mm.max(sizing.bundle_od_mm)).or_insert_with(
                        || ClipPlacement {
                            tag: clip.name.clone(),
                            origin: pts[idx],
                            normal,
                            frame_body,
                            kind: ckind,
                            bundle_od_mm: sizing.bundle_od_mm,
                        },
                    );
                    if idx > start_i && idx < end_i {
                        seg.clips.push(ClipStation {
                            tag: clip.name.clone(),
                            station_mm: station_mm.clamp(0.0, seg.length_mm),
                            max_bundle_od_mm: Some(clip.bore_id_mm),
                            is_strain_relief: clip.is_strain_relief,
                        });
                    }
                }
            }

            // Netlist rows for the wires a route lists itself, from its one end to the other, once
            // its last sub-span has both ends' nodes in.
            if synthesize_explicit && !route.wires.is_empty() && end_i == last {
                let start_i = 0;
                let from_id = doc.route_anchor_node_id(route, &effective, start_i);
                // A split node takes the wires of every branch there, so it is one connector: the
                // one the first of them made.
                let refdes_at = |nid: &str, side: &str| match nodes.get(nid).map(|n| &n.kind) {
                    Some(NodeKind::Port { refdes, .. }) => refdes.clone(),
                    _ => format!("{}_{side}", route.name),
                };
                let start_refdes = refdes_at(&from_id, "A");
                let end_refdes = refdes_at(&to_id, "B");
                let wirecount = u32::try_from(route.wires.len()).unwrap_or(1);
                // Ensure both endpoints are port nodes so wire assignment finds the path.
                for (nid, refdes, at_idx, other) in [(&from_id, &start_refdes, start_i, end_i), (&to_id, &end_refdes, end_i, start_i)] {
                    let on_port = matches!(effective[at_idx].on, Some(AnchorOn::Port(_)));
                    if let Some(n) = nodes.get_mut(nid)
                        && !matches!(n.kind, NodeKind::Port { .. })
                    {
                        let exit = cad_geom::vector::direction_between(pts[at_idx].into(), pts[other].into()).map_or(Vec3::X, Vec3::from);
                        n.kind = NodeKind::Port { refdes: refdes.clone(), exit, stub_mm: 8.0, pad_normal: None };
                    }
                    let made = netlist.connectors.entry(refdes.clone()).or_insert_with(|| {
                        let mut c = LogicalConnector { refdes: refdes.clone(), ..LogicalConnector::default() };
                        c.meta.pincount = wirecount;
                        c
                    });
                    if !on_port {
                        made.meta.pincount = made.meta.pincount.max(wirecount);
                    }
                }
                let cable_id = route.name.clone();
                let first_gauge = route.wires.first().and_then(|w| WireGauge::parse(&w.gauge)).unwrap_or_default();
                let mut lwires = Vec::with_capacity(route.wires.len());
                for (wi, w) in route.wires.iter().enumerate() {
                    let idx1 = (wi + 1) as u32;
                    let gauge = WireGauge::parse(&w.gauge).unwrap_or(first_gauge);
                    let insulation = w.insulation.as_deref().map(InsulationType::infer_from_description).unwrap_or(InsulationType::Silicone);
                    lwires.push(LogicalWire {
                        index: idx1,
                        color: w.color.clone(),
                        gauge,
                        insulation,
                        od_override_mm: w.od_mm,
                        shielded: w.shielded,
                    });
                    netlist.connections.push(NetConnection {
                        from_refdes: start_refdes.clone(),
                        from_pin: w.from_pin.unwrap_or(idx1),
                        cable_id: cable_id.clone(),
                        wire_index: idx1,
                        to_refdes: end_refdes.clone(),
                        to_pin: w.to_pin.unwrap_or(idx1),
                    });
                }
                netlist.cables.insert(
                    cable_id.clone(),
                    LogicalCable {
                        id: cable_id,
                        gauge: first_gauge,
                        insulation: lwires.first().map(|w| w.insulation).unwrap_or(InsulationType::Silicone),
                        declared_length_m: None,
                        wirecount: u32::try_from(lwires.len()).unwrap_or(1),
                        wires: lwires,
                        shield: route.wires.iter().any(|w| w.shielded),
                        cable_type: String::new(),
                        mpn: String::new(),
                        notes: String::new(),
                    },
                );
            }

            bom_segments.push(BomSegmentInput {
                segment_id: seg.id.clone(),
                arc_length_mm: seg.length_mm,
                slack_fraction,
                extra_length_mm: 0.0,
                core_od_mm: seg.sizing.core_od_mm,
                bundle_od_mm: seg.sizing.bundle_od_mm,
                covering: covering.clone(),
                covered_length_mm: sheath.as_ref().and_then(|sh| sh.within(from_mm, to_mm, path.total_length_mm()).covered_mm(to_mm - from_mm)),
            });
            segments.push(seg);
        }
    }

    // Every wire runs the way the design's bodies lay it: worked out over all of its routes, not over
    // the ones chosen here.
    let nodes = nodes.into_values().collect();
    let harness = match doc.route_wiring().filter(|_| !synthesize_explicit) {
        Some(wiring) => Harness::assigned(nodes, segments, netlist, wiring.assignment),
        None => Harness::new(nodes, segments, netlist),
    }
    .map_err(|e| bad(cmd, e.to_string()))?;
    let wire_lengths_mm = harness
        .assignment
        .routed
        .iter()
        .filter_map(|wire| {
            let id = wire.wire_id();
            let length = wire.segment_ids.iter().map(|seg| conductor_mm.get(&(seg.clone(), id.clone())).copied()).sum::<Option<f64>>()?;
            Some((id, length))
        })
        .collect();
    Ok(BuiltHarness {
        harness,
        wire_lengths_mm,
        bom_segments,
        clip_placements: clip_placements.into_values().collect(),
        clip_kinds,
        contact_limits,
        port_internal_mm,
        unlaid,
    })
}

/// Run exact solidcore B-Rep clearance/interference checks on built `CableBody` solids of
/// `route_ids` against all other solid bodies in `t.world_state()`, filtering out intended
/// intra-bundle conductors, split junctions, clip bores and declared intended contacts. What could
/// not be checked is added to `unchecked`, once however many samples it is found at.
pub(super) fn exact_brep_clearance_hits(
    t: &Session,
    route_ids: &[u64],
    clearance_mm: f64,
    sample: usize,
    unchecked: &mut Vec<RouteDrcUnchecked>,
) -> Result<Vec<RouteDrcClearanceHit>> {
    let st = t.world_state()?;
    let selected: BTreeSet<u64> = route_ids.iter().copied().collect();
    let mut skip = |item: &str, other: Option<&str>, reason: String| {
        if !unchecked.iter().any(|u| u.item == item && u.other.as_deref() == other) {
            unchecked.push(RouteDrcUnchecked { item: item.into(), other: other.map(Into::into), reason });
        }
    };
    let cable_bodies: Vec<&solidcraft_doc::ModelBody> = st
        .bodies
        .iter()
        .filter(|b| {
            !b.body.is_mesh()
                && !b.is_surface()
                && matches!(t.doc.feature(b.feature).map(|f| &f.kind), Some(FeatureKind::CableBody { route, .. }) if selected.contains(route))
        })
        .collect();
    let swept: BTreeSet<u64> = cable_bodies
        .iter()
        .filter_map(|b| match t.doc.feature(b.feature)?.kind {
            FeatureKind::CableBody { route, .. } => Some(route),
            _ => None,
        })
        .collect();
    for route in t.doc.cable_routes.iter().filter(|r| selected.contains(&r.id) && !swept.contains(&r.id)) {
        skip(&route.name, None, "the route has no cable body to check: make one with `route.body`".into());
    }
    if cable_bodies.is_empty() {
        return Ok(Vec::new());
    }
    let declared = crate::cmd::interference::Declared::new(t);
    let junctions = CableJunctions::new(t, &st);
    let cable_boxes: Vec<Aabb3> = cable_bodies
        .iter()
        .map(|b| b.body.exact_bounds().unwrap_or_else(|_| b.outline_bounds()).inflated(clearance_mm.max(0.0) + 2.0 * b.body.tolerance()))
        .collect();

    let mut hits = Vec::new();
    let mut seen_pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for (cb, cbox) in cable_bodies.iter().zip(&cable_boxes) {
        if cbox.is_empty() {
            continue;
        }
        for other in &st.bodies {
            if other.name == cb.name || other.envelope {
                continue;
            }
            let key = if cb.name <= other.name { (cb.name.clone(), other.name.clone()) } else { (other.name.clone(), cb.name.clone()) };
            if !seen_pairs.insert(key) {
                continue;
            }
            if declared.reason(&cb.name, &other.name).is_some() {
                continue;
            }
            let undone = declared.has_undone_decision(&cb.name, &other.name);
            if !undone && junctions.intra_bundle_reason(&cb.name, &other.name).is_some() {
                continue;
            }
            let obox = other.body.exact_bounds().unwrap_or_else(|_| other.outline_bounds());
            if obox.is_empty() || !cbox.meets(&obox) {
                continue;
            }
            if other.body.is_mesh() || other.is_surface() {
                let kind = if other.body.is_mesh() { "a mesh" } else { "a surface" };
                skip(&cb.name, Some(&other.name), format!("`{}` is {kind}, which has no solid to check against", other.name));
                continue;
            }
            let scale = cb.body.size().min(other.body.size()).max(1.0);
            let threshold = 1e-9 * scale * scale * scale;
            let overlap = crate::cmd::interference::measure_overlap(
                &cb.body,
                &other.body,
                solidcraft_kernel::measure_mass,
                |m| crate::cmd::interference::impossible_overlap(m, &cb.body, &other.body),
                |v| v > threshold,
                true,
                || false,
            );
            if let crate::cmd::interference::OverlapOutcome::Unchecked { reason, .. } = &overlap {
                // Skins that keep a gap are of bodies apart, unless one may be inside the other.
                let faces = |b: &solidcraft_doc::ModelBody| (0..b.body.face_count()).collect::<Vec<usize>>();
                let gap = solidcraft_kernel::faces_closest(&cb.body, &faces(cb), &other.body, &faces(other)).ok().flatten();
                let holds = |a: &Aabb3, b: &Aabb3| a.contains(b.min) && a.contains(b.max);
                let apart = gap.is_some_and(|d| d.distance > cb.body.tolerance() + other.body.tolerance());
                if !apart || holds(cbox, &obox) || holds(&obox, cbox) {
                    skip(&cb.name, Some(&other.name), reason.clone());
                }
            }
            match overlap {
                crate::cmd::interference::OverlapOutcome::Measured(m) if m.volume > threshold => {
                    if !undone && junctions.why_overlap(&cb.name, &other.name, m.bbox.min.into(), m.bbox.max.into()).is_some() {
                        continue;
                    }
                    hits.push(RouteDrcClearanceHit {
                        sample,
                        cable_body: cb.name.clone(),
                        other_body: other.name.clone(),
                        volume_mm3: Some(m.volume),
                        distance_mm: Some(0.0),
                        message: format!("cable body `{}` overlaps `{}` by {:.3} mm³", cb.name, other.name, m.volume),
                    });
                }
                _ if clearance_mm > 1e-6 => {
                    let fa: Vec<usize> = (0..cb.body.face_count()).collect();
                    let fb: Vec<usize> = (0..other.body.face_count()).collect();
                    let Ok(Some(dist)) = solidcraft_kernel::faces_closest(&cb.body, &fa, &other.body, &fb) else {
                        skip(&cb.name, Some(&other.name), format!("the clearance to `{}` could not be measured", other.name));
                        continue;
                    };
                    if dist.distance >= clearance_mm - 1e-6
                        || (!undone && junctions.why_near(&cb.name, &other.name, dist.from.into(), dist.to.into(), dist.distance).is_some())
                    {
                        continue;
                    }
                    hits.push(RouteDrcClearanceHit {
                        sample,
                        cable_body: cb.name.clone(),
                        other_body: other.name.clone(),
                        volume_mm3: None,
                        distance_mm: Some(dist.distance),
                        message: format!(
                            "cable body `{}` passes {:.2} mm from `{}` (required clearance {:.2} mm)",
                            cb.name, dist.distance, other.name, clearance_mm
                        ),
                    });
                }
                _ => {}
            }
        }
    }
    Ok(hits)
}

/// The harness DRC of `route.check`: every rule read at each pose the motion takes, and reported
/// as it is worst.
pub(super) struct PoseDrc<'a> {
    drc: &'a RouteDrcParams,
    cmd: &'a str,
    route_ids: Vec<u64>,
    options: DrcOptions,
    keepouts: Vec<Keepout>,
    envelope: Option<Aabb3>,
    /// What each rule found of each group of items, from the pose where it is broken worst, in the
    /// order they were first found.
    found: Vec<Vec<RouteDrcFinding>>,
    /// Where in `found` the findings of a rule and its items are.
    places: BTreeMap<(String, Vec<String>), usize>,
    clearance_hits: Vec<RouteDrcClearanceHit>,
    unchecked: Vec<RouteDrcUnchecked>,
    poses: usize,
}

/// How far the worst of `findings` is past its limit, whichever side of it that is.
fn past_limit(findings: &[RouteDrcFinding]) -> f64 {
    findings.iter().map(|f| (f.measured - f.limit).abs()).fold(0.0, f64::max)
}

impl<'a> PoseDrc<'a> {
    /// The check `drc` asks for of the harness `checked` is in, or of the whole design.
    pub(super) fn new(s: &Session, checked: Option<&CableRoute>, drc: &'a RouteDrcParams, cmd: &'a str) -> Result<Self> {
        let route_ids: Vec<u64> = match checked {
            Some(route) if !drc.whole_harness.unwrap_or(true) => {
                let mut ids = vec![route.id];
                ids.extend(s.doc.route_ancestors(route).into_iter().map(|(id, _)| id));
                ids.extend(s.doc.route_descendants(route.id));
                ids.sort_unstable();
                ids.dedup();
                ids
            }
            _ => s.doc.cable_routes.iter().map(|r| r.id).collect(),
        };
        let mut options = DrcOptions::default();
        if let Some(gap) = drc.min_emi_gap_mm {
            options.min_emi_gap_mm = gap;
        }
        if let Some(span) = drc.max_unsupported_mm {
            options.max_unsupported_mm = span;
        }
        for name in &drc.skip {
            let Some(rule) = parse_drc_rule(name) else {
                return Err(bad(cmd, format!("unknown DRC rule `{name}` in `drc.skip`")));
            };
            options.skip.insert(rule);
        }
        let keepouts = drc
            .keepout_zones
            .iter()
            .enumerate()
            .map(|(i, z)| {
                let name = z.name.clone().unwrap_or_else(|| format!("keepout_{}", i + 1));
                Ok(Keepout { name: name.clone(), bounds: parse_box(z, &name, cmd)?, reason: z.reason.clone() })
            })
            .collect::<Result<Vec<_>>>()?;
        let envelope = drc.keep_inside_bounds.as_ref().map(|b| parse_box(b, "keep_inside_bounds", cmd)).transpose()?;
        Ok(Self {
            drc,
            cmd,
            route_ids,
            options,
            keepouts,
            envelope,
            found: Vec::new(),
            places: BTreeMap::new(),
            clearance_hits: Vec::new(),
            unchecked: Vec::new(),
            poses: 0,
        })
    }

    /// Whether it reads the bodies, which then have to be built at each pose.
    pub(super) fn checks_clearance(&self) -> bool {
        self.drc.check_clearance
    }

    /// Check the harness as `t` places it, at sample `sample` of the motion.
    pub(super) fn check_pose(&mut self, t: &Session, sample: usize) -> Result<()> {
        self.poses += 1;
        let built = build_document_harness(t, &self.route_ids, false, 0.05, self.cmd)?;
        for (item, reason) in built.unlaid {
            if !self.unchecked.iter().any(|u| u.item == item && u.other.is_none()) {
                self.unchecked.push(RouteDrcUnchecked { item, other: None, reason });
            }
        }
        let context = DrcContext {
            contacts: built.contact_limits,
            loads_a: self.drc.loads_a.clone(),
            keepouts: self.keepouts.clone(),
            envelope: self.envelope,
            clips: built.clip_placements,
            options: self.options.clone(),
        };
        let report = check_harness(&built.harness, &context).map_err(|e| bad(self.cmd, e.to_string()))?;
        let mut here: Vec<Vec<RouteDrcFinding>> = Vec::new();
        let mut at: BTreeMap<(String, Vec<String>), usize> = BTreeMap::new();
        for f in report.findings {
            let finding = RouteDrcFinding {
                rule: f.rule.as_str().to_string(),
                advisory: f.rule.is_advice(),
                items: f.items,
                measured: f.measured,
                limit: f.limit,
                at: f.at.map(<[f64; 3]>::from),
                message: if sample == 0 { f.message } else { format!("{} (at sample {sample})", f.message) },
            };
            let place = *at.entry((finding.rule.clone(), finding.items.clone())).or_insert(here.len());
            match here.get_mut(place) {
                Some(group) => group.push(finding),
                None => here.push(vec![finding]),
            }
        }
        for group in here {
            let Some(key) = group.first().map(|f| (f.rule.clone(), f.items.clone())) else { continue };
            match self.places.get(&key).and_then(|&i| self.found.get_mut(i)) {
                Some(worst) if past_limit(&group) > past_limit(worst) => *worst = group,
                Some(_) => {}
                None => {
                    self.places.insert(key, self.found.len());
                    self.found.push(group);
                }
            }
        }
        if self.drc.check_clearance {
            let gap = self.drc.clearance_mm.unwrap_or(0.0).max(0.0);
            self.clearance_hits.extend(exact_brep_clearance_hits(t, &self.route_ids, gap, sample, &mut self.unchecked)?);
        }
        Ok(())
    }

    /// What was found over the poses checked.
    pub(super) fn report(self, max_delta_l_pct: Option<f64>) -> RouteDrcReport {
        let findings: Vec<RouteDrcFinding> = self.found.into_iter().flatten().collect();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for f in &findings {
            *counts.entry(f.rule.clone()).or_insert(0) += 1;
        }
        let ok = findings.iter().all(|f| f.advisory) && self.clearance_hits.is_empty() && self.unchecked.is_empty();
        RouteDrcReport {
            ok,
            findings,
            counts,
            clearance_hits: self.clearance_hits,
            unchecked: self.unchecked,
            poses_checked: self.poses,
            max_delta_l_pct,
        }
    }
}

// --- route.netlist.set / route.netlist.get -------------------------------------------------------

fn plating_from_param(p: ContactPlatingParam) -> SavedContactPlating {
    match p {
        ContactPlatingParam::Tin => SavedContactPlating::Tin,
        ContactPlatingParam::Gold => SavedContactPlating::Gold,
        ContactPlatingParam::Silver => SavedContactPlating::Silver,
        ContactPlatingParam::Nickel => SavedContactPlating::Nickel,
    }
}

fn plating_to_param(p: SavedContactPlating) -> ContactPlatingParam {
    match p {
        SavedContactPlating::Tin => ContactPlatingParam::Tin,
        SavedContactPlating::Gold => ContactPlatingParam::Gold,
        SavedContactPlating::Silver => ContactPlatingParam::Silver,
        SavedContactPlating::Nickel => ContactPlatingParam::Nickel,
    }
}

pub(super) fn netlist_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.netlist.set";
    let params: RouteNetlistSetParams = crate::schema::read(cmd, p)?;
    if params.clear {
        if !s.doc.route_netlist.is_empty() {
            s.doc_mut().route_netlist = SavedNetlist::default();
        }
        return super::typed_reply(cmd, RouteNetlistSummary { connectors: 0, cables: 0, connections: 0, mates: 0, param_warnings: Vec::new() });
    }
    let limit = usize::try_from(MAX_PINS).unwrap_or(usize::MAX);
    let counted = |what: String, count: usize| {
        if count > limit { Err(bad(cmd, format!("{what} is {count}: at most {limit}"))) } else { Ok(()) }
    };
    for (refdes, c) in &params.connectors {
        counted(format!("connector `{refdes}`: `pincount`"), usize::try_from(c.pincount).unwrap_or(usize::MAX))?;
        counted(format!("connector `{refdes}`: the number of `pinlabels`"), c.pinlabels.len())?;
    }
    for (id, c) in &params.cables {
        counted(format!("cable `{id}`: `wirecount`"), usize::try_from(c.wirecount).unwrap_or(usize::MAX))?;
        counted(format!("cable `{id}`: the number of `colors`"), c.colors.len())?;
        counted(format!("cable `{id}`: the number of `wires`"), c.wires.len())?;
        if c.declared_length_m.is_some_and(|m| !(0.0..1e6).contains(&m)) {
            return Err(bad(cmd, format!("cable `{id}`: `declared_length_m` must be 0 or more and below 1e6")));
        }
        if let Some(w) = c.wires.iter().find(|w| w.od_override_mm.is_some_and(|od| !(od > 0.0 && od < 1e4))) {
            return Err(bad(cmd, format!("cable `{id}` wire {}: `od_override_mm` must be above 0 and below 1e4", w.index)));
        }
    }
    let mut incoming = SavedNetlist::default();
    if let Some(m) = params.metadata {
        incoming.metadata = SavedHarnessMetadata { title: m.title, pn: m.pn, revision: m.revision, author: m.author, date: m.date, notes: m.notes };
    }
    for (refdes, c) in params.connectors {
        incoming.connectors.insert(
            refdes.clone(),
            SavedLogicalConnector {
                refdes,
                connector_type: c.connector_type,
                subtype: c.subtype,
                manufacturer: c.manufacturer,
                mpn: c.mpn,
                terminal_mpn: c.terminal_mpn,
                pincount: c.pincount,
                pinlabels: c.pinlabels,
                color: c.color,
                plating: c.plating.map(plating_from_param),
                notes: c.notes,
            },
        );
    }
    for (id, c) in params.cables {
        if WireGauge::parse(&c.gauge).is_none() {
            return Err(bad(cmd, format!("cable `{id}`: gauge `{}` is not a recognized AWG or mm² gauge", c.gauge)));
        }
        let wires = if !c.wires.is_empty() {
            c.wires
                .into_iter()
                .map(|w| {
                    let gauge = w.gauge.unwrap_or_else(|| c.gauge.clone());
                    if WireGauge::parse(&gauge).is_none() {
                        return Err(bad(cmd, format!("cable `{id}` wire {}: invalid gauge `{gauge}`", w.index)));
                    }
                    Ok(SavedLogicalWire {
                        index: w.index,
                        color: if w.color.trim().is_empty() { "BK".into() } else { w.color.trim().to_string() },
                        gauge,
                        insulation: w.insulation.or_else(|| c.insulation.clone()),
                        od_override_mm: w.od_override_mm,
                        shielded: w.shielded || c.shield,
                    })
                })
                .collect::<Result<Vec<_>>>()?
        } else {
            let count = c.wirecount.max(u32::try_from(c.colors.len()).unwrap_or(1)).max(1);
            (1..=count)
                .map(|idx| SavedLogicalWire {
                    index: idx,
                    color: c.colors.get((idx - 1) as usize).cloned().filter(|col| !col.is_empty()).unwrap_or_else(|| "BK".into()),
                    gauge: c.gauge.clone(),
                    insulation: c.insulation.clone(),
                    od_override_mm: None,
                    shielded: c.shield,
                })
                .collect()
        };
        let wirecount = c.wirecount.max(u32::try_from(wires.len()).unwrap_or(1));
        incoming.cables.insert(
            id.clone(),
            SavedLogicalCable {
                id,
                gauge: c.gauge,
                insulation: c.insulation,
                declared_length_m: c.declared_length_m,
                wirecount,
                wires,
                shield: c.shield,
                cable_type: c.cable_type,
                mpn: c.mpn,
                notes: c.notes,
            },
        );
    }
    incoming.connections = params
        .connections
        .into_iter()
        .map(|c| SavedNetConnection {
            from_refdes: c.from_refdes,
            from_pin: c.from_pin,
            cable_id: c.cable_id,
            wire_index: c.wire_index,
            to_refdes: c.to_refdes,
            to_pin: c.to_pin,
        })
        .collect();
    incoming.mates = params
        .mates
        .into_iter()
        .map(|m| SavedConnectorMate { a_refdes: m.a_refdes, a_pins: m.a_pins, b_refdes: m.b_refdes, b_pins: m.b_pins })
        .collect();

    let mut merged = s.doc.route_netlist.to_feature_netlist();
    merged.merge(incoming.to_feature_netlist(), params.replace);
    let saved = SavedNetlist::from_feature_netlist(&merged);
    let summary = RouteNetlistSummary {
        connectors: saved.connectors.len(),
        cables: saved.cables.len(),
        connections: saved.connections.len(),
        mates: saved.mates.len(),
        param_warnings: Vec::new(),
    };
    if saved != s.doc.route_netlist {
        s.doc_mut().route_netlist = saved;
    }
    super::typed_reply(cmd, summary)
}

pub(super) fn netlist_get(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.netlist.get";
    let _: RouteNetlistGetParams = crate::schema::read(cmd, p)?;
    let nl = &s.doc.route_netlist;
    let got = RouteNetlistGot {
        metadata: HarnessMetadataParam {
            title: nl.metadata.title.clone(),
            pn: nl.metadata.pn.clone(),
            revision: nl.metadata.revision.clone(),
            author: nl.metadata.author.clone(),
            date: nl.metadata.date.clone(),
            notes: nl.metadata.notes.clone(),
        },
        connectors: nl
            .connectors
            .iter()
            .map(|(k, c)| {
                (
                    k.clone(),
                    NetlistConnectorParam {
                        connector_type: c.connector_type.clone(),
                        subtype: c.subtype.clone(),
                        manufacturer: c.manufacturer.clone(),
                        mpn: c.mpn.clone(),
                        terminal_mpn: c.terminal_mpn.clone(),
                        pincount: c.pincount,
                        pinlabels: c.pinlabels.clone(),
                        color: c.color.clone(),
                        plating: c.plating.map(plating_to_param),
                        notes: c.notes.clone(),
                    },
                )
            })
            .collect(),
        cables: nl
            .cables
            .iter()
            .map(|(k, c)| {
                (
                    k.clone(),
                    NetlistCableParam {
                        gauge: c.gauge.clone(),
                        insulation: c.insulation.clone(),
                        declared_length_m: c.declared_length_m,
                        wirecount: c.wirecount,
                        wires: c
                            .wires
                            .iter()
                            .map(|w| NetlistWireParam {
                                index: w.index,
                                color: w.color.clone(),
                                gauge: Some(w.gauge.clone()),
                                insulation: w.insulation.clone(),
                                od_override_mm: w.od_override_mm,
                                shielded: w.shielded,
                            })
                            .collect(),
                        colors: Vec::new(),
                        shield: c.shield,
                        cable_type: c.cable_type.clone(),
                        mpn: c.mpn.clone(),
                        notes: c.notes.clone(),
                    },
                )
            })
            .collect(),
        connections: nl
            .connections
            .iter()
            .map(|c| NetlistConnectionParam {
                from_refdes: c.from_refdes.clone(),
                from_pin: c.from_pin,
                cable_id: c.cable_id.clone(),
                wire_index: c.wire_index,
                to_refdes: c.to_refdes.clone(),
                to_pin: c.to_pin,
            })
            .collect(),
        mates: nl
            .mates
            .iter()
            .map(|m| NetlistMateParam {
                a_refdes: m.a_refdes.clone(),
                a_pins: m.a_pins.clone(),
                b_refdes: m.b_refdes.clone(),
                b_pins: m.b_pins.clone(),
            })
            .collect(),
        param_warnings: Vec::new(),
    };
    super::typed_reply(cmd, got)
}

// --- route.auto ----------------------------------------------------------------------------------

fn resolve_auto_end(s: &Session, given: &crate::schema::route_check::RouteAnchorParam, cmd: &str) -> Result<(RouteAnchor, RouteEnd)> {
    one_place_each(std::slice::from_ref(given), cmd)?;
    if let Some(key) = &given.port {
        let port = &s.doc.ports[port_index(s, key, cmd)?];
        let anchor = RouteAnchor {
            occurrence: port.occurrence.clone(),
            component: port.component,
            point: port.point,
            on: Some(AnchorOn::Port(port.id)),
            sources: port.sources.clone(),
            ..placeless()
        };
        let point = anchor_at(s, &anchor, true).map_err(|b| bad(cmd, format!("port `{}` is broken: {}", port.name, b.word())))?;
        let exit = shown_direction(s, &port.occurrence, port.exit_dir);
        let stub = port.stub_mm();
        return Ok((anchor, RouteEnd { point, exit, stub }));
    }
    if let Some(key) = &given.clip {
        let clip = &s.doc.route_clips[clip_index(s, key, cmd)?];
        let anchor = RouteAnchor {
            occurrence: clip.occurrence.clone(),
            component: clip.component,
            point: clip.point,
            on: Some(AnchorOn::Clip { id: clip.id, reversed: false }),
            sources: clip.sources.clone(),
            ..placeless()
        };
        let point = anchor_at(s, &anchor, true).map_err(|b| bad(cmd, format!("clip `{}` is broken: {}", clip.name, b.word())))?;
        let exit = shown_direction(s, &clip.occurrence, clip.axis);
        return Ok((anchor, RouteEnd { point, exit, stub: 0.5 * clip.width_mm }));
    }
    let occ = given.occurrence.as_ref().ok_or_else(|| bad(cmd, "each endpoint needs `{port}` or `{occurrence, point}`"))?;
    let pt_val = given.point.as_ref().ok_or_else(|| bad(cmd, "each endpoint needs `point: [x, y, z]`"))?;
    let at = crate::params::vec3(pt_val).ok_or_else(|| bad(cmd, "`point` must be [x, y, z]"))?;
    let host = Host::shown(s, exact_anchor_path(s, occ, cmd)?, cmd)?;
    let local = host.local_point(at, cmd)?;
    let sources = host.sources(s, "the endpoint", cmd)?;
    let exit = given.direction.and_then(|d| cad_geom::vector::unit(d).map(Vec3::from));
    let anchor = RouteAnchor { occurrence: host.path, component: host.component, point: local, sources, ..placeless() };
    Ok((anchor, RouteEnd { point: at, exit, stub: if exit.is_some() { 8.0 } else { 0.0 } }))
}

/// The core diameter `route.auto` lays a new cable at where neither an `od` nor wires say (mm).
const AUTO_CORE_OD_MM: f64 = 6.0;

/// The least bend radius of a cable that does not say, in its outer diameters.
fn default_bend_factor(is_dynamic: bool) -> f64 {
    if is_dynamic { 6.0 } else { 4.0 }
}

/// Saves `route` over the one with its id, its branches starting where `carried` says
/// ([`carried_splits`]). A shape accepted for a cable of the routes that hang from it is no answer
/// to where they start now.
fn replace_route(s: &mut Session, route: CableRoute, carried: &[(u64, usize)]) {
    let descendants = s.doc.route_descendants(route.id);
    let doc = s.doc_mut();
    for r in &mut doc.cable_routes {
        if let Some(&(_, split)) = carried.iter().find(|(id, _)| *id == r.id)
            && let Some(from) = &mut r.from
        {
            from.anchor = split;
        }
        if descendants.contains(&r.id) {
            r.accepted = None;
        }
    }
    if let Some(slot) = doc.cable_routes.iter_mut().find(|r| r.id == route.id) {
        *slot = route;
    }
}

pub(super) fn auto_route_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.auto";
    let params: RouteAutoParams = crate::schema::read(cmd, p)?;
    if params.body && s.active_component != 0 {
        return Err(bad(cmd, "a cable's body is made in the top assembly: activate it first"));
    }
    let (start_anchor, start_end) = resolve_auto_end(s, &params.from, cmd)?;
    let (end_anchor, end_end) = resolve_auto_end(s, &params.to, cmd)?;
    // An existing route keeps what the call leaves out, and the way is found for the cable it
    // then is.
    let old = match &params.route {
        Some(key) => {
            let id = route_id(s, key, cmd)?;
            Some(s.doc.cable_route(id).ok_or_else(|| bad(cmd, "route not found"))?.clone())
        }
        None => None,
    };
    if let Some(old) = &old {
        let refused = |why: &str| Err(bad(cmd, format!("route `{}` {why}", old.name)));
        if old.section.is_some() {
            return refused("is a flat cable, which is not routed on its own yet: lay it with `route.edit` `anchors`");
        }
        if old.lengths.is_some() {
            return refused("has set lengths, which a new way would not match: clear them first (`route.edit` with `lengths: null`)");
        }
        if old.from.is_some() {
            return refused("branches from another, and would lose its start there: clear it first (`route.edit` with `from: null`)");
        }
    }
    let kept = |given: bool| old.as_ref().filter(|_| !given);
    let wires = match kept(params.wires.is_some()) {
        Some(old) => old.wires.clone(),
        None => parse_wires(params.wires, cmd)?,
    };
    let lay = match kept(params.lay.is_some()) {
        Some(old) => old.lay,
        None => parse_lay(params.lay, cmd)?,
    };
    let sheath = match kept(params.sheath.is_some()) {
        Some(old) => old.sheath.clone(),
        None => parse_sheath(params.sheath, cmd)?,
    };
    let is_dynamic = params.is_dynamic.unwrap_or(old.as_ref().is_some_and(|r| r.is_dynamic));
    let saved_bend_factor = params.min_bend_factor.or(old.as_ref().and_then(|r| r.min_bend_factor));
    let explicit_od = radius(params.od, cmd, "`od`")?;

    let mut clip_gates = Vec::with_capacity(params.clips.len());
    let mut clip_ids_by_tag: BTreeMap<String, u64> = BTreeMap::new();
    let mut ignore_clips = BTreeSet::new();
    for key in &params.clips {
        let clip = &s.doc.route_clips[clip_index(s, key, cmd)?];
        let bare = RouteAnchor {
            occurrence: clip.occurrence.clone(),
            component: clip.component,
            point: clip.point,
            on: Some(AnchorOn::Clip { id: clip.id, reversed: false }),
            sources: clip.sources.clone(),
            ..placeless()
        };
        let point = anchor_at(s, &bare, true).map_err(|b| bad(cmd, format!("clip `{}` is broken: {}", clip.name, b.word())))?;
        let axis = shown_direction(s, &clip.occurrence, clip.axis);
        clip_gates.push(ClipGate { tag: clip.name.clone(), point, axis, reach_mm: (0.5 * clip.width_mm).max(4.0) });
        clip_ids_by_tag.insert(clip.name.clone(), clip.id);
        ignore_clips.insert(clip.id);
    }

    // The core's diameter as the route saves it: its wires' where it lists them, else the call's or
    // the one it had.
    let saved_od = explicit_od.or(old.as_ref().and_then(|r| r.od)).or(wires.is_empty().then_some(AUTO_CORE_OD_MM));
    let covering = sheath.as_ref().map(|sh| sh.to_covering_spec());
    let from_netlist = match &old {
        Some(old) if wires.is_empty() => {
            s.doc.effective_route_od(&CableRoute { wires: Vec::new(), sheath: sheath.clone(), od: saved_od, ..old.clone() })
        }
        _ => None,
    };
    let bundle_od_mm = match from_netlist {
        Some(od) => od,
        None => {
            let specs: Vec<ConductorSpec> = wires.iter().map(|w| w.to_conductor_spec()).collect();
            let hints: Vec<&str> = wires.iter().map(|w| w.id.as_str()).collect();
            let lay = lay.map_or(BundleLay::Auto, RouteLay::to_bundle_lay);
            bundle_sizing(&specs, lay.resolve(specs.len(), &hints, covering.is_some()), covering.as_ref(), saved_od)
                .map_err(|e| bad(cmd, e.to_string()))?
                .bundle_od_mm
        }
    };
    let clearance_mm = params.clearance_mm.unwrap_or(3.0);
    if !(0.0..1e5).contains(&clearance_mm) {
        return Err(bad(cmd, "`clearance_mm` must be 0 or more and finite"));
    }
    if params.min_bend_factor.is_some_and(|f| !(1.0..=50.0).contains(&f)) {
        return Err(bad(cmd, "`min_bend_factor` must be between 1 and 50"));
    }
    let min_bend_factor =
        saved_bend_factor.unwrap_or(default_bend_factor(is_dynamic)).max(covering.as_ref().map_or(0.0, |c| c.kind.min_bend_factor()));
    let keepouts = params
        .keepout_zones
        .iter()
        .enumerate()
        .map(|(i, z)| parse_box(z, z.name.as_deref().unwrap_or(&format!("keepout_{}", i + 1)), cmd))
        .collect::<Result<Vec<_>>>()?;

    let (mut obstacles, obs_bounds) = model_obstacles(s, &params.ignore_bodies, &ignore_clips, cmd)?;
    let room = match &params.bounds {
        Some(b) => parse_box(b, "bounds", cmd)?,
        None => {
            let mut bb = obs_bounds;
            bb.add(start_end.point);
            bb.add(end_end.point);
            for c in &clip_gates {
                bb.add(c.point);
            }
            for k in &keepouts {
                bb = bb.union(k);
            }
            bb.inflated(60.0 + bundle_od_mm + clearance_mm)
        }
    };
    let mut settings = RouteSettings::default();
    if let Some(w) = params.wall_weight {
        if !(0.0..=20.0).contains(&w) {
            return Err(bad(cmd, "`wall_weight` must be between 0 and 20"));
        }
        settings.wall_weight = w;
    }
    if let Some(step) = params.grid_step_mm {
        if !(1.0..=200.0).contains(&step) {
            return Err(bad(cmd, "`grid_step_mm` must be between 1 and 200 mm"));
        }
        settings.step = Some(step);
    }

    let request =
        AutoRouteRequest { start: start_end, end: end_end, clips: clip_gates, bundle_od_mm, clearance_mm, min_bend_factor, room, keepouts, settings };
    let found = find_route(&request, &mut obstacles).map_err(|e| bad(cmd, format!("auto-route failed: {e}")))?;

    // Assemble anchors for the saved CableRoute (start + waypoints + end).
    let mut anchors = Vec::with_capacity(found.waypoints.len() + 2);
    anchors.push(start_anchor);
    for wp in &found.waypoints {
        match &wp.kind {
            solidcraft_feature_route::auto_route::WaypointKind::Clip(tag) => {
                if let Some(&cid) = clip_ids_by_tag.get(tag)
                    && let Some(clip) = s.doc.route_clip(cid)
                {
                    anchors.push(RouteAnchor {
                        occurrence: clip.occurrence.clone(),
                        component: clip.component,
                        point: clip.point,
                        on: Some(AnchorOn::Clip { id: cid, reversed: false }),
                        sources: clip.sources.clone(),
                        ..placeless()
                    });
                    continue;
                }
                anchors.push(RouteAnchor { point: wp.point, ..placeless() });
            }
            solidcraft_feature_route::auto_route::WaypointKind::Straight | solidcraft_feature_route::auto_route::WaypointKind::Way => {
                let r = wp.bend_radius_mm.filter(|r| r.is_finite() && *r > 0.0);
                anchors.push(RouteAnchor { point: wp.point, radius: r, round: r.is_some(), ..placeless() });
            }
        }
    }
    anchors.push(end_anchor);

    // Orient clip `reversed` flags to match route direction.
    let pts: Vec<Option<Vec3>> = anchors.iter().map(|a| anchor_at(s, &s.doc.anchor_now(a, false, false), true).ok()).collect();
    for (i, a) in anchors.iter_mut().enumerate() {
        if let Some(AnchorOn::Clip { id, reversed }) = &mut a.on
            && let Some(clip) = s.doc.route_clip(*id)
            && let (Some(before), Some(after), Some(axis)) = (
                i.checked_sub(1).and_then(|j| pts.get(j).copied().flatten()),
                pts.get(i + 1).copied().flatten(),
                shown_direction(s, &clip.occurrence, clip.axis),
            )
        {
            *reversed = cad_geom::vector::dot((after - before).into(), axis.into()) < 0.0;
        }
    }

    let anchor_count = anchors.len();
    let given_name = params.name.filter(|n| !n.trim().is_empty());
    let (id, name) = if let Some(old) = old {
        let effective = combine_effective_anchors(s, None, &anchors, cmd)?;
        let carried = carried_splits(s, &old, &effective, false, cmd)?;
        let name = given_name.unwrap_or_else(|| old.name.clone());
        let updated = CableRoute {
            id: old.id,
            name: name.clone(),
            anchors,
            from: None,
            od: saved_od,
            lengths: None,
            section: None,
            accepted: None,
            wires,
            lay,
            sheath,
            is_dynamic,
            min_bend_factor: saved_bend_factor,
            curve: old.curve,
        };
        replace_route(s, updated, &carried);
        (old.id, name)
    } else {
        let id = s.doc_mut().allocate_id()?;
        let name = given_name.unwrap_or_else(|| super::free_name("Route", s.doc.cable_routes.iter().map(|r| r.name.as_str())));
        s.doc_mut().cable_routes.push(CableRoute {
            id,
            name: name.clone(),
            anchors,
            from: None,
            od: saved_od,
            lengths: None,
            section: None,
            accepted: None,
            wires,
            lay,
            sheath,
            is_dynamic,
            min_bend_factor: saved_bend_factor,
            curve: None,
        });
        (id, name)
    };

    let body = if params.body {
        let already = s.doc.features.iter().any(|f| matches!(f.kind, FeatureKind::CableBody { route, .. } if route == id));
        if already {
            None
        } else {
            let kind = FeatureKind::CableBody { route: id, corner_radius: Some(found.required_bend_radius_mm) };
            Some(super::super::features::add_feature(s, &json!({"name": name, "body_name": name}), kind)?)
        }
    } else {
        None
    };

    super::typed_reply(
        cmd,
        RouteAutoResult {
            route: id,
            name,
            anchors: anchor_count,
            od_mm: bundle_od_mm,
            length_mm: found.length_mm,
            least_bend_radius_mm: if found.least_bend_radius_mm.is_finite() { found.least_bend_radius_mm } else { 1e9 },
            required_bend_radius_mm: found.required_bend_radius_mm,
            clearance_mm: found.clearance_mm,
            wall_hugged_fraction: found.wall_hugged_fraction,
            grid_step_mm: found.grid_step_mm,
            expanded_nodes: found.expanded_nodes,
            body,
            param_warnings: Vec::new(),
        },
    )
}

// --- route.relax ---------------------------------------------------------------------------------

pub(super) fn relax_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.relax";
    let params: RouteRelaxParams = crate::schema::read(cmd, p)?;
    let route_ids = select_routes(s, &params.routes, cmd)?;
    if route_ids.is_empty() {
        return Err(bad(cmd, "there are no saved routes to relax"));
    }
    let clearance_mm = params.clearance_mm.unwrap_or(2.0);
    let max_shift_mm = params.max_shift_mm.unwrap_or(18.0);
    let max_iterations = params.max_iterations.unwrap_or(25).min(200);
    if !(clearance_mm.is_finite() && clearance_mm >= 0.0) || !(max_shift_mm.is_finite() && max_shift_mm >= 0.0) {
        return Err(bad(cmd, "`clearance_mm` and `max_shift_mm` must be finite and 0 or more"));
    }
    let mut keepouts = params
        .keepout_zones
        .iter()
        .enumerate()
        .map(|(i, z)| parse_box(z, z.name.as_deref().unwrap_or(&format!("keepout_{}", i + 1)), cmd))
        .collect::<Result<Vec<_>>>()?;
    let room = params.bounds.as_ref().map(|b| parse_box(b, "bounds", cmd)).transpose()?;

    // A flat cable or one of set lengths is solved along its anchors: moving them is not easing it.
    let held = |r: &CableRoute| r.section.is_some() || r.lengths.is_some();
    if !params.routes.is_empty()
        && let Some(r) = s.doc.cable_routes.iter().find(|r| route_ids.contains(&r.id) && held(r))
    {
        return Err(bad(cmd, format!("route `{}` is a flat cable or has set lengths, so its anchors stay where they are: leave it out", r.name)));
    }

    // Collect clips referenced by selected routes so their own bores don't repel them.
    let mut ignore_clips = BTreeSet::new();
    for &rid in &route_ids {
        if let Some(r) = s.doc.cable_route(rid)
            && let Some(eff) = s.doc.route_effective_anchors(r)
        {
            for a in eff {
                if let Some(AnchorOn::Clip { id, .. }) = a.on {
                    ignore_clips.insert(id);
                }
            }
        }
    }
    let (mut obstacles, _) = model_obstacles(s, &params.ignore_bodies, &ignore_clips, cmd)?;

    // Power routes (thickest wire 12 AWG or more) that stay put are kept out of, span by span.
    if let Some(emi_gap) = params.emi_separation_mm {
        if !(emi_gap.is_finite() && emi_gap >= 0.0) {
            return Err(bad(cmd, "`emi_separation_mm` must be finite and 0 or more"));
        }
        let mut kept_from = false;
        for r in s.doc.cable_routes.iter().filter(|r| !route_ids.contains(&r.id)) {
            let spans = s.doc.route_span_conductors(r);
            if !spans.iter().flat_map(|sp| &sp.conductors).any(|c| c.gauge.nearest_awg() <= 12) {
                continue;
            }
            let Some(eff) = s.doc.route_effective_anchors(r) else { continue };
            let reach = 0.5 * s.doc.effective_route_od(r).unwrap_or(AUTO_CORE_OD_MM) + emi_gap;
            let pts: Vec<Vec3> = eff.iter().filter_map(|a| anchor_at(s, a, true).ok()).collect();
            for w in pts.windows(2) {
                let mut bb = Aabb3::EMPTY;
                bb.add(w[0]);
                bb.add(w[1]);
                keepouts.push(bb.inflated(reach));
                kept_from = true;
            }
        }
        if !kept_from {
            return Err(bad(
                cmd,
                "`emi_separation_mm` keeps the routes being eased away from the power routes (12 AWG or thicker) that are not: name the signal routes in `routes`",
            ));
        }
    }

    let mut nodes: BTreeMap<String, RelaxNode> = BTreeMap::new();
    let mut port_by_node: BTreeMap<String, u64> = BTreeMap::new();
    let mut segments: Vec<RelaxSegment> = Vec::new();
    let mut seg_meta: Vec<(u64, String, Vec<Option<usize>>)> = Vec::new();

    for &rid in &route_ids {
        let Some(route) = s.doc.cable_route(rid) else { continue };
        let Some(eff) = s.doc.route_effective_anchors(route) else { continue };
        if eff.len() < 2 {
            continue;
        }
        let pts: Vec<Vec3> = eff
            .iter()
            .map(|a| anchor_at(s, a, true))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|b| bad(cmd, format!("route `{}` has a broken anchor: {}", route.name, b.word())))?;
        let last = eff.len() - 1;
        let from_id = s.doc.route_anchor_node_id(route, &eff, 0);
        let to_id = s.doc.route_anchor_node_id(route, &eff, last);
        for (idx, nid) in [(0, from_id.as_str()), (last, to_id.as_str())] {
            if nodes.contains_key(nid) {
                continue;
            }
            let (hold, exit, exempt_mm) = match eff[idx].on {
                Some(AnchorOn::Port(pid)) => {
                    port_by_node.insert(nid.to_string(), pid);
                    let exit = s.doc.port(pid).and_then(|port| {
                        let dir = shown_direction(s, &port.occurrence, port.exit_dir)?;
                        let turns_about = (port.kind == PortKind::Lug)
                            .then(|| port.pad_normal.and_then(|n| shown_direction(s, &port.occurrence, n)).unwrap_or(Vec3::Z));
                        Some(PortExit { direction: dir, stub_mm: port.stub_mm(), turns_about })
                    });
                    (Hold::Fixed, exit, 14.0)
                }
                Some(AnchorOn::Clip { .. }) => (Hold::Fixed, None, 10.0),
                None => (Hold::Fixed, None, 0.0),
            };
            nodes.insert(nid.to_string(), RelaxNode { id: nid.to_string(), position: pts[idx], hold, exit, exempt_mm });
        }
        let mut waypoints = Vec::new();
        // The anchor of the route's own each waypoint may move; none for one that stays.
        let mut own_indices = Vec::new();
        let inherited = usize::from(route.from.is_some());
        let splits = s.doc.route_split_indices(route);
        for i in 1..last {
            let a = &eff[i];
            let stays = held(route) || splits.contains(&i) || a.on.is_some() || a.slides || a.direction.is_some();
            waypoints.push((pts[i], if stays { Hold::Fixed } else { Hold::Free }));
            own_indices.push((!stays).then_some(i - inherited));
        }
        let od = s.doc.effective_route_od(route).unwrap_or(AUTO_CORE_OD_MM);
        let covering = route.sheath.as_ref().map(|sh| sh.to_covering_spec());
        let bend_r = required_bend_radius_mm(od, covering.as_ref(), route.min_bend_factor.unwrap_or(default_bend_factor(route.is_dynamic)), None);
        segments.push(RelaxSegment {
            id: format!("R{}", route.id),
            from_node: from_id,
            to_node: to_id,
            waypoints,
            bundle_od_mm: od,
            bend_radius_mm: bend_r,
        });
        seg_meta.push((route.id, route.name.clone(), own_indices));
    }

    let node_list: Vec<RelaxNode> = nodes.into_values().collect();
    let options = RelaxOptions { clearance_mm, max_shift_mm, max_iterations, clock_lugs: params.clock_lugs.unwrap_or(true), keepouts, room };
    let relaxed = relax_harness(&node_list, &segments, &options, &mut obstacles).map_err(|e| bad(cmd, format!("relax failed: {e}")))?;
    let [tight_before, tight_after] = relaxed.tight_corners();
    let mut nodes_moved = relaxed.nodes.iter().filter(|n| n.moved).count();

    // Lugs turned on their studs, read before anything is saved.
    let mut lugs_turned = Vec::new();
    let mut turned_exits: Vec<(u64, Vec3)> = Vec::new();
    for rnode in &relaxed.nodes {
        if rnode.turned_deg > 1e-3
            && let Some(&pid) = port_by_node.get(&rnode.id)
            && let Some(exit) = rnode.exit
            && let Some(port) = s.doc.port(pid)
        {
            let host = Host::shown(s, port.occurrence.clone(), cmd)?;
            turned_exits.push((pid, host.local_direction(exit.direction.into(), "`exit_dir`", cmd)?));
            lugs_turned.push(RelaxedLugInfo { port: pid, name: port.name.clone(), turned_deg: rnode.turned_deg });
        }
    }

    // Each route's eased anchors, and where the branches from it start then.
    let mut out_segments = Vec::with_capacity(seg_meta.len());
    let mut eased: Vec<(CableRoute, Vec<(u64, usize)>)> = Vec::new();
    for ((rid, rname, own_indices), rseg) in seg_meta.into_iter().zip(&relaxed.segments) {
        let Some(old) = s.doc.cable_route(rid) else { continue };
        let covering = old.sheath.as_ref().map(|sh| sh.to_covering_spec());
        let bend_r = required_bend_radius_mm(
            s.doc.effective_route_od(old).unwrap_or(AUTO_CORE_OD_MM),
            covering.as_ref(),
            old.min_bend_factor.unwrap_or(default_bend_factor(old.is_dynamic)),
            None,
        );
        let mut placed: BTreeMap<usize, Option<Vec3>> = own_indices.iter().flatten().map(|&i| (i, None)).collect();
        for &(waypoint, at) in &rseg.waypoints {
            if let Some(&Some(own)) = own_indices.get(waypoint) {
                placed.insert(own, Some(at));
            }
        }
        let mut anchors = Vec::with_capacity(old.anchors.len());
        for (i, orig) in old.anchors.iter().enumerate() {
            let at = match placed.get(&i) {
                None => {
                    anchors.push(orig.clone());
                    continue;
                }
                // Easing left the anchor out.
                Some(None) => continue,
                Some(Some(at)) => *at,
            };
            let host = Host::shown(s, orig.occurrence.clone(), cmd)?;
            let mut a = orig.clone();
            a.point = host.local_point(at, cmd)?;
            nodes_moved += usize::from(a.point != orig.point);
            if a.radius.is_none_or(|r| r < bend_r && rseg.after.tight_corners == 0) {
                a.radius = Some(bend_r);
                a.round = true;
            }
            anchors.push(a);
        }
        if anchors != old.anchors {
            let effective = combine_effective_anchors(s, old.from, &anchors, cmd)?;
            let carried = carried_splits(s, old, &effective, old.from.is_some(), cmd)?;
            eased.push((CableRoute { anchors, accepted: None, ..old.clone() }, carried));
        }
        out_segments.push(RelaxedRouteSummary {
            route: rid,
            name: rname,
            tight_corners_before: rseg.before.tight_corners,
            tight_corners_after: rseg.after.tight_corners,
            least_radius_before_mm: rseg.before.least_radius.is_finite().then_some(rseg.before.least_radius),
            least_radius_after_mm: rseg.after.least_radius.is_finite().then_some(rseg.after.least_radius),
            clearance_before_mm: rseg.before.clearance,
            clearance_after_mm: rseg.after.clearance,
        });
    }
    if !turned_exits.is_empty() {
        // A turned lug moves every route on it, not only the eased ones.
        super::ports::change(s, |doc| {
            for (pid, exit) in turned_exits {
                if let Some(port) = doc.ports.iter_mut().find(|p| p.id == pid) {
                    port.exit_dir = exit;
                }
            }
        });
    }
    for (mut route, carried) in eased {
        // A route eased before this one may have moved where it starts.
        route.from = s.doc.cable_route(route.id).and_then(|r| r.from);
        replace_route(s, route, &carried);
    }

    super::typed_reply(
        cmd,
        RouteRelaxResult {
            routes_relaxed: out_segments.len(),
            tight_corners_before: tight_before,
            tight_corners_after: tight_after,
            nodes_moved,
            lugs_turned,
            segments: out_segments,
            param_warnings: Vec::new(),
        },
    )
}

// --- route.bom -----------------------------------------------------------------------------------

fn build_bom_for(
    s: &Session,
    route_ids: &[u64],
    name_override: Option<&str>,
    slack: f64,
    round_mm: f64,
    cmd: &str,
) -> Result<(BuiltHarness, HarnessBom)> {
    if !(0.0..=1.0).contains(&slack) {
        return Err(bad(cmd, "`slack_fraction` must be between 0 and 1"));
    }
    if !(0.0..=1000.0).contains(&round_mm) {
        return Err(bad(cmd, "`round_mm` must be between 0 and 1000 mm"));
    }
    let built = build_document_harness(s, route_ids, true, slack, cmd)?;
    if let Some((name, why)) = built.unlaid.first() {
        return Err(bad(cmd, format!("route `{name}` cannot be laid: {why}. Repair it, or name the other routes in `routes`")));
    }
    let harness_name = name_override
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .or_else(|| (!built.harness.netlist.metadata.title.is_empty()).then_some(built.harness.netlist.metadata.title.as_str()))
        .unwrap_or(&s.doc.name);
    let bom = build_harness_bom_with_wire_lengths(
        harness_name,
        &built.harness.netlist,
        &built.harness.assignment.routed,
        &built.bom_segments,
        &built.port_internal_mm,
        round_mm,
        &built.wire_lengths_mm,
    );
    Ok((built, bom))
}

fn format_bom_csv(bom: &HarnessBom) -> String {
    let esc = |s: &str| {
        if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
    };
    let mut out = String::from(
        "wire_id,cable_id,from_refdes,from_pin,from_pin_label,from_terminal_mpn,to_refdes,to_pin,to_pin_label,to_terminal_mpn,gauge,color,ul_style,measured_3d_mm,cut_length_mm,strip_a_mm,strip_b_mm,shielded,label_text\n",
    );
    for w in &bom.wires {
        let row = [
            esc(&w.wire_id),
            esc(&w.cable_id),
            esc(&w.from_refdes),
            w.from_pin.to_string(),
            esc(&w.from_pin_label),
            esc(&w.from_terminal_mpn),
            esc(&w.to_refdes),
            w.to_pin.to_string(),
            esc(&w.to_pin_label),
            esc(&w.to_terminal_mpn),
            esc(&w.gauge),
            esc(&w.color),
            esc(&w.ul_style),
            format!("{:.2}", w.measured_3d_mm),
            format!("{:.2}", w.cut_length_mm),
            format!("{:.1}", w.strip_a_mm),
            format!("{:.1}", w.strip_b_mm),
            w.shielded.to_string(),
            esc(&w.label_text),
        ]
        .join(",");
        out.push_str(&row);
        out.push('\n');
    }
    out
}

pub(super) fn bom_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.bom";
    let params: RouteBomParams = crate::schema::read(cmd, p)?;
    let slack = params.slack_fraction.unwrap_or(0.05);
    let round_mm = params.round_mm.unwrap_or(5.0);
    let route_ids = select_routes(s, &params.routes, cmd)?;
    let (_, bom) = build_bom_for(s, &route_ids, params.name.as_deref(), slack, round_mm, cmd)?;
    let (path, bytes) = if let Some(dest) = params.path {
        let csv = format_bom_csv(&bom);
        let len = csv.len();
        solidcraft_io::vfs::write(&dest, csv.as_bytes()).map_err(|e| bad(cmd, e.to_string()))?;
        (Some(dest), Some(len))
    } else {
        (None, None)
    };
    let reply = RouteBomResult {
        harness_name: bom.harness_name,
        wires: bom
            .wires
            .into_iter()
            .map(|w| BomWireRowOut {
                wire_id: w.wire_id,
                cable_id: w.cable_id,
                from_refdes: w.from_refdes,
                from_pin: w.from_pin,
                from_pin_label: w.from_pin_label,
                from_terminal_mpn: w.from_terminal_mpn,
                to_refdes: w.to_refdes,
                to_pin: w.to_pin,
                to_pin_label: w.to_pin_label,
                to_terminal_mpn: w.to_terminal_mpn,
                gauge: w.gauge,
                color: w.color,
                ul_style: w.ul_style,
                measured_3d_mm: w.measured_3d_mm,
                cut_length_mm: w.cut_length_mm,
                strip_a_mm: w.strip_a_mm,
                strip_b_mm: w.strip_b_mm,
                shielded: w.shielded,
                label_text: w.label_text,
            })
            .collect(),
        wire_spools: bom
            .wire_spools
            .into_iter()
            .map(|sp| BomSpoolRowOut {
                gauge: sp.gauge,
                color: sp.color,
                color_name: sp.color_name,
                ul_style: sp.ul_style,
                wire_count: sp.wire_count,
                total_cut_length_mm: sp.total_cut_length_mm,
                purchase_length_m: sp.purchase_length_m,
            })
            .collect(),
        connectors: bom
            .connectors
            .into_iter()
            .map(|c| BomConnectorRowOut {
                refdes: c.refdes,
                connector_type: c.connector_type,
                manufacturer: c.manufacturer,
                mpn: c.mpn,
                terminal_mpn: c.terminal_mpn,
                pincount: c.pincount,
                populated_pins: c.populated_pins,
                plating: c.plating,
            })
            .collect(),
        coverings: bom
            .coverings
            .into_iter()
            .map(|c| BomCoveringRowOut {
                segment_id: c.segment_id,
                covering_kind: c.covering_kind,
                color: c.color,
                mpn: c.mpn,
                nominal_id_mm: c.nominal_id_mm,
                cut_length_mm: c.cut_length_mm,
            })
            .collect(),
        cable_cut_lengths_m: bom.cable_cut_lengths_m,
        cable_measured_3d_m: bom.cable_measured_3d_m,
        total_copper_mass_g: bom.total_copper_mass_g,
        total_harness_mass_g: bom.total_harness_mass_g,
        path,
        bytes,
        param_warnings: Vec::new(),
    };
    super::typed_reply(cmd, reply)
}

// --- route.wireviz.import / route.wireviz.sync ---------------------------------------------------

pub(super) fn wireviz_import(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.wireviz.import";
    let params: RouteWirevizImportParams = crate::schema::read(cmd, p)?;
    let text = match (&params.path, &params.yaml) {
        (Some(path), None) => solidcraft_io::vfs::read_to_string(path, MAX_WIREVIZ_BYTES).map_err(|e| bad(cmd, e.to_string()))?,
        (None, Some(yaml)) => yaml.clone(),
        (Some(_), Some(_)) => return Err(bad(cmd, "give `path` or `yaml`, not both")),
        (None, None) => return Err(bad(cmd, "give `path` (a WireViz YAML file) or inline `yaml`")),
    };
    let imported = parse_wireviz_yaml(&text).map_err(|e| bad(cmd, e.to_string()))?;
    let mut merged = s.doc.route_netlist.to_feature_netlist();
    merged.merge(imported.netlist, params.replace);
    let saved = SavedNetlist::from_feature_netlist(&merged);
    let reply = RouteWirevizImportResult {
        connectors: saved.connectors.len(),
        cables: saved.cables.len(),
        connections: saved.connections.len(),
        mates: saved.mates.len(),
        warnings: imported.warnings.into_iter().map(|w| WirevizWarningOut { line: w.line, reason: w.reason }).collect(),
        param_warnings: Vec::new(),
    };
    if saved != s.doc.route_netlist {
        s.doc_mut().route_netlist = saved;
    }
    super::typed_reply(cmd, reply)
}

pub(super) fn wireviz_sync(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.wireviz.sync";
    let params: RouteWirevizSyncParams = crate::schema::read(cmd, p)?;
    let (source_text, dest_path) = match (&params.path, &params.yaml) {
        (Some(path), None) => {
            let text = solidcraft_io::vfs::read_to_string(path, MAX_WIREVIZ_BYTES).map_err(|e| bad(cmd, e.to_string()))?;
            (text, Some(path.clone()))
        }
        (None, Some(yaml)) => (yaml.clone(), None),
        (Some(_), Some(_)) => return Err(bad(cmd, "give `path` or `yaml`, not both")),
        (None, None) => return Err(bad(cmd, "give `path` or inline `yaml`")),
    };
    let slack = params.slack_fraction.unwrap_or(0.05);
    let round_mm = params.round_mm.unwrap_or(5.0);
    let route_ids = select_routes(s, &params.routes, cmd)?;
    let (_, bom) = build_bom_for(s, &route_ids, None, slack, round_mm, cmd)?;
    let synced = sync_wireviz_lengths(&source_text, &bom.cable_cut_lengths_m, &bom.cable_measured_3d_m).map_err(|e| bad(cmd, e.to_string()))?;
    let written = if let Some(path) = &dest_path
        && !params.dry_run
    {
        solidcraft_io::vfs::write(path, synced.text.as_bytes()).map_err(|e| bad(cmd, e.to_string()))?;
        true
    } else {
        false
    };
    let inline_yaml = dest_path.is_none().then_some(synced.text);
    let reply = RouteWirevizSyncResult {
        diffs: synced
            .diffs
            .into_iter()
            .map(|d| WirevizSyncDiffOut {
                cable: d.cable,
                old_length_m: d.old_length_m,
                measured_3d_m: d.measured_3d_m,
                cut_length_m: d.cut_length_m,
                delta_mm: d.delta_mm,
            })
            .collect(),
        not_written: synced.not_written,
        written,
        path: dest_path,
        yaml: inline_yaml,
        param_warnings: Vec::new(),
    };
    super::typed_reply(cmd, reply)
}

// --- route.nailboard.export ----------------------------------------------------------------------

pub(super) fn nailboard_export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.nailboard.export";
    let params: RouteNailboardExportParams = crate::schema::read(cmd, p)?;
    let route_ids = select_routes(s, &params.routes, cmd)?;
    let (built, bom) = build_bom_for(s, &route_ids, None, 0.05, 5.0, cmd)?;
    if built.harness.segments.is_empty() {
        return Err(bad(cmd, "there are no routed segments to lay out on a nailboard"));
    }
    let flat = flatten_harness(&built.harness, &NailboardOptions { fold_width_mm: params.fold_width_mm, branch_margin_mm: params.branch_margin_mm })
        .map_err(|e| bad(cmd, e.to_string()))?;
    let size = match params.sheet_size.unwrap_or(NailboardSheetSize::Auto) {
        NailboardSheetSize::Auto => SheetSize::Auto,
        NailboardSheetSize::A3 => SheetSize::A3,
        NailboardSheetSize::A2 => SheetSize::A2,
        NailboardSheetSize::A1 => SheetSize::A1,
        NailboardSheetSize::A0 => SheetSize::A0,
    };
    let sheet_opts = SheetOptions {
        scale: params.scale.unwrap_or(1.0),
        size,
        wire_table: params.wire_table.unwrap_or(true),
        connector_table: params.connector_table.unwrap_or(true),
        shop_notes: params.shop_notes.unwrap_or(true),
    };
    let sheet = nailboard_sheet(&flat, &built.harness.netlist.metadata, &bom, &sheet_opts).map_err(|e| bad(cmd, e.to_string()))?;
    let format = params.format.unwrap_or_else(|| {
        if params.path.as_deref().is_some_and(|p| p.to_ascii_lowercase().ends_with(".pdf")) { NailboardFormat::Pdf } else { NailboardFormat::Svg }
    });
    let (bytes, svg_inline) = match format {
        NailboardFormat::Svg => {
            let svg = sheet.to_svg();
            let len = svg.len();
            if let Some(dest) = &params.path {
                solidcraft_io::vfs::write(dest, svg.as_bytes()).map_err(|e| bad(cmd, e.to_string()))?;
                (len, None)
            } else {
                (len, Some(svg))
            }
        }
        NailboardFormat::Pdf => {
            let Some(dest) = &params.path else {
                return Err(bad(cmd, "PDF nailboard export needs an output `path`"));
            };
            let pdf = sheet.to_pdf().map_err(|e| bad(cmd, e.to_string()))?;
            let len = pdf.len();
            solidcraft_io::vfs::write(dest, &pdf).map_err(|e| bad(cmd, e.to_string()))?;
            (len, None)
        }
    };
    let warnings = nailboard_warnings(&flat);
    super::typed_reply(
        cmd,
        RouteNailboardExportResult {
            format,
            width_mm: sheet.width_mm,
            height_mm: sheet.height_mm,
            segments: flat.segments.len(),
            loops_cut: flat.loops_cut(),
            folded: flat.folded,
            warnings,
            path: params.path,
            bytes,
            svg: svg_inline,
            param_warnings: Vec::new(),
        },
    )
}

// --- route.guide.export --------------------------------------------------------------------------

pub(super) fn guide_export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.guide.export";
    let params: RouteGuideExportParams = crate::schema::read(cmd, p)?;
    let route_ids = select_routes(s, &params.routes, cmd)?;
    let (built, bom) = build_bom_for(s, &route_ids, None, 0.05, 5.0, cmd)?;
    let board = if built.harness.segments.is_empty() { None } else { flatten_harness(&built.harness, &NailboardOptions::default()).ok() };
    let moving_joints: Vec<String> = s
        .doc
        .assembly
        .joints
        .iter()
        .filter(|j| !j.suppressed && !matches!(j.kind, solidcraft_doc::joints::JointKind::Rigid))
        .map(|j| j.name.clone())
        .collect();
    let ctx = BuildGuideContext {
        nailboard_file: params.nailboard_file,
        moving_joints,
        extra_notes: params.extra_notes,
        mounting_holes: Vec::new(),
        clip_kinds: built.clip_kinds,
    };
    let guide = build_guide(&built.harness, &bom, board.as_ref(), &ctx);
    let format = params.format.unwrap_or_else(|| {
        if params.path.as_deref().is_some_and(|p| p.to_ascii_lowercase().ends_with(".html") || p.to_ascii_lowercase().ends_with(".htm")) {
            BuildGuideFormat::Html
        } else {
            BuildGuideFormat::Markdown
        }
    });
    let text = match format {
        BuildGuideFormat::Markdown => guide.to_markdown(),
        BuildGuideFormat::Html => guide.to_html(),
    };
    let bytes = text.len();
    let content = if let Some(dest) = &params.path {
        solidcraft_io::vfs::write(dest, text.as_bytes()).map_err(|e| bad(cmd, e.to_string()))?;
        None
    } else {
        Some(text)
    };
    super::typed_reply(cmd, RouteGuideExportResult { format, path: params.path, bytes, content, param_warnings: Vec::new() })
}
