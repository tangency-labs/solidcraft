//! Copy and paste of sketch geometry (#1480). `sketch.copy` keeps the chosen curves and points
//! with the constraints and dimensions that lie wholly among them (a dimension keeps its
//! expression), plus `Equal` constraints referencing curves left behind in the same sketch;
//! `sketch.paste` adds an independent copy to the sketch being edited, at a point or offset from
//! the original, as one undo step, and selects it. Positional constraints that reach outside the
//! copied geometry (to the origin, to projected edges, to other curves) are left behind, as are
//! fixes, so the pasted geometry can be moved straight away. External `Equal` constraints are
//! dropped when pasting into another sketch or design, or if the referenced curve no longer
//! exists. An offset copied with all its sources is pasted as an offset of their copies, with its
//! own dimension (#31484); one copied in part is pasted as plain geometry.

use cad_geom::det::DetMath;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_doc::Document;
use solidcraft_doc::expr::without_formula_marker;
use solidcraft_geom::Aabb2;
use solidcraft_sketch::{Analysis, BiarcSpline, ConstraintKind, CopiedOffsets, CurveKind, LinkKind, LinkSource, Sketch};

use super::sketch::edit;
use super::sketch_store;
use super::{CommandSpec, in_sketch};
use crate::params::{bad, move2, string_list, vec2};
use crate::schema::sketch_clipboard::{Copied, CopyParams, CutParams, PasteParams, Pasted, ReplaceParams, Replaced};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Sel, Session};

const COPY_CONTRACT: TypedContract<CopyParams> = TypedContract::new();
const CUT_CONTRACT: TypedContract<CutParams> = TypedContract::new();
const PASTE_CONTRACT: TypedContract<PasteParams> = TypedContract::new();
const REPLACE_CONTRACT: TypedContract<ReplaceParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sketch.copy", "Copy Sketch Entities", crate::checked!("sketch.copy", copy)).icon("copy")
        .noundo()
        .enabled(in_sketch)
        .contract(&COPY_CONTRACT)
        .output(output_schema_for::<Copied>)
        .params(concat!("entities?: [curve or point ids] (default: the selected sketch geometry); the constraints and dimensions among them (and `Equal` constraints to other curves in the same sketch) come along", sketch_target_doc!())),
    CommandSpec::new("sketch.cut", "Cut Sketch Entities", crate::checked!("sketch.cut", cut)).icon("cut")
        .enabled(in_sketch)
        .contract(&CUT_CONTRACT)
        .output(output_schema_for::<Copied>)
        .params(concat!("entities?: [curve or point ids] (default: the selected sketch geometry): copies them as sketch.copy does, then deletes them (one undo step)", sketch_target_doc!())),
    CommandSpec::new("sketch.paste", "Paste Sketch Entities", crate::checked!("sketch.paste", paste))
        .icon("paste")
        .enabled(in_sketch)
        .contract(&PASTE_CONTRACT)
        .output(output_schema_for::<Pasted>)
        .params(concat!(
        "at?: [x, y] (sketch point the copy's centre goes to) | translate?: [x, y]; without either, offset from the original in its own sketch and at the same coordinates in another",
        sketch_target_doc!(),
    )),
    CommandSpec::new("sketch.replace", "Replace Sketch", crate::checked!("sketch.replace", replace))
        .icon("sketch")
        .contract(&REPLACE_CONTRACT)
        .output(output_schema_for::<Replaced>)
        .params(
        "sketch?: the sketch to replace (default: the active sketch); from: the sketch whose contents take its place (id or name); file?: a design file `from` is in (default: this design); keep_ids?: true gives the new curves and points `from`'s ids (default false: new ids, so a feature that names an old curve or point, such as an extrude side face `<Extrude>:side:l6`, must be reselected). The sketch keeps its plane, place in the timeline and the features built on it; its curves, points, constraints, dimensions and texts become a copy of `from`'s, at the same sketch coordinates (one undo step). `ids` maps each of `from`'s curve and point ids to the id it has now",
    ),
];

/// A curve of the clipboard; its points are indices into [`SketchClip::points`].
#[derive(Clone, Debug)]
pub struct ClipCurve {
    /// The curve's id in the sketch it was copied from.
    pub id: String,
    pub kind: CurveKind,
    pub construction: bool,
    pub centerline: bool,
    pub reversed: bool,
    pub infinite: bool,
    pub spline_handle_of: Option<String>,
    pub spline_control_polygon_of: Option<String>,
}

/// A constraint or dimension of the clipboard, over clipboard points and curves. A dimension
/// keeps the expression and unit of its parameter.
#[derive(Clone, Debug)]
pub struct ClipConstraint {
    pub kind: ConstraintKind,
    pub param: Option<(String, String)>,
    /// A marked taper's self-contained angle expression, for pasting without the source design's parameters.
    pub diametral_taper: Option<String>,
    /// The original constraint of an angle linked to a name in this design.
    pub named_angle: Option<String>,
    pub driven: bool,
    pub text: Option<Vec2>,
    /// Its tolerance, role and count (RFC 0025), pasted with it.
    pub tolerance: Option<solidcraft_sketch::DimensionTolerance>,
    pub role: solidcraft_sketch::DimensionRole,
    pub count: Option<u32>,
}

/// An editable spline and the clipboard indices of its original point and curve IDs.
#[derive(Clone, Debug)]
struct ClipBiarc {
    spline: BiarcSpline,
    points: BTreeMap<String, usize>,
    curves: BTreeMap<String, usize>,
    fixed: BTreeSet<usize>,
}

/// An `Equal` constraint between a clipboard curve and an uncopied curve left behind in
/// [`SketchClip::source_sketch`]. Re-attached on paste back into that sketch while the external
/// curve still exists by id; dropped on paste into another sketch or design.
#[derive(Clone, Debug)]
pub struct ClipExternalEqual {
    /// Index into [`SketchClip::curves`] for the copied curve.
    pub copied: usize,
    /// Id of the uncopied curve in [`SketchClip::source_sketch`].
    pub external_id: String,
    /// `true` when the external curve was `a` in `Equal { a, b }`, `false` when it was `b`.
    pub external_first: bool,
}

