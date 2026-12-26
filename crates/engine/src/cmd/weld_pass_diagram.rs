//! `weld.pass_diagram` (#40133): one saved groove weld's section as an SVG picture at 1:1, its
//! passes numbered in the order they are welded, for a weld procedure's joint sketch.
//!
//! The section, the passes and the parts beside them are the weld's own
//! (`solidcraft_doc::weld_build::section`): the passes drawn are its saved layout's, else those it lays
//! by itself. Here they are laid on paper as a scene (`solidcraft_geom::paper`): the parts grey and hatched, the
//! passes in the weld's colour, layers next to each other light and dark in turn, and the numbers
//! black. Both tints are light, so lines and numbers still read on a black and white copy.
use super::CommandSpec;
use crate::drawing_view::lines_across;
use crate::params::bad;
use crate::schema::weld::{WeldPassDiagram, WeldPassDiagramParams, WeldPassEntry, WeldPassLayoutFrom};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use cad_geom::rigid::Rigid2;
use cad_values::{Region2, Seg2, Vec2};
use serde_json::Value;
use solidcraft_doc::weld_build::section::{GrooveSection, LayoutFrom, groove_section};
use solidcraft_doc::weld_follow::{WeldStatus, follow_picks};
use solidcraft_geom::paper::text::{Font, TextRun};
use solidcraft_geom::paper::{Group, Item, ObjectKind, Scene};
use solidcraft_geom::{Aabb2, Region2Geom, Seg2Geom, Vec2Geom};
use solidcraft_sketch::{PaperFonts, TextStyle};
use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_4;

const CMD: &str = "weld.pass_diagram";
const CONTRACT: TypedContract<WeldPassDiagramParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Export Weld Pass Diagram", crate::checked!("weld.pass_diagram", diagram))
    .icon("weld")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<WeldPassDiagram>)
    .params(concat!(
        "id: the weld's identity; passes?: [passes per layer, root first] (drawn in place of the weld's own, not saved); ",
        "path?: the .svg file to write (left out: the picture comes back as svg) ",
        "→ {id, number, layout, layout_from: given|saved|by_itself, passes: [{number, layer}], thickness_mm, size_mm, path?, svg?}. ",
        "The section of a straight groove weld made from one side (square, v, bevel, u, j, y, hy), cut square half way along it at 1:1, ",
        "with each pass numbered in the order welded, 1 the root; the parts it cuts are hatched, a backing strip among them where it is a part. ",
        "Any other weld is refused with the reason and nothing is written. Nothing in the design is changed.",
    ))];

/// The joint's outline and the lines between passes (mm).
const OUTLINE: f64 = 0.5;
const PASS_LINE: f64 = 0.25;
const THIN: f64 = 0.18;
/// How high a number's figures and the caption's capitals are (mm).
const LETTERING: f64 = 3.0;
/// The clear border round everything drawn, and between the drawing and its caption (mm).
const BORDER: f64 = 5.0;
/// How far apart, line to line, the numbers written beside the drawing stand (mm).
const LABEL_PITCH: f64 = 5.0;
/// How far apart two pieces of an outline are drawn together (mm).
const JOINT: f64 = 1e-6;
/// The parts' hatch spacing (mm): each part's lines lean the other way from the last one's, and
/// every third part's are closer.
const SPACING: [f64; 3] = [3.0, 3.0, 1.5];

const PART: [u8; 3] = [0xE3, 0xE3, 0xE3];
const HATCH: [u8; 3] = [0x6E, 0x6E, 0x6E];
const INK: [u8; 3] = [0, 0, 0];
/// How much white is mixed into the weld's colour, layer by layer in turn: over half, so black
/// lines and numbers stand on it, and its paper copy stays white, whatever the colour.
const WHITE: [f64; 2] = [0.80, 0.55];

/// What is drawn, each in one colour: its groups' object in the scene.
#[derive(Clone, Copy)]
#[repr(u64)]
enum Mark {
    Parts = 1,
    Hatching = 2,
    LightLayers = 3,
    DarkLayers = 4,
    Lines = 5,
    Lettering = 6,
}

fn tint(colour: [u8; 3], white: f64) -> [u8; 3] {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    colour.map(|c| (f64::from(c) * (1.0 - white) + 255.0 * white).round() as u8)
}

/// Lettering put on the scene, with the fonts it uses.
struct Lettering {
    fonts: PaperFonts,
    used: Vec<Font>,
}

