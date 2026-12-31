//! `cargo xtask mesh-decisions`: model decisions use exact geometry. What an operation does,
//! which bodies it touches, which face or edge a point or a name refers to, depths and nearness
//! are worked out from the exact B-rep (SMLib: `Body::exact_bounds`, `apart` in
//! `crates/kernel-solidcore/src/ops.rs`, point classification, projection). A mesh, a body's display
//! tessellation or an imported mesh body, is for display, export, picking previews and measuring
//! mesh bodies.
//!
//! The check reads the non-test Rust of the model crates ([`CRATES`]), following each crate's
//! module tree from its `lib.rs` (a `#[cfg(test)]` module, function or impl is left out), and
//! finds the functions that use a mesh ([`site_uses`] names the patterns). The modules and the
//! functions whose job is display, export, previews or mesh bodies are skipped
//! ([`SKIPPED_MODULES`], [`SKIPPED_FUNCTIONS`], each with its reason).
//! Every other function that uses a mesh is a decision site. The sites there are today are
//! listed in [`LIST`], one file a site, `<path>/<function>.txt` holding what it decides with the
//! mesh (a method `Type::name` is `Type.name.txt`), so two fixes never edit the same file. The
//! list only shrinks: the check fails on a site the list does not name, and on a listed site that
//! no longer uses a mesh (its fix deletes its file), as `tests/KNOWN_FAILING_TESTS` and
//! `schema/unconverted.txt` do.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use syn::visit::{self, Visit};

pub const LIST: &str = "xtask/mesh-decisions";

/// The crates whose code decides geometry: the document, the engine and the kernel.
pub const CRATES: &[&str] = &["crates/doc", "crates/engine", "crates/feature-drawing", "crates/feature-plastic", "crates/kernel-solidcore"];

/// The crates where `ModelBody::mesh()` (no argument) is a display mesh. In the kernel, the
/// one argument-less `mesh()` is a T-spline's control net (`solidcore_nurbs::tspline::TSpline::mesh`),
/// which is exact geometry, and `ModelBody` does not exist there.
const MODEL_BODY_CRATES: &[&str] = &["crates/doc", "crates/engine"];

/// Modules (a file, or a directory with everything below it) whose job is display, export,
/// previews or mesh bodies: their mesh use is what a mesh is for. Or that hold no mesh at all,
/// only a field the check's syntactic pattern takes for one.
pub const SKIPPED_MODULES: &[(&str, &str)] = &[
    ("crates/doc/src/display_quality.rs", "the viewport's display quality levels"),
    ("crates/doc/src/gpu_plan.rs", "the display plan in the form the viewport evaluates on the GPU"),
    ("crates/doc/src/placed_mesh.rs", "the display meshes and plans of bodies and placed parts"),
    ("crates/doc/src/point_cloud.rs", "no mesh: the triangles of a point cloud's own complex"),
    ("crates/doc/src/point_cloud_complex.rs", "no mesh: the triangles of a point cloud's own complex"),
    ("crates/doc/src/point_cloud_distribution.rs", "no mesh: the triangles of a point cloud's own complex"),
    ("crates/engine/src/thumbnail.rs", "a design's thumbnail picture"),
    ("crates/engine/src/cmd/mesh.rs", "mesh bodies: repair, decimate and inspect imported meshes"),
    ("crates/engine/src/cmd/render", "rendered pictures"),
    ("crates/engine/src/cmd/render.rs", "rendered pictures"),
    ("crates/engine/src/cmd/silhouette.rs", "a picture's view-aligned silhouette of the display meshes"),
    ("crates/engine/src/cmd/surface_analysis.rs", "view analyses: zebra, draft and curvature shading of the display mesh"),
    ("crates/engine/src/cosmetic_threads.rs", "cosmetic thread hatching drawn on the displayed triangles"),
    ("crates/engine/src/drawing_view_lines.rs", "a drawing's view lines and their counts, from display meshes"),
    (
        "crates/engine/src/forms_prototype/extrusion_preview.rs",
        "display-only extrusion feedback; authored extrusion is computed and accepted separately",
    ),
    ("crates/engine/src/fuzz.rs", "the fuzz harness, which frames what it built"),
    ("crates/engine/src/mesh_lines/meshes.rs", "a drawing's view lines from display meshes"),
    ("crates/engine/src/mesh_lines/scene.rs", "a drawing's hidden-line occlusion over display meshes"),
    ("crates/engine/src/pick_pieces.rs", "the pieces a click on a rim or surface picks, over the display mesh, as hover and box select take them"),
    ("crates/engine/src/product_scene.rs", "the scene a rendered picture draws"),
    ("crates/engine/src/render_jobs.rs", "rendered pictures"),
    ("crates/engine/src/schema/drawing_view.rs", "the counts of a drawing's view lines from display meshes"),
    ("crates/engine/src/slicer_files.rs", "the mesh export a 3D-printing slicer opens"),
    ("crates/engine/src/snap.rs", "the pointer's snap preview over the display mesh"),
    ("crates/engine/src/view.rs", "the viewport's meshes, edges and highlights"),
    ("crates/kernel-solidcore/src/meshbody.rs", "mesh bodies"),
    ("crates/kernel-solidcore/src/native/preview.rs", "a feature's preview mesh"),
    ("crates/kernel-solidcore/src/polybool.rs", "mesh bodies: booleans of a body with a closed triangle mesh"),
];

/// Functions, in modules that also decide geometry, whose job is the display mesh itself, a
/// preview, or a mesh body.
pub const SKIPPED_FUNCTIONS: &[(&str, &str)] = &[
    (
        "crates/doc/src/document.rs:MeshData::generate_crease_normals",
        "mesh bodies: explicit shading metadata; positions, triangles and model decisions are unchanged",
    ),
    ("crates/doc/src/document.rs:MeshData::eq", "mesh bodies: compares imported mesh source-array identities"),
    ("crates/doc/src/construct.rs:lies_on_mesh", "mesh bodies: whether a face pick landed on a mesh body, which has no faces"),
    ("crates/doc/src/eval.rs:ImportDigests::of", "mesh-body imports: retained content identities, not tessellated-solid decisions"),
    ("crates/doc/src/eval.rs:MeshDigest::matches", "mesh-body imports: compares retained source-array identities"),
    ("crates/doc/src/eval.rs:ModelBody::display_plan", "the display plan"),
    ("crates/doc/src/eval.rs:ModelBody::gpu_plan_at", "the display plan in the form the GPU evaluates"),
    ("crates/doc/src/eval.rs:ModelBody::read_mesh_in_place", "the display mesh where the body stands"),
    ("crates/doc/src/eval.rs:ModelBody::plan_mesh", "the display plan's mesh"),
    ("crates/doc/src/eval.rs:ModelBody::plan_mesh_at", "the display plan's mesh"),
    ("crates/doc/src/eval.rs:ModelBody::plan_mesh_in_place_at", "the display plan's mesh where the body stands"),
    ("crates/doc/src/eval.rs:ModelBody::plan_mesh_soon", "the display plan's mesh, made ahead"),
    ("crates/doc/src/eval.rs:ModelBody::refined_display", "the display plan at a finer quality"),
    ("crates/doc/src/eval.rs:ModelBody::warm_plan_in_place", "the display plan, made ahead"),
    ("crates/doc/src/eval.rs:ModelState::warm_display", "display meshes made ahead"),
    ("crates/doc/src/eval.rs:ModelState::warm_display_at", "display meshes made ahead"),
    ("crates/doc/src/eval.rs:ModelState::warm_meshes", "display meshes made ahead"),
    ("crates/doc/src/eval.rs:PreparedMeshImport::body", "mesh-body imports: compares retained source-array identities"),
    ("crates/doc/src/eval.rs:build_import_mesh", "mesh bodies: a mesh import's triangles"),
    ("crates/doc/src/eval.rs:feature_json", "fingerprints feature inputs; triangles are only embedded mesh-body source data"),
    ("crates/doc/src/eval.rs:mesh_content_digest", "mesh-body imports: hashes source arrays without geometric classification"),
    ("crates/doc/src/forms/profile.rs:Profile::display_with_body", "the fitted CAD surface's display mesh and editable guide drawing"),
    ("crates/doc/src/forms/profile.rs:Profile::preview", "the editable Surface guide grid's preview mesh and picking index"),
    ("crates/doc/src/forms/profile/partition.rs:display_mesh", "the Surface display's skin triangles and logical guide drawing"),
    ("crates/doc/src/name_lookup.rs:mesh_body_edges", "mesh bodies: an imported mesh body's edges, which are its mesh's, for finding one by name"),
    ("crates/doc/src/placement_reuse.rs:same_feature", "mesh bodies: compares imported mesh source-array identities"),
    (
        "crates/doc/src/project.rs:section_segments",
        "mesh bodies, and the sections of links made up to 0.68.0 (project_sampled.rs): every other B-rep section uses the exact trimmed-face query",
    ),
    ("crates/doc/src/project_sampled.rs:body_section", "a link made up to 0.68.0 keeps the curves it was made with, which later features name"),
    ("crates/doc/src/project_sampled.rs:face_section", "a link made up to 0.68.0 keeps the curves it was made with, which later features name"),
    ("crates/doc/src/project3d.rs:flat_outline", "mesh bodies: the flat patch of an imported mesh's triangles that a face pick on it means"),
    ("crates/doc/src/project3d.rs:iso_curve", "mesh bodies only: B-rep iso curves use exact surface parameters and trims"),
    ("crates/engine/src/cmd/file.rs:mesh_data", "mesh bodies: copies a linked mesh body's data"),
    ("crates/engine/src/cmd/file.rs:saved_preview", "the preview picture saved in a design"),
    ("crates/engine/src/cmd/forms_prototype/blend/surface.rs:bodies", "Blender surface export's triangle meshes of evaluated CAD bodies"),
    (
        "crates/engine/src/cmd/package_flatten.rs:mesh_base",
        "mesh bodies: File > Package without history keeps a body the user chose as a mesh, as the mesh exports write it",
    ),
    ("crates/engine/src/cmd/plugin.rs:mesh", "a plugin's model.mesh export: a bounded copy of a body's display tessellation"),
    (
        "crates/engine/src/cmd/sketch_inspect.rs:mesh_body_minimum_radii",
        "mesh bodies: normal-turn radius estimates for imported meshes; B-rep faces use exact surfaces",
    ),
    (
        "crates/engine/src/version_compare.rs:display_triangles",
        "the triangles a version compare colours; whether each piece changed is measured on the other version's exact faces",
    ),
    ("crates/kernel-solidcore/src/body.rs:Body::classify_point", "mesh bodies: its mesh-body branch (a B-rep is classified by SMLib)"),
    ("crates/kernel-solidcore/src/body.rs:Body::display_plan", "the display plan the viewport draws, the router's or the held kernel's"),
    ("crates/kernel-solidcore/src/body.rs:Body::mesh_with_plan", "the display mesh of a display plan made already"),
    ("crates/kernel-solidcore/src/body.rs:Body::retained_bytes", "the evaluation cache's memory estimate"),
    ("crates/kernel-solidcore/src/loopback.rs:Loopback::tessellate", "the loopback kernel's display tessellation of a body it holds"),
    ("crates/kernel-solidcore/src/step_in/records.rs:mesh_part", "mesh bodies: an imported part given as triangles, checked and made a mesh body"),
];

