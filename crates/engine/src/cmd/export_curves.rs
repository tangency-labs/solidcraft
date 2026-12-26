//! The curves of sketches in an exact export (`sketch_curves`, #40200): which sketches the file
//! holds, and their curves where the file has its bodies. A flat file has each sketch at every
//! placement of its component, in the world; a STEP assembly has it once, in its component's
//! product, and one of chosen bodies in the products of the placements it is asked for at. What a
//! sketch's curves are is [`solidcraft_doc::export_curves`]'s.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_doc::export_curves::{FittedCurve, SketchCurveSet, sketch_at_copy, sketch_curve_set, sketch_in_component, sketch_in_placement};
use solidcraft_doc::{Document, SolvedSketch};
use solidcraft_io::{ComponentCurves, PlacedCurves, StepAssemblyRoot};
use solidcraft_kernel::CurveSet;
use solidcraft_sketch::WireSpace;

use crate::params::bad;
use crate::schema::file::SketchCurves;
use crate::view::{sketch_shown, sketch_shown_at};
use crate::{EngineError, Result, Session};

/// The sketches an export was asked for, and beside which bodies.
pub(super) struct Request {
    asked: SketchCurves,
    /// The placed bodies the export was given by name: only sketches at their placements are
    /// written then, but for named ones. Empty when it was given none.
    beside: Vec<String>,
}

/// The curves of an export, with what it says of them.
pub(super) struct Curves<T> {
    pub sets: T,
    pub warnings: Vec<String>,
}

/// A sketch and the placements of it an export writes, by occurrence path.
struct Wanted {
    id: u64,
    /// The placements to write it at.
    at: Vec<Vec<u64>>,
    /// Whether it is hidden at another placement of its component.
    hidden_elsewhere: bool,
}

impl Request {
    pub fn new(asked: SketchCurves, beside: &[String]) -> Self {
        Request { asked, beside: beside.to_vec() }
    }

    /// The curves for a flat file, in the world, a set for each placement.
    ///
    /// # Errors
    /// A named sketch that is none, or has nothing to write.
    pub fn placed(&self, s: &Session, cmd: &str) -> Result<Curves<Vec<CurveSet>>> {
        let world = s.world_state()?;
        let mut out = Curves { sets: Vec::new(), warnings: Vec::new() };
        for wanted in self.wanted(s, cmd)? {
            let ss = world.sketch(wanted.id).ok_or_else(|| not_built(s, cmd, wanted.id))?;
            let Some(drawn) = self.drawn(cmd, ss, &mut out.warnings)? else { continue };
            let component = component_of(s, wanted.id);
            let shown = s.feature_path(component);
            for path in &wanted.at {
                let mut set = if *path == shown {
                    drawn.set.clone()
                } else {
                    let copies = world.sketch_copies.get(&wanted.id).map(|copies| copies.as_ref()).unwrap_or_default();
                    let Some(copy) = copies.iter().find(|c| c.path == *path) else { continue };
                    sketch_curve_set(&sketch_at_copy(ss, &copy.delta)?)?.set
                };
                // Named as the bodies placed beside it are: plain at the first placement, and with
                // the names of the occurrences at the others.
                if *path != s.doc.first_path(component) {
                    set.name = format!("{} ({})", set.name, occurrence_names(s, path));
                }
                if !set.curves.is_empty() {
                    out.sets.push(set);
                }
            }
        }
        Ok(out)
    }

