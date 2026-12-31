//! Dependency layering rules (plan/architecture.md §3).
//!
//! Adapted from CADCraft's xtask (MIT OR Apache-2.0), see ATTRIBUTION.md.
//!
//! The rule engine works on a small, metadata-independent model so it can be
//! unit-tested; `from_metadata` builds that model from `cargo metadata`.

use serde_json::Value;

/// Where a workspace crate sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Regular layered crate.
    Layer(u8),
    /// Layer 0, and additionally may depend on no workspace crate at all.
    Standalone,
    /// Test tooling: may depend on anything up to L5 (it sits at L6 for rule
    /// purposes); other crates may use it only as a dev-dependency.
    Testkit,
    /// Binaries and build tooling: exempt from the rules.
    Exempt,
    /// Crates other front ends use too, kept extractable while they live here: they may depend
    /// on other shared crates and on external crates (UI toolkits included) only. solidcore and
    /// solidcore-record are git dependencies, not workspace members, so they count as external.
    /// Any crate may depend on a shared crate; `cargo xtask shared` builds each on its own.
    Shared,
}

impl Class {
    fn layer(self) -> Option<u8> {
        match self {
            Class::Layer(l) => Some(l),
            Class::Standalone => Some(0),
            Class::Testkit => Some(6),
            // Shared crates sit outside the layer order; `check` handles them before it asks.
            Class::Exempt | Class::Shared => None,
        }
    }
}

/// The layering table. Names are package names without the `solidcraft-`
/// prefix.
pub const TABLE: &[(&str, Class)] = &[
    // SolidCraft's shared maths on plain values: every feature crate's, and no kernel's (cad-values only)
    ("math", Class::Layer(0)),
    ("geom", Class::Layer(0)),
    ("kernel-services", Class::Layer(0)),
    // the kernel interface: the trait a kernel's adapter implements (docs/design/kernel-layer.md); solidcore-record only
    ("kernel-api", Class::Layer(0)),
    // a tiny kernel of its own built against kernel-api alone, proving an adapter outside the tree can hold bodies (PROBE_CRATES); tests only
    ("kernel-probe", Class::Testkit),
    // scx's adapter to the kernel interface, on kernel-api and scx's own crates; only the
    // composition root names it, behind a feature (ROOT_KERNELS)
    ("kernel-scx", Class::Layer(1)),
    // the derive macros (proc-macro, no workspace dependencies)
    ("derive", Class::Standalone),
    // `msg!`: message ids checked against the English catalog at compile time (proc-macro, no
    // workspace dependencies)
    ("ui-text-macros", Class::Standalone),
    // `#[plugin]`: UI kit functions a plugin panel may call (proc-macro, no workspace dependencies)
    ("ui-kit-macros", Class::Shared),
    // the 3Dconnexion driver's client API on macOS (no workspace dependencies)
    ("3dx-client", Class::Standalone),
    // security-scoped bookmarks for the Mac App Store build (no workspace dependencies; #26091)
    ("bookmarks", Class::Standalone),
    // the profiler: timed spans for every layer, the kernel's calls to commands (no workspace dependencies)
    ("profile", Class::Standalone),
    // a saved design's picture and summary for file browsers, read without the kernel (format only)
    ("design-preview", Class::Layer(0)),
    // a picture file's header and EXIF orientation, for doc and render alike (no workspace dependencies)
    ("image-orientation", Class::Standalone),
    ("sketch", Class::Layer(1)),
    // one crate a feature area: SolidCraft's own code on plain values and the shared maths, reaching the
    // kernel only through the adapter's router (above it in the same layer, INTRA_LAYER_ORDER)
    ("feature-sheet-metal", Class::Layer(1)),
    ("feature-cam", Class::Layer(1)),
    // Forms: editable subdivision cages, their fitting, Match and pipes, on geom alone (its kernel
    // services through geom), so the kernel adapter's tests can build Form cages
    ("feature-forms", Class::Layer(1)),
    ("feature-cell-grid", Class::Layer(1)),
    ("feature-contact", Class::Layer(1)),
    ("feature-drawing", Class::Layer(1)),
    ("feature-fabrication", Class::Layer(1)),
    ("feature-frames", Class::Layer(1)),
    ("feature-holes", Class::Layer(1)),
    // the 3D Brush's ink: strokes laid on model faces, and its shapes
    ("feature-ink", Class::Layer(1)),
    // the 3D Brush shapes: the ink strokes of a line, an arrow, a rectangle or an ellipse
    ("feature-ink-shapes", Class::Layer(1)),
    ("feature-route", Class::Layer(1)),
    ("feature-shaft-spline", Class::Layer(1)),
    ("feature-mesh-fit", Class::Layer(1)),
    // tolerance analysis on plain numbers: no kernel, no document
    ("feature-tolerance", Class::Layer(1)),
    ("feature-plastic", Class::Layer(1)),
    // weld symbols and their drawing, on geom's shapes; spot, seam and projection weld bodies through the kernel adapter
    ("feature-weld", Class::Layer(1)),
    // the curved-face weld bead builder feature-weld calls, through the kernel adapter (welds #35311: its maths
    // moves to solidcore in a later pass)
    ("weld-curved", Class::Layer(1)),
    // the older wrapper over solidcore, which the adapter still calls for the families not yet on solidcore-ops
    ("smlib", Class::Layer(1)),
    // STEP (ISO 10303) exchange structure and geometry, no modelling backend
    ("step", Class::Layer(1)),
    // solidcore's adapter to the kernel interface (docs/design/kernel-layer.md §12 step 10): the only
    // crate besides smlib that reaches solidcore beyond its record types; only the router names it
    ("kernel-solidcore", Class::Layer(1)),
    // the kernel router: the app's one door to a kernel; names no solidcore crate itself
    ("kernel", Class::Layer(1)),
    ("render", Class::Layer(1)),
    // multibody dynamics (rigid bodies, joints, forces, time integration; geom only)
    ("dynamics", Class::Layer(1)),
    ("doc", Class::Layer(2)),
    ("io", Class::Layer(3)),
    // the stable snapshot analysis tools read designs through (reads designs with io)
    ("exchange", Class::Layer(3)),
    // the one boundary to cadmpeg (RFC 0021): FreeCAD, Rhino, OpenUSD and IGES files read into records
    ("cadmpeg", Class::Layer(3)),
    ("engine", Class::Layer(4)),
    // command families in crates of their own, each built on the engine, and the crate that hands
    // every family to the engine for each program (solidcraft_engine_app::install)
    ("engine-cam", Class::Layer(4)),
    ("engine-app", Class::Layer(4)),
    ("ui-egui", Class::Layer(5)),
    ("gpu", Class::Layer(5)),
    ("mcp", Class::Layer(5)),
    ("testkit", Class::Testkit),
    // App-agnostic plugin contracts and the component runtime (RFC 0002 §6b).
    ("craft-plugin", Class::Shared),
    ("craft-plugin-wasm", Class::Shared),
    // the one embedded script runtime: Rhai in a sandbox, app-agnostic like craft-plugin (docs/design/scripting.md)
    ("craft-script", Class::Shared),
    // the sRGB transfer rule and the surface-analysis palette, read by the renderer and the theme (#13291)
    ("color", Class::Shared),
    // palette-role icon SVG parsing shared by the renderer and plugin validation (no UI toolkit)
    ("icon-svg", Class::Shared),
    // length display: a millimetre value in a design unit with its decimal places (no dependencies)
    ("display-units", Class::Shared),
    // the widget handle and rect registry UI components publish into and scenarios/the control channel read (#12936)
    ("ui-registry", Class::Shared),
    // message catalogs' machinery and bidirectional text: lookup, formatting, language choice (#13290)
    ("ui-text", Class::Shared),
    // the MCP server machinery: JSON-RPC over stdio, lifecycle, tool schemas and argument checks; apps register their tools (#12947)
    ("mcp-server", Class::Shared),
    // versioned file formats: the format tag, the version registry and its upgrade, a newer file told; apps register their versions
    ("format", Class::Shared),
    // the token contract UI components draw with: light and dark tokens, colour vision, tab accents, theme state (#13304)
    ("theme", Class::Shared),
    // 3D mouse descriptors, reports and calibration (no workspace dependencies; the apps read the device); shared so FieldCraft reads devices the same way, through the kit (#23205)
    ("space-mouse", Class::Shared),
    // the UI kit and its components (ribbon, app bar, history and navigation bars, view compass, window chrome, theme files), drawn from host data (#14251)
    ("ui-kit", Class::Shared),
    // the app-neutral panel placement core: panels by id, dock, floating and window placement, saved layout values (#17363)
    ("panel-layout", Class::Shared),
    // Semantic UI snapshots and intents shared by all hosts (D1).
    ("ui-intent", Class::Shared),
    // SolidCraft's look, ready to install into the kit: icon masters and roles, code-drawn glyphs, IBM Plex faces, built-in themes
    ("look", Class::Shared),
    // the control channel: the per-launch token and its files, what a request still running does (#12946)
    ("control", Class::Shared),
    // the window's own control requests over egui: ui.screenshot and ui.resize (#12946)
    ("control-egui", Class::Shared),
    // the viewport renderer: camera, picture description and CPU rasterizer, shading models, hatches (#12943)
    ("viewport", Class::Shared),
    // its GPU work on wgpu: pipelines, offscreen pictures, adapter selection, plan evaluation (#12943)
    ("viewport-gpu", Class::Shared),
    // the viewport in an egui window: egui-wgpu paint callbacks and install (#12943)
    ("viewport-egui", Class::Shared),
    // SolidCraft's own window painter and runner on a stock egui-wgpu and egui-winit (no eframe)
    ("window-gpu", Class::Shared),
    // the views of a design as plain data: kinds, the set a design keeps open, the saved form (no UI toolkit)
    ("views", Class::Shared),
    // apps and tooling
    ("solidcraft", Class::Exempt),
    ("cli", Class::Exempt),
    ("quicklook", Class::Exempt),
    ("web", Class::Exempt),
    // the UI kit's component gallery (docs.solidcraft.io/kit/), desktop and browser
    ("ui-kit-gallery", Class::Exempt),
    ("xtask", Class::Exempt),
];

/// Explicit orderings *within* a layer (earlier may be used by later).
/// geom uses math, the kernel services and the kernel interface's eval traits; the kernel services use math and those traits and re-export kernel-api's forms. The GPU crate is used by the UI and the MCP server. The
/// kernel adapter uses `step` and is used by sketch and by every feature crate. io is used by the
/// exchange snapshot and uses cadmpeg. holes is used by fabrication, and sheet metal by plastic and welds.
pub const INTRA_LAYER_ORDER: &[&[&str]] = &[
    &["math", "geom"],
    &["kernel-services", "geom"],
    &["math", "kernel-services"],
    // geom and the kernel services evaluate records through the interface's read-only eval traits
    &["kernel-api", "geom"],
    &["kernel-api", "kernel-services"],
    &["gpu", "ui-egui"],
    &["gpu", "mcp"],
    // the adapter uses smlib and step; the router uses only the adapter
    &["smlib", "kernel-solidcore"],
    // the adapter's subdivision chart tests fit Form cages (dev only)
    &["feature-forms", "kernel-solidcore"],
    &["step", "kernel-solidcore"],
    &["kernel-solidcore", "kernel"],
    &["kernel", "sketch"],
    &["io", "exchange"],
    &["cadmpeg", "io"],
    &["kernel", "feature-cell-grid"],
    &["kernel", "feature-contact"],
    &["kernel", "feature-fabrication"],
    // feature-forms takes solidcore's Forms maths through the router (`form_services`)
    &["kernel", "feature-forms"],
    &["kernel", "feature-frames"],
    &["kernel", "feature-holes"],
    &["kernel", "feature-mesh-fit"],
    &["kernel", "feature-plastic"],
    &["kernel", "weld-curved"],
    &["weld-curved", "feature-weld"],
    &["kernel", "feature-shaft-spline"],
    &["kernel", "feature-sheet-metal"],
    &["kernel", "feature-weld"],
    &["feature-holes", "feature-fabrication"],
    &["feature-sheet-metal", "feature-plastic"],
    // a stake weld crosses its path's corners the way sheet metal routes them
    &["feature-sheet-metal", "feature-weld"],
    // a command family builds on the engine; engine-app installs every family
    &["engine", "engine-cam", "engine-app"],
    // the engine's integration tests install every family first (dev only: cargo refuses a normal cycle)
    &["engine-app", "engine"],
];