/// What a function does with a mesh, the patterns the check matches:
/// - `.mesh(t)` (one argument): `kernel::Body::mesh`, a body's tessellation;
/// - `.mesh()` or `.try_mesh()` (none), in [`MODEL_BODY_CRATES`]: a model body's display mesh;
/// - `.mesh_plan(t)`, `.mesh_of(plan)`: the tessellation plan and the mesh it evaluates to;
/// - `.plan_mesh()`, `.plan_mesh_at(q)`, `.display_plan()`, `.display_plan_at(q)`: the display
///   plan and its mesh;
/// - `mesh_box(..)`, `body_box(..)`, `reference_mesh(..)`: a box or mesh from a tessellation;
/// - `.triangles`: reading a mesh's triangles (nearest point, ray casts, inside tests);
/// - `closest_on_triangle(..)`: the nearest point of a triangle.
fn site_uses(call: &Call, model_body: bool) -> Option<&'static str> {
    match (call, call.name()) {
        (Call::Method { args: 1, .. }, "mesh") => Some(".mesh(t)"),
        (Call::Method { args: 0, .. }, "mesh") if model_body => Some(".mesh()"),
        (Call::Method { args: 0, .. }, "try_mesh") if model_body => Some(".try_mesh()"),
        (Call::Method { .. }, "mesh_plan") => Some(".mesh_plan()"),
        (Call::Method { .. }, "mesh_of") => Some(".mesh_of()"),
        (Call::Method { .. }, "plan_mesh" | "plan_mesh_at") => Some(".plan_mesh()"),
        (Call::Method { .. }, "display_plan" | "display_plan_at") => Some(".display_plan()"),
        (Call::Function { .. }, "mesh_box") => Some("mesh_box()"),
        (Call::Function { .. }, "body_box") => Some("body_box()"),
        (Call::Function { .. }, "reference_mesh") => Some("reference_mesh()"),
        (Call::Function { .. }, "closest_on_triangle") => Some("closest_on_triangle()"),
        (Call::Method { args: 0, .. }, "triangle_indices") => Some(".triangle_indices()"),
        (Call::Field { .. }, "triangles") => Some(".triangles"),
        _ => None,
    }
}

/// A use in the source that [`site_uses`] grades.
enum Call {
    Method { name: String, args: usize },
    Function { name: String },
    Field { name: String },
}

impl Call {
    fn name(&self) -> &str {
        match self {
            Call::Method { name, .. } | Call::Function { name } | Call::Field { name } => name,
        }
    }
}

pub fn run(root: &Path) -> Result<(), String> {
    println!("{}", check(root, SKIPPED_MODULES, SKIPPED_FUNCTIONS)?);
    Ok(())
}

/// The sites under `root`, these modules and functions skipped, graded against [`LIST`].
fn check(root: &Path, modules: &[(&str, &str)], functions: &[(&str, &str)]) -> Result<String, String> {
    let found = scan_skipping(root, modules, functions)?;
    let text = read_list(&root.join(LIST)).map_err(|e| format!("{LIST}: {e}"))?;
    grade(&text, &found).map_err(|e| format!("{LIST}: {e}"))
}

/// The listed sites as the known-failing format grades them: `<path>:<function> <why>`, one a
/// line, sorted. Each `.txt` file under `dir` is a site: its path below `dir` is the source file
/// and its stem the function (`.` for `::`), and it holds the reason on one line.
fn read_list(dir: &Path) -> Result<String, String> {
    let mut lines = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(here) = pending.pop() {
        for entry in std::fs::read_dir(&here).map_err(|e| format!("{}: {e}", here.display()))? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            if path.extension().is_none_or(|x| x != "txt") {
                continue;
            }
            let shown = relative(dir, &path);
            let (file, function) = shown.rsplit_once('/').ok_or_else(|| format!("{shown}: a site's file sits under its source path"))?;
            let function = function.strip_suffix(".txt").unwrap_or(function).replace('.', "::");
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{shown}: {e}"))?;
            let why = text.trim();
            if why.is_empty() || why.contains('\n') {
                return Err(format!("{shown}: say on one line what the function decides with the mesh"));
            }
            lines.push(format!("{file}:{function} {why}"));
        }
    }
    lines.sort();
    Ok(lines.join("\n"))
}

/// Every decision site under `root`, these modules and functions skipped: `<path>:<function>`
/// with the patterns it uses. A skipped module that does not exist, or a skipped function that
/// does not use a mesh, is an error: the skips stay true.
fn scan_skipping(root: &Path, modules: &[(&str, &str)], functions: &[(&str, &str)]) -> Result<BTreeMap<String, Vec<&'static str>>, String> {
    for (skip, _) in modules {
        if !root.join(skip).exists() {
            return Err(format!("{skip} is skipped but does not exist: take it off SKIPPED_MODULES in xtask/src/mesh_decisions.rs"));
        }
    }
    let mut found = BTreeMap::new();
    for krate in CRATES {
        let model_body = MODEL_BODY_CRATES.contains(krate);
        // The crate's module files a level of the module tree at a time, each read and parsed once
        // on a core of its own: its sites, and the files of the modules it declares (the next level).
        let mut level = vec![(root.join(krate).join("src/lib.rs"), true)];
        let mut seen = BTreeSet::new();
        while !level.is_empty() {
            let parsed = crate::parallel::map(&level, |(file, owns_dir)| module(file, *owns_dir, model_body))?;
            let mut next = Vec::new();
            for ((file, owns_dir), parsed) in level.iter().zip(parsed) {
                let (sites, children) = parsed?;
                // A file reached again the same way adds nothing; reached as `name.rs` and as a
                // directory's module it declares children in two places, as before.
                if !seen.insert((file.clone(), *owns_dir)) {
                    continue;
                }
                let rel = relative(root, file);
                if !modules.iter().any(|(skip, _)| rel == *skip || rel.starts_with(&format!("{skip}/"))) {
                    for (function, uses) in sites {
                        found.insert(format!("{rel}:{function}"), uses);
                    }
                }
                next.extend(children);
            }
            level = next;
        }
    }
    for (skip, _) in functions {
        if found.remove(*skip).is_none() {
            return Err(format!("{skip} is skipped but uses no mesh: take it off SKIPPED_FUNCTIONS in xtask/src/mesh_decisions.rs"));
        }
    }
    Ok(found)
}

pub(crate) fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

/// A function's name in its file, with the mesh patterns it uses.
type Sites = BTreeMap<String, Vec<&'static str>>;