/// A group whose members were all copied: a paste makes a new group of their copies.
#[derive(Clone, Debug)]
pub struct ClipGroup {
    /// Its non-text members, as indices into [`SketchClip::curves`].
    pub curves: Vec<usize>,
    /// Its text members, as indices into [`SketchClip::texts`].
    pub texts: Vec<usize>,
    /// Its axis, when that was copied too.
    pub axis: Option<usize>,
    /// Its axis origin and angle when the axis curve itself was not copied.
    pub pose: Option<(Vec2, f64)>,
    pub scale: solidcraft_sketch::GroupScale,
    pub name: Option<String>,
    /// The constraints it holds, as indices into [`SketchClip::constraints`].
    pub held: Vec<usize>,
    /// Whether it shows the constraints it holds while closed.
    pub show_held: bool,
}

/// Sketch geometry copied with `sketch.copy`, in the sketch coordinates it was copied from.
#[derive(Clone, Debug, Default)]
pub struct SketchClip {
    /// The sketch it was copied from (`u64::MAX` after `sketch.cut` or for another design, so a
    /// paste does not offset from the original).
    pub sketch: u64,
    /// Original sketch feature id for re-attaching [`Self::external_equals`] (`None` for
    /// whole-sketch copies or copies from another design).
    pub source_sketch: Option<u64>,
    pub points: Vec<Vec2>,
    /// Each of [`Self::points`]' id in the sketch it was copied from.
    pub point_ids: Vec<String>,
    pub curves: Vec<ClipCurve>,
    pub constraints: Vec<ClipConstraint>,
    biarcs: Vec<ClipBiarc>,
    pub external_equals: Vec<ClipExternalEqual>,
    /// The offsets copied with all their sources, over the copied curves' ids in their sketch.
    pub offsets: CopiedOffsets,
    /// Text sources (their outlines are made again on paste). A path, when kept, is the index of
    /// a clipboard curve.
    pub texts: Vec<(LinkSource, Option<usize>)>,
    /// Construction flags in each text source's outline order.
    pub text_construction: Vec<Vec<bool>>,
    /// The groups copied whole.
    pub groups: Vec<ClipGroup>,
    /// Lone points (not used by a copied curve), as indices into `points`.
    pub lone: Vec<usize>,
    /// Centre of the copied geometry's bounding box: what `at` places.
    pub center: Vec2,
    /// Size of the bounding box (the larger side), for the paste offset.
    pub extent: f64,
    /// Pastes made without a position since the copy (each lands one offset further on).
    pub pastes: u32,
    /// The clipboard point that stands for the sketch origin (in a whole-sketch copy): a paste
    /// ties it to the origin of the sketch it goes to rather than adding a point.
    pub origin: Option<usize>,
}

/// The id of a sketch's origin point.
const ORIGIN: &str = "origin";

impl SketchClip {
    /// A shared angle can become a taper (or the reverse) between Copy and Paste.
    /// Follow the source dimension only while it still uses the copied name.
    fn changed_tapers(&self, doc: &Document) -> BTreeMap<&str, bool> {
        let mut changed = BTreeMap::new();
        let Some(source) = self.source_sketch.and_then(|id| sketch_store::read(doc, id).ok()) else { return changed };
        let named: BTreeMap<_, _> = self.constraints.iter().filter_map(|c| Some((c.named_angle.as_deref()?, c))).collect();
        if named.is_empty() {
            return changed;
        }
        for c in &source.constraints {
            let Some((&id, copied)) = named.get_key_value(c.id.as_str()) else { continue };
            let taper = source.diametral_tapers.contains(id);
            if taper != copied.diametral_taper.is_some()
                && let Some((expr, _)) = &copied.param
                && let Some(current) = c.param.as_deref().and_then(|name| doc.param(name))
                && without_formula_marker(&current.expr).trim() == without_formula_marker(expr).trim()
            {
                changed.insert(id, taper);
            }
        }
        changed
    }

    /// This clipboard as another design pastes it (#9258): at the same sketch coordinates (its
    /// sketch ids mean nothing there), and with nothing that names the copied design's
    /// parameters. A dimension whose expression names a parameter keeps its value, in its unit
    /// (another design's parameter of the same name would be another thing); a text keeps its
    /// words, height and angle as numbers.
    pub fn for_another_design(&self) -> SketchClip {
        let mut clip = self.clone();
        clip.sketch = u64::MAX;
        clip.source_sketch = None;
        clip.external_equals.clear();
        clip.pastes = 0;
        for c in &mut clip.constraints {
            let Some((expr, unit)) = c.param.as_mut() else { continue };
            if let Some(taper) = &c.diametral_taper {
                expr.clone_from(taper);
                continue;
            }
            if solidcraft_doc::expr::references(expr).is_empty() {
                continue;
            }
            let v = c.kind.value().unwrap_or_default();
            if solidcraft_doc::expr::unit_info(unit).is_none() {
                *unit = if c.kind.is_angle() { "rad" } else { "mm" }.into();
            }
            let value = if c.kind.is_angle() { solidcraft_doc::expr::Value::angle(v) } else { solidcraft_doc::expr::Value::length(v) };
            let shown = solidcraft_doc::expr::value_in_unit(value, unit);
            *expr = format!("{}", if shown.is_finite() { shown } else { 0.0 });
        }
        for (src, _) in &mut clip.texts {
            if let LinkSource::Text { exprs, .. } = src {
                **exprs = Default::default();
            }
        }
        clip
    }
}

/// Curve and point ids named by `entities`, or the selected sketch geometry.
fn chosen(s: &Session, p: &Value, cmd: &str) -> Result<Vec<String>> {
    if p.get("entities").is_some() {
        return string_list(cmd, p, "entities");
    }
    Ok(s.selection
        .iter()
        .filter_map(|sel| match sel {
            Sel::SketchCurve { id, .. } | Sel::SketchPoint { id } => Some(id.clone()),
            _ => None,
        })
        .collect())
}

fn text_of(sk: &Sketch, ci: usize) -> Option<&str> {
    let link = sk.curves.get(ci)?.link.as_deref()?;
    sk.link(link).filter(|l| l.kind == LinkKind::Text).map(|l| l.id.as_str())
}

fn copy(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.copy";
    let id = sketch_store::target(s, p, cmd)?;
    let ids = chosen(s, p, cmd)?;
    if ids.is_empty() {
        return Err(bad(cmd, "select the sketch curves or points to copy"));
    }
    let sk = shown(s, id)?;
    let source = rebuilt_projection(s, id, &sk, &ids).unwrap_or(&sk);
    let (clip, out) = clip_of(&s.doc, source, id, &ids, false, cmd)?;
    s.sketch_clipboard = Some(clip);
    reply(cmd, out)
}

