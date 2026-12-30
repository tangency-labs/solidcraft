//! The nailboard of a harness: the harness laid flat at full size, on a sheet to build it on.
//!
//! [`flatten_harness`] lays it out and [`nailboard_sheet`] draws it, with its cut list,
//! connectors and notes, for [`Sheet::to_svg`] and [`Sheet::to_pdf`].

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::Aabb2;
use cad_geom::harness_nailboard::{BoardNode, BoardOptions, BoardSegment, FlatPiece, lay_flat, place_along};
use cad_geom::label_place::{polyline_length, segment_meets_box};
use cad_values::Vec2;

use crate::bundle::{CoveringKind, CoveringSpec};
use crate::harness::{Harness, HarnessError, NodeKind};
use crate::netlist::{HarnessBom, HarnessMetadata};
use crate::sheet::{Sheet, text_width};

/// How a harness is laid flat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NailboardOptions {
    /// The width of the board past which the trunk is bent down it (mm), or `None` to run
    /// straight on.
    pub fold_width_mm: Option<f64>,
    /// The room to leave beside each branch (mm), or `None` for the usual 28 mm.
    pub branch_margin_mm: Option<f64>,
}

/// What a node is on the board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlatNodeKind {
    /// A connector.
    Connector {
        /// Its reference designator.
        refdes: String,
        /// Its part number.
        mpn: String,
    },
    /// Where the harness branches.
    Breakout,
    /// A clip or a bend the harness is led round.
    Guide {
        /// The clip's tag, or the node's ID.
        label: String,
    },
}

/// A node on the board.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatNode {
    /// The node.
    pub id: String,
    /// Its place (mm).
    pub place: Vec2,
    /// The unit direction the harness arrives in.
    pub direction: Vec2,
    /// What it is.
    pub kind: FlatNodeKind,
}

/// A clip along a segment on the board.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatClipTick {
    /// The clip.
    pub tag: String,
    /// How far along the segment it is (mm).
    pub station_mm: f64,
    /// Its place (mm).
    pub place: Vec2,
    /// The unit direction of the segment there.
    pub direction: Vec2,
    /// Whether it relieves strain.
    pub is_strain_relief: bool,
}

/// The end of a segment that closes a loop, cut loose to lie flat.
#[derive(Clone, Debug, PartialEq)]
pub struct LoopClosure {
    /// The label of both places.
    pub marker: String,
    /// Where the loose end lies (mm).
    pub loose_end: Vec2,
    /// The node it belongs on.
    pub node: String,
}

/// A segment on the board.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatSegment {
    /// The segment.
    pub id: String,
    /// The node it starts at.
    pub from_node: String,
    /// The node it ends at.
    pub to_node: String,
    /// Its centreline, as long as the segment.
    pub pieces: Vec<FlatPiece>,
    /// Its true length (mm).
    pub length_mm: f64,
    /// The bundle's diameter (mm).
    pub bundle_od_mm: f64,
    /// What covers it.
    pub covering: Option<CoveringSpec>,
    /// Whether it flexes in use.
    pub is_dynamic: bool,
    /// Its middle (mm).
    pub middle: Vec2,
    /// The unit direction of the segment there.
    pub middle_direction: Vec2,
    /// Its clips.
    pub clips: Vec<FlatClipTick>,
    /// Its loose end, if it closes a loop.
    pub loop_closure: Option<LoopClosure>,
}

/// A harness laid flat at full size.
#[derive(Clone, Debug, PartialEq)]
pub struct Nailboard {
    /// The nodes.
    pub nodes: Vec<FlatNode>,
    /// The segments.
    pub segments: Vec<FlatSegment>,
    /// The box of all of it (mm).
    pub bounds: Aabb2,
    /// The pairs of segments drawn over each other for want of room.
    pub clashes: Vec<[String; 2]>,
    /// The nodes no segment reaches, which are not on the board.
    pub left_out: Vec<String>,
    /// How many segments are bent to stay within the fold width.
    pub folded: usize,
}

impl Nailboard {
    /// How many loops were cut to lie flat.
    pub fn loops_cut(&self) -> usize {
        self.segments.iter().filter(|s| s.loop_closure.is_some()).count()
    }
}