/// The module at `file`, read and parsed once: the functions in it that use a mesh, and the files
/// of the non-test modules it declares, each with whether it owns its directory. `owns_dir` is
/// whether `file` is a `lib.rs` or `mod.rs` (its submodules sit beside it) rather than `name.rs`
/// (its submodules sit in `name/`).
/// Whether `source` may declare an out-of-line module (`mod <ident>;`).
/// Conservatively scans bytes for the standalone keyword `mod` followed (ignoring whitespace and
/// comments) by an identifier and `;`, so files that only have inline `#[cfg(test)] mod tests { ... }`
/// do not need a full `syn::parse_file` during module discovery.
pub(crate) fn may_have_out_of_line_mod(source: &str) -> bool {
    let b = source.as_bytes();
    let skip_ws_comments = |mut j: usize| -> usize {
        loop {
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j + 1 < b.len() && b[j] == b'/' && b[j + 1] == b'/' {
                j += 2;
                while j < b.len() && b[j] != b'\n' {
                    j += 1;
                }
            } else if j + 1 < b.len() && b[j] == b'/' && b[j + 1] == b'*' {
                j += 2;
                let mut depth = 1usize;
                while j + 1 < b.len() && depth > 0 {
                    if b[j] == b'/' && b[j + 1] == b'*' {
                        depth += 1;
                        j += 2;
                    } else if b[j] == b'*' && b[j + 1] == b'/' {
                        depth -= 1;
                        j += 2;
                    } else {
                        j += 1;
                    }
                }
            } else {
                return j;
            }
        }
    };
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            i += 1;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            if &b[start..i] == b"mod" {
                let mut j = skip_ws_comments(i);
                if j + 2 < b.len() && b[j] == b'r' && b[j + 1] == b'#' {
                    j += 2;
                }
                if j < b.len() && (b[j].is_ascii_alphabetic() || b[j] == b'_') {
                    j += 1;
                    while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                        j += 1;
                    }
                    j = skip_ws_comments(j);
                    if b.get(j) == Some(&b';') {
                        return true;
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    false
}

fn has_mesh_keyword(source: &str) -> bool {
    ["mesh", "display_plan", "body_box", "closest_on_triangle", "triangle_indices", "triangles"].iter().any(|k| source.contains(k))
}

/// Strips top-level `#[cfg(test)] mod ...;` and `#[cfg(test)] mod ... { ... }` blocks (along with
/// any outer attributes and doc comments immediately attached to them), replacing stripped bytes
/// with only their `\n` characters so line numbers for the rest of the file stay exact.
///
/// Falls back cleanly to `Cow::Borrowed(source)` on any unbalanced delimiter/unterminated literal
/// so `syn::parse_file` still fails closed identically on invalid Rust.
pub(crate) fn strip_cfg_test_mods(source: &str) -> Cow<'_, str> {
    strip_top_level_test_items(source, false)
}

/// Like [`strip_cfg_test_mods`], and also strips top-level `#[test] fn ... { ... }`,
/// `#[cfg(test)] fn ... { ... }`, and `#[cfg(test)] macro_rules! ... { ... }` items whose bodies
/// are ignored by non-test repository checks (`ui-containers`, `app-geometry`).
pub(crate) fn strip_test_only_items(source: &str) -> Cow<'_, str> {
    strip_top_level_test_items(source, true)
}