/// A projection rebuilt during evaluation may show new points and curves before any edit
/// writes them to the sketch. If the selection needs one, copy the whole selection from that
/// evaluation so the curves and their point indices all refer to the same sketch.
fn rebuilt_projection<'a>(s: &'a Session, id: u64, sk: &Sketch, ids: &[String]) -> Option<&'a Sketch> {
    if !sk.links.iter().any(|link| link.kind == LinkKind::Project) {
        return None;
    }
    let result = s.model.result(id).filter(|r| !r.stale && !r.skipped && r.error.is_none())?;
    let live = &result.state.sketch(id)?.sketch;
    let needs_live = ids.iter().any(|name| {
        if sk.curve_index(name).is_some() || sk.resolve_point(name).is_some() {
            return false;
        }
        let link = live
            .curve_index(name)
            .and_then(|i| live.curves.get(i))
            .and_then(|c| c.link.as_deref())
            .or_else(|| live.point_by_ref(name).and_then(|p| p.link.as_deref()));
        link.and_then(|key| sk.link(key)).is_some_and(|link| link.kind == LinkKind::Project)
    });
    needs_live.then_some(live)
}

/// Sketch `id` with the curves it shows. A changed distance can give a rounded outline's offset
/// corner arcs or take them away, and the stored sketch keeps the curves it had until the next
/// sketch edit.
fn shown(s: &Session, id: u64) -> Result<Cow<'_, Sketch>> {
    let stored = sketch_store::read(&s.doc, id)?;
    if stored.offsets.iter().all(|o| o.topology.is_none()) {
        return Ok(Cow::Borrowed(stored));
    }
    let live_driven = (!s.model.results.is_empty()).then(|| s.model.state().driven_params());
    let (vals, _) = s.doc.param_values_with(live_driven.as_ref());
    let mut sk = stored.clone();
    let solved = s
        .doc
        .solve_sketch_with_analysis(&vals, &mut sk, &stored.driving_values(), None, Analysis::StatusOnly)
        .is_ok_and(|report| report.keeps_orientation());
    let same_curves = sk.curves.iter().map(|c| &c.id).eq(stored.curves.iter().map(|c| &c.id));
    Ok(if solved && !same_curves { Cow::Owned(sk) } else { Cow::Borrowed(stored) })
}

fn external_equal(cmap: &BTreeMap<usize, usize>, sk: &Sketch, a: usize, b: usize) -> Option<ClipExternalEqual> {
    let (copied, ext_idx, external_first) = match (cmap.get(&a).copied(), cmap.get(&b).copied()) {
        (Some(copied), None) => (copied, b, false),
        (None, Some(copied)) => (copied, a, true),
        _ => return None,
    };
    let external_id = sk.curves.get(ext_idx)?.id.clone();
    Some(ClipExternalEqual { copied, external_id, external_first })
}