/// Lays a harness flat, every segment at its true length.
///
/// # Errors
///
/// A harness that does not hold together ([`Harness::check`]) or has no segments, or options that
/// are not usable numbers.
pub fn flatten_harness(harness: &Harness, options: &NailboardOptions) -> Result<Nailboard, HarnessError> {
    harness.check()?;
    let is_port = |kind: &NodeKind| matches!(kind, NodeKind::Port { .. });
    let nodes: Vec<BoardNode> = harness
        .nodes
        .iter()
        .map(|n| BoardNode { position: n.position, room: if is_port(&n.kind) { 22.0 } else { 8.0 }, port: is_port(&n.kind) })
        .collect();
    let index: BTreeMap<&str, usize> = harness.nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
    let mut segments = Vec::with_capacity(harness.segments.len());
    for s in &harness.segments {
        let (Some(&from), Some(&to)) = (index.get(s.from_node.as_str()), index.get(s.to_node.as_str())) else {
            return Err(HarnessError::new("lay a harness flat", format!("segment `{}` ends at no node", s.id)));
        };
        // `leaving` looks into the segment, so at its end it looks back.
        let tangents = s.leaving(&s.from_node).zip(s.leaving(&s.to_node)).map(|(start, back)| [start, -back]);
        segments.push(BoardSegment { from, to, length: s.length_mm, od: s.sizing.bundle_od_mm, tangents });
    }
    let usual = BoardOptions::default();
    let board = BoardOptions { fold_width: options.fold_width_mm, margin: options.branch_margin_mm.unwrap_or(usual.margin) };
    let layout = lay_flat(&nodes, &segments, board)?;

    let mut flat = Nailboard { nodes: vec![], segments: vec![], bounds: layout.bounds, clashes: vec![], left_out: vec![], folded: layout.folded };
    for (node, laid) in harness.nodes.iter().zip(&layout.nodes) {
        let Some(laid) = laid else {
            flat.left_out.push(node.id.clone());
            continue;
        };
        let kind = match &node.kind {
            NodeKind::Port { refdes, .. } => {
                let mpn = harness.netlist.connectors.get(refdes).map(|c| c.meta.mpn.clone()).unwrap_or_default();
                FlatNodeKind::Connector { refdes: refdes.clone(), mpn }
            }
            _ if harness.segments_at(&node.id).count() >= 3 => FlatNodeKind::Breakout,
            NodeKind::Clip { tag, .. } => FlatNodeKind::Guide { label: tag.clone() },
            NodeKind::Branch | NodeKind::Waypoint => FlatNodeKind::Guide { label: node.id.clone() },
        };
        flat.nodes.push(FlatNode { id: node.id.clone(), place: laid.place, direction: laid.direction, kind });
    }
    for (segment, laid) in harness.segments.iter().zip(layout.segments) {
        let on_board = |s: f64| place_along(&laid.pieces, s).unwrap_or((Vec2::ZERO, Vec2::X));
        let clip = |c: &crate::harness::ClipStation| {
            let (place, direction) = on_board(c.station_mm);
            FlatClipTick { tag: c.tag.clone(), station_mm: c.station_mm, place, direction, is_strain_relief: c.is_strain_relief }
        };
        let loop_closure = laid.cut.then(|| LoopClosure {
            marker: format!("LOOP_CLOSURE_{} ({})", flat.loops_cut() + 1, segment.id),
            loose_end: on_board(f64::INFINITY).0,
            node: segment.to_node.clone(),
        });
        let (middle, middle_direction) = on_board(0.5 * segment.length_mm);
        flat.segments.push(FlatSegment {
            id: segment.id.clone(),
            from_node: segment.from_node.clone(),
            to_node: segment.to_node.clone(),
            length_mm: segment.length_mm,
            bundle_od_mm: segment.sizing.bundle_od_mm,
            covering: segment.covering.clone(),
            is_dynamic: segment.is_dynamic,
            middle,
            middle_direction,
            clips: segment.clips.iter().map(clip).collect(),
            loop_closure,
            pieces: laid.pieces,
        });
    }
    let name = |i: usize| harness.segments.get(i).map(|s| s.id.clone()).unwrap_or_default();
    flat.clashes = layout.clashes.iter().map(|c| [name(c.first), name(c.second)]).collect();
    Ok(flat)
}

/// The size of a nailboard's sheet, lying on its long side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SheetSize {
    /// The smallest of A3 to A0 that holds it, or as large as it needs.
    #[default]
    Auto,
    /// 420 × 297 mm.
    A3,
    /// 594 × 420 mm.
    A2,
    /// 841 × 594 mm.
    A1,
    /// 1189 × 841 mm.
    A0,
}

impl SheetSize {
    /// Its width and height (mm); `None` for [`SheetSize::Auto`].
    pub fn size_mm(self) -> Option<(f64, f64)> {
        match self {
            Self::Auto => None,
            Self::A3 => Some((420.0, 297.0)),
            Self::A2 => Some((594.0, 420.0)),
            Self::A1 => Some((841.0, 594.0)),
            Self::A0 => Some((1189.0, 841.0)),
        }
    }
}

/// What goes on a nailboard's sheet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetOptions {
    /// How much larger than the harness it is drawn: 1 to build on.
    pub scale: f64,
    /// The size of the sheet.
    pub size: SheetSize,
    /// Whether to list the wires with their cut lengths.
    pub wire_table: bool,
    /// Whether to list the connectors with their terminals.
    pub connector_table: bool,
    /// Whether to add the manufacturing notes.
    pub shop_notes: bool,
}

impl Default for SheetOptions {
    fn default() -> Self {
        SheetOptions { scale: 1.0, size: SheetSize::Auto, wire_table: true, connector_table: true, shop_notes: true }
    }
}

