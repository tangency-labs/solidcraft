//! How far one curve lies from another, all along it: two edges or two free curves compared, each
//! given as the pieces it is made of. The stations, the nearest points, the stretches compared and
//! the mean are the kernel's ([`solidcore::query::curves_apart::curves_apart`]), on the exact curves.
//! Ops checks the inputs and converts.

use solidcore::eval::Curve as KRecord;
use solidcore::query::curves_apart as q;
use solidcore::SolidError;
use solidcore_convert::record_vec3;
use solidcore_record::brep::{check_curve, check_interval, Budget, Curve};

use crate::session::run;
use crate::{Error, Result};

pub use solidcore_record::curve_query::{ApartAsked, ApartStation, CurvesApart};

impl crate::session::Answer for CurvesApart {}

/// The pieces of a curve, in any order: each a record curve and an interval of its parameter.
fn pieces(of: &[(Curve, [f64; 2])]) -> Result<Vec<(KRecord, [f64; 2])>> {
    of.iter()
        .map(|(curve, interval)| {
            if check_curve(curve, &mut Budget::input()).is_err()
                || check_interval(interval, curve.natural()).is_err()
            {
                return Err(Error::Argument);
            }
            let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
            Ok((record, *interval))
        })
        .collect()
}

/// How far curve `a` lies from curve `b` all along `a` ([`CurvesApart`]), each the pieces it is made
/// of in any order: a piece's ends that meet no other piece's are the curve's ends, past which
/// nothing is compared. The distance has no sign.
///
/// # Errors
/// [`Error::Argument`] for a curve or an interval the record or the kernel's constructors refuse, a
/// curve without a piece, a first one without a length, or an `asked` that is no length; the
/// kernel's status otherwise (a traced intersection curve, which has no constructor yet);
/// [`Error::Cancelled`] when the token over the call stops it.
pub fn curves_apart(
    a: &[(Curve, [f64; 2])],
    b: &[(Curve, [f64; 2])],
    asked: ApartAsked,
) -> Result<CurvesApart> {
    let (a, b) = (pieces(a)?, pieces(b)?);
    let asked = q::ApartAsked {
        spacing: asked.spacing,
        past: asked.past,
        within: asked.within,
    };
    run("curves_apart::curves_apart", |k| {
        let found = match q::curves_apart(k, &a, &b, &asked) {
            Ok(found) => found,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        Ok(Ok(CurvesApart {
            stations: found
                .stations
                .iter()
                .map(|s| ApartStation {
                    piece: s.piece,
                    step: s.step,
                    point: record_vec3(s.point),
                    foot: record_vec3(s.foot),
                    distance: s.distance,
                    compared: s.compared,
                })
                .collect(),
            largest: found.largest,
            mean: found.mean,
            length: found.length,
            compared: found.compared,
            spacing: found.spacing,
        }))
    })?
}