/// The clipboard copy of the entities `ids` of sketch `id` (`sk`, in `doc`), and what it holds.
/// `whole` is a copy of the whole sketch for [`replace`]: its fixes come along, its constraints to
/// the origin stay tied to the origin of the sketch it goes to, and an empty sketch is a copy too.
fn clip_of(doc: &Document, sk: &Sketch, id: u64, ids: &[String], whole: bool, cmd: &str) -> Result<(SketchClip, Copied)> {
    let (mut cs, mut ps, mut texts): (Vec<usize>, Vec<usize>, Vec<String>) = (Vec::new(), Vec::new(), Vec::new());
    for e in ids {
        if let Some(c) = sk.curve_index(e) {
            match text_of(sk, c) {
                Some(t) if !texts.iter().any(|x| x == t) => texts.push(t.to_string()),
                Some(_) => {}
                None if !cs.contains(&c) => cs.push(c),
                None => {}
            }
        } else if let Some(q) = sk.resolve_point(e) {
            match sk.points.get(q).and_then(|x| x.link.as_deref()).and_then(|l| sk.link(l)).filter(|l| l.kind == LinkKind::Text) {
                Some(l) if !texts.contains(&l.id) => texts.push(l.id.clone()),
                Some(_) => {}
                None if !ps.contains(&q) => ps.push(q),
                None => {}
            }
        } else if sk.biarc_spline(e).is_none() {
            return Err(bad(cmd, format!("unknown sketch entity `{e}`")));
        }
    }
    let chosen: BTreeSet<_> = ids.iter().map(String::as_str).collect();
    let biarcs: Vec<_> =
        sk.biarc_splines.iter().filter(|spline| chosen.contains(spline.id.as_str()) || spline.all_curves().any(|id| chosen.contains(id))).collect();
    let mut seen: BTreeSet<_> = cs.iter().copied().collect();
    for spline in &biarcs {
        for member in spline.all_curves() {
            let ci = sk.curve_index(member).ok_or_else(|| bad(cmd, "missing biarc curve"))?;
            if seen.insert(ci) {
                cs.push(ci);
            }
        }
    }
    // A spline and its guides are one editable entity. A guide copied alone is
    // ordinary construction geometry; a copied spline brings every guide.
    let parents: BTreeSet<String> =
        cs.iter().filter_map(|i| sk.curves.get(*i)).filter(|c| matches!(c.kind, CurveKind::Spline { .. })).map(|c| c.id.clone()).collect();
    for (i, c) in sk.curves.iter().enumerate() {
        if c.spline_guide_owner().is_some_and(|owner| parents.contains(owner)) && !cs.contains(&i) {
            cs.push(i);
        }
    }
    let mut clip = SketchClip { sketch: id, source_sketch: (!whole).then_some(id), ..Default::default() };
    // Points: those of the copied curves, then the lone ones, each once.
    let mut pmap: BTreeMap<usize, usize> = BTreeMap::new();
    if whole && let Some(o) = sk.points.iter().position(|q| q.id == ORIGIN) {
        clip.points.push(Vec2::ZERO);
        clip.point_ids.push(ORIGIN.to_string());
        clip.origin = Some(0);
        pmap.insert(o, 0);
    }
    let take = |q: usize, clip: &mut SketchClip, pmap: &mut BTreeMap<usize, usize>| -> usize {
        *pmap.entry(q).or_insert_with(|| {
            clip.points.push(sk.point(q).unwrap_or_default());
            clip.point_ids.push(sk.points.get(q).map(|x| x.id.clone()).unwrap_or_default());
            clip.points.len() - 1
        })
    };
    let mut cmap: BTreeMap<usize, usize> = BTreeMap::new();
    for &c in &cs {
        let Some(cu) = sk.curves.get(c) else { continue };
        let mut kind = cu.kind.clone();
        let used: Vec<(usize, usize)> = kind.point_ids().into_iter().map(|q| (q, take(q, &mut clip, &mut pmap))).collect();
        kind.map_points(&|q| used.iter().find(|(o, _)| *o == q).map_or(q, |(_, n)| *n));
        cmap.insert(c, clip.curves.len());
        // Projected geometry comes in as ordinary geometry.
        clip.curves.push(ClipCurve {
            id: cu.id.clone(),
            kind,
            construction: cu.construction,
            centerline: cu.centerline,
            reversed: cu.reversed,
            infinite: cu.infinite,
            spline_handle_of: cu.spline_handle_of.clone().filter(|owner| parents.contains(owner)),
            spline_control_polygon_of: cu.spline_control_polygon_of.clone().filter(|owner| parents.contains(owner)),
        });
    }
    if !biarcs.is_empty() {
        let dependent = sk.biarc_dependent_points();
        for spline in biarcs {
            let mut points = BTreeMap::new();
            let mut fixed = BTreeSet::new();
            let mut add_point = |id: &str, legacy_node: bool| -> Result<()> {
                let index = sk.point_index(id).ok_or_else(|| bad(cmd, "missing biarc point"))?;
                let copied = take(index, &mut clip, &mut pmap);
                points.insert(id.to_string(), copied);
                if legacy_node || dependent.get(index).copied().unwrap_or(false) {
                    fixed.insert(copied);
                }
                Ok(())
            };
            for node in &spline.nodes {
                add_point(&node.point, node.handle.is_none())?;
                if let Some(handle) = &node.handle {
                    add_point(&handle.point, false)?;
                }
            }
            // A straight piece does not use its reserved center until it becomes an arc.
            for center in spline.reserved_centers() {
                add_point(center, false)?;
            }
            let mut curves = BTreeMap::new();
            for member in spline.all_curves() {
                let index = sk.curve_index(member).ok_or_else(|| bad(cmd, "missing biarc curve"))?;
                let curve = sk.curves.get(index).ok_or_else(|| bad(cmd, "missing biarc curve"))?;
                let copied = *cmap.get(&index).ok_or_else(|| bad(cmd, "missing copied biarc curve"))?;
                curves.insert(member.to_string(), copied);
                for point in curve.kind.point_ids() {
                    if dependent.get(point).copied().unwrap_or(false) {
                        fixed.insert(*pmap.get(&point).ok_or_else(|| bad(cmd, "missing copied biarc point"))?);
                    }
                }
            }
            clip.biarcs.push(ClipBiarc { spline: spline.clone(), points, curves, fixed });
        }
    }
    for &q in &ps {
        let known = pmap.contains_key(&q);
        let n = take(q, &mut clip, &mut pmap);
        if !known {
            clip.lone.push(n);
        }
    }
    // Replace takes an offset as the geometry it made.
    if !whole {
        let copied: BTreeSet<&str> = clip.curves.iter().map(|c| c.id.as_str()).collect();
        clip.offsets = sk.offsets_among(&copied);
    }
    // A group copied whole is copied as a group; one copied in part comes as plain geometry.
    let mut whole_groups = Vec::new();
    for b in &sk.groups {
        let mut group_curves = Vec::new();
        let mut group_texts = Vec::new();
        let mut complete = !b.curves.is_empty();
        for c in &b.curves {
            let Some(i) = sk.curve_index(c) else {
                complete = false;
                break;
            };
            if let Some(t) = text_of(sk, i) {
                if let Some(ti) = texts.iter().position(|x| x == t) {
                    if !group_texts.contains(&ti) {
                        group_texts.push(ti);
                    }
                } else {
                    complete = false;
                    break;
                }
            } else if let Some(&ci) = cmap.get(&i) {
                group_curves.push(ci);
            } else {
                complete = false;
                break;
            }
        }
        if complete && (!group_curves.is_empty() || !group_texts.is_empty()) {
            let axis = sk.curve_index(&b.axis).and_then(|i| cmap.get(&i).copied());
            let pose = axis.is_none().then(|| sk.group_axis_pose(&b.axis)).flatten();
            whole_groups.push((
                b,
                ClipGroup {
                    curves: group_curves,
                    texts: group_texts,
                    axis,
                    pose,
                    scale: b.scale,
                    name: b.name.clone(),
                    held: Vec::new(),
                    show_held: b.show_held,
                },
            ));
        }
    }
    // What each group copied whole holds, an open group's as it will when it closes.
    let holds: BTreeMap<&str, Vec<String>> = whole_groups.iter().map(|(b, _)| (b.id.as_str(), sk.would_hold(b))).collect();
    // Where each copied constraint went in the clipboard, by its id.
    let mut copied: BTreeMap<&str, usize> = BTreeMap::new();
    for c in &sk.constraints {
        // Pattern relations stay with the original, and so do the dimension of an offset that
        // isn't copied and the fixes of a part copy.
        let stays = match &c.kind {
            ConstraintKind::PatternPoint { .. } | ConstraintKind::PatternRadius { .. } | ConstraintKind::PatternSpacing { .. } => true,
            ConstraintKind::OffsetDistance { output, .. } => !clip.offsets.owns_output(output),
            ConstraintKind::Fix { .. } => !whole,
            _ => false,
        };
        if stays {
            continue;
        }
        // A held constraint comes as it would drive once released; one of a group copied in part
        // comes only where it holds, as Ungroup keeps it.
        let mut kind = match sk.held_kind_now(&c.id) {
            Some(kind) => {
                let in_whole = whole_groups.iter().any(|(b, _)| holds.get(b.id.as_str()).is_some_and(|h| h.contains(&c.id)));
                if !in_whole && solidcraft_sketch::kind_residual(sk, &kind) > solidcraft_sketch::CONSISTENT {
                    continue;
                }
                kind
            }
            None => c.kind.clone(),
        };
        if !kind.remap(&|q| pmap.get(&q).copied(), &|k| cmap.get(&k).copied()) {
            // Text is regenerated on paste, so its outline IDs have no clipboard mapping.
            // In particular, Cut must fail before deleting a group that would lose a dimension.
            if !texts.is_empty() && holds.values().any(|held| held.contains(&c.id)) {
                let (points, curves) = c.kind.indices();
                if points.iter().any(|&i| sk.points.get(i).and_then(|p| p.link.as_ref()).is_some_and(|id| texts.contains(id)))
                    || curves.iter().any(|&i| sk.is_text_curve(i))
                {
                    return Err(bad(cmd, format!("cannot copy a group holding constraint `{}` on a text outline", c.id)));
                }
            }
            if !whole
                && let ConstraintKind::Equal { a, b } = c.kind
                && let Some(eq) = external_equal(&cmap, sk, a, b)
            {
                clip.external_equals.push(eq);
            }
            continue;
        }
        let param = c.param.as_ref().map(|name| match doc.param(name) {
            Some(x) => (x.expr.clone(), x.unit.clone()),
            None => (format!("{}", kind.value().unwrap_or_default()), if kind.is_angle() { "rad".into() } else { "mm".into() }),
        });
        let diametral_taper = param.as_ref().filter(|_| sk.diametral_tapers.contains(&c.id)).and_then(|(text, _)| {
            let source = without_formula_marker(text).trim();
            let expression = doc.param(source).map_or(source, |p| p.expr.as_str());
            solidcraft_doc::expr::diametral_taper_ratio(expression).map(|_| expression.to_owned())
        });
        let named_angle = if matches!(kind, ConstraintKind::Angle { .. }) && !c.driven && !whole {
            param.as_ref().filter(|(text, _)| doc.param(without_formula_marker(text).trim()).is_some()).map(|_| c.id.clone())
        } else {
            None
        };
        copied.insert(c.id.as_str(), clip.constraints.len());
        clip.constraints.push(ClipConstraint {
            kind,
            param,
            diametral_taper,
            named_angle,
            driven: c.driven,
            text: c.text,
            tolerance: c.tolerance.clone(),
            role: c.role,
            count: c.count,
        });
    }
    for (b, mut group) in whole_groups {
        group.held = holds.get(b.id.as_str()).into_iter().flatten().filter_map(|h| copied.get(h.as_str()).copied()).collect();
        clip.groups.push(group);
    }
    for t in &texts {
        let Some(mut src) = sk.link(t).map(|l| l.source.clone()) else { continue };
        let LinkSource::Text { style, .. } = &mut src else { continue };
        // A text on a path copied with its path follows the copy; otherwise it is set straight.
        let path = style.path.as_deref().and_then(|pid| sk.curve_index(pid)).and_then(|pc| cmap.get(&pc).copied());
        if path.is_none() {
            style.path = None;
        }
        clip.text_construction.push(sk.link_curves(t).into_iter().filter_map(|i| sk.curves.get(i).map(|c| c.construction)).collect());
        clip.texts.push((src, path));
    }
    // Bounds of everything copied, as drawn.
    let mut bounds = Aabb2::EMPTY;
    let mut add = |q: Vec2| bounds.add(q);
    let mut drawn: Vec<usize> = cs.clone();
    for t in &texts {
        drawn.extend(sk.link_curves(t));
    }
    for c in drawn {
        sk.polyline(c).into_iter().for_each(&mut add);
    }
    for &n in &clip.lone {
        if let Some(q) = clip.points.get(n) {
            add(*q);
        }
    }
    if !bounds.is_empty() {
        clip.center = bounds.center();
        let size = bounds.size();
        clip.extent = size.x.max(size.y);
    } else if !whole {
        return Err(bad(cmd, "nothing to copy"));
    }
    let out = Copied {
        curves: clip.curves.len() + texts.iter().map(|t| sk.link_curves(t).len()).sum::<usize>(),
        points: clip.lone.len(),
        texts: texts.len(),
        constraints: clip.constraints.len() + clip.external_equals.len(),
        center: [clip.center.x, clip.center.y],
        param_warnings: Vec::new(),
    };
    Ok((clip, out))
}

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn cut(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.cut";
    if !(p.is_object() || p.is_null()) {
        return Err(bad(cmd, "params must be an object"));
    }
    let entities = chosen(s, p, cmd)?;
    // Said by Cut's own name: its scissors are taken for Trim's (#38965), and the copy this is
    // built on would answer as `sketch.copy`.
    if entities.is_empty() {
        return Err(crate::EngineError::Other("Cut: select sketch curves or points first. To shorten a curve at a crossing, use Trim".into()));
    }
    let target = sketch_store::target(s, p, cmd)?;
    let shown = shown(s, target)?;
    let sk = rebuilt_projection(s, target, &shown, &entities).unwrap_or(&shown);
    let mut copied = entities.clone();
    if !sk.biarc_splines.is_empty() {
        // Deleting a point that belongs to a spline also deletes the spline.
        let points: BTreeSet<_> = entities.iter().filter_map(|id| sk.resolve_point(id)).collect();
        if !points.is_empty() {
            let removed: BTreeSet<_> =
                sk.curves.iter().filter(|curve| curve.kind.point_ids().iter().any(|p| points.contains(p))).map(|curve| curve.id.as_str()).collect();
            for spline in &sk.biarc_splines {
                if spline.all_curves().any(|id| removed.contains(id))
                    || spline.reserved_centers().filter_map(|id| sk.point_index(id)).any(|index| points.contains(&index))
                {
                    copied.push(spline.id.clone());
                }
            }
        }
    }
    let (mut clip, out) = clip_of(&s.doc, sk, target, &copied, false, cmd)?;
    let out = reply(cmd, out)?;
    // The entities are of the sketch as shown, so delete them from that one.
    if let Cow::Owned(sk) = shown {
        sketch_store::write(s.doc_mut(), target, sk)?;
    }
    let delete = super::find_command("sketch.delete").ok_or_else(|| bad("sketch.cut", "sketch.delete is missing"))?;
    delete.run_nested(s, &json!({ "entities": entities, "sketch": target }))?;
    s.clear_selection();
    // The cut geometry is gone: a paste back into this sketch goes where it was, not offset.
    clip.sketch = u64::MAX;
    s.sketch_clipboard = Some(clip);
    Ok(out)
}

