//! The route: which kernel each operation is asked of first (`docs/design/kernel-layer.md` §8,
//! "Selection"; §12, step 14).
//!
//! A route names a kernel for the whole run (`first`, what `SOLIDCRAFT_KERNEL` sets) and, per
//! operation, a kernel that wins over it (`SOLIDCRAFT_KERNEL_ROUTE=fillet=alt,boolean=solidcore`).
//! An operation is named as [`OpKind::name`] spells it; an operation the router asks by another
//! name (a surface operation with no [`OpKind`] of its own) follows `first`. `solidcore` as an
//! operation's kernel keeps that operation on solidcore whatever `first` says. The empty route,
//! the one every build we ship runs, asks no other kernel: everything runs on solidcore.
//!
//! The route is read once at start and kept for the run: switching kernels takes a restart (§11).
//! A design records the route it was built on in this spelling ([`Route::spelling`], §5).

use std::collections::BTreeMap;

use crate::OpKind;

/// The kernel we ship, as a route names it.
pub const SOLIDCORE: &str = "solidcore";

/// Which kernel each operation is asked of first. See the module documentation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Route {
    /// The kernel asked first for every operation `ops` does not name; `None`: solidcore.
    pub first: Option<String>,
    /// Per operation (by [`OpKind::name`]), the kernel asked first for it; [`SOLIDCORE`] keeps
    /// it on solidcore.
    pub ops: BTreeMap<String, String>,
}

/// A part of a route's text that names nothing this route can use: logged once by the caller and
/// left out, never a reason to stop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ignored {
    /// The part as written.
    pub part: String,
    /// Why it was left out.
    pub why: &'static str,
}

impl Route {
    /// The route that asks `kernel` first for every operation (`SOLIDCRAFT_KERNEL=<kernel>`):
    /// empty for solidcore or no name.
    pub fn first(kernel: Option<&str>) -> Route {
        let first = kernel.map(str::trim).filter(|k| !k.is_empty() && *k != SOLIDCORE).map(str::to_owned);
        Route { first, ops: BTreeMap::new() }
    }