fn intra_layer_allowed(from: &str, to: &str) -> bool {
    let (from, to) = (short_name(from), short_name(to));
    INTRA_LAYER_ORDER.iter().any(|chain| match (chain.iter().position(|n| *n == from), chain.iter().position(|n| *n == to)) {
        (Some(f), Some(t)) => t < f,
        _ => false,
    })
}

/// External crates that constitute a UI toolkit / windowing dependency.
/// Entries ending in `*` are prefixes.
pub const UI_CRATES: &[&str] = &["egui", "eframe", "egui-wgpu", "wgpu", "winit", "egui_kittest", "rfd", "bevy*"];

/// Shared packages whose normal and build dependency trees must stay toolkit-free (D10).
pub const TOOLKIT_FREE: &[&str] = &["color", "control", "panel-layout", "ui-intent", "ui-text", "viewport", "views"];

/// First layer allowed to use UI crates.
pub const UI_MIN_LAYER: u8 = 5;

pub fn short_name(pkg: &str) -> &str {
    pkg.strip_prefix("solidcraft-").unwrap_or(pkg)
}

pub fn classify(pkg: &str) -> Option<Class> {
    let s = short_name(pkg);
    TABLE.iter().find(|(n, _)| *n == s).map(|(_, c)| *c)
}

fn is_ui_crate(name: &str) -> bool {
    UI_CRATES.iter().any(|p| match p.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => name == *p,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepKind {
    Normal,
    Dev,
    Build,
}

#[derive(Debug, Clone)]
pub struct Dep {
    pub name: String,
    pub kind: DepKind,
    /// `true` if the dependency is a workspace member.
    pub workspace: bool,
    /// `true` if the package comes from tangency-labs/solidcore (its git URL, or the vendored
    /// `solidcore/` directory), whatever it is called.
    pub from_solidcore: bool,
}

#[derive(Debug, Clone)]
pub struct Crate {
    pub name: String,
    /// The crate's directory relative to the workspace root (`crates/smlib`).
    pub path: String,
    pub deps: Vec<Dep>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Violation {
    Unregistered {
        krate: String,
    },
    Upward {
        krate: String,
        dep: String,
        from: u8,
        to: u8,
        kind: DepKind,
    },
    StandaloneHasWorkspaceDep {
        krate: String,
        dep: String,
    },
    TestkitAsNormalDep {
        krate: String,
    },
    UiBelowL5 {
        krate: String,
        dep: String,
        layer: u8,
    },
    /// A UI crate reached below L5 through a workspace crate on the way (a Shared one: those may
    /// use UI toolkits), which [`Violation::UiBelowL5`] does not see.
    UiReachedBelowL5 {
        krate: String,
        via: String,
        dep: String,
        layer: u8,
    },
    SharedDependsOnApp {
        krate: String,
        dep: String,
    },
    PluginDependsOnSolidCraft {
        krate: String,
        via: String,
        dep: String,
    },
    /// A crate other than [`SCRIPT_CRATE`] uses a script engine directly.
    ScriptEngineOutsideScript {
        krate: String,
        dep: String,
    },
    /// A crate in [`PROBE_CRATES`] depends on something besides the kernel interface.
    ProbeBeyondKernelApi {
        krate: String,
        dep: String,
    },
    /// A crate other than the router ([`ROUTER_CRATE`]) depends on a kernel's adapter.
    AdapterOutsideRouter {
        krate: String,
        dep: String,
    },
    /// A crate other than the composition root ([`COMPOSITION_ROOT`]) depends on a kernel it
    /// hands the router ([`ROOT_KERNELS`]).
    KernelOutsideRoot {
        krate: String,
        dep: String,
    },
}

/// The kernel router (docs/design/kernel-layer.md §1): the one crate that names a kernel's adapter.
pub const ROUTER_CRATE: &str = "solidcraft-kernel";
/// The kernels' adapters behind the router: only [`ROUTER_CRATE`] depends on one, in any
/// dependency kind, so every caller goes through the router.
pub const ADAPTER_PACKAGES: &[&str] = &["solidcraft-kernel-solidcore"];

/// The kernels the composition root hands the router as `HeldKernel`s (docs/design/kernel-layer.md
/// §3, "Only the composition root names a kernel"): only [`COMPOSITION_ROOT`] depends on one, in
/// any dependency kind, so the router and every caller know it through the interface alone.
pub const ROOT_KERNELS: &[&str] = &["solidcraft-kernel-scx"];
/// The crate that lists the kernels a binary is built with (`compiled_kernels`), for the window
/// and the CLI alike.
pub const COMPOSITION_ROOT: &str = "solidcraft-cli";

/// Kernels built against the kernel interface alone, as an adapter outside this tree would be
/// (docs/design/kernel-layer.md §12): no dependency but `solidcraft-kernel-api`, so a type an
/// adapter needs that the interface does not export fails their build.
pub const PROBE_CRATES: &[&str] = &["solidcraft-kernel-probe"];

/// The one crate that may embed a script engine (docs/design/scripting.md, section 1): Rhai, and
/// TypeScript on QuickJS-NG (RFC #32260).
pub const SCRIPT_CRATE: &str = "craft-script";
/// Embedded script engines: only [`SCRIPT_CRATE`] may depend on one.
pub const SCRIPT_ENGINES: &[&str] = &["rhai", "rquickjs"];

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Violation::Unregistered { krate } => {
                write!(f, "{krate}: unknown workspace crate; register it in xtask/src/layers.rs TABLE (see plan/architecture.md §3)")
            }
            Violation::Upward { krate, dep, from, to, kind } => {
                write!(f, "{krate} (L{from}) -> {dep} (L{to}) [{kind:?}]: may only depend on strictly lower layers")
            }
            Violation::StandaloneHasWorkspaceDep { krate, dep } => {
                write!(f, "{krate}: standalone crate must not depend on workspace crate {dep}")
            }
            Violation::TestkitAsNormalDep { krate } => {
                write!(f, "{krate}: solidcraft-testkit may only be a dev-dependency")
            }
            Violation::UiBelowL5 { krate, dep, layer } => {
                write!(f, "{krate} (L{layer}) depends on UI crate `{dep}`; UI toolkits are only allowed in L5+")
            }
            Violation::UiReachedBelowL5 { krate, via, dep, layer } => {
                write!(f, "{krate} (L{layer}) reaches UI crate `{dep}` through {via}; UI toolkits are only allowed in L5+, directly or not")
            }
            Violation::SharedDependsOnApp { krate, dep } => {
                write!(f, "{krate}: shared crate must depend only on other shared crates, solidcore and external crates, not workspace crate {dep}")
            }
            Violation::PluginDependsOnSolidCraft { krate, via, dep } => {
                write!(
                    f,
                    "{krate}: reaches SolidCraft crate `{dep}` through {via}; plugin and script crates must be app-agnostic (RFC 0002 §6b, docs/design/scripting.md)"
                )
            }
            Violation::ScriptEngineOutsideScript { krate, dep } => {
                write!(
                    f,
                    "{krate} depends on `{dep}`; only {SCRIPT_CRATE} (crates/script) may embed a script engine: build on its Profile and Runtime (docs/design/scripting.md)"
                )
            }
            Violation::ProbeBeyondKernelApi { krate, dep } => {
                write!(
                    f,
                    "{krate} depends on `{dep}`; a probe kernel builds against solidcraft-kernel-api alone: what it needs must come from the kernel interface (docs/design/kernel-layer.md §12)"
                )
            }
            Violation::AdapterOutsideRouter { krate, dep } => {
                write!(
                    f,
                    "{krate} depends on kernel adapter `{dep}`; only the router ({ROUTER_CRATE}, crates/kernel) names an adapter: call the kernel through solidcraft_kernel (docs/design/kernel-layer.md §1)"
                )
            }
            Violation::KernelOutsideRoot { krate, dep } => {
                write!(
                    f,
                    "{krate} depends on kernel `{dep}`; only the composition root ({COMPOSITION_ROOT}) names a kernel it hands the router: ask through solidcraft_kernel (docs/design/kernel-layer.md §3)"
                )
            }
        }
    }
}

/// Check all rules. Returns violations sorted for stable output.
pub fn check(crates: &[Crate]) -> Vec<String> {
    let mut violations: Vec<_> = check_with(crates, classify).into_iter().map(|v| v.to_string()).collect();
    match toolkit_free_check(&crate::root()) {
        Ok(found) => violations.extend(found),
        Err(error) => violations.push(error),
    }
    match std::fs::read_to_string(crate::root().join(CAD_VALUES_MANIFEST)) {
        Ok(text) => violations.extend(cad_values_deps(&text)),
        Err(error) => violations.push(format!("{CAD_VALUES_MANIFEST}: {error}")),
    }
    violations.sort();
    violations
}

/// The neutral values crate's manifest (docs/design/kernel-layer.md §3, "The neutral crate").
const CAD_VALUES_MANIFEST: &str = "solidcore/crates/cad-values/Cargo.toml";

