//! How far round its axis a face's surface has to turn on in a local operation, for the new
//! surfaces beside it to meet it (solidcraft#39040).
//!
//! Not upstream. The extension turns a cylinder, cone, sphere or torus on round its axis by the
//! reach asked, but past either side by at most a quarter of the turn the face leaves open, so
//! that it never laps itself. A side of a plate that ends on a disc round the plate's corner
//! leaves a quarter turn open there: moved in by more than `r sin 22.5°` it met the disc's wall
//! past that share, and the move was refused. Here each corner of the face gives the run round
//! the axis from where it is to where it goes ([`AxisRun`]), and the extension holds the runs
//! ([`Surface::extended_sides_to_hold`]): where its own share holds them all, it is the very same.
//!
//! A corner goes to where the two new surfaces beside the face there meet its own: two planes'
//! line, or one plane (the radical plane of two quadrics) at the height the corner has on the
//! axis. Of two such points it is the one nearer the corner, as the mitre takes the nearer
//! crossing. The runs only say how far to extend: they decide nothing about the result, and a
//! meeting not found here leaves the extension's own share.
//!
//! No recursion.

use super::{along_line, planes_line, quadric, Dv, Exact, Implicit, Ivl, Tangent};
use crate::error::Result;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::surface::extend::{AxisRun, ConeForm};
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surface::{Surface, SurfaceKind};

/// The sine under which a plane counts as square to the axis: it cuts the circles round the axis
/// nowhere or along themselves.
const SQUARE_SINE: f64 = 1.0e-9;

/// The axis a face's new surface turns about, and its class.
#[derive(Debug, Clone, Copy)]
pub(super) struct Turning {
    origin: Vec3,
    axis: Vec3,
    surface: Implicit,
}

/// The plane `normal·(x − p) = height` that cuts the face's new surface beside a corner `p`.
#[derive(Debug, Clone, Copy)]
struct Cut {
    normal: Vec3,
    height: f64,
}

fn middle(x: Ivl) -> f64 {
    0.5 * (x.lo + x.hi)
}

fn middles(v: Dv) -> Vec3 {
    Vec3::new(middle(v.x.v), middle(v.y.v), middle(v.z.v))
}

impl Turning {
    /// The axis of `surface`, a cylinder, cone, sphere or torus, or the offset of one's, a cylinder
    /// or cone without its label too ([`ConeForm`]); `None` for any other kind.
    ///
    /// # Errors
    ///
    /// Only a cancellation: a surface that can't be read has no axis.
    pub(super) fn of(k: &Kernel, surface: &Surface) -> Result<Option<Self>> {
        if let Some(labelled) = Self::of_label(surface) {
            return Ok(Some(labelled));
        }
        let form = match ConeForm::read(k, surface) {
            Err(e) if e.is_cancelled() => return Err(e),
            found => found.ok().flatten(),
        };
        Ok(form.and_then(|form| match form.implicit() {
            surface @ Implicit::Cone { origin, axis, .. } => Some(Self {
                origin,
                axis,
                surface,
            }),
            _ => None,
        }))
    }