impl Lettering {
    /// `text` about `middle`, and the box it takes.
    fn about(&mut self, text: &str, middle: Vec2) -> Result<(Vec<TextRun>, Aabb2)> {
        let lines = self.fonts.lines(text, LETTERING, None, &TextStyle::default()).map_err(|e| bad(CMD, e.to_string()))?;
        let half = Vec2::new(lines.lines.iter().map(|(_, width)| *width).fold(0.0, f64::max), LETTERING) * 0.5;
        let (runs, fonts) = lines.set(middle - half, 0.0).map_err(|e| bad(CMD, e.to_string()))?.unwrap_or_default();
        for font in fonts {
            match self.used.iter_mut().find(|held| held.id == font.id) {
                Some(held) => held.glyphs.extend(font.glyphs),
                None => self.used.push(font),
            }
        }
        Ok((runs, [middle - half, middle + half].into_iter().collect()))
    }
}

/// Where in `region` the box `label` (about the origin), with a little clear round it, lies whole:
/// the place nearest `at` of a grid over the region. The box's edge is followed closely, as a
/// pass's curved edge can cut across between two corners.
fn room(region: &Region2, at: Vec2, label: &Aabb2) -> Option<Vec2> {
    const CLEAR: f64 = 0.4;
    const STEPS: u32 = 12;
    let part = |k: u32, of: u32| f64::from(k) / f64::from(of);
    let (b, all, inside) = (label.inflated(CLEAR), region.bounds(), region.prepared());
    let (across, up) = (Vec2::new(b.size().x, 0.0), Vec2::new(0.0, b.size().y));
    let edge: Vec<Vec2> =
        (0..=8).map(|k| part(k, 8)).flat_map(|t| [b.min + across * t, b.max - across * t, b.min + up * t, b.max - up * t]).collect();
    let (wide, high) = (Vec2::new(all.size().x, 0.0), Vec2::new(0.0, all.size().y));
    let mut places: Vec<Vec2> =
        (0..=STEPS).flat_map(|i| (0..=STEPS).map(move |j| (i, j))).map(|(i, j)| all.min + wide * part(i, STEPS) + high * part(j, STEPS)).collect();
    places.push(at);
    places.sort_by(|p, q| p.dist(at).total_cmp(&q.dist(at)));
    places.into_iter().find(|&place| edge.iter().all(|&p| inside.contains(place + p)))
}

fn stroke(path: Vec<Seg2>, closed: bool, width_mm: f64) -> Item {
    Item::Stroke { path, closed, width_mm, pattern: None }
}