/// `cad-values` names no solidcore crate in any dependency table (normal, build, dev, or a
/// target's), the neutral maths crates included (its manifest: serde only): the record's schema moves into it, and kernel-api will depend on it alone, so it must
/// never pull a kernel back in (§3, steps 4 and 5). It is not in the app workspace, so the
/// metadata rules above never see its dependencies.
fn cad_values_deps(manifest: &str) -> Vec<String> {
    let doc: toml::Table = match manifest.parse() {
        Ok(doc) => doc,
        Err(error) => return vec![format!("{CAD_VALUES_MANIFEST}: {error}")],
    };
    let kinds = ["dependencies", "build-dependencies", "dev-dependencies"];
    let mut tables: Vec<&toml::Table> = kinds.iter().filter_map(|k| doc.get(*k).and_then(toml::Value::as_table)).collect();
    if let Some(targets) = doc.get("target").and_then(toml::Value::as_table) {
        for target in targets.values().filter_map(toml::Value::as_table) {
            tables.extend(kinds.iter().filter_map(|k| target.get(*k).and_then(toml::Value::as_table)));
        }
    }
    let mut out: Vec<String> = tables
        .iter()
        .flat_map(|t| t.iter())
        .filter(|(name, spec)| {
            let package = spec.get("package").and_then(toml::Value::as_str).unwrap_or(name);
            [package, name.as_str()].iter().any(|n| *n == "solidcore" || n.starts_with("solidcore-") || n.starts_with("step-"))
        })
        .map(|(name, _)| {
            format!("cad-values depends on `{name}`; the neutral values crate names no solidcore crate (docs/design/kernel-layer.md §3)")
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The workspace-only metadata used for layer ordering stops at external packages. Ask Cargo
/// for the resolved trees of these seven roots, including optional and target-specific edges.
fn toolkit_free_check(root: &std::path::Path) -> Result<std::collections::BTreeSet<String>, String> {
    let mut cmd = crate::cargo();
    cmd.current_dir(root).args([
        "tree",
        "--color",
        "never",
        "--edges",
        "normal,build",
        "--all-features",
        "--no-dedupe",
        "--target",
        "all",
        "--prefix",
        "depth",
        "--format",
        "|{p}",
    ]);
    for package in TOOLKIT_FREE {
        cmd.arg("-p").arg(format!("solidcraft-{package}"));
    }
    let output = cmd.output().map_err(|e| format!("toolkit-free dependency check: {e}"))?;
    if !output.status.success() {
        return Err(format!("toolkit-free dependency check: {}", String::from_utf8_lossy(&output.stderr)));
    }
    let tree = std::str::from_utf8(&output.stdout).map_err(|e| format!("cargo tree output: {e}"))?;
    let mut violations = std::collections::BTreeSet::new();
    let mut source = "";
    for line in tree.lines().filter(|l| !l.is_empty()) {
        let Some((depth, package)) = line.split_once('|') else {
            return Err(format!("unexpected cargo tree line: {line}"));
        };
        let name = package.split_whitespace().next().ok_or("missing package name in cargo tree")?;
        if depth == "0" {
            source = name;
        } else if is_ui_crate(name) {
            violations.insert(format!("{source} reaches UI crate `{name}` in its normal or build dependencies"));
        }
    }
    Ok(violations)
}

/// `check` against any classification (the tests use one with crates TABLE does not have).
fn check_with(crates: &[Crate], classify: impl Fn(&str) -> Option<Class>) -> Vec<Violation> {
    let mut out = Vec::new();
    for c in crates {
        let Some(class) = classify(&c.name) else {
            out.push(Violation::Unregistered { krate: c.name.clone() });
            continue;
        };
        if class == Class::Exempt {
            continue;
        }
        let layer = class.layer().unwrap_or(0);
        for d in &c.deps {
            // Self dev-dependencies (e.g. to enable features in tests) are fine.
            if d.name == c.name {
                continue;
            }
            if d.workspace {
                if class == Class::Standalone {
                    out.push(Violation::StandaloneHasWorkspaceDep { krate: c.name.clone(), dep: d.name.clone() });
                    continue;
                }
                if class == Class::Shared {
                    // Every kind counts, dev included: its tests must build after extraction,
                    // so not even testkit.
                    match classify(&d.name) {
                        // Unregistered deps are reported on their own entry.
                        None | Some(Class::Shared) => {}
                        Some(_) => out.push(Violation::SharedDependsOnApp { krate: c.name.clone(), dep: d.name.clone() }),
                    }
                    continue;
                }
                match classify(&d.name) {
                    // Unregistered deps are reported on their own entry; any crate may use a shared one.
                    None | Some(Class::Shared) => {}
                    Some(Class::Testkit) if d.kind != DepKind::Dev => {
                        out.push(Violation::TestkitAsNormalDep { krate: c.name.clone() });
                    }
                    Some(Class::Testkit) => {}
                    Some(dc) => {
                        let to = dc.layer().unwrap_or(u8::MAX);
                        if to >= layer && !(to == layer && intra_layer_allowed(&c.name, &d.name)) {
                            out.push(Violation::Upward {
                                krate: c.name.clone(),
                                dep: d.name.clone(),
                                from: layer,
                                to: if to == u8::MAX { 7 } else { to },
                                kind: d.kind,
                            });
                        }
                    }
                }
            } else if class != Class::Shared && layer < UI_MIN_LAYER && is_ui_crate(&d.name) {
                out.push(Violation::UiBelowL5 { krate: c.name.clone(), dep: d.name.clone(), layer });
            }
        }
    }
    out.extend(ui_reached_below_l5(crates, &classify));
    out.extend(plugin_reaches_solidcraft(crates));
    out.extend(script_engine_outside_script(crates));
    out.extend(probe_beyond_kernel_api(crates));
    out.extend(adapter_outside_router(crates));
    out.extend(kernel_outside_root(crates));
    out.sort_by_key(|v| v.to_string());
    out.dedup();
    out
}

/// Plugin contracts and runtimes must remain independent of every SolidCraft crate, including
/// shared crates and test dependencies. Follow workspace dependencies to catch indirect uses too.
fn plugin_reaches_solidcraft(crates: &[Crate]) -> Vec<Violation> {
    let by_name: std::collections::HashMap<&str, &Crate> = crates.iter().map(|c| (c.name.as_str(), c)).collect();
    let mut out = Vec::new();
    for c in crates.iter().filter(|c| matches!(c.name.as_str(), "craft-plugin" | "craft-plugin-wasm" | "craft-script")) {
        let (mut seen, mut todo) = (std::collections::BTreeSet::new(), vec![c.name.as_str()]);
        while let Some(name) = todo.pop() {
            let Some(k) = by_name.get(name) else { continue };
            for d in &k.deps {
                if d.name == "solidcraft" || d.name.starts_with("solidcraft-") {
                    out.push(Violation::PluginDependsOnSolidCraft { krate: c.name.clone(), via: name.to_owned(), dep: d.name.clone() });
                }
                if d.workspace && seen.insert(d.name.as_str()) {
                    todo.push(d.name.as_str());
                }
            }
        }
    }
    out
}

/// Probe kernels ([`PROBE_CRATES`]) build on the kernel interface alone: any normal or build
/// dependency but `solidcraft-kernel-api` is one an adapter outside the tree would not have.
fn probe_beyond_kernel_api(crates: &[Crate]) -> Vec<Violation> {
    crates
        .iter()
        .filter(|c| PROBE_CRATES.contains(&c.name.as_str()))
        .flat_map(|c| {
            c.deps
                .iter()
                .filter(|d| d.kind != DepKind::Dev && d.name != "solidcraft-kernel-api" && d.name != c.name)
                .map(|d| Violation::ProbeBeyondKernelApi { krate: c.name.clone(), dep: d.name.clone() })
        })
        .collect()
}

/// Only the router ([`ROUTER_CRATE`]) depends on a kernel's adapter ([`ADAPTER_PACKAGES`]), in any
/// dependency kind: the rest of the app calls the kernel through the router's paths.
fn adapter_outside_router(crates: &[Crate]) -> Vec<Violation> {
    crates
        .iter()
        .filter(|c| c.name != ROUTER_CRATE)
        .flat_map(|c| {
            c.deps
                .iter()
                .filter(|d| ADAPTER_PACKAGES.contains(&d.name.as_str()) && d.name != c.name)
                .map(|d| Violation::AdapterOutsideRouter { krate: c.name.clone(), dep: d.name.clone() })
        })
        .collect()
}

/// Only the composition root ([`COMPOSITION_ROOT`]) depends on a kernel it hands the router
/// ([`ROOT_KERNELS`]), in any dependency kind.
fn kernel_outside_root(crates: &[Crate]) -> Vec<Violation> {
    crates
        .iter()
        .filter(|c| c.name != COMPOSITION_ROOT)
        .flat_map(|c| {
            c.deps
                .iter()
                .filter(|d| ROOT_KERNELS.contains(&d.name.as_str()) && d.name != c.name)
                .map(|d| Violation::KernelOutsideRoot { krate: c.name.clone(), dep: d.name.clone() })
        })
        .collect()
}

/// One script runtime: no crate but [`SCRIPT_CRATE`] depends on a script engine, in any
/// dependency kind (a test's engine would be a second one too).
fn script_engine_outside_script(crates: &[Crate]) -> Vec<Violation> {
    crates
        .iter()
        .filter(|c| c.name != SCRIPT_CRATE)
        .flat_map(|c| {
            c.deps
                .iter()
                .filter(|d| SCRIPT_ENGINES.contains(&d.name.as_str()))
                .map(|d| Violation::ScriptEngineOutsideScript { krate: c.name.clone(), dep: d.name.clone() })
        })
        .collect()
}

/// The dependencies `c` builds with (normal and build, not dev), itself left out.
fn built_with(c: &Crate) -> impl Iterator<Item = &Dep> {
    c.deps.iter().filter(move |d| d.kind != DepKind::Dev && d.name != c.name)
}

/// Every UI crate a crate below L5 reaches through the workspace crates it builds with (normal
/// and build dependencies, any depth): egui or wgpu must not come in through a Shared crate either.
fn ui_reached_below_l5(crates: &[Crate], classify: &impl Fn(&str) -> Option<Class>) -> Vec<Violation> {
    let by_name: std::collections::HashMap<&str, &Crate> = crates.iter().map(|c| (c.name.as_str(), c)).collect();
    let mut out = Vec::new();
    for c in crates {
        let Some(Class::Layer(layer)) = classify(&c.name) else { continue };
        if layer >= UI_MIN_LAYER {
            continue;
        }
        let (mut seen, mut todo) = (std::collections::BTreeSet::new(), vec![c.name.as_str()]);
        while let Some(name) = todo.pop() {
            let Some(k) = by_name.get(name) else { continue };
            for d in built_with(k) {
                if d.workspace {
                    if seen.insert(d.name.as_str()) {
                        todo.push(d.name.as_str());
                    }
                } else if name != c.name && is_ui_crate(&d.name) {
                    out.push(Violation::UiReachedBelowL5 { krate: c.name.clone(), via: name.to_owned(), dep: d.name.clone(), layer });
                }
            }
        }
    }
    out
}

/// Build the model from `cargo metadata --format-version 1 --no-deps`.
pub fn from_metadata(meta: &Value, root: Option<&std::path::Path>) -> Result<Vec<Crate>, String> {
    let pkgs = meta["packages"].as_array().ok_or("metadata: no packages array")?;
    let members: Vec<&str> = pkgs.iter().filter_map(|p| p["name"].as_str()).collect();
    let mut out = Vec::new();
    for p in pkgs {
        let name = p["name"].as_str().ok_or("package without name")?.to_owned();
        let manifest = p["manifest_path"].as_str().unwrap_or_default();
        let path = match (root, std::path::Path::new(manifest).parent()) {
            (Some(r), Some(dir)) => dir.strip_prefix(r).map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| name.clone()),
            _ => name.clone(),
        };
        let mut deps = Vec::new();
        for d in p["dependencies"].as_array().into_iter().flatten() {
            let dname = d["name"].as_str().unwrap_or_default().to_owned();
            let kind = match d["kind"].as_str() {
                Some("dev") => DepKind::Dev,
                Some("build") => DepKind::Build,
                _ => DepKind::Normal,
            };
            let workspace = members.contains(&dname.as_str()) || d["path"].is_string();
            let from_git = d["source"].as_str().is_some_and(|u| u.contains("tangency-labs/solidcore"));
            let vendored = match (root, d["path"].as_str()) {
                (Some(r), Some(p)) => std::path::Path::new(p).strip_prefix(r).is_ok_and(|rel| rel.starts_with("solidcore")),
                _ => false,
            };
            // A kernel-neutral crate kept in the solidcore subtree is not solidcore's.
            let vendored = vendored && !NEUTRAL_CRATES.contains(&dname.as_str());
            deps.push(Dep { name: dname, kind, workspace, from_solidcore: from_git || vendored });
        }
        out.push(Crate { name, path, deps });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Crates kept in the solidcore subtree that any crate may depend on (docs/design/kernel-layer.md;
/// solidcore/docs/layers.md): plain values and the display mesh a kernel and the app both name, and
/// solidcore's open maths crates, the maths on plain numbers that app crates use instead of keeping
/// their own (`solidcore-numerics` and `solidcore-nurbs`, and `solidcore-geom` once it is cut out of
/// the kernel; `cad-geom` until it folds into it), and `solidcore-failure`, the plain data of a
/// failure (its kinds, codes and classes) that a kernel interface names and `cad-refusals` folds
/// into (RFC 0024 §14.2), `solidcore-weld-values`, a weld bead operation's plain values, and
/// `solidcore-par`, the one way threads that a call waits for are started (a browser build can
/// install its worker pool there). They hold no body, topology, record or kernel error, so they are
/// not solidcore dependencies for the seam, adapter or coupling rules.
pub const NEUTRAL_CRATES: &[&str] = &[
    "cad-values",
    "cad-mesh",
    "cad-geom",
    "cad-refusals",
    "solidcore-failure",
    "solidcore-geom",
    "solidcore-numerics",
    "solidcore-nurbs",
    "solidcore-par",
    "solidcore-weld-values",
];

/// The allowlist of today's direct uses of solidcore's inner crates.
pub const SEAM_LIST: &str = "xtask/solidcore-seam.txt";

/// The solidcore crates apps may use, one a line (solidcore docs/layers.md §1). After vendoring
/// solidcore owns the list at `solidcore/public-crates.txt`; the rule reads that first and falls
/// back to the xtask copy, so cutover changes no code.
pub const SEAM_PUBLIC: &[&str] = &["solidcore/public-crates.txt", "xtask/solidcore-public.txt"];

/// The crate names in a public-crates file (`#` comments, blank lines skipped).
pub fn parse_public(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split_whitespace().next().unwrap_or(l).to_owned())
        .collect()
}

/// The public-crates text under `root`: the first of [`SEAM_PUBLIC`] that exists.
pub fn read_public(root: &std::path::Path) -> Result<String, String> {
    for p in SEAM_PUBLIC {
        if let Ok(t) = std::fs::read_to_string(root.join(p)) {
            return Ok(t);
        }
    }
    Err(format!("none of {SEAM_PUBLIC:?} exists"))
}

/// Package names that are solidcore's, whichever way they come in. Anything else from
/// tangency-labs/solidcore is caught by its source (`Dep::from_solidcore`). The open maths crates
/// ([`NEUTRAL_CRATES`]) are not: any crate may name them.
pub fn is_solidcore_name(name: &str) -> bool {
    (name == "solidcore" || name.starts_with("solidcore-") || name.starts_with("step-")) && !NEUTRAL_CRATES.contains(&name)
}

/// The seam rule: SolidCraft crosses into solidcore only through the public crates ([`SEAM_PUBLIC`]),
/// except the kernel adapter ([`ADAPTER_CRATES`]), which may use any solidcore crate. Every other
/// solidcore crate, in any dependency kind, must be named in `allow` (lines
/// `crate-path -> solidcore-crate  reason`; `#` comments). The list only shrinks: a listed use
/// that is gone is an error too. Returns the messages, sorted.
pub fn seam_check(crates: &[Crate], allow: &str, public: &str) -> Vec<String> {
    let public = parse_public(public);
    let mut errors = Vec::new();
    let mut listed: Vec<(String, String)> = Vec::new();
    for (n, line) in allow.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.splitn(2, " -> ");
        let (Some(from), Some(rest)) = (it.next(), it.next()) else {
            errors.push(format!("{SEAM_LIST}:{}: expected `crate-path -> solidcore-crate  reason`", n + 1));
            continue;
        };
        let mut parts = rest.split_whitespace();
        let (Some(to), Some(_reason)) = (parts.next(), parts.next()) else {
            errors.push(format!(
                "{SEAM_LIST}:{}: `{line}` needs a one-line reason after the crate name, naming the solidcore issue or plan step that removes it",
                n + 1
            ));
            continue;
        };
        listed.push((from.trim().to_owned(), to.to_owned()));
    }
    let mut used: Vec<(String, String)> = Vec::new();
    for c in crates {
        // After vendoring, solidcore's own crates are workspace members; their rules are its own.
        // The adapter translates between kernel-api and solidcore and may name any of its crates.
        if is_solidcore_name(&c.name) || ADAPTER_CRATES.contains(&c.path.as_str()) {
            continue;
        }
        for d in &c.deps {
            if !(is_solidcore_name(&d.name) || d.from_solidcore) || public.contains(&d.name) {
                continue;
            }
            let key = (c.path.clone(), d.name.clone());
            if used.contains(&key) {
                continue;
            }
            used.push(key.clone());
            if !listed.contains(&key) {
                errors.push(format!(
                    "{} ({}) uses solidcore crate `{}` [{:?}]: call solidcore-ops or solidcore-tess instead (solidcore docs/layers.md; `Order` comes via solidcore_ops::Order, not solidcore-convert)",
                    c.path, c.name, d.name, d.kind
                ));
            }
        }
    }
    for (from, to) in &listed {
        if !used.contains(&(from.clone(), to.clone())) {
            errors.push(format!("{SEAM_LIST}: `{from} -> {to}` is no longer used; remove it from the list"));
        }
    }
    errors.sort();
    errors.dedup();
    errors
}

/// The list of crates other than the kernel adapter that still depend on solidcore crates beyond
/// the record's data types, each with the reason and the step that removes it.
pub const ADAPTER_LIST: &str = "xtask/kernel-adapter.txt";

/// The SolidCraft crates that are solidcore's adapter to the kernel interface
/// (docs/design/kernel-layer.md): only they may depend on solidcore crates beyond
/// `solidcore-record`.
pub const ADAPTER_CRATES: &[&str] = &["crates/kernel-solidcore", "crates/smlib"];

/// The cadmpeg boundary (RFC 0021 §3.2): `crates/cadmpeg` is the one caller of `solidcore-cadir`,
/// which reads CADIR into B-rep records and writes records into CADIR. That use is the boundary's
/// and not an app crate's coupling to a kernel, so the adapter rule and the kernel-coupling ratchet
/// pass it; any other solidcore use in `crates/cadmpeg` is judged as in any app crate.
pub const CADIR_BOUNDARY: (&str, &str) = ("crates/cadmpeg", "solidcore-cadir");

/// Whether `crate_path` using solidcore crate `dep` is the cadmpeg boundary's use ([`CADIR_BOUNDARY`]).
pub fn is_cadir_boundary(crate_path: &str, dep: &str) -> bool {
    (crate_path, dep) == CADIR_BOUNDARY
}

/// The solidcore crate every SolidCraft crate may use: the record's data types, the body format.
const RECORD: &str = "solidcore-record";

/// The adapter rule: a SolidCraft crate reaches solidcore through the kernel adapter
/// ([`ADAPTER_CRATES`]), taking solidcore's services from `solidcraft_kernel::services`. Any other
/// crate's dependency, of any kind, on a solidcore crate other than [`RECORD`] must be named in
/// `allow` (lines `crate-path -> solidcore-crate  reason`; `#` comments). The list only shrinks: a
/// listed use that is gone is an error too. Returns the messages, sorted.
pub fn adapter_check(crates: &[Crate], allow: &str) -> Vec<String> {
    let mut errors = Vec::new();
    let mut listed: Vec<(String, String)> = Vec::new();
    for (n, line) in allow.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.splitn(2, " -> ");
        let (Some(from), Some(rest)) = (it.next(), it.next()) else {
            errors.push(format!("{ADAPTER_LIST}:{}: expected `crate-path -> solidcore-crate  reason`", n + 1));
            continue;
        };
        let mut parts = rest.split_whitespace();
        let (Some(to), Some(_reason)) = (parts.next(), parts.next()) else {
            errors.push(format!("{ADAPTER_LIST}:{}: `{line}` needs a one-line reason after the crate name, naming the step that removes it", n + 1));
            continue;
        };
        listed.push((from.trim().to_owned(), to.to_owned()));
    }
    let mut used: Vec<(String, String)> = Vec::new();
    for c in crates {
        if is_solidcore_name(&c.name) || c.path.starts_with("solidcore/") || ADAPTER_CRATES.contains(&c.path.as_str()) {
            continue;
        }
        for d in &c.deps {
            // The services adapter is below geom (and below smlib). Its backends are the public ops
            // API and tess's plan evaluator (the record's evaluation moved here from geom, §12 step 6).
            if c.path == "crates/kernel/services" && (d.name == "solidcore-ops" || d.name == "solidcore-tess") && d.kind == DepKind::Normal {
                continue;
            }
            if d.name == "solidcraft-kernel-services" && c.path != "crates/geom" {
                errors.push(format!("{} must use solidcraft_kernel::services", c.path));
            }
            if !(is_solidcore_name(&d.name) || d.from_solidcore) || d.name == RECORD || is_cadir_boundary(&c.path, &d.name) {
                continue;
            }
            let key = (c.path.clone(), d.name.clone());
            if used.contains(&key) {
                continue;
            }
            used.push(key.clone());
            if !listed.contains(&key) {
                errors.push(format!(
                    "{} ({}) uses solidcore crate `{}` [{:?}]: only the kernel adapter (crates/kernel-solidcore) may; take it from solidcraft_kernel::services, or the operation from solidcraft_kernel (docs/design/kernel-layer.md)",
                    c.path, c.name, d.name, d.kind
                ));
            }
        }
    }
    for (from, to) in &listed {
        if !used.contains(&(from.clone(), to.clone())) {
            errors.push(format!("{ADAPTER_LIST}: `{from} -> {to}` is no longer used; remove it from the list"));
        }
    }
    errors.sort();
    errors.dedup();
    errors
}

/// One rule, one message: solidcore must build from its own tree alone.
const STANDALONE_RULE: &str = "solidcore must build on its own; see solidcore/docs/layers.md";

/// Collapse `.` and `..` in a relative path without touching the disk. `None` when it climbs above its start.
fn normalize_rel(path: &str) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for part in path.replace('\\', "/").split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            p => out.push(p.to_owned()),
        }
    }
    Some(out)
}

