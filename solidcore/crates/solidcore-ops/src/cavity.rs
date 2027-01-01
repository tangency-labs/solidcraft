//! The hollows of a body and how wide the widest way out of each is ([`Body::cavities`]): the
//! kernel's search ([`solidcore::query::way_out`]) with its faces named by an [`Order`] and its
//! places as plain numbers, with outlines to draw them by.

use solidcore::math::{Point3, Vec3};
use solidcore::query::way_out as kernel;

use crate::body::Body;
use crate::order::Order;
use crate::session::{with_body, Answer};
use crate::{Error, Result};

pub use kernel::Verdict;

impl Answer for kernel::Cavities {}

/// Where the widest way out of a hollow is narrowest.
#[derive(Clone, Debug, PartialEq)]
pub struct Opening {
    /// The middle of the largest ball that passes there.
    pub at: [f64; 3],
    /// The way there, unit length, towards the outside.
    pub along: [f64; 3],
    /// That ball's diameter.
    pub width: f64,
    /// A ball this wide gets out: proved.
    pub at_least: f64,
    /// The ball's circle across the way, for drawing; its first point again at the end.
    pub rim: Vec<[f64; 3]>,
}

/// A hollow of a body.
#[derive(Clone, Debug, PartialEq)]
pub struct Cavity {
    /// Its way out against the width asked for.
    pub verdict: Verdict,
    /// The middle and the diameter of the largest ball found with room in it.
    pub ball: Option<([f64; 3], f64)>,
    /// Three circles of that ball, square to each other, for drawing.
    pub outline: Vec<Vec<[f64; 3]>>,
    /// `None` for a sealed one, and where no way was found.
    pub opening: Option<Opening>,
    /// No ball wider than this gets out: proved. `None` where that is not known.
    pub at_most: Option<f64>,
    /// The faces round a sealed one, as the order names them.
    pub faces: Vec<usize>,
}

/// The hollows of a body ([`Body::cavities`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Cavities {
    /// The sealed ones first, then the open ones from the largest ball down.
    pub list: Vec<Cavity>,
    /// Hollows without room for a ball of this diameter are not looked for, sealed ones aside.
    pub smallest: f64,
    /// Whether the search came to its end: else a hollow may be missing.
    pub complete: bool,
}

fn circle(at: Point3, along: Vec3, width: f64) -> Vec<[f64; 3]> {
    kernel::ring(at, along, width)
        .into_iter()
        .map(Vec3::to_array)
        .collect()
}

fn cavity(found: kernel::Cavity, order: &Order) -> Cavity {
    let index = |f| order.faces.iter().position(|o| *o == f);
    Cavity {
        verdict: found.verdict,
        ball: found.ball.map(|(at, width)| (at.to_array(), width)),
        outline: found.ball.map_or_else(Vec::new, |(at, width)| {
            [Vec3::X, Vec3::Y, Vec3::Z]
                .map(|along| circle(at, along, width))
                .into()
        }),
        opening: found.opening.map(|o| Opening {
            at: o.at.to_array(),
            along: o.along.to_array(),
            width: o.width,
            at_least: o.at_least,
            rim: circle(o.at, o.along, o.width),
        }),
        at_most: found.at_most,
        faces: found.faces.into_iter().filter_map(index).collect(),
    }
}

impl Body {
    /// The hollows of this solid, and whether a ball of diameter `width` gets out of each along
    /// some way ([`solidcore::query::way_out::cavities`]): the regions it closes all round, and the
    /// open ones larger than their way out. On the exact trimmed faces, never a mesh. `order` is
    /// the body's own. The body is only read.
    ///
    /// # Errors
    /// [`Error::Argument`] for a `width` that is not finite and above 0; [`Error::Refused`] for a
    /// body without material (a sheet); [`Error::Cancelled`] when the token over the call stops it;
    /// any other kernel error.
    pub fn cavities(&self, order: &Order, width: f64) -> Result<Cavities> {
        if !(width.is_finite() && width > 0.0) {
            return Err(Error::Argument);
        }
        let found = with_body("cavities", self, |k, b| kernel::cavities(k, b, width))?;
        Ok(Cavities {
            list: found.list.into_iter().map(|c| cavity(c, order)).collect(),
            smallest: found.smallest,
            complete: found.complete,
        })
    }
}
