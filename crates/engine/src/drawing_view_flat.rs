//! Flat pattern views (#13030): a sheet-metal body's flat as `sheet.flat_pattern` reports it
//! ([`crate::cmd::flat_reply`], the one reader), lying on its own plane turned a [`QuarterTurn`] at a
//! time. Its outlines are visible lines through the reply's points (within 0.001 mm), its cut-outs
//! visible lines along their exact shapes, so a round hole stays one circle. What is cut to a depth,
//! such as engraved text, is drawn along its exact shapes too (#36780): in the top face, which the flat
//! is seen from, as visible lines, and in the bottom one, or inside the sheet, as hidden lines. A bend
//! line bent up is a chain line (long dash, dot), one bent down a double-chain line (long dash, two
//! dots), both narrow ([`bend_dashes_mm`]). No model is evaluated.
//! Its cuts with no width, rolls' lines and formed beads (#39391) are drawn as its DXF draws them ([`marks`]).

use cad_geom::loop_lines::join_stretches;
use cad_values::{Seg2, Vec2};
use serde_json::Value;
use solidcraft_doc::drawing::view::{FlatOf, QuarterTurn, turn_sin_cos};
use solidcraft_geom::Aabb2;
use solidcraft_geom::drawing_detail::Shape;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::line::{LineGroup, LineKind, Pen, Pens};
use solidcraft_geom::paper::text::Font;
use solidcraft_geom::paper::{Dashes, Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{PaperFonts, TextStyle};

use super::Extents;
use super::lines::{chain_dashes_mm, chain_line, drawable};
use crate::params::bad;
use crate::{Result, Session};

/// A flat pattern view's flat on the view's plane: turned, not yet scaled or placed.
#[derive(Clone, Debug)]
pub struct Flat {
    /// Each loop of the flat, its outlines first, then its cut-outs.
    loops: Vec<Vec<Seg2>>,
    /// Each loop of its pockets, and whether it is hidden: not in the top face.
    pockets: Vec<(Vec<Seg2>, bool)>,
    /// Each bend line's ends, whether it bends up, and its bend's number.
    bends: Vec<(Vec2, Vec2, bool, usize)>,
    /// The box round its outlines.
    pub model: Aabb2,
    /// Each press-in hardware hole's feature, copy and centre (#20112), in the order the reply lists them.
    hardware: Vec<(u64, u32, Vec2)>,
    /// Its other lines ([`marks`]).
    marks: Vec<Mark>,
}

/// A line of the flat that is no loop of its material and no bend line, and the kind of line it is drawn as.
#[derive(Clone, Debug)]
struct Mark {
    path: Vec<Seg2>,
    closed: bool,
    kind: LineKind,
}

/// How near, in the flat's millimetres, two lines are one line, which the view draws once.
const ONE_LINE_MM: f64 = 1e-6;

impl Flat {
    /// How far it reaches on the view's plane: exactly its outlines' box, whose middle is on the
    /// view's centre.
    pub(crate) fn extents(&self) -> Extents {
        Extents { model: self.model, error_mm: 0.0, bodies: 1, about: None }
    }

    /// The centre, on the view's plane, of hole `copy` (from 0) of press-in hardware feature `feature`: none
    /// when the flat has no such hole, which a hardware callout reads as lost.
    pub fn hardware_at(&self, feature: u64, copy: u32) -> Option<Vec2> {
        self.hardware.iter().find(|(f, c, _)| *f == feature && *c == copy).map(|(_, _, at)| *at)
    }
}

/// The flat of `of`'s body in `s`'s design, turned as `of` is, then by its view's `rotation`; refused
/// in `sheet.flat_pattern`'s words when the body is no sheet metal, or its flat doesn't match it.
pub fn flat(s: &Session, of: &FlatOf, rotation: f64, cmd: &str) -> Result<Flat> {
    flat_from(&crate::cmd::flat_reply(s, Some(&of.body), cmd)?, of.turn, rotation, cmd)
}

/// The flat `reply` (`sheet.flat_pattern`'s) reports, turned `turn`, then `rotation` degrees
/// anticlockwise, its view's turn on its sheet. A flat is already 2D on its plane, so the view's
/// turned basis (`ResolvedView::drawn`) never reaches it: it turns here.
pub fn flat_from(reply: &Value, turn: QuarterTurn, rotation: f64, cmd: &str) -> Result<Flat> {
    let unread = |key: &str| bad(cmd, format!("the flat pattern's `{key}` can't be read"));
    let turn = Turn::new(turn, rotation);
    let outlines = list(reply, "outline").ok_or_else(|| unread("outline"))?;
    let outlines = outlines.iter().map(|ring| points(ring, &turn).map(|ring| closed(&ring))).collect::<Option<Vec<_>>>();
    let outlines = outlines.ok_or_else(|| unread("outline"))?;
    let model = outlines.iter().flatten().fold(Aabb2::EMPTY, |b, seg| b.union(&seg.bounds()));
    let cut_outs = list(reply, "cutout_shapes").ok_or_else(|| unread("cutout_shapes"))?;
    let cut_outs = cut_outs.iter().map(|shape| shape_segs(shape, &turn)).collect::<Option<Vec<_>>>().ok_or_else(|| unread("cutout_shapes"))?;
    let pockets = list(reply, "pockets").ok_or_else(|| unread("pockets"))?.iter().map(|p| pocket_loops(p, &cut_outs, &turn));
    let pockets = pockets.collect::<Option<Vec<_>>>().ok_or_else(|| unread("pockets"))?.into_iter().flatten().collect();
    let bend = |b: &Value| {
        let number = usize::try_from(b.get("bend")?.as_u64()?).ok()?;
        Some((point(b.get("start")?, &turn)?, point(b.get("end")?, &turn)?, b.get("direction")? == "up", number))
    };
    let bends = list(reply, "bends").ok_or_else(|| unread("bends"))?.iter().map(bend).collect::<Option<Vec<_>>>().ok_or_else(|| unread("bends"))?;
    // Absent when the part has no press-in hardware.
    let hardware = list(reply, "hardware").map_or_else(Vec::new, |all| {
        all.iter()
            .filter_map(|h| {
                let copy = u32::try_from(h.get("copy")?.as_u64()?).ok()?;
                Some((h.get("feature")?.as_u64()?, copy, point(h.get("position")?, &turn)?))
            })
            .collect()
    });
    let edges: Vec<Seg2> = outlines.iter().chain(&cut_outs).flatten().copied().collect();
    let marks = marks(reply, &edges, &turn).map_err(unread)?;
    Ok(Flat { loops: outlines.into_iter().chain(cut_outs).collect(), pockets, bends, model, hardware, marks })
}

/// The flat's lines beside its loops and bend lines, in the line types of its DXF (`sheet.export_dxf`): each
/// cut with no width (`slits`, a tear relief's) a visible line, as it is on OUTLINE; each roll's lines
/// (`roll_lines`) narrow and solid, as on ROLL; and each formed bead's centre line and footprint (`beads`)
/// narrow and dashed, as on FORM_UP and FORM_DOWN. Where a cut or a roll's line is there twice, or runs along
/// `edges`, the loops' own, it is drawn once. The name of the list that can't be read, when one can't.
fn marks(reply: &Value, edges: &[Seg2], turn: &Turn) -> std::result::Result<Vec<Mark>, &'static str> {
    // The reply leaves an empty list out.
    let rows = |key: &'static str| reply.get(key).map_or(Ok(&[] as &[Value]), |rows| rows.as_array().map(Vec::as_slice).ok_or(key));
    let between = |a: Option<&Value>, b: Option<&Value>| Some([point(a?, turn)?, point(b?, turn)?]);
    let ends = |row: &Value| between(row.get("start"), row.get("end"));
    let slits = rows("slits")?.iter().map(|cut| between(cut.get(0), cut.get(1))).collect::<Option<Vec<_>>>().ok_or("slits")?;
    let rolls = rows("roll_lines")?.iter().map(ends).collect::<Option<Vec<_>>>().ok_or("roll_lines")?;
    let along = |edge: &Seg2, line: &Seg2| [line.start(), line.mid(), line.end()].iter().all(|p| edge.distance_to(*p) <= ONE_LINE_MM);
    let mut out = Vec::new();
    for (lines, kind) in [(slits, LineKind::Visible), (rolls, LineKind::Thin)] {
        for [a, b] in join_stretches(lines, ONE_LINE_MM) {
            let line = Seg2::Line { a, b };
            // Within one edge, or with edges along parts of it: `uncovered_by` answers the second.
            if !edges.iter().any(|edge| along(edge, &line)) {
                let pieces = line.uncovered_by(edges, ONE_LINE_MM);
                out.extend(pieces.into_iter().map(|piece| Mark { path: vec![piece], closed: false, kind }));
            }
        }
    }
    for bead in rows("beads")? {
        let footprint = bead.get("footprint").and_then(|corners| points(corners, turn)).ok_or("beads")?;
        let [a, b] = ends(bead).ok_or("beads")?;
        out.push(Mark { path: vec![Seg2::Line { a, b }], closed: false, kind: LineKind::Hidden });
        out.push(Mark { path: closed(&footprint), closed: true, kind: LineKind::Hidden });
    }
    Ok(out)
}