/// The step a paste without a position moves by: a tenth of the copy's size, rounded up to 1, 2
/// or 5 times a power of ten (at least 1 mm).
fn paste_step(extent: f64) -> f64 {
    let want = (extent * 0.1).max(1.0);
    let mag = 10f64.det_powf(want.det_log10().floor());
    [1.0, 2.0, 5.0, 10.0].iter().map(|k| k * mag).find(|x| *x >= want - 1e-9).unwrap_or(want)
}

fn paste(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.paste";
    // `p["sketch"] = …` below panics on anything but an object.
    if !(p.is_object() || p.is_null()) {
        return Err(bad(cmd, "params must be an object"));
    }
    let Some(clip) = s.sketch_clipboard.clone() else { return Err(bad(cmd, "nothing copied (sketch.copy first)")) };
    let target = sketch_store::target(s, p, cmd)?;
    let positioned = p.get("at").is_some() || p.get("translate").is_some();
    let t = if let Some(v) = p.get("at") {
        vec2(v).ok_or_else(|| bad(cmd, "`at` must be [x, y]"))? - clip.center
    } else if let Some(v) = p.get("translate") {
        move2(v).ok_or_else(|| bad(cmd, "`translate` must be [x, y]"))?
    } else if target == clip.sketch {
        let d = paste_step(clip.extent) * f64::from(clip.pastes.saturating_add(1));
        Vec2::new(d, -d)
    } else {
        Vec2::ZERO
    };
    if !(t.x.is_finite() && t.y.is_finite()) {
        return Err(bad(cmd, "the paste position must be finite"));
    }
    let mut p = p.clone();
    p["sketch"] = json!(target);
    let same_sketch = clip.source_sketch == Some(target);
    let ((curves, lone, constraints, _), info) = edit(s, &p, cmd, false, |sk, doc| paste_clip(sk, doc, &clip, t, same_sketch, false))?;
    if !positioned
        && target == clip.sketch
        && let Some(c) = s.sketch_clipboard.as_mut()
    {
        c.pastes = c.pastes.saturating_add(1);
    }
    // The pasted geometry is selected, ready to move.
    if s.active_sketch == Some(target) {
        s.selection = curves
            .iter()
            .map(|id| Sel::SketchCurve { id: id.clone(), sketch: None })
            .chain(lone.iter().map(|id| Sel::SketchPoint { id: id.clone() }))
            .collect();
    }
    reply(cmd, Pasted { curves, points: lone, constraints, translate: [t.x, t.y], sketch: info, param_warnings: Vec::new() })
}