/// The room round the frame (mm).
const MARGIN: f64 = 15.0;
/// The room for the notes and the title block (mm).
const BAND: f64 = 54.0;
/// The gap above the tables (mm).
const TABLE_GAP: f64 = 12.0;
/// The room for the calibration bar (mm).
const BAR: f64 = 22.0;
/// The room for the heading (mm).
const HEADING: f64 = 12.0;

const NOTES: &[&str] = &[
    "1. WORKMANSHIP: Manufacture & inspect per IPC/WHMA-A-620 Class 2. RoHS/REACH compliant.",
    "2. TOLERANCES: Overall & branch lengths +/- 5.0 mm (+10/-0 mm on dynamic fold spans).",
    "3. TESTING: 100% continuity (<1 ohm), pin-out, and isolation (OL) of adjacent pins on different nets and power to GND.",
    "4. PLATING: Match contact plating across all mated pairs (NO Tin-to-Gold mixing).",
    "5. LABELS: Print heat-shrink markers at both ends of every wire/bundle per From-To table.",
    "6. SLEEVING: Install PET braid & heat-shrink boots BEFORE crimping second connector end.",
];

/// Draws a nailboard on a sheet: the harness at `options.scale`, a bar to check the print with, its
/// wires and connectors, and a title block.
///
/// # Errors
///
/// A scale that is not a positive number, or a sheet of a fixed size the drawing does not fit: it
/// is never shrunk, since it would no longer be what to build on.
pub fn nailboard_sheet(flat: &Nailboard, meta: &HarnessMetadata, bom: &HarnessBom, options: &SheetOptions) -> Result<Sheet, HarnessError> {
    let refuse = |reason: String| Err(HarnessError::new("draw a nailboard", reason));
    let scale = options.scale;
    if !(scale.is_finite() && scale > 0.0) {
        return refuse(format!("the scale is {scale}"));
    }
    let board = flat.bounds.size() * scale;
    if !board.is_finite() {
        return refuse("the board has no finite size".into());
    }
    let wires = if options.wire_table { bom.wires.len() } else { 0 };
    let connectors = if options.connector_table { bom.connectors.len() } else { 0 };
    let rows = wires.max(connectors);
    let row_height = if rows > 30 { 4.6 } else { 5.6 };
    let tables = if rows == 0 { 0.0 } else { (rows + 2) as f64 * row_height + 6.0 + TABLE_GAP };
    // Labels stand up to 30 mm out of the board's own box.
    // The bar a print is checked with grows with the scale, too.
    let bar_w = 2.0 * (MARGIN + 8.0) + 100.0 * scale;
    let need_w = (board.x.max(60.0) + 2.0 * MARGIN + 60.0).max(bar_w).max(420.0);
    let need_h = (board.y.max(40.0) + 2.0 * MARGIN + BAND + tables + BAR + HEADING + 30.0).max(297.0);
    let holds = |(w, h): (f64, f64)| w >= need_w && h >= need_h;
    let (width, height) = match options.size.size_mm() {
        Some(size) if holds(size) => size,
        Some((w, h)) => return refuse(format!("the drawing needs {need_w:.0} × {need_h:.0} mm, and the sheet is {w} × {h} mm")),
        None => {
            let standard = [SheetSize::A3, SheetSize::A2, SheetSize::A1, SheetSize::A0].into_iter().filter_map(SheetSize::size_mm);
            standard.into_iter().find(|size| holds(*size)).unwrap_or((need_w.ceil(), need_h.ceil()))
        }
    };

    let name = [&meta.title, &meta.pn, &bom.harness_name].into_iter().find(|n| !n.trim().is_empty()).map_or("UNTITLED", |n| n.trim());
    let mut sheet = Sheet { title: format!("Nailboard: {name}"), width_mm: width, height_mm: height, marks: Vec::new() };
    let inner = width - 2.0 * MARGIN;
    sheet.rectangle(Vec2::ZERO, Vec2::new(width, height), 0.25);
    sheet.rectangle(Vec2::new(MARGIN, MARGIN), Vec2::new(inner, height - 2.0 * MARGIN), 0.55);
    let folded = if flat.folded > 0 { " | SHOWN FOLDED" } else { "" };
    let heading =
        format!("HARNESS NAILBOARD: {name} | SCALE {}:1 | {} SEGMENTS | {} WIRES{folded}", ratio(scale), flat.segments.len(), bom.wires.len());
    sheet.text_within(Vec2::new(MARGIN + 5.0, height - MARGIN - 7.5), 4.0, true, &heading, inner - 10.0);

    let bar_y = MARGIN + BAND + tables + 4.0;
    let zone = Aabb2 { min: Vec2::new(MARGIN + 4.0, MARGIN + BAND + tables + BAR), max: Vec2::new(width - MARGIN - 4.0, height - MARGIN - HEADING) };
    draw_board(&mut sheet, flat, scale, zone);
    calibration_bar(&mut sheet, Vec2::new(MARGIN + 8.0, bar_y), scale);

    let top = MARGIN + BAND + tables - TABLE_GAP;
    let wires_wide = if connectors == 0 { inner - 8.0 } else { 0.62 * (inner - 12.0) };
    if wires > 0 {
        wire_table(&mut sheet, bom, Vec2::new(MARGIN + 4.0, top), wires_wide, row_height);
    }
    if connectors > 0 {
        let left = if wires == 0 { 0.0 } else { wires_wide + 4.0 };
        connector_table(&mut sheet, bom, Vec2::new(MARGIN + 4.0 + left, top), inner - 8.0 - left, row_height);
    }
    let title_w = (0.48 * inner).min(175.0);
    if options.shop_notes {
        let (left, room) = (MARGIN + 5.0, inner - title_w - 12.0);
        sheet.text_within(Vec2::new(left, MARGIN + 41.0), 2.5, true, "MANUFACTURING & WORKMANSHIP NOTES (IPC/WHMA-A-620 CLASS 2)", room);
        for (i, note) in NOTES.iter().enumerate() {
            sheet.text_within(Vec2::new(left, MARGIN + 34.5 - 5.3 * i as f64), 2.1, false, note, room);
        }
    }
    let corner = Vec2::new(width - MARGIN - title_w, MARGIN);
    sheet.rectangle(corner, Vec2::new(title_w, 46.0), 0.45);
    for y in [14.0, 28.0] {
        sheet.stroke(vec![corner + Vec2::new(0.0, y), corner + Vec2::new(title_w, y)], 0.25, &[]);
    }
    let or_dash = |text: &str| if text.trim().is_empty() { "—".to_owned() } else { text.trim().to_owned() };
    let mut part = format!("PART NO: {} | REV: {}", or_dash(&meta.pn), or_dash(&meta.revision));
    for more in [&meta.author, &meta.date].into_iter().filter(|more| !more.trim().is_empty()) {
        part.push_str(" | ");
        part.push_str(more.trim());
    }
    let size = format!(
        "SCALE {}:1 | SHEET {width:.0} x {height:.0} mm | MASS {:.1} g (Cu {:.1} g)",
        ratio(scale),
        bom.total_harness_mass_g,
        bom.total_copper_mass_g
    );
    for (y, text_height, text) in [(35.0, 3.4, name), (19.5, 2.6, part.as_str()), (5.5, 2.3, &size)] {
        sheet.text_within(corner + Vec2::new(4.0, y), text_height, text_height > 3.0, text, title_w - 8.0);
    }
    Ok(sheet)
}