/// A [`QuarterTurn`] on the flat's own plane, then its view's turn: each point through the turn's
/// basis, whose axes are signed unit axes, so it maps exactly, then turned by the view's turn
/// ([`turn_sin_cos`], exact at the quarter turns too); an arc's angles turn by both.
struct Turn {
    x: Vec2,
    y: Vec2,
    angle: f64,
}

impl Turn {
    fn new(turn: QuarterTurn, rotation: f64) -> Turn {
        let basis = turn.basis();
        let (x, y) = (Vec2::new(basis.x.x, basis.x.y), Vec2::new(basis.y.x, basis.y.y));
        // A point's coordinates turn anticlockwise, so the axes they are read along turn back.
        let (sin, cos) = turn_sin_cos(rotation);
        let angle = (f64::from(u16::from(turn)) + rotation).to_radians();
        Turn { x: x * cos - y * sin, y: x * sin + y * cos, angle }
    }

    fn apply(&self, p: Vec2) -> Vec2 {
        Vec2::new(p.dot(self.x), p.dot(self.y))
    }
}

/// The array at `key` of a reply.
fn list<'a>(reply: &'a Value, key: &str) -> Option<&'a Vec<Value>> {
    reply.get(key)?.as_array()
}

/// A reply's `[x, y]`, turned.
fn point(v: &Value, turn: &Turn) -> Option<Vec2> {
    let at = |i: usize| v.get(i)?.as_f64();
    Some(turn.apply(Vec2::new(at(0)?, at(1)?)))
}

