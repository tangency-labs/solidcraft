//! The wall in the sheet metal engine (`cargo xtask layers`; #6748; `docs/design/sheet-kinds.md`,
//! "What keeps it from happening again").
//!
//! A sheet metal part is its masters: surfaces in space, and what each edge between them is. The solid
//! and the flat are each built from the masters, and the solid is never built from the flat. #9245 set out
//! to do that, and built the solid by folding the flat. Nothing in the build said so. This check does:
//!
//! - **Crates.** The masters' crate and the solid's builder depend on the workspace crates [`WALL`] lists
//!   and no other, in any dependency kind. The flat's crate ([`FLAT`]) is on neither list, and none of the
//!   three may reach the other side through another crate.
//! - **Kernel calls.** Both use the kernel, and the kernel can flatten curves too
//!   (`solidcraft_kernel::developables`). So each kernel path they name is on [`KERNEL_CALLS`], with what
//!   it is for. A step that needs another call adds its line in the same change, where a reviewer sees it.
//! - **Shapes.** Neither asks what kind of surface a panel is ([`SHAPE_WORDS`]). A route for one shape is
//!   how sheet metal came to have fifteen, and none for a free-form panel. A shape that fails is fixed in
//!   the routine every shape goes through, or refused.
//! - **Names.** Neither renames a dependency, so a kernel call is always written `solidcraft_kernel::…`
//!   and the two lists above see it.
//!
//! A crate's `tests` folder is not read: those tests have to make spheres and tubes to build. A test
//! module inside `src` is read like the rest of the file, so a test that makes a shape goes in `tests`.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use proc_macro2::{TokenStream, TokenTree};

use crate::layers::Crate;

/// The crate that lays a sheet out flat. Until step 59 of the plan it also holds the older sheet records,
/// and the older builder in `crates/doc` folds what it lays out.
pub const FLAT: &str = "solidcraft-feature-sheet-metal";
/// The masters: what the solid and the flat are both built from.
pub const MASTERS: &str = "solidcraft-feature-sheet-masters";
/// The solid's builder.
pub const SOLID: &str = "solidcraft-feature-sheet-solid";

/// Each crate on the near side of the wall, with every workspace crate it may depend on.
pub const WALL: &[(&str, &[&str])] = &[
    (MASTERS, &["solidcraft-kernel", "solidcraft-math", "cad-geom", "cad-values"]),
    (SOLID, &[MASTERS, "solidcraft-kernel", "solidcraft-math", "cad-geom", "cad-values"]),
];

/// Every kernel path the crates of [`WALL`] may name, and what for. None of them flattens a surface, and
/// none is for one shape.
pub const KERNEL_CALLS: &[(&str, &str)] = &[
    ("solidcraft_kernel::Body", "the masters' surface body, and a piece's solid"),
    ("solidcraft_kernel::KernelError", "the kernel's refusal, passed on"),
    ("solidcraft_kernel::query::Query", "which panels an edge joins, and whether the sheet turns there"),
    ("solidcraft_kernel::remove_faces", "one piece's panels, taken from the masters' surface"),
    ("solidcraft_kernel::thicken", "a surface of any shape given the sheet's thickness"),
];

/// Names that tell one kind of surface or curve from another, or read a body's record, which does. Each
/// is part of a name in lower case (`cylinder` is in `cylinder_axial_extent`).
pub const SHAPE_WORDS: &[&str] = &[
    "cylind",
    "conic",
    "sphere",
    "spheric",
    "torus",
    "toroid",
    "nurbs",
    "spline",
    "bezier",
    "planar",
    "plane_normal",
    "is_line",
    "curve_kind",
    "surface_kind",
    "revolution",
    "record",
    "face_plane",
    "face_exact",
    "edge_exact",
    "edge_curve",
    "principal_curvature",
    "straying",
];

/// The same, for names that are part of too many others to look for inside a name (`edge_lines` are the
/// points along an edge of any curve; `edge_line` is the line, if it is one).
const SHAPE_NAMES: &[&str] = &["cone", "cones", "Cone", "Surface", "Curve", "edge_line", "EdgeLine", "FaceExact", "EdgeExact"];

/// The violations in the workspace at `root`, whose crates are `crates`.
pub fn check(crates: &[Crate], root: &Path) -> Result<Vec<String>, String> {
    let mut out = dependencies(crates);
    for (krate, _) in WALL {
        let Some(c) = crates.iter().find(|c| c.name == *krate) else { continue };
        for file in sources(&root.join(&c.path).join("src"))? {
            let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let rel = file.strip_prefix(root).unwrap_or(&file).to_string_lossy().replace('\\', "/");
            out.extend(source(&rel, &text)?);
        }
    }
    out.sort();
    Ok(out)
}