/// The feature id of the sketch `key` (an id or a name, as [`sketch_store::target`] reads them)
/// in `doc`. A name is found as [`super::features::find_sketch`] finds one: `component`'s own sketch
/// first, and a name several sketches share is refused with their ids.
fn sketch_in(doc: &Document, key: &Value, component: Option<u64>, cmd: &str) -> Result<u64> {
    let is_sketch = |f: &solidcraft_doc::Feature| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. });
    let (name, found) = match key {
        Value::Number(n) => {
            let id = n.as_u64().ok_or_else(|| bad(cmd, "`from` must be a sketch id or name"))?;
            (id.to_string(), doc.feature(id))
        }
        Value::String(x) => {
            let by_id = x.parse::<u64>().ok().and_then(|id| doc.feature(id)).filter(|f| is_sketch(f));
            let named = || {
                doc.find_one_feature_in(x, component, is_sketch).map_err(|ids| {
                    let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
                    bad(cmd, format!("several sketches are called `{x}` (ids {ids}): give the sketch's id"))
                })
            };
            let found = match by_id {
                Some(f) => Some(f),
                None => named()?,
            };
            (x.clone(), found.or_else(|| doc.find_feature(x)))
        }
        _ => return Err(bad(cmd, "`from` must be a sketch id or name")),
    };
    let f = found.ok_or_else(|| bad(cmd, format!("no sketch `{name}`")))?;
    if !matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. }) {
        return Err(bad(cmd, format!("`{name}` is not a sketch")));
    }
    Ok(f.id)
}

/// A copy of every curve, point, constraint, dimension and text of sketch `id` in `doc`.
fn whole_clip(doc: &Document, id: u64, cmd: &str) -> Result<SketchClip> {
    let sk = sketch_store::read(doc, id)?;
    let ids: Vec<String> = sk.curves.iter().map(|c| c.id.clone()).chain(sk.points.iter().filter(|q| q.id != ORIGIN).map(|q| q.id.clone())).collect();
    Ok(clip_of(doc, sk, id, &ids, true, cmd)?.0)
}

/// `sketch.replace` (#11125): the sketch keeps its feature (plane, place in the timeline, name,
/// display options and what is built on it) and takes a copy of another sketch's contents, as a
/// whole-sketch copy and paste would. Projected geometry comes as ordinary geometry; patterns,
/// offsets and formula curves come as the geometry they made. The dimension parameters the old
/// contents had, when nothing else uses them, go with them. The new contents get new ids, unless
/// `keep_ids` asks for the source's curve and point ids (#21550).
fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.replace";
    if !(p.is_object() || p.is_null()) {
        return Err(bad(cmd, "params must be an object"));
    }
    let target = sketch_store::target(s, p, cmd)?;
    let from = p.get("from").filter(|v| !v.is_null()).ok_or_else(|| bad(cmd, "`from`: the sketch to take the contents of"))?;
    let file = match p.get("file").filter(|v| !v.is_null()) {
        None => None,
        Some(Value::String(f)) if !f.trim().is_empty() => Some(f.clone()),
        Some(_) => return Err(bad(cmd, "`file` must be the path of a design file")),
    };
    let keep_ids = match p.get("keep_ids").filter(|v| !v.is_null()) {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`keep_ids` must be true or false")),
    };
    let clip = match &file {
        Some(path) => {
            let (other, _) =
                solidcraft_io::read_design_file(path, None::<fn(solidcraft_io::DesignPreview)>).map_err(|e| bad(cmd, format!("{path}: {e}")))?;
            let source = sketch_in(&other, from, Some(0), cmd)?;
            whole_clip(&other, source, cmd)?.for_another_design()
        }
        None => {
            let source = sketch_in(&s.doc, from, Some(s.active_component), cmd)?;
            if source == target {
                return Err(bad(cmd, "a sketch can't be replaced by itself"));
            }
            whole_clip(&s.doc, source, cmd)?
        }
    };
    let ((curves, points, constraints, ids), info) = edit(s, &json!({ "sketch": target }), cmd, false, |sk, doc| {
        let old: Vec<String> = sk.constraints.iter().filter_map(|c| c.param.clone()).collect();
        // Emptied, but its id counters kept: the new contents' ids carry on from the old ones, so
        // a reference to an old curve or point (a sweep path, a profile picked by its curves)
        // finds nothing and says so, rather than taking a new, unrelated curve that happens to get
        // the same id.
        let mut fresh = sk.clone();
        fresh.points.retain(|q| q.id == ORIGIN);
        fresh.curves.clear();
        fresh.constraints.clear();
        fresh.diametral_tapers.clear();
        fresh.patterns.clear();
        fresh.groups.clear();
        fresh.links.clear();
        fresh.offsets.clear();
        fresh.freeform_offsets.clear();
        fresh.wires.clear();
        fresh.equations.clear();
        fresh.biarc_splines.clear();
        // The old contents' own dimension parameters go with them; one something else uses stays.
        sketch_store::write(doc, target, fresh.clone())?;
        for name in &old {
            if doc.param(name).is_some_and(|x| x.model) {
                let _ = doc.remove_param(name);
            }
        }
        *sk = fresh;
        // With `keep_ids` the new contents take the source's curve and point ids instead (#21550):
        // the caller asked for a reference to `l1` to find the new `l1`.
        paste_clip(sk, doc, &clip, Vec2::ZERO, false, keep_ids)
    })?;
    if s.active_sketch == Some(target) {
        s.clear_selection();
    }
    let source = match from {
        Value::String(x) => x.clone(),
        other => other.to_string(),
    };
    reply(cmd, Replaced { sketch_id: target, from: source, file, curves, points, constraints, ids, sketch: info, param_warnings: Vec::new() })
}

