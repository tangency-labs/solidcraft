//! A surface extended past several sides of its natural box in turn, each side exactly
//! ([`Surface::extended_by_distance`]): [`Surface::extended_sides`], the one kernel entry the
//! callers that extend a surface "on every side" take.
//!
//! Not upstream: upstream's `CreateExtendedSurface` extends every side by an estimated
//! distance, fits its extension by least squares and removes knots within a tolerance; it is
//! not ported, this exact path replaces it.
//!
//! Each asked side, in [`BoxSide::ALL`]'s order, is extended on the box the sides before it
//! left (the result's natural box), so a later side runs along the earlier extensions. A side
//! is left as it is, and said so, where the surface closes in its direction (a full turn: an
//! extension would lap the surface) or where the side is not proved longer than a point (a
//! pole or an apex: its certified diameter's lower bound is 0), as upstream leaves a closed
//! direction and a singular side. Every other side is extended or refused with the side's
//! own typed error. A side asked a distance below its resolution (the shortest extension its
//! knot can carry is proved past it) is left unchanged, and said so
//! ([`SideExtension::Unchanged`]), on every path.
//!
//! Two more rules (owner, 2026-11-04):
//! - **Unbounded.** A plane's side at `+-INFINITE_PARAMETER` (the kernel's infinite plane) is
//!   left: the plane has no side there to extend past.
//! - **Analytic kinds as themselves.** A cone or sphere (or an offset surface of one; a
//!   plane too for a caller keeping its trims, [`Surface::extended_sides_keeping_parameters`];
//!   otherwise a plane is widened as a plane) is extended by its own NURBS net continued
//!   Natural whatever the continuity asked, the source's net and parameters bit for bit, still
//!   on its analytic surface (certified): round its axis up to a quarter of the turn the source
//!   leaves open, along its generator never past its apex or pole, and said so where that caps
//!   the distance (`analytic`). A torus follows the same rule for `Natural` (never past the
//!   full turn of its tube); for any other continuity (`Ruled`, `Tangent`, `Curvature`), its
//!   sides round the axis are extended first on its torus as above, and its sides along its
//!   tube then as asked, matching a surface of revolution whose generator is a circle arc. A
//!   surface of revolution is extended along its generator as asked, on its B-spline form row
//!   by row: its rows are one generator turned and weighted, every construction here commutes
//!   with both, so the result is the revolution of the generator extended; its side round its
//!   axis is left. A revolution whose generator is an arc of one circle is a torus but for its
//!   label: its sides round the axis are extended first, as a torus's (`analytic`), and its
//!   sides along the generator then as any revolution's, along them.
//!
//! - **Rows that close.** Natural keeps a B-spline's row on its last span's conic; where a
//!   side's edge row is proved one ellipse's arc, the side is extended up to a quarter of the
//!   turn the source leaves open there (the shorter of its two edge rows'), as an analytic's
//!   round its axis, and said so; one proved a full turn already is closed (solidcore#3481).
//!
//! - **Ball patches as themselves.** A ball patch (the sphere's triangle with a pole) is
//!   extended by its own net continued Natural (the source bit for bit, every point still on
//!   the sphere, certified), round the pole up to a quarter of the turn it leaves open and
//!   away from it up to half the arc left to the antipode, its pole's side collapsed
//!   (`ball`).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::{Continuity, ExtendRefusal, Turn};
use crate::error::surface::SurfaceFailure;
use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector3d::Point3;
use crate::kernel::Kernel;
use crate::math::INFINITE_PARAMETER;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::side::{Across, BoxSide};
use crate::surface::surface::{Surface, SurfaceKind};

const OP: &str = "surface::extend::Surface::extended_sides";

/// Smaller asks checked against all requested sides before naming a distance that works.
const NAMING_TRIES: usize = 60;