/// The picture of `section`: its scene and what colour each object is in, the weld's `colour`
/// tinted.
fn picture(section: &GrooveSection, colour: [u8; 3]) -> Result<(Scene, BTreeMap<u64, [u8; 3]>)> {
    // a region boolean's pieces meet to its tolerance, a drawing's exactly
    let mut section = section.clone();
    let regions =
        section.parts.iter_mut().flat_map(|p| &mut p.regions).chain(section.passes.iter_mut().flat_map(|p| &mut p.regions)).chain(&mut section.weld);
    for ring in regions.flat_map(|r| std::iter::once(&mut r.outer).chain(&mut r.holes)) {
        if !cad_geom::space_section::close_joints(&mut ring.segs, JOINT) {
            return Err(bad(CMD, "an outline of the weld's section does not close"));
        }
    }
    let section = &section;
    let mut lettering = Lettering { fonts: PaperFonts::new("", "en", true), used: Vec::new() };
    let mut groups: Vec<Group> = Vec::new();
    let mut draw = |mark: Mark, kind: ObjectKind, items: Vec<Item>| {
        if !items.is_empty() {
            groups.push(Group { object: mark as u64, kind, items });
        }
    };
    let fills = |regions: &[Region2]| regions.iter().map(|r| Item::Fill { region: r.clone() }).collect::<Vec<_>>();
    let mut drawn = Aabb2::default();
    for region in section.parts.iter().flat_map(|p| &p.regions).chain(&section.weld) {
        drawn = drawn.union(&region.bounds());
    }
    let mut outline = Vec::new();
    // a part's edge on the window is where the picture ends, not the part: no line there
    let window: Aabb2 = section.window.into_iter().collect();
    let within = window.inflated(-1e-6);
    for (k, part) in section.parts.iter().enumerate() {
        draw(Mark::Parts, ObjectKind::View, fills(&part.regions));
        let angle = if k % 2 == 0 { FRAC_PI_4 } else { 3.0 * FRAC_PI_4 };
        let lines = lines_across(&part.regions, angle, SPACING[k % SPACING.len()], false).map_err(|e| bad(CMD, e))?;
        draw(Mark::Hatching, ObjectKind::View, lines.into_iter().map(|line| stroke(vec![line], false, THIN)).collect());
        let edges = part.regions.iter().flat_map(Region2::loops).flat_map(|ring| &ring.segs);
        outline.extend(edges.filter(|edge| within.contains(edge.mid())).map(|edge| stroke(vec![*edge], false, OUTLINE)));
    }
    outline.extend(section.weld.iter().flat_map(Region2::loops).map(|ring| stroke(ring.segs.clone(), true, OUTLINE)));
    let mut between = Vec::new();
    for pass in &section.passes {
        let layer = if pass.layer % 2 == 0 { Mark::LightLayers } else { Mark::DarkLayers };
        draw(layer, ObjectKind::WeldAnnotation, fills(&pass.regions));
        between.extend(pass.regions.iter().flat_map(Region2::loops).map(|ring| stroke(ring.segs.clone(), true, PASS_LINE)));
    }
    draw(Mark::Lines, ObjectKind::View, between);
    draw(Mark::Lines, ObjectKind::View, outline);

    // each number in its pass, else beside the drawing on the pass's side with a line to it
    let mut numbers = Vec::new();
    let mut beside: [Vec<(Vec2, usize)>; 2] = [Vec::new(), Vec::new()];
    let weld: Aabb2 = section.weld.iter().map(Region2Geom::bounds).fold(Aabb2::default(), |all, b| all.union(&b));
    for pass in &section.passes {
        let Some(region) = pass.regions.iter().max_by(|a, b| a.area().total_cmp(&b.area())) else { continue };
        let at = region.interior_point();
        let text = pass.number.to_string();
        let (_, label) = lettering.about(&text, Vec2::ZERO)?;
        match room(region, at, &label) {
            Some(place) => numbers.extend(lettering.about(&text, place)?.0.into_iter().map(Item::Text)),
            None => beside[usize::from(at.x > weld.center().x)].push((at, pass.number)),
        }
    }
    let mut leaders = Vec::new();
    let mut all = drawn;
    for (right, mut labels) in beside.into_iter().enumerate() {
        labels.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
        let x = if right == 1 { drawn.max.x + BORDER } else { drawn.min.x - BORDER };
        let mut free = f64::NEG_INFINITY;
        for (at, number) in labels {
            let y = at.y.max(free);
            free = y + LABEL_PITCH;
            let (runs, label) = lettering.about(&number.to_string(), Vec2::new(x, y))?;
            let end = Vec2::new(if right == 1 { label.min.x - 0.8 } else { label.max.x + 0.8 }, y);
            leaders.push(stroke(vec![Seg2::Line { a: at, b: end }], false, THIN));
            leaders.extend(solidcraft_kernel::hatch::dot_region(at, 0.8).map(|region| Item::Fill { region }));
            numbers.extend(runs.into_iter().map(Item::Text));
            all = all.union(&label);
        }
    }
    draw(Mark::Lines, ObjectKind::WeldAnnotation, leaders);
    let below = Vec2::new(all.center().x, all.min.y - BORDER - LETTERING);
    let (runs, label) = lettering.about(&caption(section), below)?;
    numbers.extend(runs.into_iter().map(Item::Text));
    all = all.union(&label);
    draw(Mark::Lettering, ObjectKind::WeldAnnotation, numbers);

    let page = all.inflated(BORDER);
    let onto = Rigid2::shifted(-page.min);
    for item in groups.iter_mut().flat_map(|g| &mut g.items) {
        match item {
            Item::Stroke { path, .. } => path.iter_mut().for_each(|seg| *seg = onto.seg(seg)),
            Item::Fill { region } => *region = onto.region(region),
            Item::Text(run) => run.origin = onto.point(run.origin),
            Item::Picture(_) => {}
        }
    }
    lettering.used.sort_by_key(|font| font.id);
    let scene = Scene { fonts: lettering.used, ..Scene::new(page.size(), groups) };
    let colours = [
        (Mark::Parts, PART),
        (Mark::Hatching, HATCH),
        (Mark::LightLayers, tint(colour, WHITE[0])),
        (Mark::DarkLayers, tint(colour, WHITE[1])),
        (Mark::Lines, INK),
        (Mark::Lettering, INK),
    ];
    Ok((scene, colours.map(|(mark, rgb)| (mark as u64, rgb)).into()))
}

