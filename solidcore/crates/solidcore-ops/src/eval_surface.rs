//! Exact evaluation of a portable surface in its record parameters: solidcore's
//! [`solidcore::eval::SurfaceEval`] over the record, in the record's vectors.

use solidcore::eval::SurfaceEval;
use solidcore_record::{
    brep::{Curve, Surface},
    Vec3,
};

pub use solidcore::eval::normal_section::SectionJet;
pub use solidcore::eval::{Domain, EvalError, Starts, MAX_PARTIAL_ORDER};
pub use solidcore_convert::Table as Partials;

use solidcore_convert::{record_table, record_triple, record_vec3, vec3};

/// A surface evaluator that owns its geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct ExactSurface(SurfaceEval);

impl ExactSurface {
    /// Read a portable surface record. A label with no (u, v) of its own (a blend, a sweep, a
    /// ball patch: its face evaluates its NURBS form), an unsupported degree or a malformed
    /// record is refused.
    pub fn new(surface: &Surface) -> Result<Self, EvalError> {
        let surface =
            solidcore_convert::surface(surface).map_err(|e| EvalError::Invalid(e.0.to_string()))?;
        SurfaceEval::new(&surface).map(Self)
    }

    /// The kernel's evaluator.
    pub fn eval(&self) -> &SurfaceEval {
        &self.0
    }

    /// The parameter box and periods.
    pub fn domain(&self) -> Domain {
        self.0.domain()
    }

    /// Point and first partial derivatives at (u, v).
    pub fn derivs(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        self.0.derivs(u, v).map(record_triple)
    }

    /// The point at `uv`.
    pub fn point(&self, uv: [f64; 2]) -> Option<Vec3> {
        self.0.point(uv).map(record_vec3)
    }

    /// The second partial derivatives `(S_uu, S_uv, S_vv)` at (u, v).
    pub fn second(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        self.0.second(u, v).map(record_triple)
    }

    /// The partial derivatives at (u, v) up to [`MAX_PARTIAL_ORDER`].
    pub fn partials(&self, u: f64, v: f64) -> Option<Partials> {
        self.0.partials(u, v).map(|d| record_table(&d))
    }

    /// The first three derivatives of the parameter line `uv + t * direction` on an open spline
    /// ([`SurfaceEval::spline_line_derivatives`]); `None` on any other surface.
    pub fn spline_line_derivatives(&self, uv: [f64; 2], direction: [f64; 2]) -> Option<[Vec3; 3]> {
        self.0
            .spline_line_derivatives(uv, direction)
            .map(|d| d.map(record_vec3))
    }

    /// The parameters of `p`, a point within `accept` of the surface, from `near` when given.
    pub fn project(&self, p: Vec3, near: Option<[f64; 2]>, accept: f64) -> Option<[f64; 2]> {
        self.0.project(vec3(p), near, accept)
    }

    /// [`Self::project`] with the search grid of a spline or revolution kept in `starts`, which
    /// must serve this surface only.
    pub fn project_with(
        &self,
        starts: &Starts,
        p: Vec3,
        near: Option<[f64; 2]>,
        accept: f64,
    ) -> Option<[f64; 2]> {
        self.0.project_with(starts, vec3(p), near, accept)
    }

    /// Whether moving along each direction at `uv` leaves the point where it is (a pole).
    pub fn pole(&self, uv: [f64; 2]) -> Result<[bool; 2], EvalError> {
        self.0.pole(uv)
    }

    /// [`Self::pole`], or within `reach` mm of one ([`SurfaceEval::pole_within`]).
    pub fn pole_within(&self, uv: [f64; 2], reach: f64) -> Result<[bool; 2], EvalError> {
        self.0.pole_within(uv, reach)
    }
}

/// The normal section at the point of `d` with unit normal `normal`, along the unit tangent
/// `direction` ([`solidcore::eval::normal_section::normal_section`]).
pub fn normal_section(d: &Partials, normal: Vec3, direction: Vec3) -> Option<SectionJet> {
    solidcore::eval::normal_section::normal_section(
        &solidcore_convert::table(d),
        vec3(normal),
        vec3(direction),
    )
}

/// The parameter box of a face on `label` over its boundary `loops` (each edge's curve, its
/// interval and whether the loop runs along it), a boundary point on a pole where the label is
/// collapsed there within `reach` mm (the face's tolerance): solidcore's
/// [`solidcore::eval::form::extent`] over records. `Ok(None)` where the label or a boundary point
/// has no parameters; a record the kernel cannot read is [`EvalError::Invalid`].
pub fn extent(
    label: &Surface,
    loops: &[Vec<(&Curve, [f64; 2], bool)>],
    reach: f64,
) -> Result<Option<[[f64; 2]; 2]>, EvalError> {
    let invalid = |e: solidcore_record::brep::Invalid| EvalError::Invalid(e.0.to_string());
    let label = solidcore_convert::surface(label).map_err(invalid)?;
    let curves = loops
        .iter()
        .map(|l| {
            l.iter()
                .map(|(c, i, f)| Ok((solidcore_convert::curve(c).map_err(invalid)?, *i, *f)))
                .collect::<Result<Vec<_>, EvalError>>()
        })
        .collect::<Result<Vec<_>, EvalError>>()?;
    let borrowed: Vec<Vec<(&solidcore::eval::Curve, [f64; 2], bool)>> = curves
        .iter()
        .map(|l| l.iter().map(|(c, i, f)| (c, *i, *f)).collect())
        .collect();
    solidcore::eval::form::extent(&label, &borrowed, reach)
}
