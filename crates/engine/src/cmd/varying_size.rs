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
    let given = s.doc.with_design_unit(&given, Kind::Length);
    let mm = |e: &str| is_literal(e).then(|| s.doc.eval(e, Kind::Length).ok()).flatten();
    match (mm(&given), mm(stored)) {
        (Some(given), Some(stored)) => (given - stored).abs() <= 1e-9,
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
}