/// The ids of what a paste added: curves (those of texts included), lone points, constraints,
/// and each copied curve's and point's id in its source sketch with the id its copy got.
type PastedIds = (Vec<String>, Vec<String>, Vec<String>, BTreeMap<String, String>);

impl ClipBiarc {
    fn paste(&self, sk: &mut Sketch, points: &[usize], curves: &[usize]) -> Result<()> {
        let missing = || solidcraft_sketch::SketchError::Invalid("missing pasted biarc entity".into());
        for index in &self.fixed {
            let point = points.get(*index).and_then(|&i| sk.points.get_mut(i)).ok_or_else(missing)?;
            point.fixed = true;
        }
        let point = |id: &str| -> Result<String> {
            let point = self.points.get(id).and_then(|&i| points.get(i)).and_then(|&i| sk.points.get(i)).ok_or_else(missing)?;
            Ok(point.id.clone())
        };
        let curve = |id: &str| -> Result<String> {
            let curve = self.curves.get(id).and_then(|&i| curves.get(i)).and_then(|&i| sk.curves.get(i)).ok_or_else(missing)?;
            Ok(curve.id.clone())
        };
        let mut spline = self.spline.clone();
        for node in &mut spline.nodes {
            node.point = point(&node.point)?;
            if let Some(handle) = &mut node.handle {
                handle.point = point(&handle.point)?;
                handle.curve = curve(&handle.curve)?;
            }
        }
        for span in &mut spline.spans {
            for id in &mut span.curves {
                *id = curve(id)?;
            }
            for id in span.centers.iter_mut().flatten() {
                *id = point(id)?;
            }
        }
        if spline.nodes.iter().all(|node| node.handle.is_none()) {
            for index in self.curves.values() {
                let curve = curves.get(*index).and_then(|&i| sk.curves.get_mut(i)).ok_or_else(missing)?;
                curve.fixed = true;
            }
        }
        spline.id = sk.fresh("biarc")?;
        sk.biarc_splines.push(spline);
        Ok(())
    }
}