/// The dependency entries of a manifest: (table description, key, spec) for every dependency table (workspace,
/// target-specific, dev, build and the old spellings) and for `[patch]`/`[replace]`.
fn manifest_dep_entries(doc: &toml::Table) -> Vec<(String, String, toml::Value)> {
    const KINDS: [&str; 5] = ["dependencies", "dev-dependencies", "build-dependencies", "dev_dependencies", "build_dependencies"];
    let mut out = Vec::new();
    let mut add = |what: String, t: Option<&toml::Value>| {
        for (k, v) in t.and_then(toml::Value::as_table).into_iter().flatten() {
            out.push((what.clone(), k.clone(), v.clone()));
        }
    };
    for kind in KINDS {
        add(format!("[{kind}]"), doc.get(kind));
        add(format!("[workspace.{kind}]"), doc.get("workspace").and_then(|w| w.get(kind)));
    }
    for (cfg, t) in doc.get("target").and_then(toml::Value::as_table).into_iter().flatten() {
        for kind in KINDS {
            add(format!("[target.{cfg}.{kind}]"), t.get(kind));
        }
    }
    for (source, t) in doc.get("patch").and_then(toml::Value::as_table).into_iter().flatten() {
        add(format!("[patch.{source}]"), Some(t));
    }
    add("[replace]".into(), doc.get("replace"));
    out
}