fn points(v: &Value, turn: &Turn) -> Option<Vec<Vec2>> {
    v.as_array()?.iter().map(|p| point(p, turn)).collect()
}

/// The lines round a loop of `points`, back to its first, which a ring doesn't repeat.
fn closed(points: &[Vec2]) -> Vec<Seg2> {
    let mut ring = points.to_vec();
    if let Some(&first) = points.first().filter(|first| points.last() != Some(*first)) {
        ring.push(first);
    }
    lines(&ring)
}

/// The lines from each of `points` to the next.
fn lines(points: &[Vec2]) -> Vec<Seg2> {
    points.windows(2).filter_map(|pair| if let [a, b] = pair { Some(Seg2::Line { a: *a, b: *b }) } else { None }).collect()
}

/// A cut-out's exact shape as the reply gives it (`loop_shape`), turned: a whole circle as two half
/// arcs, or its lines, arcs and point lists.
fn shape_segs(shape: &Value, turn: &Turn) -> Option<Vec<Seg2>> {
    if let Some(circle) = shape.get("circle") {
        return Some(circle_segs(point(circle.get("center")?, turn)?, circle.get("radius")?.as_f64()?, turn));
    }
    let mut segs = Vec::new();
    for seg in shape.get("segments")?.as_array()? {
        if let Some([a, b]) = seg.get("line").and_then(Value::as_array).map(Vec::as_slice) {
            segs.push(Seg2::Line { a: point(a, turn)?, b: point(b, turn)? });
        } else if let Some(arc) = seg.get("arc") {
            let degrees = |key: &str| arc.get(key).and_then(Value::as_f64).map(f64::to_radians);
            segs.push(Seg2::Arc {
                center: point(arc.get("center")?, turn)?,
                radius: arc.get("radius")?.as_f64()?,
                start: degrees("start_deg")? + turn.angle,
                sweep: degrees("sweep_deg")?,
            });
        } else {
            segs.extend(lines(&points(seg.get("polyline")?, turn)?));
        }
    }
    Some(segs)
}

