//! A length that varies between places, as the surface tools' handlers read it: the one way for
//! every tool that takes `{"sizes": [{"at": [x, y, z], "size": length}, …]}` ([`crate::schema::sizes`]).

use serde_json::{Map, Value};
use solidcraft_doc::expr::Kind;
use solidcraft_doc::{Expr, SizePlaces};

use super::features::check_expr;
use crate::params::bad;
use crate::schema::sizes::sizes;
use crate::{Result, Session};

/// `given` as a feature saves it: its own size, the one at the first place, and the places where
/// there is another (`None` where every size given is the same). `at` is the parameter's name and
/// `places` says where the places go, for messages.
pub(super) fn varying_size(s: &Session, given: &Map<String, Value>, at: &str, places: &str, cmd: &str) -> Result<(Expr, Option<SizePlaces>)> {
    let given = sizes(given, places).map_err(|problem| bad(cmd, format!("`{at}`: {problem}")))?;
    for (i, (_, size)) in given.iter().enumerate() {
        check_expr(s, size, Kind::Length, cmd, &format!("{at}.sizes[{i}].size"))?;
    }
    SizePlaces::of_given(given).ok_or_else(|| bad(cmd, format!("`{at}` needs `sizes`")))
}