/// The standalone rule: every manifest under `solidcore/` (`manifests`: repo-relative path, text) builds from
/// solidcore's own tree. No dependency, `[workspace.dependencies]` entry or `[patch]` may point with `path` outside
/// `solidcore/`, and none may be a SolidCraft crate (`solidcraft-*`, also behind `package = ...`).
pub fn standalone_check(manifests: &[(String, String)]) -> Vec<String> {
    let mut errors = Vec::new();
    for (file, text) in manifests {
        let doc = match text.parse::<toml::Table>() {
            Ok(d) => d,
            Err(e) => {
                errors.push(format!("{file}: cannot parse the manifest ({e}); {STANDALONE_RULE}"));
                continue;
            }
        };
        let dir: Vec<String> = file.rsplit_once('/').map(|(d, _)| d).and_then(normalize_rel).unwrap_or_default();
        for (what, key, spec) in manifest_dep_entries(&doc) {
            let real = spec.get("package").and_then(toml::Value::as_str).unwrap_or(&key);
            if real.starts_with("solidcraft-") || key.starts_with("solidcraft-") {
                errors.push(format!("{file}: {what} dependency `{key}` is a SolidCraft crate; {STANDALONE_RULE}"));
            }
            if let Some(path) = spec.get("path").and_then(toml::Value::as_str) {
                let joined = normalize_rel(&format!("{}/{path}", dir.join("/")));
                if !joined.is_some_and(|p| p.first().map(String::as_str) == Some("solidcore")) {
                    errors.push(format!("{file}: {what} dependency `{key}` has path `{path}`, which leaves solidcore/; {STANDALONE_RULE}"));
                }
            }
        }
    }
    errors.sort();
    errors.dedup();
    errors
}

/// Every `Cargo.toml` under `root/solidcore`, as (repo-relative path, text). Skips build output and the
/// upstream checkout.
pub fn read_solidcore_manifests(root: &std::path::Path) -> Result<Vec<(String, String)>, String> {
    read_manifests(root, "solidcore")
}

/// Every `Cargo.toml` in the repository, as (repo-relative path, text). Skips build output (`target*`), hidden
/// folders and solidcore's upstream checkout.
pub fn read_all_manifests(root: &std::path::Path) -> Result<Vec<(String, String)>, String> {
    read_manifests(root, "")
}

/// Every `Cargo.toml` under `root/rel` (`rel` empty for the whole repository).
fn read_manifests(root: &std::path::Path, rel: &str) -> Result<Vec<(String, String)>, String> {
    fn walk(root: &std::path::Path, rel: &str, out: &mut Vec<(String, String)>) -> Result<(), String> {
        let dir = root.join(rel);
        let Ok(rd) = std::fs::read_dir(&dir) else { return Ok(()) };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            let child = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if !(matches!(name.as_str(), "upstream" | "node_modules") || name.starts_with("target") || name.starts_with('.')) {
                    walk(root, &child, out)?;
                }
            } else if name == "Cargo.toml" {
                let text = std::fs::read_to_string(e.path()).map_err(|e| format!("{child}: {e}"))?;
                out.push((child, text));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, rel, &mut out)?;
    Ok(out)
}

/// The allowlist of today's `cadmpeg-*` dependencies outside [`CADMPEG_HOMES`].
pub const CADMPEG_LIST: &str = "xtask/cadmpeg-uses.txt";

/// The manifests that may depend on cadmpeg crates (RFC 0021 §3.4): the codec library behind
/// `crates/cadmpeg`, and `solidcore-cadir`, which reads CADIR into B-rep records.
pub const CADMPEG_HOMES: &[&str] = &["crates/cadmpeg/Cargo.toml", "solidcore/crates/solidcore-cadir/Cargo.toml"];

/// Whether a package name is one of cadmpeg's crates.
fn is_cadmpeg_name(name: &str) -> bool {
    name == "cadmpeg" || name.starts_with("cadmpeg-")
}

/// The cadmpeg rule: only [`CADMPEG_HOMES`] depend on a cadmpeg crate. Every other manifest's dependency (any
/// table: workspace, target, dev, build, `[patch]`; also behind `package = ...`) must be named in `allow` (lines
/// `manifest-path -> cadmpeg-crate  reason`; `#` comments). The list only shrinks: a listed use that is gone is an
/// error too. `manifests` are (repo-relative path, text). Returns the messages, sorted.
pub fn cadmpeg_check(manifests: &[(String, String)], allow: &str) -> Vec<String> {
    let mut errors = Vec::new();
    let mut listed: Vec<(String, String)> = Vec::new();
    for (n, line) in allow.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.splitn(2, " -> ");
        let (Some(from), Some(rest)) = (it.next(), it.next()) else {
            errors.push(format!("{CADMPEG_LIST}:{}: expected `manifest-path -> cadmpeg-crate  reason`", n + 1));
            continue;
        };
        let mut parts = rest.split_whitespace();
        let (Some(to), Some(_reason)) = (parts.next(), parts.next()) else {
            errors.push(format!("{CADMPEG_LIST}:{}: `{line}` needs a one-line reason after the crate name, naming the issue that removes it", n + 1));
            continue;
        };
        listed.push((from.trim().to_owned(), to.to_owned()));
    }
    let mut used: Vec<(String, String)> = Vec::new();
    for (file, text) in manifests {
        if CADMPEG_HOMES.contains(&file.as_str()) {
            continue;
        }
        let Ok(doc) = text.parse::<toml::Table>() else { continue };
        for (_, key, spec) in manifest_dep_entries(&doc) {
            let real = spec.get("package").and_then(toml::Value::as_str).unwrap_or(&key).to_owned();
            if !is_cadmpeg_name(&real) {
                continue;
            }
            let k = (file.clone(), real);
            if used.contains(&k) {
                continue;
            }
            used.push(k.clone());
            if !listed.contains(&k) {
                errors.push(format!(
                    "{} depends on cadmpeg crate `{}`: only crates/cadmpeg and solidcore-cadir may; call crates/cadmpeg's API in SolidCraft's own types (docs/layers.md, RFC 0021)",
                    k.0, k.1
                ));
            }
        }
    }
    for (from, to) in &listed {
        if !used.contains(&(from.clone(), to.clone())) {
            errors.push(format!("{CADMPEG_LIST}: `{from} -> {to}` is no longer used; remove it from the list"));
        }
    }
    errors.sort();
    errors.dedup();
    errors
}

/// The window's crate, which the workspace takes without its default features.
const UI_CRATE: &str = "solidcraft-ui-egui";

/// The window-features rule: an app (a manifest under `apps/`) that depends on `solidcraft-ui-egui` has every
/// default feature of that crate on in its own default build. The workspace takes the crate without its defaults,
/// while its own tests run with them, so what sits behind a feature an app forgets is missing from the shipped
/// window and every test stays green. `manifests` are (repo-relative path, text). Returns the messages, sorted.
pub fn window_features_check(manifests: &[(String, String)]) -> Vec<String> {
    let strings = |v: Option<&toml::Value>| -> Vec<String> {
        v.and_then(toml::Value::as_array).into_iter().flatten().filter_map(toml::Value::as_str).map(str::to_owned).collect()
    };
    let docs: Vec<(&str, toml::Table)> = manifests.iter().filter_map(|(f, t)| Some((f.as_str(), t.parse().ok()?))).collect();
    let is_ui = |d: &toml::Table| d.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str) == Some(UI_CRATE);
    let Some((_, ui)) = docs.iter().find(|(_, d)| is_ui(d)) else {
        return vec![format!("no manifest of `{UI_CRATE}` found: the window-features rule has nothing to read")];
    };
    let wanted = strings(ui.get("features").and_then(|f| f.get("default")));
    let mut errors = Vec::new();
    for (file, doc) in docs.iter().filter(|(f, _)| f.starts_with("apps/")) {
        let Some(dep) = doc.get("dependencies").and_then(|d| d.get(UI_CRATE)) else { continue };
        let mut on = strings(dep.get("features"));
        // What the app's own defaults turn on, one feature of its own leading to the next.
        let features = doc.get("features");
        let (mut open, mut seen) = (vec!["default".to_owned()], Vec::new());
        while let Some(name) = open.pop() {
            if seen.contains(&name) {
                continue;
            }
            for entry in strings(features.and_then(|f| f.get(&name))) {
                match entry.split_once('/') {
                    Some((krate, feature)) if krate.trim_end_matches('?') == UI_CRATE => on.push(feature.to_owned()),
                    Some(_) => {}
                    None => open.push(entry),
                }
            }
            seen.push(name);
        }
        for feature in wanted.iter().filter(|f| !on.contains(f)) {
            errors.push(format!(
                "{file}: its default build leaves out `{UI_CRATE}/{feature}`, so what the window has behind `{feature}` is missing from the app while {UI_CRATE}'s own tests have it; add it to the app's `{feature}` feature"
            ));
        }
    }
    errors.sort();
    errors
}

