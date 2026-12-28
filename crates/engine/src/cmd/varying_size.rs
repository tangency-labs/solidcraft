//! A length that varies between places, as the surface tools' handlers read it: the one way for
//! every tool that takes `{"sizes": [{"at": [x, y, z], "size": length}, …]}` ([`crate::schema::sizes`]).

use serde_json::{Map, Value, json};
use solidcraft_doc::expr::{Kind, is_literal};
use solidcraft_doc::{Expr, SizePlaces};

use super::features::check_expr;
use crate::params::bad;
use crate::schema::sizes::sizes;
use crate::{Result, Session};

/// `given` as a feature saves it: its own size, the one at the first place, and the places. `at`
/// is the parameter's name and `places` says where the places go, for messages.
pub(super) fn varying_size(s: &Session, given: &Map<String, Value>, at: &str, places: &str, cmd: &str) -> Result<(Expr, SizePlaces)> {
    let given = sizes(given, places).map_err(|problem| bad(cmd, format!("`{at}`: {problem}")))?;
    for (i, (_, size)) in given.iter().enumerate() {
        check_expr(s, size, Kind::Length, cmd, &format!("{at}.sizes[{i}].size"))?;
    }
    SizePlaces::of_given(given).ok_or_else(|| bad(cmd, format!("`{at}` needs `sizes`")))
}

/// Whether `given`, what an edit has for a feature's one length, leaves it at the `stored` one, so
/// that the feature's other lengths stay too. A bare number given is in the design's units, as
/// the command reads it, where a stored one is millimetres: `5` is not a stored `5` in an inch
/// design. Two plain lengths are compared as lengths (`0.5 cm` is a stored `5`), anything else as
/// it is written.
pub(super) fn is_stored_length(s: &Session, given: Option<&Value>, stored: &Expr) -> bool {
    let Some(given) = given.and_then(|given| crate::params::expr(&json!({ "length": given }), "length")) else { return false };
    compared(s, &given, stored, |given, stored| (given - stored).abs() <= 1e-9)
}

/// Whether `given`, read as in [`is_stored_length`], is the `stored` length itself, however it is
/// written (`0.5 cm` is a stored `5`), and not one near it: two sizes a little apart at two places
/// near each other are far apart on a face that goes on past them.
pub(super) fn is_same_length(s: &Session, given: &Expr, stored: &Expr) -> bool {
    // (a unit is a factor, which rounds)
    compared(s, given, stored, |given, stored| (given - stored).abs() <= 4.0 * f64::EPSILON * given.abs())
}

/// `near` of `given`, in the design's units, and the `stored` length, in mm, where both are plain
/// lengths; else whether they are written the same.
fn compared(s: &Session, given: &str, stored: &Expr, near: impl Fn(f64, f64) -> bool) -> bool {
    let given = s.doc.with_design_unit(given, Kind::Length);
    let mm = |e: &str| is_literal(e).then(|| s.doc.eval(e, Kind::Length).ok()).flatten();
    match (mm(&given), mm(stored)) {
        (Some(given), Some(stored)) => near(given, stored),
        _ => given.trim() == stored.trim(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A length an edit gives is read in the design's units and a stored one in millimetres:
    /// `5` leaves a stored `5` in a millimetre design alone, where `5 mm` does in any. 5 mm is
    /// 0.5 cm, and 1 in is 25.4 mm. An expression is the stored one only as it is written, and
    /// a value that is no length never is.
    #[test]
    fn a_length_given_is_read_in_the_designs_units() {
        for (units, given, stored, same) in [
            ("mm", json!(5), "5", true),
            ("mm", json!("5 mm"), "5", true),
            ("mm", json!("0.5 cm"), "5", true),
            ("mm", json!(5), "5 in", false),
            ("mm", json!(6), "5", false),
            ("in", json!(5), "5", false),
            ("in", json!("5"), "5", false),
            ("in", json!("5 mm"), "5", true),
            ("in", json!(5), "5 in", true),
            ("in", json!(1), "25.4", true),
            ("in", json!(0), "0", true),
            ("in", json!("w"), "w", true),
            ("mm", json!("w"), "5", false),
            ("mm", json!("5"), "w", false),
            ("mm", json!(true), "5", false),
        ] {
            let mut s = Session::default();
            s.execute("document.units", &json!({ "units": units })).unwrap();
            s.execute("parameters.add", &json!({"name": "w", "expression": "5 mm"})).unwrap();
            assert_eq!(is_stored_length(&s, Some(&given), &Expr::new(stored)), same, "{given} for {stored} in {units}");
        }
        assert!(!is_stored_length(&Session::default(), None, &Expr::new("5")));
    }

    /// One length in two units is the same one, `0.7 in` and 17.78 mm too, which round apart; one
    /// 5e-10 mm longer is stored for an edit, and not the same.
    #[test]
    fn a_length_a_little_longer_is_not_the_same() {
        let s = Session::default();
        for (given, stored, same) in
            [("1", "1", true), ("0.1 cm", "1", true), ("0.7 in", "17.78", true), ("1.0000000005", "1", false), ("0", "0", true)]
        {
            let (given, stored) = (Expr::new(given), Expr::new(stored));
            assert_eq!(is_same_length(&s, &given, &stored), same, "{given} for {stored}");
            assert!(is_stored_length(&s, Some(&json!(given.as_str())), &stored), "{given} for {stored}");
        }
    }
}