/// A scale without zeros it can do without.
fn ratio(scale: f64) -> String {
    format!("{scale:.3}").trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Half the width a segment's corridor is drawn with.
fn corridor(segment: &FlatSegment, scale: f64) -> f64 {
    (0.5 * segment.bundle_od_mm * scale).clamp(1.2, 18.0)
}

fn draw_board(sheet: &mut Sheet, flat: &Nailboard, scale: f64, zone: Aabb2) {
    const CENTRELINE: &[f64] = &[6.0, 2.5, 1.5, 2.5];
    const COVERING: &[f64] = &[3.0, 2.0];
    const CONNECTOR: Vec2 = Vec2 { x: 14.0, y: 10.0 };
    /// How far chords stray from a bend (mm).
    const TOLERANCE: f64 = 0.02;
    let origin = zone.center() - flat.bounds.center() * scale;
    let paper = |p: Vec2| origin + p * scale;
    let mut labels = Labels { zone, lines: Vec::new(), boxes: Vec::new() };

    for segment in &flat.segments {
        let half = corridor(segment, scale);
        let mut draw = |beside: f64, width: f64, dash: &'static [f64]| {
            let mut points: Vec<Vec2> = Vec::new();
            for piece in &segment.pieces {
                points.extend(piece.beside(beside / scale).points(TOLERANCE / scale).into_iter().map(paper));
            }
            points.dedup();
            sheet.stroke(points.clone(), width, dash);
            points
        };
        draw(half, 0.45, &[]);
        draw(-half, 0.45, &[]);
        if segment.covering.is_some() {
            draw(half + 1.4, 0.22, COVERING);
            draw(-half - 1.4, 0.22, COVERING);
        }
        let middle = draw(0.0, 0.18, CENTRELINE);
        labels.lines.extend(middle.windows(2).filter_map(|w| Some((*w.first()?, *w.last()?, half))));
        for clip in &segment.clips {
            let (at, reach) = (paper(clip.place), left_of(clip.direction) * (half + 4.0));
            sheet.stroke(vec![at - reach, at + reach], 0.4, &[]);
            if clip.is_strain_relief {
                let at = at + clip.direction * 1.8;
                sheet.stroke(vec![at - reach, at + reach], 0.4, &[]);
            }
            labels.lines.push((at - reach, at + reach, 0.4));
        }
    }
    let busy = flat.segments.len() > 16;
    let places: BTreeMap<&str, Vec2> = flat.nodes.iter().map(|n| (n.id.as_str(), paper(n.place))).collect();
    for node in &flat.nodes {
        let at = paper(node.place);
        let radius = match &node.kind {
            FlatNodeKind::Connector { .. } => {
                let corner = at - CONNECTOR * 0.5;
                sheet.rectangle(corner, CONNECTOR, 0.55);
                // The ring marks pin 1.
                sheet.circle(corner + Vec2::new(2.2, CONNECTOR.y - 2.2), 1.0, 0.3);
                labels.boxes.push(Aabb2 { min: corner, max: corner + CONNECTOR });
                continue;
            }
            FlatNodeKind::Breakout => 3.2,
            FlatNodeKind::Guide { .. } => 2.0,
        };
        sheet.circle(at, radius, 0.35);
        labels.boxes.push(Aabb2 { min: at, max: at }.inflated(radius));
    }
    for closure in flat.segments.iter().filter_map(|s| s.loop_closure.as_ref()) {
        let at = paper(closure.loose_end);
        sheet.circle(at, 2.5, 0.35);
        labels.boxes.push(Aabb2 { min: at, max: at }.inflated(2.5));
    }

    // The labels, now that all they have to stay clear of is there.
    for node in &flat.nodes {
        let at = paper(node.place);
        match &node.kind {
            FlatNodeKind::Connector { refdes, mpn } => {
                labels.write(sheet, at, at + Vec2::new(0.0, 9.5), 2.8, &format!("{refdes} (P1)"));
                if !mpn.trim().is_empty() {
                    labels.write(sheet, at, at - Vec2::new(0.0, 9.0), 2.0, mpn.trim());
                }
            }
            FlatNodeKind::Breakout if !busy => labels.write(sheet, at, at + Vec2::new(0.0, 7.0), 2.1, &format!("BREAKOUT {}", node.id)),
            FlatNodeKind::Breakout => {}
            FlatNodeKind::Guide { label } => labels.write(sheet, at, at + Vec2::new(0.0, 6.0), 2.1, label),
        }
    }
    for segment in &flat.segments {
        let half = corridor(segment, scale);
        if let Some(closure) = &segment.loop_closure {
            let ends = [Some(paper(closure.loose_end)), places.get(closure.node.as_str()).copied()];
            for at in ends.into_iter().flatten() {
                labels.write(sheet, at, at - Vec2::new(0.0, 7.0), 2.3, &closure.marker);
            }
        }
        for clip in &segment.clips {
            let relief = if clip.is_strain_relief { " [SR]" } else { "" };
            let (at, text) = (paper(clip.place), format!("{} ({:.0} mm){relief}", clip.tag, clip.station_mm));
            labels.write(sheet, at, at + left_of(clip.direction) * (half + 7.0), 2.2, &text);
        }
        let covering = segment.covering.as_ref().map_or(String::new(), |c| format!("  {}", covering_code(c.kind)));
        let flexes = if segment.is_dynamic { " [DYN]" } else { "" };
        let text = format!("{}: L={:.1} mm  OD={:.1} mm{covering}{flexes}", segment.id, segment.length_mm, segment.bundle_od_mm);
        let (at, way) = (paper(segment.middle), segment.middle_direction);
        let place =
            if way.y.abs() > way.x.abs() { at + Vec2::new(half + 4.0 + 0.5 * text_width(&text, 2.4), 0.0) } else { at - Vec2::new(0.0, half + 5.0) };
        labels.write(sheet, at, place, 2.4, &text);
    }
}