pub fn describe(class: Option<Class>) -> String {
    match class {
        Some(Class::Layer(l)) => format!("L{l}"),
        Some(Class::Standalone) => "L0 standalone".into(),
        Some(Class::Testkit) => "testkit".into(),
        Some(Class::Exempt) => "exempt".into(),
        Some(Class::Shared) => "shared".into(),
        None => "UNREGISTERED".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(crates: &[Crate]) -> Vec<Violation> {
        check_with(crates, classify)
    }

    fn c(name: &str, deps: &[(&str, DepKind, bool)]) -> Crate {
        Crate {
            name: name.into(),
            path: format!("crates/{}", short_name(name)),
            deps: deps.iter().map(|(n, k, w)| Dep { name: (*n).into(), kind: *k, workspace: *w, from_solidcore: false }).collect(),
        }
    }
    use DepKind::*;

    #[test]
    fn clean_downward_graph_passes() {
        let g = [
            c("solidcraft-geom", &[("kurbo", Normal, false)]),
            c("solidcraft-doc", &[("solidcraft-geom", Normal, true)]),
            c("solidcraft-engine", &[("solidcraft-doc", Normal, true), ("solidcraft-testkit", Dev, true)]),
            c("solidcraft-ui-egui", &[("solidcraft-engine", Normal, true), ("egui", Normal, false)]),
            c("solidcraft-cli", &[("solidcraft-ui-egui", Normal, true)]),
        ];
        assert!(check(&g).is_empty(), "{:?}", check(&g));
    }

    /// Ask Cargo to resolve a small offline workspace so this also tests dependency aliases,
    /// target and feature selection, and build vs dev edges through non-workspace packages.
    #[test]
    fn toolkit_free_follows_resolved_normal_and_build_edges_only() {
        use std::fs;
        /// Removes the scratch workspace however the test ends.
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let scratch = Scratch(std::env::temp_dir().join(format!("toolkit-free-{}-{nanos}", std::process::id())));
        let root = &scratch.0;
        // `create_dir` fails if the directory exists, so no stale members from an earlier run are read.
        fs::create_dir(root).unwrap();
        fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = ['crates/*']\nexclude = ['external/*']\nresolver = '3'\n").unwrap();
        let package = |dir: &str, name: &str, deps: &str| {
            let path = root.join(dir);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("lib.rs"), "").unwrap();
            fs::write(
                path.join("Cargo.toml"),
                format!("[package]\nname = '{name}'\nversion = '0.1.0'\nedition = '2024'\n[lib]\npath = 'lib.rs'\n{deps}"),
            )
            .unwrap();
        };
        for name in TOOLKIT_FREE {
            let deps = match *name {
                "ui-intent" => "[dependencies]\nshared-helper = { path = '../helper' }",
                "control" => "[dev-dependencies]\nrfd = { path = '../../external/rfd' }",
                "color" => "[target.'cfg(target_arch = \"wasm32\")'.dependencies]\nwgpu = { path = '../../external/wgpu', optional = true }",
                _ => "",
            };
            package(&format!("crates/{name}"), &format!("solidcraft-{name}"), deps);
        }
        package("crates/helper", "shared-helper", "[dependencies]\nrenamed = { package = 'adapter', path = '../../external/adapter' }");
        package(
            "external/adapter",
            "adapter",
            "[build-dependencies]\nbevy_ecs = { path = '../bevy_ecs' }\n[dev-dependencies]\negui = { path = '../egui' }",
        );
        for name in ["bevy_ecs", "egui", "rfd", "wgpu"] {
            package(&format!("external/{name}"), name, "");
        }
        let result = toolkit_free_check(root);
        drop(scratch);
        let found = result.unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().any(|e| e.contains("solidcraft-ui-intent") && e.contains("`bevy_ecs`")));
        assert!(found.iter().any(|e| e.contains("solidcraft-color") && e.contains("`wgpu`")));
    }

    #[test]
    fn upward_dependency_flagged() {
        let v = check(&[c("solidcraft-doc", &[("solidcraft-engine", Normal, true)])]);
        assert!(matches!(v[..], [Violation::Upward { from: 2, to: 4, .. }]));
    }

    #[test]
    fn sideways_dependency_flagged() {
        let v = check(&[c("solidcraft-kernel", &[("solidcraft-sketch", Normal, true)])]);
        assert!(matches!(v[..], [Violation::Upward { from: 1, to: 1, .. }]));
    }

    #[test]
    fn self_dev_dependency_ignored() {
        assert!(check(&[c("solidcraft-doc", &[("solidcraft-doc", Dev, true)])]).is_empty());
    }

    #[test]
    fn upward_dev_dependency_flagged() {
        let v = check(&[c("solidcraft-geom", &[("solidcraft-doc", Dev, true)])]);
        assert!(matches!(v[..], [Violation::Upward { kind: Dev, .. }]));
    }

    /// egui or wgpu that a Shared crate brings in is caught below L5 too, at any depth, naming the
    /// crate it comes through; dev-dependencies and L5 crates are not.
    #[test]
    fn ui_crates_reached_through_a_shared_crate_below_l5_flagged() {
        let classes = |pkg: &str| if short_name(pkg).starts_with("view") { Some(Class::Shared) } else { classify(pkg) };
        let g = [
            c("solidcraft-engine", &[("solidcraft-doc", Normal, true), ("solidcraft-viewtest", Dev, true)]),
            c("solidcraft-doc", &[("solidcraft-viewbase", Normal, true)]),
            c("solidcraft-viewbase", &[("solidcraft-viewgpu", Normal, true), ("serde", Normal, false)]),
            c("solidcraft-viewgpu", &[("wgpu", Normal, false), ("egui", Normal, false)]),
            c("solidcraft-viewtest", &[("egui-wgpu", Normal, false)]),
            c("solidcraft-ui-egui", &[("solidcraft-viewgpu", Normal, true)]),
        ];
        let v = check_with(&g, classes);
        let reached: Vec<(&str, &str, &str)> = v
            .iter()
            .filter_map(|v| match v {
                Violation::UiReachedBelowL5 { krate, via, dep, .. } => Some((krate.as_str(), via.as_str(), dep.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            reached,
            [
                ("solidcraft-doc", "solidcraft-viewgpu", "egui"),
                ("solidcraft-doc", "solidcraft-viewgpu", "wgpu"),
                ("solidcraft-engine", "solidcraft-viewgpu", "egui"),
                ("solidcraft-engine", "solidcraft-viewgpu", "wgpu"),
            ]
        );
        assert!(v[0].to_string().contains("reaches UI crate `egui` through solidcraft-viewgpu"), "{}", v[0]);
        let clean = [c("solidcraft-engine", &[("solidcraft-viewbase", Normal, true)]), c("solidcraft-viewbase", &[("serde", Normal, false)])];
        assert!(check_with(&clean, classes).is_empty());
    }

    #[test]
    fn ui_crates_below_l6_flagged() {
        for dep in ["egui", "eframe", "winit", "egui_kittest", "rfd", "bevy_ecs", "bevy"] {
            let v = check(&[c("solidcraft-engine", &[(dep, Normal, false)])]);
            assert!(matches!(v[..], [Violation::UiBelowL5 { layer: 4, .. }]), "{dep}");
        }
        assert!(check(&[c("solidcraft-engine", &[("egui_extras_not", Normal, false)])]).is_empty());
        assert!(check(&[c("solidcraft-ui-egui", &[("winit", Normal, false)])]).is_empty());
    }

    #[test]
    fn unregistered_crate_is_error() {
        let v = check(&[c("solidcraft-mystery", &[])]);
        assert!(matches!(&v[..], [Violation::Unregistered { krate }] if krate == "solidcraft-mystery"));
        assert!(v[0].to_string().contains("register"));
    }

    #[test]
    fn testkit_only_as_dev_dependency() {
        let v = check(&[c("solidcraft-doc", &[("solidcraft-testkit", Normal, true)])]);
        assert!(matches!(v[..], [Violation::TestkitAsNormalDep { .. }]));
        assert!(check(&[c("solidcraft-doc", &[("solidcraft-testkit", Dev, true)])]).is_empty());
        assert!(check(&[c("solidcraft-testkit", &[("solidcraft-engine", Normal, true)])]).is_empty());
    }

    #[test]
    fn apps_and_xtask_exempt() {
        for app in ["solidcraft", "solidcraft-cli", "xtask"] {
            assert!(check(&[c(app, &[("egui", Normal, false), ("solidcraft-ui-egui", Normal, true)])]).is_empty());
        }
    }

    #[test]
    fn shared_crate_must_not_depend_on_layered_crates() {
        let v = check(&[c("solidcraft-ui-registry", &[("solidcraft-engine", Normal, true)])]);
        assert!(matches!(&v[..], [Violation::SharedDependsOnApp { krate, dep }] if krate == "solidcraft-ui-registry" && dep == "solidcraft-engine"));
        assert!(v[0].to_string().contains("shared crate must depend only on"));
        let v = check(&[c("solidcraft-ui-registry", &[("solidcraft-geom", Build, true)])]);
        assert!(matches!(v[..], [Violation::SharedDependsOnApp { .. }]));
    }

    #[test]
    fn any_crate_may_use_a_shared_crate() {
        for user in ["solidcraft-geom", "solidcraft-engine", "solidcraft-ui-egui", "solidcraft-testkit"] {
            assert!(check(&[c(user, &[("solidcraft-ui-registry", Normal, true)])]).is_empty(), "{user}");
        }
    }

    #[test]
    fn shared_crate_may_use_shared_and_external_crates() {
        let classes = |pkg: &str| if short_name(pkg) == "ui-text" { Some(Class::Shared) } else { classify(pkg) };
        for kind in [Normal, Dev, Build] {
            let g = [c("solidcraft-ui-registry", &[("solidcraft-ui-text", kind, true), ("serde", Normal, false), ("solidcore", Normal, false)])];
            assert!(check_with(&g, classes).is_empty(), "{kind:?}: {:?}", check_with(&g, classes));
        }
    }

    #[test]
    fn shared_crate_may_use_ui_crates() {
        for dep in ["egui", "eframe", "winit", "wgpu"] {
            assert!(check(&[c("solidcraft-ui-registry", &[(dep, Normal, false)])]).is_empty(), "{dep}");
        }
    }

    #[test]
    fn shared_crate_must_not_use_testkit_even_in_tests() {
        let v = check(&[c("solidcraft-ui-registry", &[("solidcraft-testkit", Dev, true)])]);
        assert!(matches!(v[..], [Violation::SharedDependsOnApp { .. }]));
    }

    #[test]
    fn plugin_crates_are_shared_and_may_use_each_other() {
        assert_eq!(classify("craft-plugin"), Some(Class::Shared));
        assert_eq!(classify("craft-plugin-wasm"), Some(Class::Shared));
        let g =
            [c("craft-plugin", &[("serde", Normal, false)]), c("craft-plugin-wasm", &[("craft-plugin", Normal, true), ("wasmtime", Normal, false)])];
        assert!(check(&g).is_empty());
    }

    #[test]
    fn plugin_crates_must_not_use_any_solidcraft_crate() {
        for plugin in ["craft-plugin", "craft-plugin-wasm"] {
            for kind in [Normal, Dev, Build] {
                // Even shared SolidCraft crates and dependencies outside the workspace are forbidden.
                for dep in ["solidcraft-ui-text", "solidcraft-engine", "solidcraft-testkit", "solidcraft"] {
                    for workspace in [true, false] {
                        let v = check(&[c(plugin, &[(dep, kind, workspace)])]);
                        assert!(
                            v.iter().any(
                                |v| matches!(v, Violation::PluginDependsOnSolidCraft { krate, dep: found, .. } if krate == plugin && found == dep)
                            ),
                            "{plugin}: {dep} [{kind:?}], workspace={workspace}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn only_the_script_crate_embeds_a_script_engine() {
        assert_eq!(classify("craft-script"), Some(Class::Shared));
        assert!(check(&[c("craft-script", &[("rhai", Normal, false)])]).is_empty());
        for krate in ["solidcraft-engine", "craft-plugin", "solidcraft-ui-egui"] {
            for kind in [Normal, Dev, Build] {
                for workspace in [false, true] {
                    let v = check(&[c(krate, &[("rhai", kind, workspace)])]);
                    assert!(
                        v.iter().any(|v| matches!(v, Violation::ScriptEngineOutsideScript { krate: k, dep } if k == krate && dep == "rhai")),
                        "{krate} [{kind:?}]"
                    );
                }
            }
        }
        // The script crate is app-agnostic too.
        let v = check(&[c("craft-script", &[("solidcraft-engine", Normal, true)])]);
        assert!(v.iter().any(|v| matches!(v, Violation::PluginDependsOnSolidCraft { krate, .. } if krate == "craft-script")));
    }

    #[test]
    fn a_probe_kernel_depends_on_the_kernel_interface_alone() {
        let probe = "solidcraft-kernel-probe";
        assert_eq!(classify(probe), Some(Class::Testkit));
        assert!(check(&[c(probe, &[("solidcraft-kernel-api", Normal, true), ("serde_json", Dev, false)])]).is_empty());
        for (dep, workspace) in [("solidcore-record", false), ("solidcraft-geom", true), ("serde", false)] {
            for kind in [Normal, Build] {
                let v = check(&[c(probe, &[("solidcraft-kernel-api", Normal, true), (dep, kind, workspace)])]);
                assert!(v.iter().any(|v| matches!(v, Violation::ProbeBeyondKernelApi { dep: d, .. } if d == dep)), "{dep} [{kind:?}]");
            }
        }
    }

    #[test]
    fn cad_values_names_no_solidcore_crate() {
        let today = std::fs::read_to_string(crate::root().join(CAD_VALUES_MANIFEST)).unwrap_or_default();
        assert!(today.contains("[dependencies]"), "read {CAD_VALUES_MANIFEST}");
        assert_eq!(cad_values_deps(&today), Vec::<String>::new());
        let plain = "[dependencies]\nserde = \"1\"\n[dev-dependencies]\nserde_json = \"1\"\n";
        assert!(cad_values_deps(plain).is_empty());
        for bad in [
            "[dependencies]\nsolidcore-record = { path = \"../solidcore-record\" }\n",
            "[dev-dependencies]\nsolidcore-ops = \"0.1\"\n",
            "[build-dependencies]\nsolidcore = \"1\"\n",
            "[target.'cfg(unix)'.dependencies]\nsolidcore-kernel = \"1\"\n",
            "[dependencies]\nrecord = { package = \"solidcore-record\", version = \"1\" }\n",
        ] {
            assert_eq!(cad_values_deps(bad).len(), 1, "{bad}");
        }
        // not even the open maths crates: cad-values computes nothing
        assert_eq!(cad_values_deps("[dependencies]\nsolidcore-numerics = \"1\"\n").len(), 1);
    }

    #[test]
    fn only_the_router_names_a_kernel_adapter() {
        let adapter = "solidcraft-kernel-solidcore";
        assert!(check(&[c(ROUTER_CRATE, &[(adapter, Normal, true), ("solidcraft-kernel-api", Normal, true)])]).is_empty());
        // the router reaches solidcore's wrapper only through the adapter
        assert!(!check(&[c(ROUTER_CRATE, &[("solidcraft-smlib", Normal, true)])]).is_empty());
        assert!(check(&[c(adapter, &[("solidcraft-smlib", Normal, true)])]).is_empty());
        for kind in [Normal, Dev, Build] {
            let v = check(&[c("solidcraft-doc", &[(adapter, kind, true)])]);
            assert!(v.iter().any(|v| matches!(v, Violation::AdapterOutsideRouter { krate, .. } if krate == "solidcraft-doc")), "{kind:?}: {v:?}");
        }
    }

    #[test]
    fn only_the_composition_root_names_scx() {
        let scx = "solidcraft-kernel-scx";
        assert!(check(&[c(COMPOSITION_ROOT, &[(scx, Normal, true)])]).is_empty());
        assert!(check(&[c(scx, &[("solidcraft-kernel-api", Normal, true), ("scx-brep", Normal, false)])]).is_empty());
        // the adapter reaches SolidCraft through the kernel interface, never through the router
        assert!(!check(&[c(scx, &[(ROUTER_CRATE, Normal, true)])]).is_empty());
        for krate in [ROUTER_CRATE, "solidcraft-doc", "solidcraft"] {
            for kind in [Normal, Dev, Build] {
                let v = check(&[c(krate, &[(scx, kind, true)])]);
                assert!(v.iter().any(|v| matches!(v, Violation::KernelOutsideRoot { krate: k, .. } if k == krate)), "{krate} {kind:?}: {v:?}");
            }
        }
    }

    #[test]
    fn plugin_crates_must_not_reach_solidcraft_indirectly() {
        let classes = |pkg: &str| if pkg == "generic-helper" { Some(Class::Shared) } else { classify(pkg) };
        let g = [
            c("craft-plugin-wasm", &[("craft-plugin", Normal, true)]),
            c("craft-plugin", &[("generic-helper", Dev, true)]),
            c("generic-helper", &[("solidcraft-ui-text", Build, true), ("craft-plugin", Normal, true)]),
        ];
        let v = check_with(&g, classes);
        for plugin in ["craft-plugin", "craft-plugin-wasm"] {
            assert!(v.iter().any(|v| matches!(v, Violation::PluginDependsOnSolidCraft { krate, via, dep } if krate == plugin && via == "generic-helper" && dep == "solidcraft-ui-text")));
        }
    }

    const PUB: &str = "# public\nsolidcore-ops\nsolidcore-tess\nsolidcore-record\n";

    fn seam_crate(dep: &str, kind: DepKind, from_solidcore: bool) -> Crate {
        Crate {
            name: "solidcraft-doc".into(),
            path: "crates/doc".into(),
            deps: vec![Dep { name: dep.into(), kind, workspace: false, from_solidcore }],
        }
    }

    #[test]
    fn seam_direct_kernel_use_fails() {
        for kind in [Normal, Dev, Build] {
            let e = seam_check(&[seam_crate("solidcore", kind, true)], "", PUB);
            assert_eq!(e.len(), 1, "{kind:?}");
            assert!(e[0].contains("crates/doc") && e[0].contains("`solidcore`"), "{}", e[0]);
            assert!(e[0].contains("call solidcore-ops or solidcore-tess instead (solidcore docs/layers.md") && e[0].contains("solidcore_ops::Order"));
        }
        for dep in ["solidcore-convert", "solidcore-ssi", "step-import", "step-reader"] {
            assert_eq!(seam_check(&[seam_crate(dep, Normal, false)], "", PUB).len(), 1, "{dep}");
        }
        // a solidcore crate with a name this list does not know, found by where it comes from
        assert_eq!(seam_check(&[seam_crate("brand-new-kernel-crate", Normal, true)], "", PUB).len(), 1);
    }

    fn app_crate(path: &str, dep: &str, kind: DepKind) -> Crate {
        Crate {
            name: format!("solidcraft-{}", path.rsplit('/').next().unwrap_or(path)),
            path: path.into(),
            deps: vec![Dep { name: dep.into(), kind, workspace: false, from_solidcore: true }],
        }
    }

    #[test]
    fn adapter_direct_ops_use_outside_the_adapter_fails() {
        for kind in [Normal, Dev, Build] {
            for dep in ["solidcore-ops", "solidcore-tess", "solidcore-step", "solidcore-cadir", "solidcore"] {
                let e = adapter_check(&[app_crate("crates/doc", dep, kind)], "");
                assert_eq!(e.len(), 1, "{dep} {kind:?}");
                assert!(
                    e[0].contains("crates/doc") && e[0].contains(&format!("`{dep}`")) && e[0].contains("solidcraft_kernel::services"),
                    "{}",
                    e[0]
                );
            }
        }
    }

    #[test]
    fn adapter_feature_crates_reach_solidcore_through_the_record_only() {
        let ops = adapter_check(&[app_crate("crates/feature-holes", "solidcore-ops", Normal)], "");
        assert!(ops.len() == 1 && ops[0].contains("crates/feature-holes") && ops[0].contains("`solidcore-ops`"), "{ops:?}");
        assert!(adapter_check(&[app_crate("crates/feature-holes", "solidcore-record", Normal)], "").is_empty());
        let list = "crates/feature-fabrication -> solidcore  stage A\n";
        assert!(adapter_check(&[app_crate("crates/feature-fabrication", "solidcore", Normal)], list).is_empty());
        let e = adapter_check(&[app_crate("crates/feature-fabrication", "solidcore-record", Normal)], list);
        assert!(e.len() == 1 && e[0].contains("no longer used"), "{e:?}");
    }

    #[test]
    fn adapter_record_and_the_adapter_itself_pass() {
        assert!(adapter_check(&[app_crate("crates/doc", "solidcore-record", Normal)], "").is_empty());
        assert!(adapter_check(&[app_crate("crates/kernel/services", "solidcore-ops", Normal)], "").is_empty());
        assert_eq!(adapter_check(&[app_crate("crates/kernel/services", "solidcore", Normal)], "").len(), 1);
        for path in ADAPTER_CRATES {
            assert!(adapter_check(&[app_crate(path, "solidcore-ops", Normal)], "").is_empty(), "{path}");
        }
        assert!(adapter_check(&[app_crate("solidcore/crates/solidcore-ops", "solidcore", Normal)], "").is_empty());
    }

    #[test]
    fn adapter_cadir_boundary_passes_only_for_crates_cadmpeg_and_solidcore_cadir() {
        assert!(adapter_check(&[app_crate("crates/cadmpeg", "solidcore-cadir", Normal)], "").is_empty());
        assert_eq!(adapter_check(&[app_crate("crates/cadmpeg", "solidcore-ops", Normal)], "").len(), 1);
        assert_eq!(adapter_check(&[app_crate("crates/cadmpeg", "solidcore-step", Normal)], "").len(), 1);
        assert_eq!(adapter_check(&[app_crate("crates/io", "solidcore-cadir", Normal)], "").len(), 1);
    }

    #[test]
    fn adapter_listed_use_passes_and_a_gone_one_must_leave() {
        let list = "# exceptions\ncrates/viewport -> solidcore-tess  shared display crate\n";
        assert!(adapter_check(&[app_crate("crates/viewport", "solidcore-tess", Normal)], list).is_empty());
        // listing one crate does not cover another
        assert_eq!(adapter_check(&[app_crate("crates/viewport", "solidcore-ops", Normal)], list).len(), 2);
        let e = adapter_check(&[], list);
        assert!(e.len() == 1 && e[0].contains("no longer used"), "{e:?}");
        let e = adapter_check(&[app_crate("crates/viewport", "solidcore-tess", Normal)], "crates/viewport -> solidcore-tess\n");
        assert!(e.iter().any(|m| m.contains("needs a one-line reason")), "{e:?}");
    }

    #[test]
    fn seam_public_crates_pass() {
        for dep in ["solidcore-ops", "solidcore-tess", "solidcore-record"] {
            assert!(seam_check(&[seam_crate(dep, Normal, true)], "", PUB).is_empty(), "{dep}");
        }
    }

    #[test]
    fn seam_allowlisted_use_passes() {
        let list = "# today\ncrates/doc -> solidcore  a direct call, until the switch\n";
        assert!(seam_check(&[seam_crate("solidcore", Normal, true)], list, PUB).is_empty());
        // listing one crate does not cover another solidcore crate
        assert_eq!(seam_check(&[seam_crate("solidcore-convert", Normal, true)], list, PUB).len(), 2);
    }

    #[test]
    fn seam_removed_use_must_leave_the_list() {
        let list = "crates/doc -> solidcore  a direct call\n";
        let e = seam_check(&[seam_crate("solidcore-ops", Normal, true)], list, PUB);
        assert_eq!(e.len(), 1);
        assert!(e[0].contains("remove it from the list"), "{}", e[0]);
    }

    #[test]
    fn seam_public_list_is_data() {
        // a crate added to the public list passes; one left off it fails
        let c = [seam_crate("solidcore-newthing", Normal, true)];
        assert_eq!(seam_check(&c, "", PUB).len(), 1);
        assert!(seam_check(&c, "", "solidcore-newthing  # ops gained it\n").is_empty());
    }

    #[test]
    fn seam_public_list_prefers_solidcore_copy() {
        let dir = std::env::temp_dir().join(format!("seam-public-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("solidcore")).unwrap();
        std::fs::create_dir_all(dir.join("xtask")).unwrap();
        std::fs::write(dir.join("xtask/solidcore-public.txt"), "old\n").unwrap();
        assert_eq!(read_public(&dir).unwrap(), "old\n");
        std::fs::write(dir.join("solidcore/public-crates.txt"), "new\n").unwrap();
        assert_eq!(read_public(&dir).unwrap(), "new\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_adapter_may_use_any_solidcore_crate() {
        for path in ADAPTER_CRATES {
            for dep in ["solidcore", "solidcore-kernel", "solidcore-convert", "solidcore-blend"] {
                let c = [Crate {
                    name: "adapter".into(),
                    path: (*path).into(),
                    deps: vec![Dep { name: dep.into(), kind: Normal, workspace: false, from_solidcore: true }],
                }];
                assert!(seam_check(&c, "", PUB).is_empty(), "{path} -> {dep}");
                assert!(adapter_check(&c, "").is_empty(), "{path} -> {dep}");
            }
        }
    }

    #[test]
    fn any_crate_may_use_the_open_maths_crates() {
        for dep in ["cad-geom", "solidcore-numerics", "solidcore-geom", "solidcore-nurbs"] {
            assert!(!is_solidcore_name(dep), "{dep}");
            for path in ["crates/doc", "crates/sketch", "crates/feature-holes"] {
                let c = [Crate {
                    name: "app".into(),
                    path: path.into(),
                    deps: vec![Dep { name: dep.into(), kind: Normal, workspace: true, from_solidcore: false }],
                }];
                assert!(seam_check(&c, "", PUB).is_empty(), "{path} -> {dep}");
                assert!(adapter_check(&c, "").is_empty(), "{path} -> {dep}");
            }
        }
        // the kernel crates behind the facade stay closed
        assert!(is_solidcore_name("solidcore-kernel") && is_solidcore_name("solidcore-base"));
    }

    #[test]
    fn seam_list_lines_need_a_reason() {
        let e = seam_check(&[seam_crate("solidcore", Normal, true)], "crates/doc -> solidcore\n", PUB);
        assert!(e.iter().any(|m| m.contains("needs a one-line reason")), "{e:?}");
    }

    #[test]
    fn seam_matches_by_package_name_not_source() {
        let meta: Value = serde_json::from_str(
            r#"{"packages":[{"name":"solidcraft-doc","manifest_path":"/w/crates/doc/Cargo.toml","dependencies":[
                {"name":"solidcore","kind":null,"path":"/w/solidcore/crates/solidcore"},
                {"name":"solidcore-ops","kind":null,"source":"git+https://github.com/tangency-labs/solidcore?rev=abc"}]}]}"#,
        )
        .unwrap();
        let g = from_metadata(&meta, Some(std::path::Path::new("/w"))).unwrap();
        assert_eq!(g[0].path, "crates/doc");
        let e = seam_check(&g, "", PUB);
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].contains("`solidcore`"));
    }

    /// A kernel-neutral crate in the solidcore subtree (cad-values) is no solidcore dependency:
    /// an app crate may name it without a seam line.
    #[test]
    fn a_neutral_crate_in_the_solidcore_subtree_is_not_solidcore() {
        let meta: Value = serde_json::from_str(
            r#"{"packages":[{"name":"solidcraft-viewport","manifest_path":"/w/crates/viewport/Cargo.toml","dependencies":[
                {"name":"cad-values","kind":null,"path":"/w/solidcore/crates/cad-values"},
                {"name":"other","kind":null,"path":"/w/solidcore/crates/other"}]}]}"#,
        )
        .unwrap();
        let g = from_metadata(&meta, Some(std::path::Path::new("/w"))).unwrap();
        assert_eq!(g[0].deps.iter().map(|d| (d.name.as_str(), d.from_solidcore)).collect::<Vec<_>>(), [("cad-values", false), ("other", true)]);
        let e = seam_check(&g, "", PUB);
        assert!(e.len() == 1 && e[0].contains("`other`"), "{e:?}");
    }

    #[test]
    fn metadata_parsing() {
        let meta: Value = serde_json::from_str(
            r#"{"packages":[
                {"name":"solidcraft-doc","dependencies":[
                    {"name":"solidcraft-geom","kind":null,"path":"/x/crates/geom"},
                    {"name":"serde","kind":null},
                    {"name":"proptest","kind":"dev"}]},
                {"name":"solidcraft-geom","dependencies":[]}
            ]}"#,
        )
        .unwrap();
        let g = from_metadata(&meta, None).unwrap();
        assert_eq!(g.len(), 2);
        let doc = g.iter().find(|c| c.name == "solidcraft-doc").unwrap();
        assert!(doc.deps[0].workspace && !doc.deps[1].workspace);
        assert_eq!(doc.deps[2].kind, Dev);
        assert!(check(&g).is_empty());
    }

    fn sc(name: &str, body: &str) -> Vec<String> {
        standalone_check(&[(name.into(), body.into())])
    }

    #[test]
    fn standalone_clean_manifest_passes() {
        let m = "[package]\nname = \"solidcore-ops\"\n[dependencies]\nthiserror = \"2\"\nsolidcore = { path = \"../solidcore\" }\n[dev-dependencies]\ngoldens = { path = \"../goldens\" }\n";
        assert!(sc("solidcore/crates/solidcore-ops/Cargo.toml", m).is_empty());
        let root = "[workspace]\nmembers = [\"crates/a\"]\n[workspace.dependencies]\nlocal = { path = \"crates/a\" }\n";
        assert!(sc("solidcore/Cargo.toml", root).is_empty());
    }

    #[test]
    fn standalone_path_outside_solidcore_fails() {
        let m = "[dependencies]\ngeom = { path = \"../../../crates/geom\" }\n";
        let e = sc("solidcore/crates/ops/Cargo.toml", m);
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].contains("solidcore/crates/ops/Cargo.toml") && e[0].contains("`geom`") && e[0].contains("solidcore must build on its own"));
        // From the workspace root, one step up is already outside.
        assert_eq!(sc("solidcore/Cargo.toml", "[workspace.dependencies]\nx = { path = \"../crates/x\" }\n").len(), 1);
    }

    #[test]
    fn standalone_solidcraft_crate_fails() {
        let e = sc("solidcore/crates/ops/Cargo.toml", "[dependencies]\nsolidcraft-geom = \"0.1\"\n");
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].contains("solidcraft-geom"));
        let renamed = "[dependencies]\ng = { package = \"solidcraft-geom\", version = \"0.1\" }\n";
        assert_eq!(sc("solidcore/crates/ops/Cargo.toml", renamed).len(), 1);
    }

    #[test]
    fn standalone_dev_build_target_and_patch_leaks_fail() {
        let dev = "[dev-dependencies]\ngeom = { path = \"../../../crates/geom\" }\n";
        assert_eq!(sc("solidcore/crates/ops/Cargo.toml", dev).len(), 1);
        let build = "[build-dependencies]\nsolidcraft-testkit = { path = \"../../../crates/testkit\" }\n";
        assert!(!sc("solidcore/crates/ops/Cargo.toml", build).is_empty());
        let target = "[target.'cfg(unix)'.dependencies]\ngeom = { path = \"../../../crates/geom\" }\n";
        assert_eq!(sc("solidcore/crates/ops/Cargo.toml", target).len(), 1);
        let patch = "[patch.crates-io]\nfoo = { path = \"../crates/foo\" }\n";
        assert_eq!(sc("solidcore/Cargo.toml", patch).len(), 1);
    }

    #[test]
    fn cadmpeg_new_use_without_a_line_fails() {
        let io = ("crates/io/Cargo.toml".to_owned(), "[dependencies]\ncadmpeg-ir = { workspace = true }\n".to_owned());
        let e = cadmpeg_check(std::slice::from_ref(&io), "");
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].contains("crates/io/Cargo.toml") && e[0].contains("`cadmpeg-ir`"));
        assert!(cadmpeg_check(&[io], "crates/io/Cargo.toml -> cadmpeg-ir  #24808 io goes through crates/cadmpeg\n").is_empty());
        // Renamed, dev, target and workspace tables count too; the homes and other crates do not.
        let renamed =
            "[dev-dependencies]\nir = { package = \"cadmpeg-ir\", version = \"0.6\" }\n[target.'cfg(unix)'.dependencies]\ncadmpeg-core = \"0.6\"\n";
        assert_eq!(cadmpeg_check(&[("crates/x/Cargo.toml".into(), renamed.into())], "").len(), 2);
        let ws = "[workspace.dependencies]\ncadmpeg-registry = \"0.6\"\nserde = \"1\"\n";
        assert_eq!(cadmpeg_check(&[("Cargo.toml".into(), ws.into())], "").len(), 1);
        for home in CADMPEG_HOMES {
            assert!(cadmpeg_check(&[((*home).into(), "[dependencies]\ncadmpeg-ir = \"0.6\"\n".into())], "").is_empty());
        }
    }

    #[test]
    fn cadmpeg_stale_or_malformed_line_fails() {
        let kernel = ("crates/kernel/Cargo.toml".to_owned(), "[dependencies]\nserde = \"1\"\n".to_owned());
        let e = cadmpeg_check(&[kernel], "crates/kernel/Cargo.toml -> cadmpeg-ir  #24808\n");
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].contains("no longer used"));
        assert_eq!(cadmpeg_check(&[], "crates/kernel/Cargo.toml -> cadmpeg-ir\n").len(), 1);
        assert_eq!(cadmpeg_check(&[], "crates/kernel/Cargo.toml cadmpeg-ir  #24808\n").len(), 1);
    }

    #[test]
    fn an_app_turns_on_every_default_feature_of_the_window_crate() {
        const DEP: &str = "[dependencies]\nsolidcraft-ui-egui = { workspace = true }\n";
        let m = |app: &str| {
            let ui = "[package]\nname = \"solidcraft-ui-egui\"\n[features]\ndefault = [\"usage-stats\", \"solidcore\"]\n";
            vec![("crates/ui-egui/Cargo.toml".to_owned(), ui.to_owned()), ("apps/a/Cargo.toml".to_owned(), app.to_owned())]
        };
        // Named for the engine only, as both apps were.
        let forgot = "[features]\ndefault = [\"solidcore\", \"usage-stats\"]\nsolidcore = [\"solidcraft-engine/solidcore\"]\nusage-stats = [\"solidcraft-ui-egui/usage-stats\"]\n";
        let e = window_features_check(&m(&format!("{forgot}{DEP}")));
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].starts_with("apps/a/Cargo.toml:") && e[0].contains("`solidcraft-ui-egui/solidcore`"), "{e:?}");
        // Through a feature of its own that another one turns on, or on the dependency itself.
        let through = "[features]\ndefault = [\"all\"]\nall = [\"solidcore\", \"solidcraft-ui-egui/usage-stats\"]\nsolidcore = [\"solidcraft-ui-egui/solidcore\"]\n";
        assert!(window_features_check(&m(&format!("{through}{DEP}"))).is_empty());
        let on_dep = "[dependencies]\nsolidcraft-ui-egui = { workspace = true, features = [\"solidcore\", \"usage-stats\"] }\n";
        assert!(window_features_check(&m(on_dep)).is_empty());
        // A feature the app has but doesn't turn on by default is still left out.
        let off = "[features]\ndefault = [\"solidcraft-ui-egui/usage-stats\"]\nsolidcore = [\"solidcraft-ui-egui/solidcore\"]\n";
        assert_eq!(window_features_check(&m(&format!("{off}{DEP}"))).len(), 1);
        // An app without the window has nothing to turn on; a missing window crate is said.
        assert!(window_features_check(&m("[dependencies]\nsolidcraft-engine = { workspace = true }\n")).is_empty());
        assert_eq!(window_features_check(&[]).len(), 1);
    }

    /// The apps as they are in the repository.
    #[test]
    fn the_apps_in_the_repository_have_the_whole_window() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let manifests = read_all_manifests(root).unwrap();
        let apps = manifests.iter().filter(|(f, t)| f.starts_with("apps/") && t.contains("solidcraft-ui-egui = ")).count();
        assert!(apps >= 2, "the desktop and the web app are read: {apps}");
        assert_eq!(window_features_check(&manifests), Vec::<String>::new());
    }
}