/// The line under the picture: how thick the plates are, and how many layers and passes.
fn caption(section: &GrooveSection) -> String {
    let count = |n: usize, one: &str, more: &str| format!("{n} {}", if n == 1 { one } else { more });
    let thick = match section.thickness {
        [Some(a), Some(b)] if a == b => Some(format!("t = {a} mm")),
        [Some(a), Some(b)] => Some(format!("t = {a} / {b} mm")),
        _ => None,
    };
    let counts = [count(section.layout.len(), "layer", "layers"), count(section.passes.len(), "pass", "passes")];
    thick.into_iter().chain(counts).collect::<Vec<_>>().join(", ")
}

fn diagram(s: &mut Session, p: &Value) -> Result<Value> {
    let request: WeldPassDiagramParams = crate::schema::read(CMD, p)?;
    if request.path.as_ref().is_some_and(|path| !path.to_ascii_lowercase().ends_with(".svg")) {
        return Err(bad(CMD, "`path` must end in .svg"));
    }
    let weld = s.doc.welds.iter().find(|w| w.id == request.id).ok_or_else(|| bad(CMD, format!("`id`: no weld has the identity {}", request.id)))?;
    let refused = |why: &str| bad(CMD, format!("W{}: {why}", weld.number));
    if weld.suppressed {
        return Err(refused("the weld is suppressed"));
    }
    if s.converted_welds().contains(&weld.id) {
        return Err(refused("the weld was made bodies (weld.to_bodies): it is no weld with passes any more"));
    }
    let state = s.world_state()?;
    let bodies: Vec<&solidcraft_doc::ModelBody> = state.bodies.iter().collect();
    // the picks found again on the parts as they are now, on a copy
    let settings = follow_picks(&weld.settings, &bodies).map_err(|status| match status {
        WeldStatus::Lost(why) | WeldStatus::Failed(why) | WeldStatus::Suppressed(why) => refused(&why),
        WeldStatus::Ambiguous { why, .. } | WeldStatus::NoLongerFits { why, .. } => refused(&why),
        WeldStatus::Built => refused("the weld was not followed"),
    })?;
    let parts: Vec<(&str, &solidcraft_doc::kernel::Body)> = bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let section = groove_section(&settings, &parts, request.passes.as_deref()).map_err(|e| refused(&e.to_string()))?;
    let (scene, colours) = picture(&section, s.weld_colour(&weld.settings))?;
    let prepared = scene.prepare().map_err(|e| bad(CMD, e.to_string()))?;
    let (svg, _) = solidcraft_io::paper::paper_svg_coloured(&prepared, &colours).map_err(|e| EngineError::Other(e.to_string()))?;
    let mut reply = WeldPassDiagram {
        id: weld.id,
        number: format!("W{}", weld.number),
        layout_from: match section.layout_from {
            LayoutFrom::Given => WeldPassLayoutFrom::Given,
            LayoutFrom::Saved => WeldPassLayoutFrom::Saved,
            LayoutFrom::ByItself => WeldPassLayoutFrom::ByItself,
        },
        passes: section.passes.iter().map(|pass| WeldPassEntry { number: pass.number, layer: pass.layer + 1 }).collect(),
        thickness_mm: section.thickness,
        layout: section.layout,
        size_mm: [scene.size_mm.x, scene.size_mm.y],
        path: None,
        svg: None,
        param_warnings: Vec::new(),
    };
    match request.path {
        Some(path) => {
            // cancelled before the file is replaced: the one there stays (once it is written, the
            // reply says so whatever is cancelled after: `execute_spec_inner`)
            if solidcraft_doc::progress::cancelled() {
                return Err(EngineError::Cancelled(CMD.into()));
            }
            solidcraft_io::vfs::check(&path).map_err(|e| EngineError::Other(e.to_string()))?;
            solidcraft_io::write_atomic(std::path::Path::new(&path), &svg, false).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
            reply.path = Some(path);
        }
        None => reply.svg = Some(String::from_utf8(svg).map_err(|e| bad(CMD, e.to_string()))?),
    }
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

#[cfg(test)]
#[path = "weld_pass_diagram_tests.rs"]
mod tests;