/// What an extension past several sides keeps to besides the sides, the continuity and the distance
/// asked ([`Surface::extended_sides`]: nothing more).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Keeping<'a> {
    /// The source's parameters, a plane's too ([`Surface::extended_sides_keeping_parameters`]).
    pub(super) parameters: bool,
    /// The surface's two ends apart round its tube and round its axis
    /// ([`Surface::extended_sides_apart`]).
    pub(super) ends_apart: bool,
    /// The runs round the axis to hold ([`Surface::extended_sides_to_hold`]).
    pub(super) runs: &'a [AxisRun],
    /// The box of the face, on this surface's parameters, where the surface was already continued
    /// past other sides of it: what a side is, and the distance across it, are read there and not
    /// on the box as it has grown. `None`: the surface's own box. (The kinds extended in closed
    /// form, `analytic` and `ball`, do not read it.)
    pub(super) face: Option<Extent2d>,
    /// What a distance refused as not exact gives.
    pub(super) not_exact: NotExact,
}

/// What an extension past several sides gives where one of them is not exact at the distance
/// ([`ExtendRefusal::NotExact`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum NotExact {
    /// The refusal, naming the longest distance found at which every side extends.
    #[default]
    Named,
    /// The refusal with the distance of the one failed pass, none searched for.
    AsIs,
    /// The extension by the distance [`Self::Named`] names, which the search for it made; the
    /// refusal where it finds none.
    Shorter,
}

/// What [`Surface::extended_sides`] did at one side of the source's box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SideExtension {
    /// Not asked.
    NotAsked,
    /// Extended: the length across it ([`Extended::across`](super::Extended::across)).
    Extended(Across),
    /// Left: the surface closes in the side's direction.
    Closed,
    /// Left: the side is not proved longer than a point.
    Collapsed,
    /// Left: a plane's side at `+-INFINITE_PARAMETER`, unbounded.
    Unbounded,
    /// Left: a revolution's side round its axis (a closed direction).
    AroundAxis,
    /// Extended less than asked, up to an apex, pole or full turn, or round an axis (or round
    /// the ellipse a B-spline's edge rows close on, Natural) a quarter of the turn left open:
    /// the length across it.
    UpToLimit(Across),
    /// Left: the distance is below the side's resolution, the shortest extension its knot
    /// can carry proved past it (`super::below_resolution`): no extension, the surface as
    /// it is there. One rule on every path (analytic, an analytic widened on its own
    /// parameters where its box ends at its form's end, ball patch, B-spline).
    Unchanged,
}

/// For a cone, sphere, torus or surface of revolution, whether side `side` runs round its
/// axis (its NURBS u is the sweep unless swapped); `None` for any other kind.
pub fn round_the_axis(s: &Surface, side: BoxSide) -> Option<bool> {
    let swap = match s.kind() {
        SurfaceKind::Cone(c) => c.rev().swap_uv(),
        SurfaceKind::Sphere(sp) => sp.base.swap_uv,
        SurfaceKind::Torus(t) => t.base.swap_uv,
        SurfaceKind::SurfOfRevolution(r) => r.swap_uv(),
        _ => return None,
    };
    Some(side.is_u() != swap)
}

/// A run round a surface's axis that an extension is asked to hold
/// ([`Surface::extended_sides_to_hold`]): the turn from a point over the surface's box to another
/// point, the short way round.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisRun {
    /// Where the run starts, over the surface's own box.
    pub from: Point3,
    /// Where it ends: past a side round the axis, or still over the box.
    pub to: Point3,
    /// How far past [`Self::to`] the extension is to go on, along the circle about the axis
    /// there.
    pub beyond: f64,
}

/// A surface extended past several sides ([`Surface::extended_sides`]).
#[derive(Debug, Clone)]
pub struct ExtendedSides {
    /// The result.
    pub surface: Surface,
    /// What was done at each side of the source's box, in [`BoxSide::ALL`]'s order.
    pub sides: [SideExtension; 4],
    /// How far the result over the source's box is from the source: the sum of the sides'
    /// [`Extended::source`](super::Extended::source), each on the one before.
    pub source: f64,
    /// The largest construction bound of the sides' extensions
    /// ([`Extended::extension`](super::Extended::extension)): each extension is within this of
    /// its construction.
    pub extension: f64,
}