/// A pocket's loops, each with whether it is hidden: its outer one, then its islands. A hole through
/// the pocket's floor is an island too, but one of `cut_outs` already draws it.
fn pocket_loops(pocket: &Value, cut_outs: &[Vec<Seg2>], turn: &Turn) -> Option<Vec<(Vec<Seg2>, bool)>> {
    let hidden = pocket.get("side")? != "top";
    let bounds = |segs: &[Seg2]| segs.iter().fold(Aabb2::EMPTY, |b, seg| b.union(&seg.bounds()));
    let cut_through = |island: &[Seg2]| {
        let island = bounds(island);
        cut_outs.iter().map(|cut| bounds(cut)).any(|cut| cut.min.dist(island.min) < 1e-6 && cut.max.dist(island.max) < 1e-6)
    };
    let outer = shape_segs(pocket.get("outline_shape")?, turn)?;
    let islands = list(pocket, "cutout_shapes")?.iter().map(|shape| shape_segs(shape, turn)).collect::<Option<Vec<_>>>()?;
    let islands = islands.into_iter().filter(|island| !cut_through(island));
    Some(std::iter::once(outer).chain(islands).map(|segs| (segs, hidden)).collect())
}

/// `flat` through `frame` as the paper scene group of the view `object`, in line `group`: each loop one
/// closed visible stroke, a hidden pocket's narrow and dashed, then each bend line one narrow dashed
/// stroke, a long dash at its middle, then its other lines ([`marks`]).
pub fn flat_group(flat: &Flat, frame: &ViewFrame, object: u64, pens: impl Into<Pens>) -> Group {
    let pens = pens.into();
    let group = pens.group;
    let bend_mm = pens.width_mm(Pen::Centre);
    let pockets = flat.pockets.iter().map(|(segs, hidden)| (segs, if *hidden { Pen::Hidden } else { Pen::Visible }));
    let loops = flat.loops.iter().map(|segs| (segs, Pen::Visible)).chain(pockets).filter_map(|(segs, pen)| {
        let path: Vec<Seg2> = segs.iter().map(|seg| frame.seg_to_paper(seg)).filter_map(drawable).collect();
        let pattern = pen.kind().dashes_mm(group).map(|d| Dashes { lengths_mm: d.to_vec(), phase_mm: 0.0 });
        (!path.is_empty()).then_some(Item::Stroke { path, closed: true, width_mm: pens.width_mm(pen), pattern, layer: None })
    });
    let map = frame.paper_map();
    let bends = flat.bends.iter().filter_map(|&(a, b, up, _)| {
        let path = vec![drawable(Seg2::Line { a: map.apply(a), b: map.apply(b) })?];
        let pattern = Some(chain_line(bend_dots(up), group, path.iter().map(Seg2::length).sum()));
        Some(Item::Stroke { path, closed: false, width_mm: bend_mm, pattern, layer: None })
    });
    let marks = flat.marks.iter().filter_map(|mark| {
        let path: Vec<Seg2> = mark.path.iter().map(|seg| frame.seg_to_paper(seg)).filter_map(drawable).collect();
        let pattern = mark.kind.dashes_mm(group).map(|lengths| Dashes { lengths_mm: lengths.to_vec(), phase_mm: 0.0 });
        // A roll's lines are set with the bend lines (one line weight), and stay solid.
        let width_mm = match mark.kind {
            LineKind::Visible => pens.width_mm(Pen::Visible),
            LineKind::Hidden => pens.width_mm(Pen::Hidden),
            _ => bend_mm,
        };
        (!path.is_empty()).then_some(Item::Stroke { path, closed: mark.closed, width_mm, pattern, layer: None })
    });
    Group { object, kind: ObjectKind::View, items: loops.chain(bends).chain(marks).collect() }
}

