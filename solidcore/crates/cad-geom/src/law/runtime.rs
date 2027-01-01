//! Bounded scalar, curve and patch expressions. Each component compiles
//! to a forward-only sequence. Editing a binding never changes the code.
//! Original Rust implementation. Parsing depth is limited to 24.

mod bounds;
mod fitting;
mod geometry;
mod parse;
mod series;
#[cfg(test)]
mod tests;

use super::{Jet, Scalar, det};
pub use bounds::ValidationError;
pub use fitting::{Fit, FitError};
pub use geometry::{CurveFrame, Surface};
use parse::{Node, Op};
pub use series::Taylor4;

const MAX_NODES: usize = 128;

/// A coefficient in the host's canonical units, with inclusive edit bounds.
#[derive(Clone, Copy, Debug)]
pub struct Parameter<'a> {
    /// Case-sensitive ASCII identifier.
    pub name: &'a str,
    /// Current value.
    pub value: f64,
    /// Inclusive lower and upper limits. Equal endpoints fix a constant.
    pub bounds: [f64; 2],
}

/// A rejected definition or evaluation. Indices and source byte offsets start at zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Only one or two independent variables and one to three outputs are supported.
    Dimension,
    /// Missing, duplicate, reserved or out-of-range binding.
    Parameter(usize),
    /// Invalid bounds or sample outside the declared range.
    Domain(usize),
    /// Maximum of sixteen named parameters.
    TooManyParameters,
    /// No binding with this name exists.
    UnknownParameter,
    /// Failure in a coordinate expression.
    Expression {
        /// Output coordinate.
        component: usize,
        /// Byte offset of the token in the original expression.
        offset: usize,
        /// Cause of failure.
        reason: Reason,
    },
}

/// Diagnostic attached to the expression token that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// A number, name or grouped expression was required.
    Operand,
    /// A function name must be followed by an opening parenthesis.
    Open,
    /// Unclosed group or wrong argument count.
    Close,
    /// Unexpected input after a complete expression.
    Trailing,
    /// Unbound name.
    Name,
    /// Invalid decimal literal.
    Literal,
    /// An input exceeded the byte, token, nesting or instruction limit.
    Limit,
    /// The logarithm requires a positive argument.
    LogDomain,
    /// Square root of a negative number, or zero when derivatives are required.
    SqrtDomain,
    /// The interval does not prove that the operand is admissible.
    Unresolved,
    /// An operation overflowed, underflowed to zero in exp, or was undefined.
    Numeric,
}

/// A parsed law. D is 1 for t or 2 for (u,v). N is the number of outputs.
/// Construction checks grammar and binding limits. Point evaluation alone
/// does not establish validity between samples.
#[derive(Debug)]
pub struct Law<'a, const D: usize, const N: usize> {
    domain: [[f64; 2]; D],
    parameters: Vec<Parameter<'a>>,
    code: [Vec<Node>; N],
}

fn contains([lo, hi]: [f64; 2], value: f64) -> bool {
    lo.is_finite() && lo <= value && value <= hi && hi.is_finite()
}