impl Surface {
    /// The surface extended `distance` past each side of its natural box in `asked`, as
    /// `how` says, exactly (module docs), a side whose direction closes or that is not proved
    /// longer than a point left as it is.
    ///
    /// # Errors
    ///
    /// Those of [`Surface::extended_by_distance`] at the first side that is refused, and of
    /// the closure and diameter queries. A side refused as not exact with no distance named
    /// (it stands on the sides extended before it, so far out that nothing there is measured
    /// to the stop) is refused naming the longest of `distance / 2^i` at which every side
    /// extends, if any.
    pub fn extended_sides(
        &self,
        k: &Kernel,
        asked: &[BoxSide],
        how: Continuity,
        distance: f64,
    ) -> Result<ExtendedSides> {
        self.extended_sides_with(k, asked, how, distance, Keeping::default())
    }

    /// [`Surface::extended_sides`] for a caller that looks up points on the result by their place:
    /// a torus (or an offset surface of one) extended as itself, `Natural`, runs on past each side
    /// along its tube for a little less than half of the turn its tube leaves open, where
    /// [`Surface::extended_sides`] lets it run on for all of it; for at most nine tenths of the way
    /// to where its last arc's parameters run to infinity (on a tube of one arc that half, and less
    /// on one carried on before). Extended past both sides the
    /// surface then never comes round to itself, so it has every point once, and a point past a
    /// side is nearer that side round the tube than the other. Round its axis a cone, cylinder,
    /// sphere or torus (a revolved circle arc too) runs on likewise, by `distance` along its least
    /// circle or a little less than half of the turn left open; not `Tangent` or `Ruled`, which
    /// ask for a straight run-off: turned on farther, a side would follow the circle as far as
    /// `Natural` does. Those, and every other side and kind, are extended as
    /// [`Surface::extended_sides`] extends them.
    ///
    /// Of a surface already continued past other sides of `face` (a box on its parameters; `None`:
    /// its own box), the distance is met at the face, not at the middle of the box as it has grown.
    /// `not_exact` says what a distance that is not exact gives.
    ///
    /// # Errors
    ///
    /// As [`Surface::extended_sides`].
    pub(crate) fn extended_sides_apart(
        &self,
        k: &Kernel,
        face: Option<Extent2d>,
        asked: &[BoxSide],
        how: Continuity,
        distance: f64,
        not_exact: NotExact,
    ) -> Result<ExtendedSides> {
        let keep = Keeping {
            ends_apart: !matches!(how, Continuity::Tangent | Continuity::Ruled),
            face,
            not_exact,
            ..Keeping::default()
        };
        self.extended_sides_with(k, asked, how, distance, keep)
    }

    /// [`Surface::extended_sides`] of a cone, cylinder, sphere or torus (a revolved circle arc
    /// too), its sides in `asked` round its axis turned past the quarter of the open turn where
    /// one of `runs` asks it: far enough to hold every run that ends past one of them, the two
    /// sides together always short of lapping the surface (`analytic`, **Runs**). A side not in
    /// `asked` is not extended for a run: the caller asks for the sides its runs end past. Every
    /// other side and every other kind is extended as [`Surface::extended_sides`] extends it.
    ///
    /// # Errors
    ///
    /// As [`Surface::extended_sides`]; [`ExtendRefusal::OverATurn`] where the runs together
    /// take the whole turn the surface leaves open; invalid input where a run's points or its
    /// distance beyond are not finite.
    pub fn extended_sides_to_hold(
        &self,
        k: &Kernel,
        asked: &[BoxSide],
        how: Continuity,
        distance: f64,
        runs: &[AxisRun],
    ) -> Result<ExtendedSides> {
        let finite = |p: Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
        if !runs
            .iter()
            .all(|r| finite(r.from) && finite(r.to) && r.beyond.is_finite())
        {
            return Err(SolidError::invalid_input(
                OP,
                "a run's points or its distance beyond are not finite",
            ));
        }
        let keep = Keeping {
            runs,
            ..Keeping::default()
        };
        self.extended_sides_with(k, asked, how, distance, keep)
    }

    /// [`Surface::extended_sides`] for a caller that keeps the face's UV trims on the result
    /// (the shell's extended offset replaces a face's surface with UV trim creation off): a
    /// plane too is extended by its own net, a B-spline on the plane's own parameters (owner,
    /// 2026-11-04: the cone, sphere and torus rule), where [`Surface::extended_sides`] widens
    /// it as a plane (its kind kept, which a caller intersecting with it reads).
    ///
    /// # Errors
    ///
    /// As [`Surface::extended_sides`].
    pub fn extended_sides_keeping_parameters(
        &self,
        k: &Kernel,
        asked: &[BoxSide],
        how: Continuity,
        distance: f64,
    ) -> Result<ExtendedSides> {
        let keep = Keeping {
            parameters: true,
            ..Keeping::default()
        };
        self.extended_sides_with(k, asked, how, distance, keep)
    }