    /// The curves for a STEP assembly headed by `root`, by component and in the component's frame.
    ///
    /// # Errors
    /// As [`Self::placed`], and a named sketch the assembly has no place for.
    pub fn by_component(&self, s: &Session, cmd: &str, root: StepAssemblyRoot) -> Result<Curves<ComponentCurves>> {
        let state = s.model.state();
        let mut out = Curves { sets: ComponentCurves::new(), warnings: Vec::new() };
        for wanted in self.wanted(s, cmd)? {
            let ss = state.sketch(wanted.id).ok_or_else(|| not_built(s, cmd, wanted.id))?;
            let component = component_of(s, wanted.id);
            if component == 0 && root == StepAssemblyRoot::Component {
                let why = format!("{}: `structure: component` writes the component alone, and this sketch is the design's own", ss.name);
                if self.named() {
                    return Err(bad(cmd, why));
                }
                out.warnings.push(why);
                continue;
            }
            let Some(drawn) = self.drawn(cmd, &sketch_in_component(&s.doc, ss)?, &mut out.warnings)? else { continue };
            if wanted.hidden_elsewhere {
                out.warnings.push(format!(
                    "{}: an assembly has a component's curves at each of its placements, so they are also where the sketch is hidden",
                    ss.name
                ));
            }
            let placed_again = wanted.hidden_elsewhere || wanted.at.len() > 1;
            if placed_again && stays_in_the_world(ss) {
                out.warnings.push(format!(
                    "{}: an assembly has a component's curves at each of its placements, so the 3D curves of this sketch that do not move with the component are at each of them too; `structure: products` writes them once",
                    ss.name
                ));
            }
            out.sets.entry(component).or_default().push(drawn.set);
        }
        Ok(out)
    }

    /// The curves for a STEP assembly of chosen bodies, at the placements each sketch is asked for
    /// at and in its component's frame. `doc` is the design as that assembly places it.
    ///
    /// # Errors
    /// As [`Self::placed`].
    pub fn by_placement(&self, s: &Session, cmd: &str, doc: &Document) -> Result<Curves<PlacedCurves>> {
        let state = s.model.state();
        let mut out = Curves { sets: PlacedCurves::default(), warnings: Vec::new() };
        for wanted in self.wanted(s, cmd)? {
            let ss = state.sketch(wanted.id).ok_or_else(|| not_built(s, cmd, wanted.id))?;
            if !stays_in_the_world(ss) {
                if let Some(drawn) = self.drawn(cmd, ss, &mut out.warnings)? {
                    out.sets.add(drawn.set, wanted.at);
                }
                continue;
            }
            // The 3D curves that stay where they are in the world are at the one placement the
            // sketch is drawn at, as in a flat file; the others have the rest of the sketch.
            let shown = s.feature_path(component_of(s, wanted.id));
            let (here, others): (Vec<_>, Vec<_>) = wanted.at.into_iter().partition(|path| *path == shown);
            let mut moving = ss.clone();
            moving.sketch.wires.retain(|w| w.space == WireSpace::Component);
            let moving = sketch_curve_set(&moving)?;
            if let Some((_, placed)) = here.first().and_then(|path| doc.path_placement(path)) {
                let Some(drawn) = self.drawn(cmd, &sketch_in_placement(ss, &placed)?, &mut out.warnings)? else { continue };
                out.sets.add(drawn.set, here);
            } else {
                let why = format!(
                    "{}: the 3D curves of this sketch that do not move with the component are at `{}` alone, where this file has no curves of it, so they are left out",
                    ss.name,
                    occurrence_names(s, &shown)
                );
                if self.named() {
                    return Err(bad(cmd, why));
                }
                out.warnings.push(why);
                out.warnings.extend(moving.fitted.iter().map(|fitted| fit_note(&ss.name, fitted)));
            }
            out.sets.add(moving.set, others);
        }
        Ok(out)
    }

    fn named(&self) -> bool {
        matches!(self.asked, SketchCurves::Named(_))
    }

    /// The curves `ss` draws, and a warning for each that is not exact. `None` for a sketch that
    /// draws none, which a warning says, or a refusal when it was asked for by name.
    fn drawn(&self, cmd: &str, ss: &SolvedSketch, warnings: &mut Vec<String>) -> Result<Option<SketchCurveSet>> {
        let drawn = sketch_curve_set(ss)?;
        if drawn.set.curves.is_empty() {
            let why = format!("{}: this sketch has no curves to export; points and construction curves are left out", ss.name);
            if self.named() {
                return Err(bad(cmd, why));
            }
            warnings.push(why);
            return Ok(None);
        }
        warnings.extend(drawn.fitted.iter().map(|fitted| fit_note(&ss.name, fitted)));
        Ok(Some(drawn))
    }