fn covering_code(kind: CoveringKind) -> &'static str {
    match kind {
        CoveringKind::PetBraid => "PET",
        CoveringKind::CorrugatedLoom => "LOOM",
        CoveringKind::Heatshrink => "HS",
        CoveringKind::Tape => "TAPE",
        CoveringKind::PvcSleeve => "PVC",
        CoveringKind::Custom => "COV",
    }
}

/// A quarter turn counterclockwise.
fn left_of(way: Vec2) -> Vec2 {
    Vec2::new(-way.y, way.x)
}

/// The labels on a board and what they stay clear of.
struct Labels {
    zone: Aabb2,
    /// Centrelines and clips: chords, and how far they reach to each side.
    lines: Vec<(Vec2, Vec2, f64)>,
    boxes: Vec<Aabb2>,
}

impl Labels {
    fn is_free(&self, label: &Aabb2) -> bool {
        let on_line = |&(a, b, half): &(Vec2, Vec2, f64)| {
            let near = label.inflated(half);
            segment_meets_box(a, b, near.min, near.max)
        };
        self.zone.contains(label.min)
            && self.zone.contains(label.max)
            && !self.boxes.iter().any(|b| b.meets(label))
            && !self.lines.iter().any(on_line)
    }

    /// Writes a label centred at `wish` or the nearest clear place found, with a line to what it
    /// is about, at `about`, where it had to move away. Where nothing is clear it goes to `wish`.
    fn write(&mut self, sheet: &mut Sheet, about: Vec2, wish: Vec2, height: f64, text: &str) {
        const ROWS: i32 = 24;
        const COLUMNS: i32 = 8;
        let size = Vec2::new(text_width(text, height), height);
        let frame = |at: Vec2| {
            let (pad, half) = (Vec2::new(1.2, 0.9), size * 0.5);
            Aabb2 { min: at - half - pad, max: at + half + pad }
        };
        let mut place = wish;
        if !self.is_free(&frame(wish)) {
            let step = Vec2::new((0.42 * size.x).clamp(14.0, 44.0), (height + 2.8).max(5.0));
            let offsets = (-ROWS..=ROWS).flat_map(|row| (-COLUMNS..=COLUMNS).map(move |column| (row, column)));
            let mut tries: Vec<(f64, Vec2)> = offsets
                .map(|(row, column)| {
                    let offset = Vec2::new(f64::from(column) * step.x, f64::from(row) * step.y);
                    (polyline_length(&[Vec2::ZERO, offset]), offset)
                })
                .collect();
            tries.sort_by(|a, b| a.0.total_cmp(&b.0));
            place = tries.iter().map(|(_, offset)| wish + *offset).find(|at| self.is_free(&frame(*at))).unwrap_or(wish);
        }
        if polyline_length(&[wish, place]) > 12.0 {
            sheet.stroke(vec![about, place - Vec2::new(0.0, 0.5 * height + 0.9)], 0.14, &[]);
        }
        self.boxes.push(frame(place));
        sheet.text(place - size * 0.5, height, false, text);
    }
}