/// True when a whitespace-stripped attribute body is `cfg(test)` or `cfg(all(..., test, ...))`,
/// matching [`test_only`].
fn is_cfg_test_compact(compact: &[u8]) -> bool {
    if compact == b"cfg(test)" {
        return true;
    }
    let Some(inner) = compact.strip_prefix(b"cfg(all(").and_then(|s| s.strip_suffix(b"))")) else {
        return false;
    };
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, &c) in inner.iter().enumerate() {
        match c {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                if &inner[start..i] == b"test" {
                    return true;
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    depth == 0 && &inner[start..] == b"test"
}

fn strip_top_level_test_items(source: &str, include_fn_and_macro: bool) -> Cow<'_, str> {
    if !source.contains("test") {
        return Cow::Borrowed(source);
    }
    if !include_fn_and_macro && !source.contains("cfg") {
        return Cow::Borrowed(source);
    }
    let b = source.as_bytes();
    let len = b.len();

    let is_id_start = |c: u8| c.is_ascii_alphabetic() || c == b'_';
    let is_id_cont = |c: u8| c.is_ascii_alphanumeric() || c == b'_';

    // Advances past a Rust raw string (`r"..."`, `r#"..."#`, `br#"..."#`, `cr#"..."#`) starting at
    // `i`, returning the index immediately after its closing quotes+hashes, or `None` if not a raw
    // string or unterminated.
    let skip_raw_string = |start: usize| -> Option<usize> {
        let mut p = start;
        if b.get(p) == Some(&b'b') || b.get(p) == Some(&b'c') {
            p += 1;
        }
        if b.get(p) != Some(&b'r') {
            return None;
        }
        p += 1;
        let mut hashes = 0usize;
        while p < len && b[p] == b'#' {
            hashes += 1;
            p += 1;
        }
        if b.get(p) != Some(&b'"') {
            return None;
        }
        p += 1;
        while p < len {
            if b[p] == b'"' {
                let mut h = 0usize;
                while h < hashes && b.get(p + 1 + h) == Some(&b'#') {
                    h += 1;
                }
                if h == hashes {
                    return Some(p + 1 + hashes);
                }
            }
            p += 1;
        }
        None
    };

    // Advances past a normal/byte/c string literal starting at the opening `"` at `q`.
    let skip_string = |q: usize| -> Option<usize> {
        let mut p = q + 1;
        while p < len {
            match b[p] {
                b'\\' => p += 2,
                b'"' => return Some(p + 1),
                _ => p += 1,
            }
        }
        None
    };

    // Advances past a `/* ... */` nested block comment starting at `start`.
    let skip_block_comment = |start: usize| -> Option<usize> {
        let mut p = start + 2;
        let mut depth = 1usize;
        while p + 1 < len && depth > 0 {
            if b[p] == b'/' && b[p + 1] == b'*' {
                depth += 1;
                p += 2;
            } else if b[p] == b'*' && b[p + 1] == b'/' {
                depth -= 1;
                p += 2;
            } else {
                p += 1;
            }
        }
        (depth == 0).then_some(p)
    };

    // Advances past a char/byte literal (`'a'`, `'\''`, `'\x7f'`, `'\u{1234}'`) starting at `'`.
    // Returns `None` if this `'` starts a lifetime (`'a`, `'static`, `'_`).
    let skip_char_lit = |tick: usize| -> Option<usize> {
        if tick + 1 >= len {
            return None;
        }
        if b[tick + 1] == b'\\' {
            let mut p = tick + 2;
            if p >= len {
                return None;
            }
            p += 1;
            while p < len && p <= tick + 12 {
                if b[p] == b'\'' {
                    return Some(p + 1);
                }
                p += 1;
            }
            return None;
        }
        // Single UTF-8 char followed by `'`:
        let ch_len = source[tick + 1..].chars().next()?.len_utf8();
        let end = tick + 1 + ch_len;
        (b.get(end) == Some(&b'\'')).then_some(end + 1)
    };

    // Scans forward from an opening delimiter (`{`, `[`, `(`) at `open` to its matching close,
    // returning the index immediately after the closing delimiter, or `None` on mismatch/EOF.
    let skip_balanced = |open: usize| -> Option<usize> {
        let mut stack: Vec<u8> = vec![match b[open] {
            b'{' => b'}',
            b'[' => b']',
            b'(' => b')',
            _ => return None,
        }];
        let mut p = open + 1;
        while p < len && !stack.is_empty() {
            match b[p] {
                b'/' if b.get(p + 1) == Some(&b'/') => {
                    p += 2;
                    while p < len && b[p] != b'\n' {
                        p += 1;
                    }
                }
                b'/' if b.get(p + 1) == Some(&b'*') => {
                    p = skip_block_comment(p)?;
                }
                b'"' => {
                    p = skip_string(p)?;
                }
                b'r' | b'b' | b'c' => {
                    if let Some(end) = skip_raw_string(p) {
                        p = end;
                    } else if (b[p] == b'b' || b[p] == b'c') && b.get(p + 1) == Some(&b'"') {
                        p = skip_string(p + 1)?;
                    } else if b[p] == b'b' && b.get(p + 1) == Some(&b'\'') {
                        p = skip_char_lit(p + 1)?;
                    } else {
                        p += 1;
                        while p < len && is_id_cont(b[p]) {
                            p += 1;
                        }
                    }
                }
                b'\'' => {
                    if let Some(end) = skip_char_lit(p) {
                        p = end;
                    } else {
                        p += 1;
                    }
                }
                b'{' => {
                    stack.push(b'}');
                    p += 1;
                }
                b'[' => {
                    stack.push(b']');
                    p += 1;
                }
                b'(' => {
                    stack.push(b')');
                    p += 1;
                }
                b'}' | b']' | b')' => {
                    if stack.pop() != Some(b[p]) {
                        return None;
                    }
                    p += 1;
                }
                c if is_id_start(c) => {
                    p += 1;
                    while p < len && is_id_cont(b[p]) {
                        p += 1;
                    }
                }
                _ => p += 1,
            }
        }
        stack.is_empty().then_some(p)
    };

    let is_exact_cfg_test = |body: &[u8]| -> bool {
        let compact: Vec<u8> = body.iter().copied().filter(|c| !c.is_ascii_whitespace()).collect();
        is_cfg_test_compact(&compact)
    };

    let is_exact_test_attr = |body: &[u8]| -> bool {
        let compact: Vec<u8> = body.iter().copied().filter(|c| !c.is_ascii_whitespace()).collect();
        compact == b"test"
    };

    let skip_ws_and_plain_comments = |mut p: usize| -> Option<usize> {
        loop {
            while p < len && b[p].is_ascii_whitespace() {
                p += 1;
            }
            if p + 1 < len && b[p] == b'/' && b[p + 1] == b'/' {
                p += 2;
                while p < len && b[p] != b'\n' {
                    p += 1;
                }
            } else if p + 1 < len && b[p] == b'/' && b[p + 1] == b'*' {
                p = skip_block_comment(p)?;
            } else {
                return Some(p);
            }
        }
    };

    let mut strips: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    let mut attr_run_start: Option<usize> = None;
    let mut saw_cfg_test = false;
    let mut saw_test_attr = false;

    while i < len {
        // Whitespace does not break an outer attribute/doc-comment run.
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Comments: doc comments (`///` not `////`, `/**` not `/***`/`/**/`) can precede an item's
        // outer attributes, so start `attr_run_start` on them if not already started.
        if b[i] == b'/' && b.get(i + 1) == Some(&b'/') {
            let is_outer_doc = b.get(i + 2) == Some(&b'/') && b.get(i + 3) != Some(&b'/');
            if is_outer_doc && attr_run_start.is_none() {
                attr_run_start = Some(i);
            }
            i += 2;
            while i < len && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            let is_outer_doc = b.get(i + 2) == Some(&b'*') && !matches!(b.get(i + 3), Some(&b'*') | Some(&b'/'));
            if is_outer_doc && attr_run_start.is_none() {
                attr_run_start = Some(i);
            }
            let Some(end) = skip_block_comment(i) else { return Cow::Borrowed(source) };
            i = end;
            continue;
        }
        // Outer attribute `#[...]` (not inner `#![...]`).
        if b[i] == b'#' && b.get(i + 1) == Some(&b'[') {
            let Some(end) = skip_balanced(i + 1) else { return Cow::Borrowed(source) };
            if attr_run_start.is_none() {
                attr_run_start = Some(i);
            }
            if is_exact_cfg_test(&b[i + 2..end - 1]) {
                saw_cfg_test = true;
            } else if include_fn_and_macro && is_exact_test_attr(&b[i + 2..end - 1]) {
                saw_test_attr = true;
            }
            i = end;
            continue;
        }
        // Inner attribute `#![...]`: does not attach to the next item.
        if b[i] == b'#' && b.get(i + 1) == Some(&b'!') && b.get(i + 2) == Some(&b'[') {
            let Some(end) = skip_balanced(i + 2) else { return Cow::Borrowed(source) };
            attr_run_start = None;
            saw_cfg_test = false;
            saw_test_attr = false;
            i = end;
            continue;
        }

        // We are now at the start of a top-level item (or token).
        if saw_cfg_test || (include_fn_and_macro && saw_test_attr) {
            let run_start = attr_run_start.unwrap_or(i);
            let mut p = i;
            // Optional visibility `pub` or `pub(...)`.
            if b[p..].starts_with(b"pub") && b.get(p + 3).is_none_or(|&c| !is_id_cont(c)) {
                p += 3;
                let Some(next) = skip_ws_and_plain_comments(p) else { return Cow::Borrowed(source) };
                p = next;
                if b.get(p) == Some(&b'(') {
                    let Some(end) = skip_balanced(p) else { return Cow::Borrowed(source) };
                    let Some(next) = skip_ws_and_plain_comments(end) else { return Cow::Borrowed(source) };
                    p = next;
                }
            }
            if saw_cfg_test && b[p..].starts_with(b"mod") && b.get(p + 3).is_none_or(|&c| !is_id_cont(c)) {
                p += 3;
                let Some(next) = skip_ws_and_plain_comments(p) else { return Cow::Borrowed(source) };
                p = next;
                if b[p..].starts_with(b"r#") {
                    p += 2;
                }
                if p < len && is_id_start(b[p]) {
                    p += 1;
                    while p < len && is_id_cont(b[p]) {
                        p += 1;
                    }
                    let Some(next) = skip_ws_and_plain_comments(p) else { return Cow::Borrowed(source) };
                    p = next;
                    if b.get(p) == Some(&b';') {
                        strips.push((run_start, p + 1));
                        i = p + 1;
                        attr_run_start = None;
                        saw_cfg_test = false;
                        saw_test_attr = false;
                        continue;
                    }
                    if b.get(p) == Some(&b'{') {
                        let Some(end) = skip_balanced(p) else { return Cow::Borrowed(source) };
                        strips.push((run_start, end));
                        i = end;
                        attr_run_start = None;
                        saw_cfg_test = false;
                        saw_test_attr = false;
                        continue;
                    }
                }
            } else if include_fn_and_macro {
                // `#[cfg(test)] macro_rules! name { ... }`
                if saw_cfg_test && p == i && b[p..].starts_with(b"macro_rules") && b.get(p + 11).is_none_or(|&c| !is_id_cont(c)) {
                    let Some(mut q) = skip_ws_and_plain_comments(p + 11) else { return Cow::Borrowed(source) };
                    if b.get(q) == Some(&b'!') {
                        let Some(next) = skip_ws_and_plain_comments(q + 1) else { return Cow::Borrowed(source) };
                        q = next;
                        if q < len && is_id_start(b[q]) {
                            q += 1;
                            while q < len && is_id_cont(b[q]) {
                                q += 1;
                            }
                            let Some(next) = skip_ws_and_plain_comments(q) else { return Cow::Borrowed(source) };
                            q = next;
                            if b.get(q) == Some(&b'{') {
                                let Some(end) = skip_balanced(q) else { return Cow::Borrowed(source) };
                                strips.push((run_start, end));
                                i = end;
                                attr_run_start = None;
                                saw_cfg_test = false;
                                saw_test_attr = false;
                                continue;
                            }
                            if matches!(b.get(q), Some(&b'(' | &b'[')) {
                                let Some(end) = skip_balanced(q) else { return Cow::Borrowed(source) };
                                let Some(after) = skip_ws_and_plain_comments(end) else { return Cow::Borrowed(source) };
                                if b.get(after) == Some(&b';') {
                                    strips.push((run_start, after + 1));
                                    i = after + 1;
                                    attr_run_start = None;
                                    saw_cfg_test = false;
                                    saw_test_attr = false;
                                    continue;
                                }
                            }
                        }
                    }
                }
                // `#[test]` / `#[cfg(test)]` free function: `[const] [async] [unsafe] [extern ["..."]] fn <ident> ... { ... }`
                let mut q = p;
                for kw in [b"const".as_slice(), b"async".as_slice(), b"unsafe".as_slice()] {
                    if b[q..].starts_with(kw) && b.get(q + kw.len()).is_none_or(|&c| !is_id_cont(c)) {
                        let Some(next) = skip_ws_and_plain_comments(q + kw.len()) else { return Cow::Borrowed(source) };
                        q = next;
                    }
                }
                if b[q..].starts_with(b"extern") && b.get(q + 6).is_none_or(|&c| !is_id_cont(c)) {
                    let Some(next) = skip_ws_and_plain_comments(q + 6) else { return Cow::Borrowed(source) };
                    q = next;
                    if b.get(q) == Some(&b'"') {
                        let Some(end) = skip_string(q) else { return Cow::Borrowed(source) };
                        let Some(next) = skip_ws_and_plain_comments(end) else { return Cow::Borrowed(source) };
                        q = next;
                    }
                }
                if b[q..].starts_with(b"fn") && b.get(q + 2).is_none_or(|&c| !is_id_cont(c)) {
                    let Some(next) = skip_ws_and_plain_comments(q + 2) else { return Cow::Borrowed(source) };
                    q = next;
                    if b[q..].starts_with(b"r#") {
                        q += 2;
                    }
                    if q < len && is_id_start(b[q]) {
                        q += 1;
                        while q < len && is_id_cont(b[q]) {
                            q += 1;
                        }
                        // Scan signature up to the opening `{` of the function body, tracking
                        // `< ... >` depth (excluding `->`) so `Result<T, E>` return types are
                        // handled cleanly while bailing out conservatively on const-generic braces.
                        let mut angle_depth = 0usize;
                        let mut body_open = None;
                        while q < len {
                            let Some(next) = skip_ws_and_plain_comments(q) else { return Cow::Borrowed(source) };
                            q = next;
                            if q >= len {
                                break;
                            }
                            match b[q] {
                                b'(' | b'[' => {
                                    let Some(end) = skip_balanced(q) else { return Cow::Borrowed(source) };
                                    q = end;
                                }
                                b'-' if b.get(q + 1) == Some(&b'>') => {
                                    q += 2;
                                }
                                b'<' => {
                                    angle_depth += 1;
                                    q += 1;
                                }
                                b'>' => {
                                    angle_depth = angle_depth.saturating_sub(1);
                                    q += 1;
                                }
                                b'{' => {
                                    if angle_depth == 0 {
                                        body_open = Some(q);
                                    }
                                    break;
                                }
                                b';' => break,
                                b'"' => {
                                    let Some(end) = skip_string(q) else { return Cow::Borrowed(source) };
                                    q = end;
                                }
                                b'\'' => {
                                    if let Some(end) = skip_char_lit(q) {
                                        q = end;
                                    } else {
                                        q += 1;
                                    }
                                }
                                _ => q += 1,
                            }
                        }
                        if let Some(open) = body_open {
                            let Some(end) = skip_balanced(open) else { return Cow::Borrowed(source) };
                            strips.push((run_start, end));
                            i = end;
                            attr_run_start = None;
                            saw_cfg_test = false;
                            saw_test_attr = false;
                            continue;
                        }
                    }
                }
            }
        }

        // Not a stripped test item: advance past this top-level token/group cleanly.
        attr_run_start = None;
        saw_cfg_test = false;
        saw_test_attr = false;
        match b[i] {
            b'{' | b'[' | b'(' => {
                let Some(end) = skip_balanced(i) else { return Cow::Borrowed(source) };
                i = end;
            }
            b'"' => {
                let Some(end) = skip_string(i) else { return Cow::Borrowed(source) };
                i = end;
            }
            b'r' | b'b' | b'c' => {
                if let Some(end) = skip_raw_string(i) {
                    i = end;
                } else if (b[i] == b'b' || b[i] == b'c') && b.get(i + 1) == Some(&b'"') {
                    let Some(end) = skip_string(i + 1) else { return Cow::Borrowed(source) };
                    i = end;
                } else if b[i] == b'b' && b.get(i + 1) == Some(&b'\'') {
                    let Some(end) = skip_char_lit(i + 1) else { return Cow::Borrowed(source) };
                    i = end;
                } else {
                    i += 1;
                    while i < len && is_id_cont(b[i]) {
                        i += 1;
                    }
                }
            }
            b'\'' => {
                if let Some(end) = skip_char_lit(i) {
                    i = end;
                } else {
                    i += 1;
                }
            }
            c if is_id_start(c) => {
                i += 1;
                while i < len && is_id_cont(b[i]) {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }

    if strips.is_empty() {
        return Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0usize;
    for (start, end) in strips {
        out.push_str(&source[cursor..start]);
        for &byte in &b[start..end] {
            if byte == b'\n' {
                out.push('\n');
            }
        }
        cursor = end;
    }
    out.push_str(&source[cursor..]);
    Cow::Owned(out)
}

/// Parses `source` into a `syn::File`, stripping top-level `#[cfg(test)] mod ...` blocks first so
/// non-test repository checks do not spend half their CPU building ASTs for inline test modules.
/// Falls back to full `syn::parse_file(source)` if stripping hits any syntax edge case.
pub(crate) fn parse_stripped_or_full(stripped: &str, source: &str) -> Result<syn::File, syn::Error> {
    match syn::parse_file(stripped) {
        Ok(ast) => Ok(ast),
        Err(_) if !std::ptr::eq(stripped.as_ptr(), source.as_ptr()) => syn::parse_file(source),
        Err(e) => Err(e),
    }
}

pub(crate) fn parse_non_test_file(source: &str) -> Result<syn::File, syn::Error> {
    let stripped = strip_test_only_items(source);
    parse_stripped_or_full(&stripped, source)
}

fn module(file: &Path, owns_dir: bool, model_body: bool) -> Result<(Sites, Vec<(PathBuf, bool)>), String> {
    let source = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let stripped = strip_cfg_test_mods(&source);
    let may_have_mods = may_have_out_of_line_mod(&stripped);
    let may_have_mesh = has_mesh_keyword(&stripped);
    if !may_have_mods && !may_have_mesh {
        return Ok((Sites::new(), Vec::new()));
    }
    let ast = parse_stripped_or_full(&stripped, &source).map_err(|e| format!("{}: cannot parse Rust source: {e}", file.display()))?;
    let mut children = Vec::new();
    if may_have_mods {
        let here = file.parent().unwrap_or(Path::new("."));
        let dir = if owns_dir { here.to_path_buf() } else { here.join(file.file_stem().unwrap_or_default()) };
        declared_modules(&ast.items, here, &dir, &mut children);
    }
    let sites = if may_have_mesh { sites_in(&ast, model_body) } else { Sites::new() };
    Ok((sites, children))
}

/// The source files of the module at `file` and of every non-test module below it, into `out`.
/// `owns_dir` is whether `file` is a `lib.rs` or `mod.rs` (its submodules sit beside it) rather
/// than `name.rs` (its submodules sit in `name/`).
pub(crate) fn module_files(file: &Path, owns_dir: bool, out: &mut Vec<PathBuf>) -> Result<(), String> {
    module_files_many(&[(file.to_path_buf(), owns_dir)], out)
}

pub(crate) type ModList = Vec<(PathBuf, bool)>;

/// Fast lossless out-of-line module discovery for `module_files_many`: scans top-level items (and
/// inline `mod foo { ... }` bodies) using our exact Rust byte-lexer, skipping non-`mod` item
/// `{ ... }` bodies without building a full `syn::File` AST. Returns `None` on any complex
/// `#[cfg(...)]` / `#[path = ...]` or unbalanced delimiter so the caller falls back to `syn`.
pub(crate) fn declared_modules_fast(source: &str, file: &Path, owns_dir: bool) -> Option<ModList> {
    let here = file.parent().unwrap_or(Path::new("."));
    let dir = if owns_dir { here.to_path_buf() } else { here.join(file.file_stem().unwrap_or_default()) };
    let mut out = Vec::new();
    declared_modules_fast_in(source, here, &dir, &mut out, None)?;
    Some(out)
}

/// Like [`declared_modules_fast`], returning both `(non_test_children, cfg_test_children)` so
/// directory-walking checks (such as `ui-containers`) can identify out-of-line `#[cfg(test)]`
/// module subtrees without scanning test-only files while still checking unreferenced files.
pub(crate) fn declared_all_and_test_modules_fast(source: &str, file: &Path, owns_dir: bool) -> Option<(ModList, ModList)> {
    let here = file.parent().unwrap_or(Path::new("."));
    let dir = if owns_dir { here.to_path_buf() } else { here.join(file.file_stem().unwrap_or_default()) };
    let mut non_test = Vec::new();
    let mut cfg_test = Vec::new();
    declared_modules_fast_in(source, here, &dir, &mut non_test, Some(&mut cfg_test))?;
    Some((non_test, cfg_test))
}

fn declared_modules_fast_in(source: &str, here: &Path, dir: &Path, out: &mut ModList, mut test_out: Option<&mut ModList>) -> Option<()> {
    let b = source.as_bytes();
    let len = b.len();
    let is_id_start = |c: u8| c.is_ascii_alphabetic() || c == b'_';
    let is_id_cont = |c: u8| c.is_ascii_alphanumeric() || c == b'_';

    let skip_block_comment = |start: usize| -> Option<usize> {
        let mut p = start + 2;
        let mut depth = 1usize;
        while p + 1 < len && depth > 0 {
            if b[p] == b'/' && b[p + 1] == b'*' {
                depth += 1;
                p += 2;
            } else if b[p] == b'*' && b[p + 1] == b'/' {
                depth -= 1;
                p += 2;
            } else {
                p += 1;
            }
        }
        (depth == 0).then_some(p)
    };
    let skip_string = |q: usize| -> Option<usize> {
        let mut p = q + 1;
        while p < len {
            match b[p] {
                b'\\' => p += 2,
                b'"' => return Some(p + 1),
                _ => p += 1,
            }
        }
        None
    };
    let skip_raw_string = |start: usize| -> Option<usize> {
        let mut p = start;
        if b.get(p) == Some(&b'b') || b.get(p) == Some(&b'c') {
            p += 1;
        }
        if b.get(p) != Some(&b'r') {
            return None;
        }
        p += 1;
        let mut hashes = 0usize;
        while p < len && b[p] == b'#' {
            hashes += 1;
            p += 1;
        }
        if b.get(p) != Some(&b'"') {
            return None;
        }
        p += 1;
        while p < len {
            if b[p] == b'"' {
                let mut h = 0usize;
                while h < hashes && b.get(p + 1 + h) == Some(&b'#') {
                    h += 1;
                }
                if h == hashes {
                    return Some(p + 1 + hashes);
                }
            }
            p += 1;
        }
        None
    };
    let skip_char_lit = |tick: usize| -> Option<usize> {
        if tick + 1 >= len {
            return None;
        }
        if b[tick + 1] == b'\\' {
            let mut p = tick + 3;
            while p < len && p <= tick + 12 {
                if b[p] == b'\'' {
                    return Some(p + 1);
                }
                p += 1;
            }
            return None;
        }
        let ch_len = source[tick + 1..].chars().next()?.len_utf8();
        let end = tick + 1 + ch_len;
        (b.get(end) == Some(&b'\'')).then_some(end + 1)
    };
    let skip_balanced = |open: usize| -> Option<usize> {
        let mut stack: Vec<u8> = vec![match b[open] {
            b'{' => b'}',
            b'[' => b']',
            b'(' => b')',
            _ => return None,
        }];
        let mut p = open + 1;
        while p < len && !stack.is_empty() {
            match b[p] {
                b'/' if b.get(p + 1) == Some(&b'/') => {
                    p += 2;
                    while p < len && b[p] != b'\n' {
                        p += 1;
                    }
                }
                b'/' if b.get(p + 1) == Some(&b'*') => p = skip_block_comment(p)?,
                b'"' => p = skip_string(p)?,
                b'r' | b'b' | b'c' => {
                    if let Some(end) = skip_raw_string(p) {
                        p = end;
                    } else if (b[p] == b'b' || b[p] == b'c') && b.get(p + 1) == Some(&b'"') {
                        p = skip_string(p + 1)?;
                    } else if b[p] == b'b' && b.get(p + 1) == Some(&b'\'') {
                        p = skip_char_lit(p + 1)?;
                    } else {
                        p += 1;
                        while p < len && is_id_cont(b[p]) {
                            p += 1;
                        }
                    }
                }
                b'\'' => {
                    if let Some(end) = skip_char_lit(p) {
                        p = end;
                    } else {
                        p += 1;
                    }
                }
                b'{' => {
                    stack.push(b'}');
                    p += 1;
                }
                b'[' => {
                    stack.push(b']');
                    p += 1;
                }
                b'(' => {
                    stack.push(b')');
                    p += 1;
                }
                b'}' | b']' | b')' => {
                    if stack.pop() != Some(b[p]) {
                        return None;
                    }
                    p += 1;
                }
                c if is_id_start(c) => {
                    p += 1;
                    while p < len && is_id_cont(b[p]) {
                        p += 1;
                    }
                }
                _ => p += 1,
            }
        }
        stack.is_empty().then_some(p)
    };
    let skip_ws_comments = |mut p: usize| -> Option<usize> {
        loop {
            while p < len && b[p].is_ascii_whitespace() {
                p += 1;
            }
            if p + 1 < len && b[p] == b'/' && b[p + 1] == b'/' {
                p += 2;
                while p < len && b[p] != b'\n' {
                    p += 1;
                }
            } else if p + 1 < len && b[p] == b'/' && b[p + 1] == b'*' {
                p = skip_block_comment(p)?;
            } else {
                return Some(p);
            }
        }
    };

    let mut i = 0usize;
    let mut is_test = false;
    let mut custom_path: Option<String> = None;
    let mut has_ambiguous_attr = false;
    while i < len {
        i = skip_ws_comments(i)?;
        if i >= len {
            break;
        }
        if b[i] == b'#' && b.get(i + 1) == Some(&b'!') && b.get(i + 2) == Some(&b'[') {
            i = skip_balanced(i + 2)?;
            continue;
        }
        if b[i] == b'#' && b.get(i + 1) == Some(&b'[') {
            let end = skip_balanced(i + 1)?;
            let body = &source[i + 2..end - 1];
            let trimmed = body.trim();
            if trimmed == "test" {
                is_test = true;
            } else if trimmed.starts_with("cfg") {
                let compact: Vec<u8> = trimmed.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
                if is_cfg_test_compact(&compact) {
                    is_test = true;
                } else if compact.windows(4).any(|w| w == b"test") {
                    has_ambiguous_attr = true;
                }
            } else if trimmed.starts_with("path") && trimmed[4..].trim_start().starts_with('=') {
                let rhs = trimmed[4..].trim_start()[1..].trim();
                if rhs.starts_with('"') && rhs.ends_with('"') && !rhs[1..rhs.len() - 1].contains(['\\', '"']) {
                    custom_path = Some(rhs[1..rhs.len() - 1].to_owned());
                } else {
                    has_ambiguous_attr = true;
                }
            }
            i = end;
            continue;
        }
        // Check for optional `pub`/`pub(...)` + `mod <ident> (; | { ... })`.
        let mut p = i;
        if b[p..].starts_with(b"pub") && b.get(p + 3).is_none_or(|&c| !is_id_cont(c)) {
            p = skip_ws_comments(p + 3)?;
            if b.get(p) == Some(&b'(') {
                p = skip_ws_comments(skip_balanced(p)?)?;
            }
        }
        if b[p..].starts_with(b"mod") && b.get(p + 3).is_none_or(|&c| !is_id_cont(c)) {
            if has_ambiguous_attr {
                return None;
            }
            p = skip_ws_comments(p + 3)?;
            let name_start = if b[p..].starts_with(b"r#") {
                p += 2;
                p
            } else {
                p
            };
            if p >= len || !is_id_start(b[p]) {
                return None;
            }
            p += 1;
            while p < len && is_id_cont(b[p]) {
                p += 1;
            }
            let name = &source[name_start..p];
            p = skip_ws_comments(p)?;
            if b.get(p) == Some(&b';') {
                let target_out = if is_test { test_out.as_deref_mut() } else { Some(&mut *out) };
                if let Some(target_out) = target_out {
                    match custom_path.take() {
                        Some(cp) => {
                            let child = here.join(cp);
                            let owns = child.file_name().is_some_and(|f| f == "mod.rs");
                            target_out.push((child, owns));
                        }
                        None => {
                            let flat = dir.join(format!("{name}.rs"));
                            if flat.is_file() {
                                target_out.push((flat, false));
                            } else {
                                target_out.push((dir.join(name).join("mod.rs"), true));
                            }
                        }
                    }
                }
                i = p + 1;
                is_test = false;
                custom_path = None;
                has_ambiguous_attr = false;
                continue;
            }
            if b.get(p) == Some(&b'{') {
                let end = skip_balanced(p)?;
                let base = match custom_path.take() {
                    Some(cp) => here.join(cp),
                    None => dir.join(name),
                };
                if !is_test {
                    declared_modules_fast_in(&source[p + 1..end - 1], &base, &base, out, test_out.as_deref_mut())?;
                } else if let Some(ref mut tout) = test_out {
                    // Any out-of-line `mod` declared inside an inline `#[cfg(test)] mod { ... }` is
                    // also test-only.
                    declared_modules_fast_in(&source[p + 1..end - 1], &base, &base, tout, None)?;
                }
                i = end;
                is_test = false;
                custom_path = None;
                has_ambiguous_attr = false;
                continue;
            }
            return None;
        }
        // Any other top-level token/group: reset item attributes and skip past it.
        is_test = false;
        custom_path = None;
        has_ambiguous_attr = false;
        match b[i] {
            b'{' | b'[' | b'(' => i = skip_balanced(i)?,
            b'"' => i = skip_string(i)?,
            b'r' | b'b' | b'c' => {
                if let Some(end) = skip_raw_string(i) {
                    i = end;
                } else if (b[i] == b'b' || b[i] == b'c') && b.get(i + 1) == Some(&b'"') {
                    i = skip_string(i + 1)?;
                } else if b[i] == b'b' && b.get(i + 1) == Some(&b'\'') {
                    i = skip_char_lit(i + 1)?;
                } else {
                    i += 1;
                    while i < len && is_id_cont(b[i]) {
                        i += 1;
                    }
                }
            }
            b'\'' => {
                if let Some(end) = skip_char_lit(i) {
                    i = end;
                } else {
                    i += 1;
                }
            }
            c if is_id_start(c) => {
                i += 1;
                while i < len && is_id_cont(b[i]) {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    Some(())
}

/// Parallel breadth-first module discovery across many crate/module roots at once.
pub(crate) fn module_files_many(roots: &[(PathBuf, bool)], out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut level: Vec<(PathBuf, bool)> = roots.to_vec();
    let mut seen = BTreeSet::new();
    while !level.is_empty() {
        let batch: Vec<(PathBuf, bool)> = level.drain(..).filter(|item| seen.insert(item.clone())).collect();
        if batch.is_empty() {
            break;
        }
        let parsed = crate::parallel::map(&batch, |(path, owns)| {
            let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            if !may_have_out_of_line_mod(&source) {
                return Ok::<_, String>(Vec::new());
            }
            if let Some(children) = declared_modules_fast(&source, path, *owns) {
                return Ok(children);
            }
            let stripped = strip_cfg_test_mods(&source);
            let ast = parse_stripped_or_full(&stripped, &source).map_err(|e| format!("{}: cannot parse Rust source: {e}", path.display()))?;
            Ok(modules_of(&ast, path, *owns))
        })?;
        for ((path, _), children) in batch.into_iter().zip(parsed) {
            out.push(path);
            level.extend(children?);
        }
    }
    Ok(())
}

/// The files of the out-of-line modules that `file`, parsed as `ast`, declares, each with whether it
/// owns its directory.
pub(crate) fn modules_of(ast: &syn::File, file: &Path, owns_dir: bool) -> Vec<(PathBuf, bool)> {
    let here = file.parent().unwrap_or(Path::new("."));
    let dir = if owns_dir { here.to_path_buf() } else { here.join(file.file_stem().unwrap_or_default()) };
    let mut children = Vec::new();
    declared_modules(&ast.items, here, &dir, &mut children);
    children
}

/// The files of the out-of-line modules `items` declare, each with whether it owns its directory.
/// `here` is the directory of the file they are in (`#[path]` resolves against it); `dir` is where
/// their files sit without one.
fn declared_modules(items: &[syn::Item], here: &Path, dir: &Path, out: &mut Vec<(PathBuf, bool)>) {
    for item in items {
        let syn::Item::Mod(m) = item else { continue };
        if test_only(&m.attrs) {
            continue;
        }
        let name = m.ident.to_string();
        let path = path_attribute(&m.attrs);
        match &m.content {
            Some((_, inner)) => {
                let base = match &path {
                    Some(p) => here.join(p),
                    None => dir.join(&name),
                };
                declared_modules(inner, &base, &base, out);
            }
            None => match path {
                Some(p) => {
                    let file = here.join(p);
                    let owns = file.file_name().is_some_and(|f| f == "mod.rs");
                    out.push((file, owns));
                }
                None => {
                    let flat = dir.join(format!("{name}.rs"));
                    if flat.is_file() {
                        out.push((flat, false));
                    } else {
                        out.push((dir.join(&name).join("mod.rs"), true));
                    }
                }
            },
        }
    }
}

fn path_attribute(attrs: &[syn::Attribute]) -> Option<String> {
    attrs.iter().find(|a| a.path().is_ident("path")).and_then(|a| match &a.meta {
        syn::Meta::NameValue(nv) => match &nv.value {
            syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(s.value()),
            _ => None,
        },
        _ => None,
    })
}

/// Whether `attrs` keep an item to test builds: `#[test]`, `#[cfg(test)]` or
/// `#[cfg(all(.., test, ..))]`.
pub(crate) fn test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        if a.path().is_ident("test") {
            return true;
        }
        if !a.path().is_ident("cfg") {
            return false;
        }
        let Ok(meta) = a.parse_args::<syn::Meta>() else { return false };
        match meta {
            syn::Meta::Path(p) => p.is_ident("test"),
            syn::Meta::List(l) if l.path.is_ident("all") => l
                .parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated)
                .is_ok_and(|items| items.iter().any(|m| m.path().is_ident("test"))),
            _ => false,
        }
    })
}

/// The functions of `source` that use a mesh, with the patterns each uses (outside test code).
#[cfg(test)]
fn sites(source: &str, model_body: bool) -> Result<Sites, String> {
    let ast = syn::parse_file(source).map_err(|e| format!("cannot parse Rust source: {e}"))?;
    Ok(sites_in(&ast, model_body))
}

/// [`sites`] of a file already parsed.
fn sites_in(ast: &syn::File, model_body: bool) -> Sites {
    let mut finder = Finder { model_body, scope: Vec::new(), found: BTreeMap::new() };
    finder.visit_file(ast);
    finder.found
}

struct Finder {
    model_body: bool,
    /// The enclosing inline modules, impl type and function, outermost first.
    scope: Vec<String>,
    found: BTreeMap<String, Vec<&'static str>>,
}

impl Finder {
    fn note(&mut self, call: Call) {
        let Some(what) = site_uses(&call, self.model_body) else { return };
        let site = if self.scope.is_empty() { "<module>".to_owned() } else { self.scope.join("::") };
        let uses = self.found.entry(site).or_default();
        if !uses.contains(&what) {
            uses.push(what);
        }
    }

    fn scoped(&mut self, name: String, f: impl FnOnce(&mut Self)) {
        self.scope.push(name);
        f(self);
        self.scope.pop();
    }

    /// A macro's arguments, when they are expressions (`format!`, `vec!`, `assert!`): syn leaves
    /// macro bodies unparsed, and a mesh call inside one is a use all the same.
    fn macro_args(&mut self, mac: &syn::Macro) {
        let parser = syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
        if let Ok(args) = mac.parse_body_with(parser) {
            for e in &args {
                self.visit_expr(e);
            }
        } else if let Ok(block) = mac.parse_body_with(syn::Block::parse_within) {
            for s in &block {
                self.visit_stmt(s);
            }
        }
    }
}

pub(crate) fn type_name(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(p) => p.path.segments.last().map_or_else(|| "<type>".to_owned(), |s| s.ident.to_string()),
        syn::Type::Reference(r) => type_name(&r.elem),
        _ => "<type>".to_owned(),
    }
}

impl<'ast> Visit<'ast> for Finder {
    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        if !test_only(&m.attrs) && m.content.is_some() {
            self.scoped(m.ident.to_string(), |f| visit::visit_item_mod(f, m));
        }
    }

    fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
        if !test_only(&i.attrs) {
            self.scoped(i.sig.ident.to_string(), |f| visit::visit_item_fn(f, i));
        }
    }

    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        if !test_only(&i.attrs) {
            self.scoped(type_name(&i.self_ty), |f| visit::visit_item_impl(f, i));
        }
    }

    fn visit_impl_item_fn(&mut self, i: &'ast syn::ImplItemFn) {
        if !test_only(&i.attrs) {
            self.scoped(i.sig.ident.to_string(), |f| visit::visit_impl_item_fn(f, i));
        }
    }

    fn visit_item_trait(&mut self, i: &'ast syn::ItemTrait) {
        if !test_only(&i.attrs) {
            self.scoped(i.ident.to_string(), |f| visit::visit_item_trait(f, i));
        }
    }

    fn visit_trait_item_fn(&mut self, i: &'ast syn::TraitItemFn) {
        if !test_only(&i.attrs) {
            self.scoped(i.sig.ident.to_string(), |f| visit::visit_trait_item_fn(f, i));
        }
    }

    fn visit_item_const(&mut self, i: &'ast syn::ItemConst) {
        if !test_only(&i.attrs) {
            self.scoped(i.ident.to_string(), |f| visit::visit_item_const(f, i));
        }
    }

    fn visit_item_static(&mut self, i: &'ast syn::ItemStatic) {
        if !test_only(&i.attrs) {
            self.scoped(i.ident.to_string(), |f| visit::visit_item_static(f, i));
        }
    }

    fn visit_stmt(&mut self, s: &'ast syn::Stmt) {
        if let syn::Stmt::Local(l) = s
            && test_only(&l.attrs)
        {
            return;
        }
        visit::visit_stmt(self, s);
    }

    fn visit_expr_method_call(&mut self, e: &'ast syn::ExprMethodCall) {
        self.note(Call::Method { name: e.method.to_string(), args: e.args.len() });
        visit::visit_expr_method_call(self, e);
    }

    fn visit_expr_call(&mut self, e: &'ast syn::ExprCall) {
        if let syn::Expr::Path(p) = e.func.as_ref()
            && let Some(last) = p.path.segments.last()
        {
            self.note(Call::Function { name: last.ident.to_string() });
        }
        visit::visit_expr_call(self, e);
    }

    fn visit_expr_field(&mut self, e: &'ast syn::ExprField) {
        if let syn::Member::Named(name) = &e.member {
            self.note(Call::Field { name: name.to_string() });
        }
        visit::visit_expr_field(self, e);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.macro_args(mac);
        visit::visit_macro(self, mac);
    }
}

/// The gate: every site in `found` is listed in `list`, and every listed site is still found.
fn grade(list: &str, found: &BTreeMap<String, Vec<&'static str>>) -> Result<String, String> {
    let listed = crate::kernel_cases::known_failing(list)?;
    let mut problems = Vec::new();
    for (site, uses) in found {
        if !listed.iter().any(|(s, _)| s == site) {
            problems.push(format!(
                "NEW: {site} decides with a mesh ({}): use exact geometry (`Body::exact_bounds`, `kernel::apart`, the B-rep's \
                 faces and edges); a mesh is for display, export, previews and mesh bodies",
                uses.join(", ")
            ));
        }
    }
    for (site, _) in &listed {
        if !found.contains_key(*site) {
            problems.push(format!("FIXED: {site} no longer uses a mesh: remove its line"));
        }
    }
    if problems.is_empty() {
        Ok(format!("mesh-decisions: {} known decision sites use a mesh; no new ones", listed.len()))
    } else {
        Err(format!("{} problem(s):\n  {}", problems.len(), problems.join("\n  ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(source: &str) -> BTreeMap<String, Vec<&'static str>> {
        sites(source, true).unwrap()
    }

    #[test]
    fn mesh_uses_are_found_per_function_outside_tests() {
        let s = found(
            r#"
            fn decides(b: &Body) -> bool { b.mesh(&tol).is_ok() }
            fn display_mesh(mb: &ModelBody) -> usize { mb.mesh().triangles.len() }
            impl Sheet { fn near(&self) -> bool { boxes_apart(&mesh_box(self.mb), &body_box(&self.tool)) } }
            fn in_macro(mb: &ModelBody) -> String { format!("{}", mb.plan_mesh().is_some()) }
            fn exact(b: &Body) -> bool { b.exact_bounds().is_ok() }
            #[cfg(test)] mod tests { fn fixture(b: &Body) { b.mesh(&tol); } }
            #[test] fn t(b: &Body) { b.mesh(&tol); }
            mod inner { fn nearest(p: Vec3, t: [Vec3; 3]) -> Vec3 { closest_on_triangle(p, t[0], t[1], t[2]) } }
            "#,
        );
        let keys: Vec<&str> = s.keys().map(String::as_str).collect();
        assert_eq!(keys, ["Sheet::near", "decides", "display_mesh", "in_macro", "inner::nearest"]);
        assert_eq!(s["display_mesh"], [".triangles", ".mesh()"]);
        assert_eq!(found("fn checked(mb: &ModelBody) -> bool { mb.try_mesh().is_ok() }")["checked"], [".try_mesh()"]);
        assert_eq!(s["Sheet::near"], ["mesh_box()", "body_box()"]);
        // In the kernel the argument-less `mesh()` is a T-spline's control net.
        assert!(sites("fn regular(ts: &TSpline) -> bool { ts.mesh().is_regular() }", false).unwrap().is_empty());
        assert!(sites("invalid Rust {{", true).is_err(), "unparseable source fails closed");
    }

    const LISTED: &str = "# comment\na.rs:decides why\nb.rs:near why\n";

    fn sites_of(names: &[&str]) -> BTreeMap<String, Vec<&'static str>> {
        names.iter().map(|n| (n.to_string(), vec![".mesh(t)"])).collect()
    }

    #[test]
    fn listed_sites_pass() {
        assert!(grade(LISTED, &sites_of(&["a.rs:decides", "b.rs:near"])).is_ok());
    }

    #[test]
    fn a_new_site_fails() {
        let e = grade(LISTED, &sites_of(&["a.rs:decides", "b.rs:near", "c.rs:picks"])).unwrap_err();
        assert!(e.contains("NEW: c.rs:picks"), "{e}");
    }

    #[test]
    fn a_fixed_site_still_listed_fails() {
        let e = grade(LISTED, &sites_of(&["a.rs:decides"])).unwrap_err();
        assert!(e.contains("FIXED: b.rs:near"), "{e}");
    }

    #[test]
    fn the_list_is_sorted_with_a_reason_each() {
        assert!(grade("b.rs:near why\na.rs:decides why\n", &sites_of(&["a.rs:decides", "b.rs:near"])).is_err());
        assert!(grade("a.rs:decides\n", &sites_of(&["a.rs:decides"])).is_err());
    }

    #[test]
    fn a_site_is_a_file_under_its_source_path() {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("solidcraft-mesh-list-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(dir.join("crates/doc/src/sheet.rs")).unwrap();
        std::fs::create_dir_all(dir.join("crates/doc/src/a.rs")).unwrap();
        std::fs::write(dir.join("crates/doc/src/sheet.rs/Sheet.near.txt"), "nears by the mesh\n").unwrap();
        std::fs::write(dir.join("crates/doc/src/a.rs/decides.txt"), "decides by the mesh").unwrap();
        assert_eq!(
            read_list(&dir).unwrap(),
            "crates/doc/src/a.rs:decides decides by the mesh\ncrates/doc/src/sheet.rs:Sheet::near nears by the mesh"
        );
        std::fs::write(dir.join("crates/doc/src/a.rs/decides.txt"), "\n").unwrap();
        assert!(read_list(&dir).unwrap_err().contains("one line"), "a site with no reason fails");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_module_tree_leaves_out_test_modules_and_follows_paths() {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("solidcraft-mesh-decisions-{}-{unique}", std::process::id()));
        let src = root.join("crates/doc/src");
        std::fs::create_dir_all(src.join("eval")).unwrap();
        std::fs::create_dir_all(root.join("crates/engine/src")).unwrap();
        std::fs::create_dir_all(root.join("crates/kernel-solidcore/src/tess")).unwrap();
        std::fs::write(src.join("lib.rs"), "mod eval;\n#[cfg(test)]\nmod tests;\n").unwrap();
        std::fs::write(src.join("eval.rs"), "#[path = \"more.rs\"]\nmod more;\nmod nested;\n").unwrap();
        std::fs::write(src.join("more.rs"), "fn skip(mb: &ModelBody) -> bool { mb.mesh().triangles.is_empty() }").unwrap();
        std::fs::write(src.join("eval/nested.rs"), "fn hit(b: &Body) { b.mesh(&t); }").unwrap();
        std::fs::write(src.join("tests.rs"), "fn fixture(b: &Body) { b.mesh(&t); }").unwrap();
        std::fs::write(root.join("crates/engine/src/lib.rs"), "").unwrap();
        for feature in ["crates/feature-drawing", "crates/feature-plastic"] {
            std::fs::create_dir_all(root.join(feature).join("src")).unwrap();
            std::fs::write(root.join(feature).join("src/lib.rs"), "").unwrap();
        }
        std::fs::write(root.join("crates/kernel-solidcore/src/lib.rs"), "mod tess;").unwrap();
        std::fs::write(root.join("crates/kernel-solidcore/src/tess/mod.rs"), "fn mesher(b: &Body) { b.mesh_plan(&t); }").unwrap();
        let found = scan_skipping(&root, &[("crates/kernel-solidcore/src/tess", "the mesher")], &[]).unwrap();
        assert!(scan_skipping(&root, &[("crates/doc/src/gone.rs", "gone")], &[]).is_err(), "a skipped module that is gone fails");
        assert!(scan_skipping(&root, &[], &[("crates/doc/src/more.rs:other", "x")]).is_err(), "a skipped function without a mesh fails");
        let keys: Vec<&str> = found.keys().map(String::as_str).collect();
        assert_eq!(keys, ["crates/doc/src/eval/nested.rs:hit", "crates/doc/src/more.rs:skip"]);
        std::fs::create_dir_all(root.join(LIST).join("crates/doc/src/eval/nested.rs")).unwrap();
        std::fs::create_dir_all(root.join(LIST).join("crates/doc/src/more.rs")).unwrap();
        std::fs::write(root.join(LIST).join("crates/doc/src/eval/nested.rs/hit.txt"), "picks a face\n").unwrap();
        std::fs::write(root.join(LIST).join("crates/doc/src/more.rs/skip.txt"), "skips a body\n").unwrap();
        std::fs::write(root.join(LIST).join("README.md"), "not a site\n").unwrap();
        let skips: &[(&str, &str)] = &[("crates/kernel-solidcore/src/tess", "the mesher")];
        check(&root, skips, &[]).unwrap();
        std::fs::write(src.join("eval/nested.rs"), "fn hit(b: &Body) { b.exact_bounds(); }").unwrap();
        assert!(check(&root, skips, &[]).unwrap_err().contains("FIXED: crates/doc/src/eval/nested.rs:hit"));
        std::fs::write(src.join("eval/nested.rs"), "fn hit(b: &Body) { b.mesh(&t); }\nfn picks(b: &Body) { b.mesh(&t); }").unwrap();
        assert!(check(&root, skips, &[]).unwrap_err().contains("NEW: crates/doc/src/eval/nested.rs:picks"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn strip_cfg_test_mods_preserves_lines_handles_strings_and_fails_closed() {
        let src = "fn a() {}\n/// doc\n#[allow(dead_code)]\n#[cfg(test)]\nmod tests {\n    fn f() { let s = r#\"}\"#; let c = '}'; }\n}\nfn b() {}\n";
        let stripped = strip_cfg_test_mods(src);
        assert!(matches!(stripped, Cow::Owned(_)));
        assert_eq!(stripped.lines().count(), src.lines().count(), "line numbers preserved");
        assert!(stripped.contains("fn a()") && stripped.contains("fn b()") && !stripped.contains("mod tests"));
        // Out-of-line `#[cfg(test)] mod foo;` is stripped too.
        let out_of_line = "mod real;\n#[cfg(test)]\n#[path = \"t.rs\"]\nmod t;\n";
        let s2 = strip_cfg_test_mods(out_of_line);
        assert!(s2.contains("mod real;") && !s2.contains("mod t;"));
        // `#[cfg(not(test))]` is untouched.
        let prod = "#[cfg(not(test))]\nmod prod { fn x() {} }\n";
        assert!(matches!(strip_cfg_test_mods(prod), Cow::Borrowed(_)));
        // Unbalanced delimiters fall back cleanly so `syn::parse_file` fails closed.
        let broken = "#[cfg(test)]\nmod tests { fn x() {";
        assert!(matches!(strip_cfg_test_mods(broken), Cow::Borrowed(_)));
        assert!(parse_non_test_file(broken).is_err());
    }

    #[test]
    fn strip_test_only_items_strips_test_fns_and_cfg_test_macros_safely() {
        let src = "fn keep() {}\n#[test]\n#[should_panic]\nfn drop_me() { egui::Window::new(\"x\"); }\n#[cfg(test)]\nmacro_rules! drop_mac { ($x:expr) => { $x }; }\n#[cfg(test)]\nfn drop_helper() { let s = \"}\"; }\nfn also_keep() {}\n";
        let stripped = strip_test_only_items(src);
        assert!(matches!(stripped, Cow::Owned(_)));
        assert_eq!(stripped.lines().count(), src.lines().count(), "line numbers preserved");
        assert!(stripped.contains("fn keep()") && stripped.contains("fn also_keep()"));
        assert!(!stripped.contains("drop_me") && !stripped.contains("drop_mac") && !stripped.contains("drop_helper"));
        // Unbalanced test function still falls back so `syn::parse_file` fails closed.
        let broken = "#[test]\nfn broken() { let x = (;";
        assert!(matches!(strip_test_only_items(broken), Cow::Borrowed(_)));
        assert!(parse_non_test_file(broken).is_err());
    }

    #[test]
    fn the_workspace_has_no_new_mesh_decisions() {
        run(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()).unwrap();
    }
}
