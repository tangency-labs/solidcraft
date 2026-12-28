//! Resolve geometric samples against an evaluated manipulation description.
//!
//! The caller resolves the datum's reference at the current revision, then passes
//! all samples in that same coordinate system. Keep one capture until release or
//! cancellation. Only its absolute candidates may be coalesced. Exact input
//! bypasses projection and goes straight to the same semantic edit reducer.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod coverage;
pub mod surface;

use self::ResolveError::{InvalidOperation, InvalidSnap, NonFinite, Unavailable};
use cad_geom::displacement::{Axis, Pair, Turn, orientation_base, quantise, quantise_bounded};
pub use cad_geom::displacement::{Sample, Snap, SpanMap, Triple};
use solidcraft_kernel::lines::line_line_closest;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::manipulation::{Binding, Candidate, Datum, ManipulationSet, Motion, TurnDomain, Unit};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ResolveError {
    #[error("operation, binding or starting value is invalid")]
    InvalidOperation,
    #[error("the sample is not finite")]
    NonFinite,
    #[error("the constraint cannot be resolved from this sample")]
    Unavailable,
    #[error("the snap policy cannot represent this input")]
    InvalidSnap,
}

#[derive(Clone, Debug)]
struct Field {
    binding: Binding,
    start: f64,
}

impl Field {
    fn resolve(&self, travel: f64, snap: Snap<'_>, wrap_from: Option<f64>) -> Result<f64, ResolveError> {
        if let Snap::Targets { values, .. } = snap
            && (values.len() > 256 || values.iter().any(|&value| !self.binding.accepts(value)))
        {
            return Err(InvalidSnap);
        }
        let value = snap.apply(self.start, travel, wrap_from).ok_or(InvalidSnap)?;
        // With two limits the canonical revolution starts at min. Only the
        // excluded arc above max needs projection. Use the same circular
        // distance as named targets, keeping the upper bound on a tie.
        if let (Some(_), Some(min), Some(max)) = (wrap_from, self.binding.min, self.binding.max)
            && value > max
        {
            return Snap::Targets { values: &[max, min], tolerance: f64::MAX }.apply(value, 0.0, wrap_from).ok_or(InvalidSnap);
        }
        // A valid starting value guarantees ordered bounds without NaNs.
        Ok(value.clamp(self.binding.min.unwrap_or(f64::NEG_INFINITY), self.binding.max.unwrap_or(f64::INFINITY)))
    }
}

#[derive(Clone, Debug)]
enum Constraint {
    Span { length: Field, axis: Axis },
    Translate { offsets: [Field; 2], plane: Pair },
    Turn { angle: Field, domain: TurnDomain, turn: Turn },
}

/// A frozen datum and grab. Changes to a travelling preview never feed back
/// into the start of the next sample. View frames keep their capture depth.
#[derive(Clone, Debug)]
pub struct Resolver {
    datum: Datum,
    constraint: Constraint,
}

impl Resolver {
    /// Start from a validated set and the current canonical values. The named
    /// operation determines the write set. The host supplies no field IDs.
    pub fn begin(set: &ManipulationSet, id: &NodeId, initial: Candidate, grab: Sample) -> Result<Self, ResolveError> {
        if !grab.is_finite() {
            return Err(NonFinite);
        }
        let op = set.operations.iter().find(|op| &op.id == id).ok_or(InvalidOperation)?;
        let origin = op.datum.origin_mm;
        let field = |key: &NodeId, unit, start| -> Result<Field, ResolveError> {
            let binding = set.driver(key, unit).filter(|b| b.accepts(start)).ok_or(InvalidOperation)?;
            Ok(Field { binding: binding.clone(), start })
        };
        let constraint = match &op.motion {
            Motion::Surface(_) => return Err(InvalidOperation),
            Motion::Span { length, direction } => {
                let Candidate::Span(start) = initial else { return Err(InvalidOperation) };
                let length = field(length, Unit::Millimetres, start)?;
                let axis = Axis::new(origin, *direction, grab, line_line_closest).ok_or(Unavailable)?;
                Constraint::Span { length, axis }
            }
            Motion::Translate { offsets: [a, b], directions } => {
                let Candidate::Translate([x, y]) = initial else { return Err(InvalidOperation) };
                let offsets = [field(a, Unit::Millimetres, x)?, field(b, Unit::Millimetres, y)?];
                let plane = Pair::new(origin, *directions, grab, line_line_closest).ok_or(Unavailable)?;
                Constraint::Translate { offsets, plane }
            }
            Motion::Turn { angle, axis, domain } => {
                let Candidate::Turn(start) = initial else { return Err(InvalidOperation) };
                let angle = field(angle, Unit::Radians, start)?;
                let turn = Turn::new(origin, *axis, grab).ok_or(Unavailable)?;
                Constraint::Turn { angle, domain: *domain, turn }
            }
        };
        Ok(Self { datum: op.datum.clone(), constraint })
    }

    /// The reference and frame provenance remain available to the owner.
    pub fn datum(&self) -> &Datum {
        &self.datum
    }