/// A bar of 100 mm at the drawing's scale, to check a print against a ruler.
fn calibration_bar(sheet: &mut Sheet, start: Vec2, scale: f64) {
    let along = |tenths: i32| start + Vec2::new(10.0 * scale * f64::from(tenths), 0.0);
    sheet.stroke(vec![start, along(10)], 0.4, &[]);
    for i in 0..=10 {
        let tick = if i % 5 == 0 { 4.0 } else { 2.0 };
        sheet.stroke(vec![along(i), along(i) + Vec2::new(0.0, tick)], 0.3, &[]);
    }
    let text = format!("CALIBRATION BAR: {:.1} mm ON PAPER = 100.0 mm TRUE (VERIFY WITH RULER BEFORE BUILDING)", 100.0 * scale);
    let room = sheet.width_mm - 2.0 * MARGIN - 16.0;
    sheet.text_within(start + Vec2::new(0.0, 6.5), 2.2, false, &text, room);
}

/// Draws a table down from its upper left corner. A column has its heading and where it starts, as
/// a share of the width.
fn table(sheet: &mut Sheet, title: &str, columns: &[(&str, f64)], rows: &[Vec<String>], corner: Vec2, width: f64, row_height: f64) {
    let line = |row: usize| corner - Vec2::new(0.0, row_height * row as f64);
    let last = rows.len() + 2;
    sheet.rectangle(line(last), Vec2::new(width, row_height * last as f64), 0.35);
    let baseline = Vec2::new(1.5, 0.5 * (row_height - 2.0));
    sheet.text_within(line(1) + baseline, 2.3, true, title, width - 3.0);
    for (r, cells) in std::iter::once(None).chain(rows.iter().map(Some)).enumerate() {
        let below = line(r + 2);
        sheet.stroke(vec![line(r + 1), line(r + 1) + Vec2::new(width, 0.0)], if r < 2 { 0.3 } else { 0.12 }, &[]);
        for (c, (heading, share)) in columns.iter().enumerate() {
            let room = (columns.get(c + 1).map_or(1.0, |next| next.1) - share) * width - 2.5;
            let text = cells.map_or(*heading, |cells| cells.get(c).map_or("", String::as_str));
            sheet.text_within(below + baseline + Vec2::new(share * width, 0.0), 2.0, cells.is_none(), text, room);
        }
    }
    for (_, share) in columns.iter().skip(1) {
        let across = Vec2::new(share * width, 0.0);
        sheet.stroke(vec![line(1) + across, line(last) + across], 0.12, &[]);
    }
}

fn wire_table(sheet: &mut Sheet, bom: &HarnessBom, corner: Vec2, width: f64, row_height: f64) {
    const COLUMNS: &[(&str, f64)] =
        &[("WIRE", 0.0), ("FROM (REF:PIN)", 0.16), ("TO (REF:PIN)", 0.37), ("GAUGE", 0.58), ("COL", 0.70), ("CUT mm", 0.78), ("STRIP A/B", 0.87)];
    let pin = |refdes: &str, pin: u32, label: &str| if label.is_empty() { format!("{refdes}:{pin}") } else { format!("{refdes}:{pin} ({label})") };
    let rows: Vec<Vec<String>> = bom
        .wires
        .iter()
        .map(|w| {
            vec![
                w.wire_id.clone(),
                pin(&w.from_refdes, w.from_pin, &w.from_pin_label),
                pin(&w.to_refdes, w.to_pin, &w.to_pin_label),
                w.gauge.clone(),
                w.color.clone(),
                format!("{:.1}", w.cut_length_mm),
                format!("{:.1} / {:.1}", w.strip_a_mm, w.strip_b_mm),
            ]
        })
        .collect();
    table(sheet, "FROM-TO WIRE CUT LIST (EXACT 3D ARC + SLACK)", COLUMNS, &rows, corner, width, row_height);
}