    /// The sketches asked for, in the model's order, each once.
    fn wanted(&self, s: &Session, cmd: &str) -> Result<Vec<Wanted>> {
        let world = s.world_state()?;
        // The placements of each component, `[]` that of the design itself.
        let mut placements: BTreeMap<u64, Vec<Vec<u64>>> = BTreeMap::new();
        for (component, path, _) in s.placed_document().placements() {
            placements.entry(component).or_default().push(path);
        }
        let of = |id: u64| placements.get(&component_of(s, id)).cloned().unwrap_or_default();
        match &self.asked {
            SketchCurves::Named(keys) => {
                let mut ids = BTreeSet::new();
                for key in keys {
                    let id = super::edit::feature_id(s, Some(key), cmd)?;
                    let name = s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
                    if !s.doc.feature(id).is_some_and(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })) {
                        return Err(bad(cmd, format!("`sketch_curves`: `{name}` is not a sketch")));
                    }
                    if world.sketch(id).is_none() {
                        return Err(not_built(s, cmd, id));
                    }
                    if of(id).is_empty() {
                        return Err(bad(cmd, format!("`sketch_curves`: the component of `{name}` is not placed in the design")));
                    }
                    ids.insert(id);
                }
                let wanted = world.sketches.iter().map(|ss| ss.feature).filter(|id| ids.contains(id));
                Ok(wanted.map(|id| Wanted { id, at: of(id), hidden_elsewhere: false }).collect())
            }
            SketchCurves::Shown => {
                let beside = self.beside_paths(s);
                let mut out = Vec::new();
                for id in world.sketches.iter().map(|ss| ss.feature) {
                    let drawn = s.feature_path(component_of(s, id));
                    let shown = |path: &Vec<u64>| if *path == drawn { sketch_shown(s, id) } else { sketch_shown_at(s, id, path) };
                    let all: Vec<Vec<u64>> = of(id).into_iter().filter(|path| beside.as_ref().is_none_or(|b| b.contains(path))).collect();
                    let at: Vec<Vec<u64>> = all.iter().filter(|path| shown(path)).cloned().collect();
                    if !at.is_empty() {
                        out.push(Wanted { id, hidden_elsewhere: at.len() < all.len(), at });
                    }
                }
                Ok(out)
            }
        }
    }

    /// The occurrence paths the bodies given by name are placed at; `None` when none was given, or
    /// every one, which is the whole design as well: the STEP options name every body that way when
    /// they write the PMI of an assembly.
    fn beside_paths(&self, s: &Session) -> Option<BTreeSet<Vec<u64>>> {
        if self.beside.is_empty() {
            return None;
        }
        let frames = s.placed_document().body_frames_with_source(&s.model.state());
        if frames.iter().all(|(world, ..)| self.beside.contains(world)) {
            return None;
        }
        Some(frames.into_iter().filter(|(world, ..)| self.beside.contains(world)).map(|(_, _, _, path, _)| path).collect())
    }
}

/// The component a sketch is in (0: the design itself).
fn component_of(s: &Session, id: u64) -> u64 {
    s.doc.feature(id).map_or(0, |f| f.component)
}

/// Whether `ss` draws 3D curves that stay where they are when its component moves.
fn stays_in_the_world(ss: &SolvedSketch) -> bool {
    ss.sketch.wires.iter().any(|w| w.space == WireSpace::World && w.pts.len() > 1)
}

fn occurrence_names(s: &Session, path: &[u64]) -> String {
    let name = |id: &u64| s.doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.name.as_str());
    path.iter().filter_map(name).collect::<Vec<_>>().join("/")
}

fn not_built(s: &Session, cmd: &str, id: u64) -> EngineError {
    let name = s.doc.feature(id).map(|f| f.name.as_str()).unwrap_or_default();
    bad(cmd, format!("`sketch_curves`: the sketch `{name}` is not built; repair it or roll the history forward first"))
}

/// What the export says of a curve the file has no exact form for.
fn fit_note(sketch: &str, fitted: &FittedCurve) -> String {
    // Rounded up, so that the bound it states holds.
    let off = (fitted.off * 1e6).ceil() / 1e6;
    format!(
        "{sketch}: the curve {} is known by its points alone, so a spline through them is written; it is within {off:.6} mm of the curve as drawn",
        fitted.curve
    )
}