impl<'a, const D: usize, const N: usize> Law<'a, D, N> {
    /// Parse once. Use dimensionless arguments for ln and exp, radians for trig.
    pub fn parse(
        source: [&str; N],
        domain: [[f64; 2]; D],
        parameters: &[Parameter<'a>],
    ) -> Result<Self, Error> {
        let axes: &[&str] = match D {
            1 => &["t"],
            2 => &["u", "v"],
            _ => return Err(Error::Dimension),
        };
        if !(1..=3).contains(&N) {
            return Err(Error::Dimension);
        }
        if parameters.len() > 16 {
            return Err(Error::TooManyParameters);
        }
        for (i, &[a, b]) in domain.iter().enumerate() {
            if !contains([a, b], a) || a == b {
                return Err(Error::Domain(i));
            }
        }
        let mut names = axes.to_vec();
        for (i, p) in parameters.iter().enumerate() {
            if !contains(p.bounds, p.value)
                || !parse::identifier(p.name)
                || names.contains(&p.name)
                || parse::function(p.name.as_bytes()).is_some()
            {
                return Err(Error::Parameter(i));
            }
            names.push(p.name);
        }
        let mut code = std::array::from_fn(|_| Vec::new());
        for (component, (slot, s)) in code.iter_mut().zip(source).enumerate() {
            *slot = parse::compile(s, &names, component)?;
        }
        Ok(Self {
            domain,
            parameters: parameters.to_vec(),
            code,
        })
    }

    /// Change one coefficient atomically inside the declared range.
    pub fn set(&mut self, name: &str, value: f64) -> Result<(), Error> {
        let (i, p) = self
            .parameters
            .iter_mut()
            .enumerate()
            .find(|(_, p)| p.name == name)
            .ok_or(Error::UnknownParameter)?;
        if !contains(p.bounds, value) {
            return Err(Error::Parameter(i));
        }
        p.value = value;
        Ok(())
    }

    /// Evaluate each component with finite inputs inside its closed domain.
    pub fn point(&self, at: [f64; D]) -> Result<[f64; N], Error> {
        self.check(at)?;
        self.evaluate(at, |i| self.parameters.get(i).map(|p| p.value), false)
    }

    /// First and second partials. A curve uses u for t and uu for tt.
    pub fn derivatives(&self, at: [f64; D]) -> Result<[Jet; N], Error> {
        self.check(at)?;
        let mut args = at.map(Jet::from);
        args.first_mut().ok_or(Error::Dimension)?.u = 1.;
        if let Some(v) = args.get_mut(1) {
            v.v = 1.;
        }
        self.evaluate(
            args,
            |i| self.parameters.get(i).map(|p| p.value.into()),
            true,
        )
    }

    fn check(&self, at: [f64; D]) -> Result<(), Error> {
        for (i, (range, value)) in self.domain.iter().zip(at).enumerate() {
            if !contains(*range, value) {
                return Err(Error::Domain(i));
            }
        }
        Ok(())
    }

    fn evaluate<T: Value>(
        &self,
        at: [T; D],
        bind: impl Fn(usize) -> Option<T>,
        smooth: bool,
    ) -> Result<[T; N], Error> {
        let mut out = [T::from(0.); N];
        let mut values = [T::from(0.); MAX_NODES];
        for (component, (slot, code)) in out.iter_mut().zip(&self.code).enumerate() {
            for (i, &Node { offset, op }) in code.iter().enumerate() {
                let fail = |reason| Error::Expression {
                    component,
                    offset,
                    reason,
                };
                let get = |j: usize| values.get(j).copied().ok_or_else(|| fail(Reason::Limit));
                let v = match op {
                    Op::Num(x) => T::from(x),
                    Op::Var(j) if j < D => *at.get(j).ok_or(Error::Dimension)?,
                    Op::Var(j) => bind(j - D).ok_or(Error::Parameter(j - D))?,
                    Op::Add(a, b) => get(a)? + get(b)?,
                    Op::Sub(a, b) => get(a)? - get(b)?,
                    Op::Mul(a, b) => get(a)? * get(b)?,
                    Op::Neg(a) => T::from(0.) - get(a)?,
                    Op::Sin(a) => get(a)?.trig().0,
                    Op::Cos(a) => get(a)?.trig().1,
                    Op::Ln(a) => get(a)?.ln_value().map_err(fail)?,
                    Op::Sqrt(a) => get(a)?.sqrt_value(smooth).map_err(fail)?,
                    Op::Exp(a) => get(a)?.exp_value().map_err(fail)?,
                };
                if !v.valid() {
                    return Err(fail(Reason::Numeric));
                }
                *values.get_mut(i).ok_or_else(|| fail(Reason::Limit))? = v;
                *slot = v;
            }
        }
        Ok(out)
    }
}

/// Numeric operations needed to run the same expression in a fit proof.
pub trait Value: Scalar {
    /// The value and any associated derivatives must be finite.
    fn valid(self) -> bool;
    /// Natural logarithm on a strictly positive domain.
    fn ln_value(self) -> Result<Self, Reason>;
    /// Principal square root. Require a positive argument for differentiable charts.
    fn sqrt_value(self, smooth: bool) -> Result<Self, Reason>;
    /// Exponential with checked numerical range.
    fn exp_value(self) -> Result<Self, Reason>;
}
impl Value for f64 {
    fn valid(self) -> bool {
        self.is_finite()
    }
    fn ln_value(self) -> Result<Self, Reason> {
        if self <= 0. {
            return Err(Reason::LogDomain);
        }
        Ok(det::ln(self))
    }
    fn sqrt_value(self, smooth: bool) -> Result<Self, Reason> {
        if self < 0. || (smooth && self == 0.) {
            return Err(Reason::SqrtDomain);
        }
        Ok(det::sqrt(self))
    }
    fn exp_value(self) -> Result<Self, Reason> {
        let y = det::exp(self);
        if y == 0. {
            return Err(Reason::Numeric);
        }
        Ok(y)
    }
}

impl Value for Jet {
    fn valid(self) -> bool {
        self.finite()
    }
    fn ln_value(self) -> Result<Self, Reason> {
        let y = self.value.ln_value()?;
        let d = self.value.recip();
        Ok(self.chain(y, d, -d * d))
    }
    fn sqrt_value(self, _: bool) -> Result<Self, Reason> {
        let y = self.value.sqrt_value(true)?;
        Ok(self.chain(y, 0.5 / y, -0.25 / y / self.value))
    }
    fn exp_value(self) -> Result<Self, Reason> {
        let y = self.value.exp_value()?;
        Ok(self.chain(y, y, y))
    }
}