/// The dependencies a crate of [`WALL`] renames (`k = { package = "solidcraft-kernel" }`), from `cargo
/// metadata`'s `meta`. [`source`] looks for the kernel by its own name, and would not see `k::thicken`.
pub fn renamed(meta: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    for p in meta["packages"].as_array().into_iter().flatten() {
        let Some(krate) = p["name"].as_str().filter(|n| WALL.iter().any(|(w, _)| w == n)) else { continue };
        for d in p["dependencies"].as_array().into_iter().flatten() {
            if let (Some(name), Some(key)) = (d["name"].as_str(), d["rename"].as_str()) {
                out.push(format!("{krate} renames its {name} dependency to `{key}`: use it under its own name, so the kernel calls it makes can be read (#6748, xtask/src/sheet_wall.rs)"));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The `.rs` files under `dir`, any depth.
fn sources(dir: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    let (mut out, mut todo) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))? {
            let path = entry.map_err(|e| format!("{}: {e}", d.display()))?.path();
            if path.is_dir() {
                todo.push(path);
            } else if path.extension().is_some_and(|x| x == "rs") {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The dependencies of `crates` that cross the wall, and a crate of the three that is gone.
fn dependencies(crates: &[Crate]) -> Vec<String> {
    let by_name: HashMap<&str, &Crate> = crates.iter().map(|c| (c.name.as_str(), c)).collect();
    let mut out = Vec::new();
    for gone in [MASTERS, SOLID, FLAT].iter().filter(|n| !by_name.contains_key(**n)) {
        out.push(format!(
            "{gone} is not in the workspace: the sheet's masters, its solid and its flat are three crates (#6748, xtask/src/sheet_wall.rs)"
        ));
    }
    for (krate, allowed) in WALL {
        let Some(c) = by_name.get(krate) else { continue };
        for d in c.deps.iter().filter(|d| d.workspace && d.name != c.name && !allowed.contains(&d.name.as_str())) {
            let why = if d.name == FLAT { "a sheet's solid is never built from its flat" } else { "it may depend only on the crates WALL lists" };
            out.push(format!("{krate} depends on {} [{:?}]: {why} (#6748, xtask/src/sheet_wall.rs)", d.name, d.kind));
        }
    }
    for (from, to) in [(MASTERS, FLAT), (SOLID, FLAT), (MASTERS, SOLID), (FLAT, SOLID)] {
        if let Some(via) = reached(&by_name, from, to) {
            out.push(format!("{from} reaches {to} through {via}: a sheet's solid and its flat are built apart, each from the masters (#6748, xtask/src/sheet_wall.rs)"));
        }
    }
    out
}

/// The crate through which `from` builds with `to`, if it does by way of another crate.
fn reached<'a>(by_name: &HashMap<&'a str, &'a Crate>, from: &str, to: &str) -> Option<&'a str> {
    let (mut seen, mut todo) = (BTreeSet::new(), Vec::new());
    let deps =
        |name: &str| by_name.get(name).into_iter().flat_map(|c| c.deps.iter().filter(|d| d.workspace && d.kind != crate::layers::DepKind::Dev));
    todo.extend(deps(from).filter(|d| d.name != to).map(|d| d.name.as_str()));
    while let Some(name) = todo.pop() {
        if !seen.insert(name) {
            continue;
        }
        for d in deps(name) {
            if d.name == to {
                return Some(name);
            }
            todo.push(d.name.as_str());
        }
    }
    None
}

/// What the source `text` of the file `rel` names that it may not.
fn source(rel: &str, text: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for (line, path) in crate::solidcore_paths::file_paths(text, &["solidcraft_kernel".to_owned()], &[]).map_err(|e| format!("{rel}: {e}"))? {
        if !KERNEL_CALLS.iter().any(|(p, _)| path == *p || path.strip_prefix(p).is_some_and(|rest| rest.starts_with("::"))) {
            out.push(format!(
                "{rel}:{line} names `{path}`, which is not a kernel call this crate may use: a sheet's solid is never built from its flat. If the call doesn't flatten and isn't for one shape, add it to KERNEL_CALLS in xtask/src/sheet_wall.rs with what it is for (#6748)"
            ));
        }
    }
    let tokens: TokenStream = text.parse().map_err(|e| format!("{rel}: {e}"))?;
    let mut names = Vec::new();
    identifiers(tokens, &mut names);
    for (line, name) in names {
        let lower = name.to_lowercase();
        if SHAPE_WORDS.iter().any(|w| lower.contains(w)) || SHAPE_NAMES.contains(&name.as_str()) {
            out.push(format!(
                "{rel}:{line} names `{name}`: the sheet's builder doesn't ask what shape a panel is. Fix the routine every shape goes through (#6748, xtask/src/sheet_wall.rs)"
            ));
        }
    }
    Ok(out)
}

/// Every identifier of `tokens` with its line. Comments and strings hold none.
fn identifiers(tokens: TokenStream, out: &mut Vec<(usize, String)>) {
    for t in tokens {
        match t {
            TokenTree::Group(g) => identifiers(g.stream(), out),
            TokenTree::Ident(i) => out.push((i.span().start().line, i.to_string())),
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::{Dep, DepKind};

    const KERNEL: &str = "solidcraft-kernel";

    fn c(name: &str, deps: &[(&str, DepKind)]) -> Crate {
        let deps = deps.iter().map(|(n, k)| Dep { name: (*n).into(), kind: *k, workspace: true, from_solidcore: false }).collect();
        Crate { name: name.into(), path: String::new(), deps }
    }

    /// The three crates as they are, with `extra` dependencies of the solid's builder.
    fn three(extra: &[(&str, DepKind)]) -> Vec<Crate> {
        let mut solid = vec![(MASTERS, DepKind::Normal), (KERNEL, DepKind::Normal)];
        solid.extend_from_slice(extra);
        vec![c(KERNEL, &[]), c(MASTERS, &[(KERNEL, DepKind::Normal)]), c(SOLID, &solid), c(FLAT, &[(KERNEL, DepKind::Normal)])]
    }

    #[test]
    fn the_solid_may_not_depend_on_the_flat_in_any_kind() {
        assert_eq!(dependencies(&three(&[])), Vec::<String>::new());
        for kind in [DepKind::Normal, DepKind::Dev, DepKind::Build] {
            let v = dependencies(&three(&[(FLAT, kind)]));
            assert!(v.iter().any(|v| v.contains("never built from its flat")), "{kind:?}: {v:?}");
        }
        assert_eq!(dependencies(&three(&[("solidcraft-doc", DepKind::Normal)])).len(), 1, "nor on a crate the list doesn't have");
    }

    #[test]
    fn nor_reach_it_through_another_crate() {
        let mut g = three(&[]);
        g[0] = c(KERNEL, &[("solidcraft-between", DepKind::Normal)]);
        g.push(c("solidcraft-between", &[(FLAT, DepKind::Normal)]));
        let v = dependencies(&g);
        assert!(v.iter().any(|v| v.starts_with(SOLID) && v.contains("through solidcraft-between")), "{v:?}");
    }

    #[test]
    fn the_flat_may_not_depend_on_the_solid() {
        let mut g = three(&[]);
        g[3] = c(FLAT, &[("solidcraft-between", DepKind::Normal)]);
        g.push(c("solidcraft-between", &[(SOLID, DepKind::Normal)]));
        assert!(dependencies(&g).iter().any(|v| v.starts_with(FLAT) && v.contains(SOLID)));
    }

    #[test]
    fn a_wall_with_a_crate_gone_fails() {
        let g: Vec<Crate> = three(&[]).into_iter().filter(|c| c.name != SOLID).collect();
        assert!(dependencies(&g).iter().any(|v| v.starts_with(SOLID) && v.contains("not in the workspace")));
    }

    #[test]
    fn a_kernel_call_that_flattens_fails_and_a_listed_one_passes() {
        let ok = "use solidcraft_kernel::Body;\nfn f(b: &Body) { let _ = solidcraft_kernel::thicken(b, 2.0, false); }";
        assert_eq!(source("a.rs", ok).unwrap(), Vec::<String>::new());
        for bad in [
            "use solidcraft_kernel::developables::flatten_curves;",
            "use solidcraft_kernel::{Body, developables};",
            "use solidcraft_kernel::developables as d;",
            "use solidcraft_kernel as k;",
            "use solidcraft_kernel::*;",
            "fn f() { solidcraft_kernel::developables::chart_point(); }",
        ] {
            let v = source("a.rs", bad).unwrap();
            assert_eq!(v.len(), 1, "{bad}: {v:?}");
            assert!(v[0].starts_with("a.rs:1 ") && v[0].contains("never built from its flat"), "{v:?}");
        }
    }

    #[test]
    fn asking_what_shape_a_panel_is_fails() {
        for bad in [
            "fn f(q: Q) { q.cylinder_axial_extent(0, 1.0); }",
            "fn f(b: B) { b.faces(0.1)[0].plane_normal; }",
            "fn f(s: S) -> bool { matches!(s, Surface::Plane { .. }) }",
            "fn f(b: B) { b.try_record(); }",
            "fn f(b: &solidcraft_kernel::Body) -> bool { b.face_plane(0).is_some() }",
            "fn f(b: &solidcraft_kernel::Body) { b.edge_curve(0).map(|e| e.kind()); }",
            "fn f(b: &solidcraft_kernel::Body) -> bool { b.edge_line(0).is_some() }",
        ] {
            assert!(!source("a.rs", bad).unwrap().is_empty(), "{bad}");
        }
        let words = "// a cylinder, a sphere and a cone\n/// a torus\nfn f() -> &'static str { \"a planar panel\" }";
        assert_eq!(source("a.rs", words).unwrap(), Vec::<String>::new(), "comments and messages may name them");
        let points = "fn f(b: &solidcraft_kernel::Body) { b.edge_lines(); }";
        assert_eq!(source("a.rs", points).unwrap(), Vec::<String>::new(), "the points along an edge are of any curve");
    }

    #[test]
    fn a_renamed_dependency_fails_in_the_two_crates_and_nowhere_else() {
        let deps = serde_json::json!([{"name": KERNEL, "rename": "k"}, {"name": "cad-geom"}]);
        let meta = serde_json::json!({"packages": [{"name": SOLID, "dependencies": deps}, {"name": FLAT, "dependencies": deps}]});
        let got = renamed(&meta);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].starts_with(SOLID) && got[0].contains("renames its solidcraft-kernel dependency to `k`"), "{got:?}");
    }
}