/// Add a copy of `clip`, moved by `t`, to `sk`. When `same_sketch` is `true`, `Equal`
/// constraints referencing curves left behind in the source sketch are re-attached where those
/// curves still exist by id. When `keep_ids` is `true`, each copied curve and point takes its
/// source id where `sk` has no entity of that id yet (a fresh id otherwise).
fn paste_clip(sk: &mut Sketch, doc: &mut Document, clip: &SketchClip, t: Vec2, same_sketch: bool, keep_ids: bool) -> Result<PastedIds> {
    if sk.curves.len().saturating_add(clip.curves.len()) > solidcraft_sketch::limits::max_curves() {
        return Err(solidcraft_sketch::SketchError::TooLarge.into());
    }
    let mut pts = Vec::with_capacity(clip.points.len());
    let origin = sk.points.iter().position(|q| q.id == ORIGIN);
    // The points and curves go in through a batch (#28130): it lists the sketch's ids once, so
    // each new id is one lookup in that list instead of a search of the whole sketch, and it
    // gives the same ids and makes the same checks as `add_point` and `add_curve`.
    #[cfg(test)]
    paste_perf_tests::count_id_search(sk);
    let mut batch = sk.batch();
    for (i, q) in clip.points.iter().enumerate() {
        match origin.filter(|_| clip.origin == Some(i)) {
            Some(o) => pts.push(o),
            None => {
                let wanted = clip.point_ids.get(i).filter(|_| keep_ids).map(String::as_str).filter(|x| !x.is_empty());
                let n = match batch.add_point(*q + t, wanted) {
                    Err(solidcraft_sketch::SketchError::Duplicate(_)) => batch.add_point(*q + t, None)?,
                    other => other?,
                };
                pts.push(n);
            }
        }
    }
    let mut made = Vec::with_capacity(clip.curves.len());
    for c in &clip.curves {
        let mut kind = c.kind.clone();
        kind.map_points(&|q| pts.get(q).copied().unwrap_or(usize::MAX));
        let wanted = Some(c.id.as_str()).filter(|x| keep_ids && !x.is_empty());
        let i = match batch.add_curve(kind.clone(), wanted) {
            Err(solidcraft_sketch::SketchError::Duplicate(_)) => batch.add_curve(kind, None)?,
            other => other?,
        };
        made.push(i);
    }
    // Each curve's flags, and its owners resolved after all curves exist (paste may have
    // assigned new ids). No insert reads the flags (it checks the points, the shape, the room
    // and the id), so setting them once every curve is in leaves the sketch as setting each one
    // straight after its insert did; an insert that fails fails the whole edit, which works on
    // a copy of the sketch.
    for (c, &i) in clip.curves.iter().zip(&made) {
        let owner = |id: &Option<String>| {
            let at = clip.curves.iter().position(|c| Some(&c.id) == id.as_ref())?;
            sk.curves.get(*made.get(at)?).map(|c| c.id.clone())
        };
        let tangent = owner(&c.spline_handle_of);
        let polygon = owner(&c.spline_control_polygon_of);
        if let Some(curve) = sk.curves.get_mut(i) {
            curve.construction = c.construction;
            curve.centerline = c.centerline;
            curve.reversed = c.reversed;
            curve.infinite = c.infinite;
            curve.spline_handle_of = tangent;
            curve.spline_control_polygon_of = polygon;
        }
    }
    if !clip.biarcs.is_empty() {
        for biarc in &clip.biarcs {
            biarc.paste(sk, &pts, &made)?;
        }
        sk.refresh_biarc_splines()?;
        sk.validate_biarc_splines()?;
    }
    let mut ids = BTreeMap::new();
    for (c, i) in clip.curves.iter().zip(&made) {
        if let Some(cu) = sk.curves.get(*i) {
            ids.insert(c.id.clone(), cu.id.clone());
        }
    }
    for (old, i) in clip.point_ids.iter().zip(&pts) {
        if let Some(q) = sk.points.get(*i).filter(|_| !old.is_empty()) {
            ids.insert(old.clone(), q.id.clone());
        }
    }
    // Before the constraints: an offset's dimension is refused without the offset.
    sk.add_copied_offsets(&clip.offsets, &mut ids)?;
    let changed = clip.changed_tapers(doc);
    let mut cons = Vec::new();
    // Each clipboard constraint's id in the sketch, once pasted.
    let mut pasted: Vec<Option<String>> = Vec::with_capacity(clip.constraints.len());
    for c in &clip.constraints {
        let mut kind = c.kind.clone();
        if !kind.remap(&|q| pts.get(q).copied(), &|k| made.get(k).copied()) {
            pasted.push(None);
            continue;
        }
        // An offset's dimension names its curve by id.
        if let ConstraintKind::OffsetDistance { output, .. } = &mut kind
            && let Some(copy) = ids.get(output)
        {
            output.clone_from(copy);
        }
        let taper = c.named_angle.as_deref().and_then(|id| changed.get(id)).copied().unwrap_or(c.diametral_taper.is_some());
        if taper
            && c.diametral_taper.is_none()
            && let ConstraintKind::Angle { a, b, .. } = kind
        {
            kind = super::sketch::taper_angle(sk, a, b)?.0;
        }
        // Each pasted dimension gets its own parameter, with the same expression.
        let param = c.param.as_ref().map(|(e, u)| doc.new_model_param(e, u)).transpose()?;
        let id = sk.add_constraint(kind, param)?;
        if taper {
            sk.diametral_tapers.insert(id.clone());
        }
        if let Some(nc) = sk.constraints.last_mut() {
            nc.driven = c.driven;
            nc.text = c.text;
            nc.tolerance.clone_from(&c.tolerance);
            nc.role = c.role;
            nc.count = c.count;
        }
        pasted.push(Some(id.clone()));
        cons.push(id);
    }
    if same_sketch {
        for eq in &clip.external_equals {
            let Some(&copied_idx) = made.get(eq.copied) else { continue };
            let Some(ext_idx) = sk.curve_index(&eq.external_id) else { continue };
            let (a, b) = if eq.external_first { (ext_idx, copied_idx) } else { (copied_idx, ext_idx) };
            cons.push(sk.add_constraint(ConstraintKind::Equal { a, b }, None)?);
        }
    }
    let mut curve_ids: Vec<String> = made.iter().filter_map(|i| sk.curves.get(*i).map(|c| c.id.clone())).collect();
    let mut pasted_texts: Vec<Vec<String>> = Vec::with_capacity(clip.texts.len());
    for (text_index, (src, path)) in clip.texts.iter().enumerate() {
        let mut src = src.clone();
        let LinkSource::Text { at, style, exprs, .. } = &mut src else {
            pasted_texts.push(Vec::new());
            continue;
        };
        style.path = path.and_then(|k| made.get(k)).and_then(|i| sk.curves.get(*i)).map(|c| c.id.clone());
        *at += t;
        // The copy sits where it was pasted: its place no longer follows the original's expressions.
        exprs.x = None;
        exprs.y = None;
        let frame = clip.groups.iter().find(|b| b.texts.contains(&text_index)).and_then(|b| {
            b.axis
                .and_then(|k| made.get(k))
                .and_then(|i| sk.curves.get(*i))
                .and_then(|c| sk.group_axis_pose(&c.id))
                .or_else(|| b.pose.map(|(origin, angle)| (origin + t, angle)))
        });
        let geom = sk.text_source_geometry_in_frame(&src, frame)?;
        let link = sk.add_link(LinkKind::Text, src, &geom)?;
        if let Some(flags) = clip.text_construction.get(text_index) {
            for (index, construction) in sk.link_curves(&link).into_iter().zip(flags) {
                if let Some(curve) = sk.curves.get_mut(index) {
                    curve.construction = *construction;
                }
            }
        }
        let ids_for_text: Vec<String> = sk.link_curves(&link).into_iter().filter_map(|i| sk.curves.get(i).map(|c| c.id.clone())).collect();
        curve_ids.extend(ids_for_text.iter().cloned());
        pasted_texts.push(ids_for_text);
    }
    for b in &clip.groups {
        let id_of = |k: &usize| made.get(*k).and_then(|i| sk.curves.get(*i)).map(|c| c.id.clone());
        let mut members: Vec<String> = b.curves.iter().filter_map(id_of).collect();
        for &ti in &b.texts {
            if let Some(tids) = pasted_texts.get(ti) {
                members.extend(tids.iter().cloned());
            }
        }
        let group = match (b.axis.as_ref().and_then(id_of), b.pose) {
            (Some(axis), _) => sk.make_group_on(&members, &axis, b.scale, b.name.clone())?,
            (None, Some((origin, angle))) => sk.make_group_at(&members, b.scale, origin + t, angle, b.name.clone())?,
            (None, None) => sk.make_group(&members, b.scale, None, b.name.clone())?,
        };
        let held: Vec<String> = b.held.iter().filter_map(|k| pasted.get(*k).cloned().flatten()).collect();
        sk.set_group_held(&group.group, &held);
        if b.show_held {
            sk.set_group_show_held(&group.group, true)?;
        }
    }
    let lone: Vec<String> = clip.lone.iter().filter_map(|n| pts.get(*n)).filter_map(|i| sk.points.get(*i).map(|q| q.id.clone())).collect();
    Ok((curve_ids, lone, cons, ids))
}

#[cfg(test)]
#[path = "sketch_clipboard_paste_perf_tests.rs"]
mod paste_perf_tests;