    /// As [`Surface::extended_sides_keeping_parameters`], without searching for the longest
    /// shorter reachable distance on an [`ExtendRefusal::NotExact`] refusal (for callers that
    /// fall back immediately when the requested margin cannot be met, avoiding up to
    /// [`NAMING_TRIES`] redundant multi-side retries).
    ///
    /// # Errors
    ///
    /// As [`Surface::extended_sides_keeping_parameters`], with `distance` left as reported by
    /// the single failed pass.
    pub fn extended_sides_keeping_parameters_no_naming(
        &self,
        k: &Kernel,
        asked: &[BoxSide],
        how: Continuity,
        distance: f64,
    ) -> Result<ExtendedSides> {
        let keep = Keeping {
            parameters: true,
            not_exact: NotExact::AsIs,
            ..Keeping::default()
        };
        self.extended_sides_with(k, asked, how, distance, keep)
    }

    fn extended_sides_with(
        &self,
        k: &Kernel,
        asked: &[BoxSide],
        how: Continuity,
        distance: f64,
        keep: Keeping<'_>,
    ) -> Result<ExtendedSides> {
        // a label its form does not prove is dropped (owner 22254, as a face's read label is,
        // `face_surface::labelled`): the surface is its exact NURBS, extended as one. A body
        // can carry such a label from recognition, rounding in its frame (an axis 1.4e-13 off
        // straight rows 94 long). The form has no label, so this goes one level down.
        if !AnalyticSupport::label_stands(k, self)? {
            if let Some(form) = crate::blend::fillet_section::station::as_b_spline(k, self)? {
                return Surface::from(form.into_owned())
                    .extended_sides_with(k, asked, how, distance, keep);
            }
        }
        // a ball patch as its sphere (`ball`)
        if let SurfaceKind::BallPatch(patch) = self.kind() {
            if let Some(e) = super::ball::ball_extended_sides(k, self, patch, asked, distance)? {
                return Ok(e);
            }
        }
        // a cone, sphere or Natural torus (a plane too when keeping) by its own net (`analytic`);
        // a torus asked for another continuity (`Ruled`, `Tangent`, `Curvature`) turns on round
        // its axis as a torus below and extends along its tube as asked, matching a revolved arc
        if let Some(e) =
            super::analytic::analytic_extended_sides(k, self, asked, how, distance, keep)?
        {
            return Ok(e);
        }
        // a torus carried on before, a B-spline now, reaches as far as one with its label
        if keep.ends_apart && how == Continuity::Natural {
            if let Some(form) = super::analytic::TorusForm::read(k, self)? {
                return form.extended_apart(k, self, asked, distance);
            }
        }
        match self.extended_in_turn(k, asked, how, distance, keep) {
            Err(SolidError::ExtendRefused {
                operation,
                refusal: ExtendRefusal::NotExact,
                distance: reached,
            }) if keep.not_exact != NotExact::AsIs && (reached.is_none() || asked.len() > 1) => {
                // A reach measured for one side may be too far for a later side. Check the
                // complete operation, using a shorter certified reach when a side gives one.
                let mut tried = reached
                    .filter(|&reach| reach > 0.0 && reach < distance)
                    .unwrap_or(distance * 0.5);
                let mut named = None;
                for _ in 0..NAMING_TRIES {
                    if tried <= 0.0 {
                        break;
                    }
                    match self.extended_in_turn(k, asked, how, tried, keep) {
                        Ok(e) => {
                            // Below every side's resolution the operation extends nothing.
                            if e.sides.iter().any(|s| {
                                matches!(
                                    s,
                                    SideExtension::Extended(_) | SideExtension::UpToLimit(_)
                                )
                            }) {
                                if keep.not_exact == NotExact::Shorter {
                                    return Ok(e);
                                }
                                named = Some(tried);
                            }
                            break;
                        }
                        Err(SolidError::ExtendRefused {
                            refusal: ExtendRefusal::NotExact,
                            distance: Some(reach),
                            ..
                        }) if reach > 0.0 && reach < tried => tried = reach,
                        _ => tried *= 0.5,
                    }
                }
                Err(SolidError::ExtendRefused {
                    operation,
                    refusal: ExtendRefusal::NotExact,
                    distance: named,
                })
            }
            other => other,
        }
    }