/// The bend notes of `flat` through `frame` (RFC 0025 §4.6): each of `notes`' texts, by its bend's
/// number, along its bend line as the flat DXF writes it, read from below or from the right, centred
/// on the line's middle, half a capital's height beside it, set in `lettering` at the drawing's text
/// height. A bend the flat no longer has, or a text that can't be set, is left out, and so is one that
/// isn't wholly inside `window`, a detail view's: text can't be cut. With them the fonts their text uses.
pub fn bend_note_items(
    flat: &Flat,
    frame: &ViewFrame,
    notes: &[(usize, String)],
    lettering: &PaperFonts,
    window: Option<&Shape>,
) -> (Vec<Item>, Vec<Font>) {
    use crate::drawing_dimension_paper::{TEXT_MM, Text, placed, text_box};
    let map = frame.paper_map();
    let (mut items, mut fonts) = (Vec::new(), Vec::new());
    for (number, text) in notes {
        let Some(&(a, b, _, _)) = flat.bends.iter().find(|bend| bend.3 == *number) else { continue };
        let (a, b) = (map.apply(a), map.apply(b));
        let Some(along) = cad_geom::vec_geom::reading_way(a, b) else { continue };
        let set = Text::set(Some(text), TEXT_MM, lettering, &TextStyle::default());
        if set.runs.is_empty() {
            continue;
        }
        // Its baseline half a capital's height off the line, as the DXF's: `placed` starts the
        // baseline `half.y - TEXT_MM` above the centre.
        let centre = (a + b) * 0.5 + along.perp() * (TEXT_MM * 1.5 - set.half.y);
        if window.is_some_and(|window| !text_box(centre, along, set.half).into_iter().all(|corner| window.contains(corner))) {
            continue;
        }
        items.extend(placed(set.runs, set.half, TEXT_MM, centre, along));
        fonts.extend(set.fonts);
    }
    (items, fonts)
}

/// A whole circle round the turned `center`, as two half arcs.
fn circle_segs(center: Vec2, radius: f64, turn: &Turn) -> Vec<Seg2> {
    use std::f64::consts::PI;
    [0.0, PI].map(|start| Seg2::Arc { center, radius, start: start + turn.angle, sweep: PI }).to_vec()
}

/// The records one perforation hole takes of a paper scene: its stroke and two half arcs.
pub(crate) const HOLE_RECORDS: usize = 3;

/// Whether a view's `holes` perforation holes fit a paper scene beside the `records` it holds. A view
/// draws all of its holes or none, so it never shows part of a perforation as if it were the whole.
pub(crate) fn holes_fit(records: usize, holes: usize) -> bool {
    holes.saturating_mul(HOLE_RECORDS).saturating_add(records) <= solidcraft_geom::paper::MAX_RECORDS
}

/// What a flat pattern view says when its perforations' `holes` are left out ([`holes_fit`]).
pub(crate) fn holes_left_out(holes: usize) -> String {
    let are = if holes == 1 { " is" } else { "s are" };
    format!(
        "{holes} perforation hole{are} left out: at {HOLE_RECORDS} records each, they don't all fit on the sheet beside what else is on it, within the {} records a paper scene takes. The flat pattern's DXF has every hole",
        solidcraft_geom::paper::MAX_RECORDS
    )
}

/// Those of `holes` near a detail view's region, by its box `around` on the view's plane: a field of
/// holes can be far larger than what a detail of it shows.
pub(crate) fn holes_near(holes: Vec<(Vec2, f64)>, of: &FlatOf, rotation: f64, around: &Aabb2) -> Vec<(Vec2, f64)> {
    let turn = Turn::new(of.turn, rotation);
    holes.into_iter().filter(|&(center, radius)| around.inflated(radius).contains(turn.apply(center))).collect()
}

/// `holes`, each its centre and radius in the flat ([`crate::cmd::flat_perforation`]), as visible
/// circles of `of`'s flat pattern view through `frame`, drawn as a round cut-out is: turned as
/// `of` is, then by the view's `rotation`.
pub(crate) fn hole_items(holes: &[(Vec2, f64)], of: &FlatOf, rotation: f64, frame: &ViewFrame, pens: impl Into<Pens>) -> Vec<Item> {
    let turn = Turn::new(of.turn, rotation);
    let width_mm = pens.into().width_mm(Pen::Visible);
    let circle = |&(center, radius): &(Vec2, f64)| {
        let path = circle_segs(turn.apply(center), radius, &turn).iter().map(|seg| frame.seg_to_paper(seg)).collect();
        Item::Stroke { path, closed: true, width_mm, pattern: None, layer: None }
    };
    holes.iter().map(circle).collect()
}

/// A bend line's dashes in line `group`: bent up, ISO 128's chain line (type 04: long dash, dot);
/// bent down, its double-chain line (type 05: long dash, two dots) (`chain_dashes_mm`).
pub fn bend_dashes_mm(up: bool, group: LineGroup) -> Vec<f64> {
    chain_dashes_mm(bend_dots(up), group)
}

/// A bend line's dots: one bent up, two bent down.
fn bend_dots(up: bool) -> usize {
    if up { 1 } else { 2 }
}