    /// Resolve a span whose visible endpoint differs from the field length.
    /// Steps apply to the endpoint measured from the grid origin. The host
    /// can select a nearby exact face in those same coordinates. Named
    /// targets remain absolute field values, as in [Self::resolve].
    pub fn resolve_endpoint(
        &self,
        sample: Sample,
        map: SpanMap,
        snap: Snap<'_>,
        nearest: impl FnOnce(f64) -> Option<f64>,
    ) -> Result<Candidate, ResolveError> {
        if !sample.is_finite() {
            return Err(NonFinite);
        }
        let Constraint::Span { length, axis } = &self.constraint else { return Err(InvalidOperation) };
        let travel = axis.travel(sample).ok_or(Unavailable)?;
        let value = if let Snap::Step(_) = snap {
            let field = map.moved(length.start, travel).ok_or(NonFinite)?;
            let end = map.endpoint(field).ok_or(NonFinite)?;
            let grid = snap.apply(0., end, None).ok_or(InvalidSnap)?;
            if let Some(target) = nearest(end) {
                map.field(target).filter(|n| length.binding.accepts(*n)).ok_or(InvalidSnap)?
            } else {
                map.field(grid)
                    .ok_or(InvalidSnap)?
                    .clamp(length.binding.min.unwrap_or(f64::NEG_INFINITY), length.binding.max.unwrap_or(f64::INFINITY))
            }
        } else {
            length.resolve(map.moved(0., travel).ok_or(NonFinite)?, snap, None)?
        };
        if !length.binding.accepts(value) || map.endpoint(value).is_none() {
            return Err(NonFinite);
        }
        Ok(Candidate::Span(value))
    }

    /// Dials and bounded sweeps snap to an absolute angle. A failed
    /// step or empty grid leaves the previous winding and sample intact.
    pub fn resolve_sweep(&mut self, sample: Sample, snap: Snap<'_>) -> Result<Candidate, ResolveError> {
        self.sweep(sample, snap, false)
    }

    fn sweep(&mut self, sample: Sample, snap: Snap<'_>, dial: bool) -> Result<Candidate, ResolveError> {
        if !sample.is_finite() {
            return Err(NonFinite);
        }
        let Constraint::Turn { angle, turn, domain } = &mut self.constraint else { return Err(InvalidOperation) };
        if *domain == TurnDomain::Orientation {
            return Err(InvalidOperation);
        }
        let (next, travel) = turn.advance(sample).ok_or(Unavailable)?;
        let value = match snap {
            Snap::Free | Snap::Step(_) if dial && *domain == TurnDomain::Accumulated && next.at_start() => {
                // Validate the step even though a reversible grab needs no grid tick.
                if let Snap::Step(step) = snap {
                    quantise(0., step).ok_or(InvalidSnap)?;
                }
                angle.start
            }
            Snap::Free | Snap::Targets { .. } => angle.resolve(travel, snap, None)?,
            Snap::Step(step) => {
                let raw = Snap::Free.apply(angle.start, travel, None).ok_or(NonFinite)?;
                quantise_bounded(raw, step, angle.binding.min, angle.binding.max).filter(|n| angle.binding.accepts(*n)).ok_or(InvalidSnap)?
            }
        };
        *turn = next;
        Ok(Candidate::Turn(value))
    }

    /// Absolute snapping for a dial, with a reversible grab. Preserve
    /// off-grid input at the starting radius only before a complete turn.
    pub fn resolve_dial(&mut self, sample: Sample, snap: Snap<'_>) -> Result<Candidate, ResolveError> {
        self.sweep(sample, snap, true)
    }

    /// Resolve every ordered sample before coalescing intermediate updates.
    /// Angular travel between samples must be below half a revolution for an
    /// unambiguous winding. A rejected sample never advances the capture.
    pub fn resolve(&mut self, sample: Sample, snap: Snap<'_>) -> Result<Candidate, ResolveError> {
        if !sample.is_finite() {
            return Err(NonFinite);
        }
        match &mut self.constraint {
            Constraint::Span { length, axis } => {
                let travel = axis.travel(sample).ok_or(Unavailable)?;
                Ok(Candidate::Span(length.resolve(travel, snap, None)?))
            }
            Constraint::Translate { offsets: [a, b], plane } => {
                let [u, v] = plane.travel(sample).ok_or(Unavailable)?;
                Ok(Candidate::Translate([a.resolve(u, snap, None)?, b.resolve(v, snap, None)?]))
            }
            Constraint::Turn { angle, turn, domain } => {
                let wrap_from = match domain {
                    TurnDomain::Orientation => Some(orientation_base(angle.binding.min, angle.binding.max)),
                    TurnDomain::Sweep | TurnDomain::Accumulated => None,
                };
                let (next, travel) = turn.advance(sample).ok_or(Unavailable)?;
                // Preserve the accepted representation at rest, including
                // the exclusive end of the canonical revolution. Test the
                // effective displacement before wrapping: a full turn moves.
                let (travel, snap) = match snap {
                    Snap::Step(step) if wrap_from.is_some() => (quantise(travel, step).ok_or(InvalidSnap)?, Snap::Free),
                    _ => (travel, snap),
                };
                let value = if wrap_from.is_some() && travel == 0.0 && matches!(snap, Snap::Free) {
                    angle.start
                } else {
                    angle.resolve(travel, snap, wrap_from)?
                };
                *turn = next;
                Ok(Candidate::Turn(value))
            }
        }
    }
}