    /// The sides of `asked` extended `distance` in turn, each on the box the sides before it
    /// left; those of a revolved circle arc round its axis, and the face they are measured at, as
    /// `keep` says.
    fn extended_in_turn(
        &self,
        k: &Kernel,
        asked: &[BoxSide],
        how: Continuity,
        distance: f64,
        keep: Keeping<'_>,
    ) -> Result<ExtendedSides> {
        let mut current: Option<Surface> = None;
        // the face: the source's own box, or the caller's where other sides of it grew before (no
        // side asked here has grown then, so the box still ends at it). Every extension keeps the
        // source's net bit for bit, so each side of the face is the source's side whatever the
        // sides before it grew: what a side is (closed, collapsed, unbounded, round an axis) is
        // decided there, on the source's net and at its size, and each extended side is measured
        // there too
        let face = match keep.face {
            Some(face) => face,
            None => self.natural_uv_domain_with_nurb(k)?,
        };
        let mut own = self;
        while let SurfaceKind::OffsetSurface(o) = own.kind() {
            own = o.base_surface();
        }
        // the side of the current result each side of the source's box is on
        let mut on = BoxSide::ALL;
        let mut sides = [SideExtension::NotAsked; 4];
        let (mut source, mut extension) = (0.0_f64, 0.0_f64);
        // a revolution of one circle arc: its sides round the axis as a torus's, first (its
        // net, parameters and sides kept, so `on` stays), each measured there in closed form
        let mut turned = [false; 4];
        if let Some(t) = super::analytic::revolution_turned_on(k, self, asked, distance, keep)? {
            for ((done, turned), &by) in sides.iter_mut().zip(&mut turned).zip(&t.sides) {
                if by != SideExtension::NotAsked {
                    (*done, *turned) = (by, true);
                }
            }
            if t.sides
                .iter()
                .any(|s| matches!(s, SideExtension::Extended(_) | SideExtension::UpToLimit(_)))
            {
                extension = t.extension;
                current = Some(t.surface);
            }
        }
        // A procedural blend's spine extension requires its whole section `t in [0, 1]`,
        // while extending across the section works after the spine has grown. Extend spine
        // sides before section sides even when the definition map is swapped (`s` along `v`).
        let side_order = match own.kind() {
            SurfaceKind::ProceduralBlend(pb) if pb.definition_map().2 => [2usize, 3, 0, 1],
            _ => [0, 1, 2, 3],
        };
        // the direction of the sides being extended (u: true), with the surface as it stood
        // before the first of them grew (`None`: this one): a blend's bound past each of them
        // grows from that surface's, which holds over its whole box, and not from the bound
        // the side before it proved, which grew once already
        // (`Surface::extended_by_distance_from`)
        let mut run: Option<(bool, Option<Surface>)> = None;
        for at in side_order {
            let Some(&source_side) = BoxSide::ALL.get(at) else {
                continue;
            };
            if !asked.contains(&source_side) || turned.get(at) == Some(&true) {
                continue;
            }
            let done = sides.get_mut(at).ok_or_else(|| {
                SolidError::surface(
                    OP,
                    SurfaceFailure::Defect {
                        why: "a side of the source's box has no result slot",
                    },
                )
            })?;
            let side = *on.get(at).ok_or_else(|| {
                SolidError::surface(
                    OP,
                    SurfaceFailure::Defect {
                        why: "a side of the source's box has no counterpart on the result, though the counterparts are one per side, four, and the loop counts the four sides",
                    },
                )
            })?;
            let surface = current.as_ref().unwrap_or(self);
            let dom = surface.natural_uv_domain_with_nurb(k)?;
            let param = if source_side.is_u() {
                SurfParamType::U
            } else {
                SurfParamType::V
            };
            // an offset surface closes and collapses where its base does
            if own.is_closed(k, &face, param, None, false)?.0 {
                *done = SideExtension::Closed;
                continue;
            }
            if own.side_diameter(k, &face, source_side)?.lower <= 0.0 {
                *done = SideExtension::Collapsed;
                continue;
            }
            if matches!(own.kind(), SurfaceKind::Plane(_))
                && source_side.at(&face).abs() >= INFINITE_PARAMETER
            {
                *done = SideExtension::Unbounded;
                continue;
            }
            // a revolution's side round its axis is left (but for one of a circle arc, above);
            // along it, its B-spline form row by row as asked, which is again a revolution
            // (its rows are one generator turned and weighted, and every construction
            // commutes with both)
            if round_the_axis(own, source_side) == Some(true) {
                *done = SideExtension::AroundAxis;
                continue;
            }
            // measured at the face: the grown box with its extent along the side cut back to
            // the face's (the side's own coordinate is the grown box's)
            let at = if side.is_u() {
                Extent2d::from_bounds(dom.min().x, face.min().y, dom.max().x, face.max().y)
            } else {
                Extent2d::from_bounds(face.min().x, dom.min().y, face.max().x, dom.max().y)
            };
            // Natural round a B-spline's edge row that closes on an ellipse: up to a quarter of
            // the turn the source leaves open there, as an analytic's round its axis, and said
            // so; a source proved a full turn there already is closed (solidcore#3481)
            let mut ask = distance;
            if how == Continuity::Natural {
                match own.natural_turn_across(k, &face, &face, source_side)? {
                    Some(Turn::Closed) => {
                        *done = SideExtension::Closed;
                        continue;
                    }
                    Some(Turn::Across(lower, _)) => ask = ask.min(0.25 * lower),
                    None => {}
                }
            }
            if run.as_ref().map(|r| r.0) != Some(source_side.is_u()) {
                run = Some((source_side.is_u(), current.clone()));
            }
            let from = run.as_ref().and_then(|r| r.1.as_ref()).unwrap_or(self);
            let by = own.continuity_at(k, source_side, how)?;
            let Some(grown) =
                surface.extended_by_distance_from(k, &dom, &at, side, by, ask, Some(from))?
            else {
                *done = SideExtension::Unchanged;
                continue;
            };
            for s in &mut on {
                *s = grown.side_of(*s);
            }
            source += grown.source;
            extension = extension.max(grown.extension);
            *done = if ask < distance {
                SideExtension::UpToLimit(grown.across)
            } else {
                SideExtension::Extended(grown.across)
            };
            current = Some(grown.surface);
        }
        // each side extended is measured again at the face: a side extended after another
        // was measured at the middle of the box the others grew, where the surface may be
        // far larger than at the face; one short of the distance at the face is not met (a
        // blend's net bounds no length of its definition: it keeps its own measure; an
        // offset surface's is its base's; a side turned on as a torus's keeps its closed form)
        if let Some(e) = &current {
            // an offset surface is measured on its base, as its extension was
            let mut measured = e;
            while let SurfaceKind::OffsetSurface(o) = measured.kind() {
                measured = o.base_surface();
            }
            if !matches!(measured.kind(), SurfaceKind::ProceduralBlend(_)) {
                for ((done, &side), &turned) in sides.iter_mut().zip(on.iter()).zip(&turned) {
                    if turned || !matches!(done, SideExtension::Extended(_)) {
                        continue;
                    }
                    let across = measured.length_across_side(k, &face, side, super::REL)?;
                    if !across.converged
                        || across.enclosure.lower
                            < distance - super::stop_allowance(&across, distance)
                    {
                        return Err(SolidError::ExtendRefused {
                            operation: OP,
                            refusal: ExtendRefusal::NotExact,
                            distance: None,
                        });
                    }
                    *done = SideExtension::Extended(across);
                }
            }
        }
        let surface = match current {
            // a Natural continuation of the net is still on an exact round's S (#2487)
            Some(e) if how == Continuity::Natural => self.carry_round_on_continuation(e),
            Some(e) => e,
            None => self.copy(k)?,
        };
        Ok(ExtendedSides {
            surface,
            sides,
            source,
            extension,
        })
    }
}