fn connector_table(sheet: &mut Sheet, bom: &HarnessBom, corner: Vec2, width: f64, row_height: f64) {
    const COLUMNS: &[(&str, f64)] = &[("REFDES", 0.0), ("HOUSING MPN", 0.24), ("TERM MPN", 0.50), ("PINS", 0.76), ("PLATE", 0.87)];
    let rows: Vec<Vec<String>> = bom
        .connectors
        .iter()
        .map(|c| {
            let pins = format!("{}/{}", c.populated_pins, c.pincount);
            vec![c.refdes.clone(), c.mpn.clone(), c.terminal_mpn.clone(), pins, c.plating.clone()]
        })
        .collect();
    table(sheet, "CONNECTOR BOM & TERMINATIONS", COLUMNS, &rows, corner, width, row_height);
}

/// The parts of a nailboard to look at before it is built on: segments drawn over each other,
/// loose ends and nodes left out.
pub fn nailboard_warnings(flat: &Nailboard) -> Vec<String> {
    let mut out: Vec<String> = flat.clashes.iter().map(|[a, b]| format!("segments `{a}` and `{b}` are drawn over each other")).collect();
    for segment in &flat.segments {
        if let Some(closure) = &segment.loop_closure {
            out.push(format!("segment `{}` closes a loop: join its loose end to `{}` ({})", segment.id, closure.node, closure.marker));
        }
    }
    let left_out: BTreeSet<&str> = flat.left_out.iter().map(String::as_str).collect();
    out.extend(left_out.into_iter().map(|id| format!("no segment reaches `{id}`, so it is not on the board")));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::samples::*;
    use crate::harness::{ClipStation, HarnessNode};
    use crate::netlist::{BomSegmentInput, build_harness_bom};
    use crate::sheet::Mark;
    use cad_values::Vec3;

    /// A trunk with a branch from its middle.
    fn tee() -> Harness {
        let (a, b) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), port("B", v(240.0, 0.0, 0.0), -Vec3::X));
        let (c, j) = (port("C", v(120.0, 90.0, 0.0), -Vec3::Y), node("J", v(120.0, 0.0, 0.0), NodeKind::Branch));
        let mut segments = vec![straight("S1", &a, &j, 6.0), straight("S2", &j, &b, 5.0), straight("S3", &j, &c, 3.0)];
        segments[0].clips.push(ClipStation { tag: "C<1>".into(), station_mm: 30.0, max_bundle_od_mm: None, is_strain_relief: true });
        segments[1].covering = Some(CoveringSpec { kind: CoveringKind::PetBraid, wall_mm: None, color: None, mpn: None });
        Harness::new(vec![a, b, c, j], segments, netlist(&[("W1", 20, "J_A", "J_B"), ("W2", 22, "J_A", "J_C")])).unwrap()
    }

    fn bom(harness: &Harness) -> HarnessBom {
        let segments: Vec<BomSegmentInput> = harness
            .segments
            .iter()
            .map(|s| BomSegmentInput {
                covered_length_mm: None,
                segment_id: s.id.clone(),
                arc_length_mm: s.length_mm,
                slack_fraction: 0.0,
                extra_length_mm: 0.0,
                core_od_mm: s.sizing.core_od_mm,
                bundle_od_mm: s.sizing.bundle_od_mm,
                covering: s.covering.clone(),
            })
            .collect();
        build_harness_bom("tee", &harness.netlist, &harness.assignment.routed, &segments, &BTreeMap::new(), 5.0)
    }

    fn texts(sheet: &Sheet) -> Vec<&str> {
        sheet.marks.iter().filter_map(|m| if let Mark::Text { text, .. } = m { Some(text.as_str()) } else { None }).collect()
    }

    #[test]
    fn segments_keep_their_length_and_their_names() {
        let harness = tee();
        let flat = flatten_harness(&harness, &NailboardOptions::default()).unwrap();
        for (flat, real) in flat.segments.iter().zip(&harness.segments) {
            let length: f64 = flat.pieces.iter().map(FlatPiece::length).sum();
            assert!((length - real.length_mm).abs() < 1e-6, "{}: {length}", flat.id);
        }
        let junction = flat.nodes.iter().find(|n| n.id == "J").unwrap();
        assert_eq!(junction.kind, FlatNodeKind::Breakout);
        let clip = &flat.segments[0].clips[0];
        assert!((polyline_length(&[clip.place, junction.place]) - 90.0).abs() < 1e-6);
        assert_eq!(nailboard_warnings(&flat), [""; 0]);
    }

    #[test]
    fn a_loop_is_cut_and_both_of_its_places_marked() {
        let corner = |id: &str, x: f64, y: f64| node(id, v(x, y, 0.0), NodeKind::Waypoint);
        let (a, b, c) = (corner("A", 0.0, 0.0), corner("B", 100.0, 0.0), corner("C", 50.0, 80.0));
        let lone = port("D", v(0.0, 0.0, 90.0), Vec3::X);
        let segments = vec![straight("AB", &a, &b, 4.0), straight("BC", &b, &c, 4.0), straight("CA", &c, &a, 4.0)];
        let harness = Harness::new(vec![a, b, c, lone], segments, netlist(&[])).unwrap();
        let flat = flatten_harness(&harness, &NailboardOptions::default()).unwrap();
        assert_eq!((flat.loops_cut(), flat.left_out.as_slice()), (1, ["D".to_owned()].as_slice()));
        assert_eq!(nailboard_warnings(&flat).len(), 2);
        let sheet = nailboard_sheet(&flat, &HarnessMetadata::default(), &HarnessBom::default(), &SheetOptions::default()).unwrap();
        assert_eq!(texts(&sheet).iter().filter(|t| t.starts_with("LOOP_CLOSURE_1")).count(), 2);
    }

    #[test]
    fn the_bar_a_print_is_checked_with_is_on_the_sheet() {
        let (a, b) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), port("B", v(45.0, 0.0, 0.0), -Vec3::X));
        let harness = Harness::new(vec![a.clone(), b.clone()], vec![straight("S", &a, &b, 4.0)], netlist(&[])).unwrap();
        let flat = flatten_harness(&harness, &NailboardOptions::default()).unwrap();
        let options = SheetOptions { scale: 10.0, wire_table: false, connector_table: false, ..SheetOptions::default() };
        let sheet = nailboard_sheet(&flat, &HarnessMetadata::default(), &HarnessBom::default(), &options).unwrap();
        let right = sheet.marks.iter().filter_map(|m| if let Mark::Stroke { points, .. } = m { Some(points) } else { None }).flatten();
        assert!(right.map(|p| p.x).fold(0.0, f64::max) <= sheet.width_mm && sheet.width_mm > 1000.0);
    }

    #[test]
    fn a_sheet_is_drawn_at_full_size() {
        let harness = tee();
        let flat = flatten_harness(&harness, &NailboardOptions::default()).unwrap();
        let meta = HarnessMetadata { title: "Arm & hand".into(), pn: "H-1".into(), ..HarnessMetadata::default() };
        let sheet = nailboard_sheet(&flat, &meta, &bom(&harness), &SheetOptions::default()).unwrap();
        // The trunk's centreline: dashed, and as long on paper as the harness is.
        let centre = sheet.marks.iter().find_map(|m| match m {
            Mark::Stroke { points, dash, .. } if dash.len() == 4 => Some(polyline_length(points)),
            _ => None,
        });
        assert!((centre.unwrap() - 120.0).abs() < 1e-6);
        let written = texts(&sheet).join("\n");
        for text in ["J_A (P1)", "BREAKOUT J", "C<1> (30 mm) [SR]", "S2: L=120.0 mm  OD=5.0 mm  PET", "W1:1", "PART NO: H-1", "SCALE 1:1"] {
            assert!(written.contains(text), "{text} is not in\n{written}");
        }
        assert!(sheet.to_svg().contains("Arm &amp; hand"));
        assert!(sheet.to_pdf().unwrap().starts_with(b"%PDF-"));
        // Everything is on the sheet.
        let on_sheet = Aabb2 { min: Vec2::ZERO, max: Vec2::new(sheet.width_mm, sheet.height_mm) };
        for mark in &sheet.marks {
            match mark {
                Mark::Stroke { points, .. } => assert!(points.iter().all(|p| on_sheet.contains(*p)), "{mark:?}"),
                Mark::Text { at, height, text, .. } => {
                    assert!(on_sheet.contains(*at) && on_sheet.contains(*at + Vec2::new(text_width(text, *height), *height)), "{mark:?}");
                }
            }
        }
    }

    #[test]
    fn a_sheet_too_small_is_refused_not_shrunk() {
        let (a, b): (HarnessNode, HarnessNode) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), port("B", v(1500.0, 0.0, 0.0), -Vec3::X));
        let segments = vec![straight("S", &a, &b, 6.0)];
        let harness = Harness::new(vec![a, b], segments, netlist(&[("W1", 20, "J_A", "J_B")])).unwrap();
        let flat = flatten_harness(&harness, &NailboardOptions::default()).unwrap();
        let draw = |options: SheetOptions| nailboard_sheet(&flat, &HarnessMetadata::default(), &bom(&harness), &options);
        let error = draw(SheetOptions { size: SheetSize::A1, ..SheetOptions::default() }).unwrap_err().to_string();
        assert!(error.contains("the sheet is 841 × 594 mm"), "{error}");
        assert!(draw(SheetOptions::default()).unwrap().width_mm > 1590.0);
        assert!(draw(SheetOptions { scale: f64::NAN, ..SheetOptions::default() }).is_err());
        // Folded, the same harness goes on a sheet a printer has.
        let folded = flatten_harness(&harness, &NailboardOptions { fold_width_mm: Some(700.0), branch_margin_mm: None }).unwrap();
        assert!(folded.folded > 0 && folded.bounds.size().x < 900.0, "{:?}", folded.bounds);
    }
}