    /// [`Self::of`] a surface that has its label.
    fn of_label(surface: &Surface) -> Option<Self> {
        let mut carrier = surface;
        while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
            carrier = o.base_surface();
        }
        let support = AnalyticSupport::of(carrier)?;
        let position = match &support {
            AnalyticSupport::Plane { .. } => return None,
            AnalyticSupport::Cylinder { placement, .. }
            | AnalyticSupport::Cone { placement, .. }
            | AnalyticSupport::Sphere { placement, .. }
            | AnalyticSupport::Torus { placement, .. } => *placement,
        };
        Some(Self {
            origin: position.origin(),
            axis: position.x_axis().cross(position.y_axis()).unitize().ok()?,
            surface: support.implicit(),
        })
    }

    /// The foot of `p` on the axis and what is left, `p` from there.
    fn radial(&self, p: Vec3) -> (Vec3, Vec3) {
        let foot = self.origin + self.axis * (p - self.origin).dot(self.axis);
        (foot, p - foot)
    }

    /// The run from the corner `p` to where it goes between the new surfaces `beside` it, each
    /// with whether it moved, `own_moved` whether the face's own did; `beyond` past it. None where
    /// they give no meeting.
    pub(super) fn runs(
        &self,
        p: Vec3,
        own_moved: bool,
        beside: [(&Exact, bool); 2],
        tangent_sine: f64,
        beyond: f64,
    ) -> Vec<AxisRun> {
        let run = |to: Vec3| AxisRun {
            from: p,
            to,
            beyond,
        };
        if let [(Exact::Plane(a), _), (Exact::Plane(c), _)] = beside {
            return self
                .on_line(p, *a, *c, tangent_sine, beyond)
                .map(run)
                .into_iter()
                .collect();
        }
        beside
            .into_iter()
            .filter(|(_, moved)| *moved || own_moved)
            .flat_map(|(surface, _)| self.cuts(p, surface))
            .filter_map(|cut| self.on_circle(p, own_moved, cut, tangent_sine).map(run))
            .collect()
    }

    /// The planes in which `surface` meets the face's own ([`quadric::Radical::planes`]).
    fn cuts(&self, p: Vec3, surface: &Exact) -> Vec<Cut> {
        match surface {
            Exact::Plane(t) => vec![Cut {
                normal: t.normal,
                height: (t.point - p).dot(t.normal),
            }],
            Exact::Quadric(q) => quadric::Radical::planes(&self.surface, q, false)
                .unwrap_or_default()
                .iter()
                .map(|plane| {
                    let (normal, height) = plane.over(Dv::constant(p));
                    Cut {
                        normal: middles(normal),
                        height: middle(height.v),
                    }
                })
                .collect(),
            Exact::Torus(_) | Exact::Net(_) => Vec::new(),
        }
    }

    /// Where the line of the planes `a` and `c` meets the face's surface nearest `p`: where it
    /// touches it, too, passing by no more than `beyond`.
    fn on_line(
        &self,
        p: Vec3,
        a: Tangent,
        c: Tangent,
        tangent_sine: f64,
        beyond: f64,
    ) -> Option<Vec3> {
        let line = planes_line(p, a, c, tangent_sine)?;
        let Some(along) = along_line(&self.surface, &line) else {
            // (a torus) at the height the line passes the corner at
            let (across, square) = if a.normal.dot(self.axis).abs() < c.normal.dot(self.axis).abs()
            {
                (a, c)
            } else {
                (c, a)
            };
            let height = (square.point - p).dot(square.normal);
            let q = p + square.normal * height;
            let cut = Cut {
                normal: across.normal,
                height: (across.point - q).dot(across.normal),
            };
            return self.on_circle(q, true, cut, tangent_sine);
        };
        let (a2, b, c0) = (middle(along.a.v), middle(along.b.v), middle(along.c.v));
        // the roots of a2 τ² + b τ + c0, by the form that loses no digits
        let disc = b * b - 4.0 * a2 * c0;
        // (half the chord squared is disc / 4 a2², and r² - (r + beyond)² where it passes by)
        let touch = -8.0 * a2 * a2 * self.radial(p).1.length() * beyond;
        if disc.is_nan() || disc < touch {
            return None;
        }
        let disc = disc.max(0.0);
        // (a corner midway between them goes to neither rather than the other)
        let apart = disc.sqrt();
        if b.abs() <= tangent_sine * apart {
            return None;
        }
        let half = -0.5 * (b + apart.copysign(b));
        let tau = [half / a2, c0 / half]
            .into_iter()
            .filter(|tau| tau.is_finite())
            .min_by(|x, y| x.abs().total_cmp(&y.abs()))?;
        Some(middles(line.x0) + middles(line.u) * tau)
    }

    /// Where `cut` meets the circle round the axis on the face's surface at `p`'s height, the
    /// point nearer `p`: `p`'s own circle, unless the face's surface `moved`.
    fn on_circle(&self, p: Vec3, moved: bool, cut: Cut, tangent_sine: f64) -> Option<Vec3> {
        let (foot, out) = self.radial(p);
        let from = out.length();
        let radius = if moved {
            self.radius_at(p, from)?
        } else {
            from
        };
        // the plane's trace in the circle's plane: at `offset` from the centre along `towards`
        let across = cut.normal - self.axis * cut.normal.dot(self.axis);
        let width = across.length();
        if !(width > SQUARE_SINE * cut.normal.length() && from > 0.0 && radius > 0.0) {
            return None;
        }
        let towards = across * (1.0 / width);
        let offset = (cut.height - cut.normal.dot(foot - p)) / width;
        let half = (radius * radius - offset * offset).sqrt();
        let side = self.axis.cross(towards);
        let along = out.dot(side);
        // (a corner midway between the two goes to neither rather than the other)
        if !half.is_finite() || along.abs() <= tangent_sine * from {
            return None;
        }
        let half = half.copysign(along);
        Some(foot + towards * offset + side * half)
    }

    /// The radius of the face's surface at `p`'s height on the axis, a torus's the one nearer
    /// `from`.
    fn radius_at(&self, p: Vec3, from: f64) -> Option<f64> {
        let radius = match self.surface {
            Implicit::Plane { .. } => return None,
            Implicit::Cone {
                origin,
                radius,
                tan_angle,
                ..
            } => radius + tan_angle * (p - origin).dot(self.axis),
            Implicit::Sphere { centre, radius } => {
                let h = (p - centre).dot(self.axis);
                (radius * radius - h * h).sqrt()
            }
            Implicit::Torus {
                centre,
                major,
                minor,
                ..
            } => {
                let h = (p - centre).dot(self.axis);
                let half = (minor * minor - h * h).sqrt();
                major + half.copysign(from - major)
            }
        };
        radius.is_finite().then_some(radius)
    }
}