    /// A route from its text, `op=kernel` pairs split by commas, `*` for every operation
    /// (`fillet=alt,boolean=solidcore,*=alt`), with what it left out: a pair that is not
    /// `name=kernel`, or names an operation the router never asks by.
    pub fn parse(text: &str) -> (Route, Vec<Ignored>) {
        let mut route = Route::default();
        let mut ignored = Vec::new();
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let Some((op, kernel)) = part.split_once('=').map(|(o, k)| (o.trim(), k.trim())) else {
                ignored.push(Ignored { part: part.to_owned(), why: "not op=kernel" });
                continue;
            };
            if kernel.is_empty() {
                ignored.push(Ignored { part: part.to_owned(), why: "no kernel named" });
            } else if op == "*" {
                route.first = (kernel != SOLIDCORE).then(|| kernel.to_owned());
            } else if OpKind::ALL.iter().any(|k| k.name() == op) {
                route.ops.insert(op.to_owned(), kernel.to_owned());
            } else {
                ignored.push(Ignored { part: part.to_owned(), why: "no such operation" });
            }
        }
        (route, ignored)
    }

    /// This route with `over`'s choices on top: its `first` when it names one, and each of its
    /// operations. How the layers combine: the shipped route, then `SOLIDCRAFT_KERNEL`, then
    /// `SOLIDCRAFT_KERNEL_ROUTE`, then a route file.
    #[must_use]
    pub fn with(mut self, over: Route) -> Route {
        if over.first.is_some() {
            self.first = over.first;
        }
        self.ops.extend(over.ops);
        self
    }

    /// The kernel asked first for operation `op` (as [`OpKind::name`] or the router's own name
    /// for it spells it); `None`: solidcore runs it.
    pub fn kernel_for(&self, op: &str) -> Option<&str> {
        match self.ops.get(op) {
            Some(kernel) => (kernel != SOLIDCORE).then_some(kernel.as_str()),
            None => self.first.as_deref(),
        }
    }

    /// Whether every operation runs on solidcore: no kernel first, none per operation.
    pub fn is_all_solidcore(&self) -> bool {
        self.first.is_none() && self.ops.values().all(|k| k == SOLIDCORE)
    }

    /// Every kernel the route names besides solidcore, once each, in order.
    pub fn kernels(&self) -> Vec<&str> {
        let mut out: Vec<&str> =
            self.first.iter().map(String::as_str).chain(self.ops.values().map(String::as_str)).filter(|k| *k != SOLIDCORE).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The route as a design and a report record it (§5): each operation by name, `*` for the
    /// kernel asked first for the rest. Empty for the all-solidcore route, so a design built on
    /// it records nothing. A pin to solidcore is kept where a kernel is asked first, since it
    /// changes what runs; without one it says nothing and is left out.
    pub fn spelling(&self) -> BTreeMap<String, String> {
        if self.is_all_solidcore() {
            return BTreeMap::new();
        }
        let mut out: BTreeMap<String, String> =
            self.ops.iter().filter(|(_, k)| self.first.is_some() || *k != SOLIDCORE).map(|(o, k)| (o.clone(), k.clone())).collect();
        if let Some(first) = &self.first {
            out.insert("*".to_owned(), first.clone());
        }
        out
    }

    /// The route back from its [`spelling`](Route::spelling), with what it left out.
    pub fn from_spelling(spelling: &BTreeMap<String, String>) -> (Route, Vec<Ignored>) {
        let text: Vec<String> = spelling.iter().map(|(o, k)| format!("{o}={k}")).collect();
        Route::parse(&text.join(","))
    }

    /// The route in words, for a report's line: `all solidcore`, or `alt first (boolean on
    /// solidcore), solidcore the rest`, or `fillet on alt, solidcore the rest`.
    pub fn words(&self) -> String {
        if self.is_all_solidcore() {
            return "all solidcore".to_owned();
        }
        let on =
            |want: &dyn Fn(&str) -> bool| -> Vec<String> { self.ops.iter().filter(|(_, k)| want(k)).map(|(o, k)| format!("{o} on {k}")).collect() };
        match &self.first {
            Some(first) => {
                let other = on(&|k| k != first);
                if other.is_empty() {
                    format!("{first} first, solidcore the rest")
                } else {
                    format!("{first} first ({}), solidcore the rest", other.join(", "))
                }
            }
            None => format!("{}, solidcore the rest", on(&|k| k != SOLIDCORE).join(", ")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ops(route: &Route) -> Vec<(&str, Option<&str>)> {
        ["fillet", "boolean", "extrude", "surface_morph"].into_iter().map(|op| (op, route.kernel_for(op))).collect()
    }

    /// The empty route and `SOLIDCRAFT_KERNEL=solidcore` ask no other kernel; a kernel named
    /// first is asked for every operation, named per operation only for that one.
    #[test]
    fn a_route_names_the_kernel_each_operation_is_asked_of() {
        assert!(Route::default().is_all_solidcore());
        assert_eq!(Route::first(Some(" solidcore ")), Route::default());
        assert_eq!(Route::first(Some("")), Route::default());
        let alt = Route::first(Some("alt"));
        assert_eq!(ops(&alt), [("fillet", Some("alt")), ("boolean", Some("alt")), ("extrude", Some("alt")), ("surface_morph", Some("alt"))]);
        let (only, ignored) = Route::parse("fillet=alt");
        assert!(ignored.is_empty());
        assert_eq!(ops(&only), [("fillet", Some("alt")), ("boolean", None), ("extrude", None), ("surface_morph", None)]);
        assert_eq!(only.kernels(), ["alt"]);
    }

    /// Per-operation choices win over the kernel asked first, `solidcore` pins an operation, `*`
    /// sets the first, and the layers combine in order.
    #[test]
    fn per_operation_choices_win_and_layers_combine() {
        let (route, ignored) = Route::parse(" fillet = probe , boolean=solidcore,*=alt ");
        assert!(ignored.is_empty(), "{ignored:?}");
        assert_eq!(ops(&route), [("fillet", Some("probe")), ("boolean", None), ("extrude", Some("alt")), ("surface_morph", Some("alt"))]);
        assert_eq!(route.kernels(), ["alt", "probe"]);
        let layered = Route::first(Some("alt")).with(Route::parse("boolean=solidcore").0).with(Route::parse("extrude=probe").0);
        assert_eq!(ops(&layered), [("fillet", Some("alt")), ("boolean", None), ("extrude", Some("probe")), ("surface_morph", Some("alt"))]);
        let back_to_solidcore = Route::first(Some("alt")).with(Route::parse("*=solidcore").0);
        assert_eq!(back_to_solidcore.first.as_deref(), Some("alt"), "`*=solidcore` names no kernel first, so it does not override one");
    }

    /// What a route cannot use is left out and said, never a reason to stop.
    #[test]
    fn what_a_route_cannot_use_is_left_out_and_said() {
        let (route, ignored) = Route::parse("filet=alt,boolean,extrude=,fillet=alt");
        assert_eq!(ops(&route)[0], ("fillet", Some("alt")));
        let why: Vec<(&str, &str)> = ignored.iter().map(|i| (i.part.as_str(), i.why)).collect();
        assert_eq!(why, [("filet=alt", "no such operation"), ("boolean", "not op=kernel"), ("extrude=", "no kernel named")]);
    }

    /// A design records the route it was built on and reads it back the same; the all-solidcore
    /// route records nothing, and a pin to solidcore is kept only where it changes what runs.
    #[test]
    fn a_route_is_spelled_for_a_design_and_read_back() {
        assert!(Route::default().spelling().is_empty());
        assert!(Route::parse("boolean=solidcore").0.spelling().is_empty());
        let (route, _) = Route::parse("*=alt,boolean=solidcore,fillet=probe");
        let spelled = route.spelling();
        let want: BTreeMap<String, String> =
            [("*", "alt"), ("boolean", "solidcore"), ("fillet", "probe")].into_iter().map(|(a, b)| (a.to_owned(), b.to_owned())).collect();
        assert_eq!(spelled, want);
        assert_eq!(Route::from_spelling(&spelled), (route.clone(), Vec::new()));
        assert_eq!(route.words(), "alt first (boolean on solidcore, fillet on probe), solidcore the rest");
        assert_eq!(Route::first(Some("loopback")).words(), "loopback first, solidcore the rest");
        assert_eq!(Route::parse("fillet=alt").0.words(), "fillet on alt, solidcore the rest");
        assert_eq!(Route::default().words(), "all solidcore");
    }
}
