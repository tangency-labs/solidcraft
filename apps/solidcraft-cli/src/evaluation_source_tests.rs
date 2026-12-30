#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;

/// The model cache is keyed by the source of the crates a model is computed from (#7168):
/// each one `doc` is built from must be in it, or an update that changed one would open
/// designs with the model the code before it computed.
#[test]
fn the_cache_key_covers_every_crate_the_model_is_computed_from() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |p: std::path::PathBuf| std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let workspace = read(root.join("Cargo.toml"));
    // `solidcraft-geom = { path = "crates/geom" }`: a workspace crate's folder.
    let folder = |name: &str| {
        let prefix = format!("{name} = {{ path = \"crates/");
        workspace.lines().find_map(|l| l.strip_prefix(prefix.as_str())?.split('"').next().map(str::to_string))
    };
    // `cad-values = { path = "solidcore/crates/cad-values" }`: the folder of one outside `crates/` and `vendor/`, which is keyed whole.
    let elsewhere = |name: &str| {
        let prefix = format!("{name} = {{ path = \"");
        let dir = workspace.lines().find_map(|l| l.strip_prefix(prefix.as_str())?.split('"').next())?;
        (!["crates/", "vendor/", "../"].iter().any(|at| dir.starts_with(at))).then(|| dir.to_string())
    };
    let keyed: Vec<&str> = env!("SOLIDCRAFT_EVALUATION_CRATES").split(',').collect();
    // The display crates are deliberately not keyed (see `EVALUATION_CRATES`): the cache holds
    // the kernel-encoded bodies and the placement shares, and the display plans are derived on
    // open from those, so a change to either cannot change a cached model.
    const DISPLAY: [&str; 2] = ["viewport", "render"];
    let (mut todo, mut seen) = (vec!["doc".to_string()], BTreeSet::new());
    while let Some(krate) = todo.pop() {
        if DISPLAY.contains(&krate.as_str()) {
            continue;
        }
        if !seen.insert(krate.clone()) {
            continue;
        }
        assert!(
            keyed.contains(&krate.as_str()),
            "crates/{krate} computes models: add it to EVALUATION_CRATES in apps/solidcraft-cli/evaluation_source.rs"
        );
        let mut built_with = false;
        for line in read(root.join("crates").join(&krate).join("Cargo.toml")).lines() {
            // A crate of this repository outside `crates/` (scx lies beside it, and its epoch stands for it).
            if built_with && let Some(dir) = line.split([' ', '.']).next().and_then(elsewhere) {
                assert!(
                    crate::evaluation_source_script::EVALUATION_OUTSIDE.contains(&dir.as_str()),
                    "{dir} computes models: add it to EVALUATION_OUTSIDE in apps/solidcraft-cli/evaluation_source.rs"
                );
            }
            if line.starts_with('[') {
                built_with = line.ends_with("dependencies]") && !line.contains("dev-dependencies");
            } else if built_with && let Some(dir) = line.split(" = ").next().filter(|n| n.starts_with("solidcraft-")).and_then(folder) {
                todo.push(dir);
            }
        }
    }
    assert_eq!(seen.len(), keyed.len(), "{seen:?} computed from, {keyed:?} keyed");
}

/// Builds without `.git` (Docker, Nix, source archives) still get a deterministic evaluation
/// source digest from disk, ignoring build/editor artifacts and release version bumps while
/// changing whenever any model-computing input changes.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn evaluation_source_hashes_disk_tree_without_git() {
    use crate::evaluation_source_script as build_script;
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = Scratch(std::env::temp_dir().join(format!(
        "solidcraft-eval-source-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )));
    let put = |rel: &str, text: &str| {
        let path = dir.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    for c in build_script::EVALUATION_CRATES {
        put(&format!("crates/{c}/src/lib.rs"), &format!("pub const CRATE: &str = \"{c}\";\n"));
    }
    for f in build_script::EVALUATION_FILES {
        put(f, "// evaluation file\n");
    }
    for dir in build_script::EVALUATION_OUTSIDE {
        put(&format!("{dir}/src/lib.rs"), "pub struct Point;\n");
    }
    put("vendor/winit/src/lib.rs", "pub fn window() {}\n");
    put("vendor/egui-wgpu/src/lib.rs", "pub fn ui_only() {}\n");
    put("vendor/README.md", "notes\n");
    let lock_v = |app_ver: &str, dep_ver: &str| {
        format!(
            "# lock\n\n[[package]]\nname = \"solidcraft\"\nversion = \"{app_ver}\"\n\n[[package]]\nname = \"sha2\"\nversion = \"{dep_ver}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
        )
    };
    let manifest_v = |app_ver: &str, opt: u8| {
        format!("[workspace.package]\nversion = \"{app_ver}\"\nedition = \"2024\"\n\n[profile.release]\nopt-level = {opt}\n")
    };
    put("Cargo.lock", &lock_v("0.40.1", "0.10.9"));
    put("Cargo.toml", &manifest_v("0.40.1", 3));

    // Without `.git`, git-based hashing returns None while disk hashing yields a trusted SHA-256.
    assert_eq!(build_script::evaluation_source(&dir.0), None);
    let base = build_script::evaluation_source_from_disk(&dir.0, false).expect("complete source tree hashes without git");
    assert_eq!(base.len(), 64);
    assert!(base.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "{base}");
    assert_ne!(base, "unknown");

    // CRLF checkouts, build outputs, excluded vendor crates, and release version bumps keep the digest.
    put("crates/doc/src/lib.rs", "pub const CRATE: &str = \"doc\";\r\n");
    put("Cargo.lock", &lock_v("0.41.0", "0.10.9").replace('\n', "\r\n"));
    put("Cargo.toml", &manifest_v("0.41.0", 3).replace('\n', "\r\n"));
    put("crates/doc/target/artifact.bin", "ignored");
    put("crates/kernel/.git/HEAD", "ref: refs/heads/main\n");
    put("vendor/egui-wgpu/src/lib.rs", "pub fn changed_ui_renderer() {}\n");
    put("vendor/README.md", "updated notes\n");
    assert_eq!(build_script::evaluation_source_from_disk(&dir.0, false).as_deref(), Some(base.as_str()));

    // An edit to a Rust file's comments alone keeps the digest (#23132).
    put("crates/doc/src/lib.rs", "/// The crate's name.\npub const CRATE: &str = \"doc\"; // noted\n");
    assert_eq!(build_script::evaluation_source_from_disk(&dir.0, false).as_deref(), Some(base.as_str()), "a comment computes no model");
    put("crates/doc/src/lib.rs", "pub const CRATE: &str = \"doc\";\n");

    // Every model-computing input invalidates the digest when changed.
    for (rel, altered, original) in [
        ("crates/doc/src/lib.rs", "pub const CRATE: &str = \"doc_v2\";\n".to_string(), "pub const CRATE: &str = \"doc\";\n".to_string()),
        ("crates/kernel/src/lib.rs", "pub const CRATE: &str = \"kernel2\";\n".into(), "pub const CRATE: &str = \"kernel\";\n".into()),
        (".cargo/config.toml", "[build]\nrustflags = [\"-C\", \"target-cpu=native\"]\n".into(), "// evaluation file\n".into()),
        ("solidcore/crates/cad-values/src/lib.rs", "pub struct Point2;\n".into(), "pub struct Point;\n".into()),
        ("vendor/winit/src/lib.rs", "pub fn window_v2() {}\n".into(), "pub fn window() {}\n".into()),
        ("Cargo.lock", lock_v("0.41.0", "0.10.10"), lock_v("0.41.0", "0.10.9")),
        ("Cargo.toml", manifest_v("0.41.0", 2), manifest_v("0.41.0", 3)),
    ] {
        put(rel, &altered);
        let changed = build_script::evaluation_source_from_disk(&dir.0, false).unwrap();
        assert_ne!(changed, base, "{rel} must change the evaluation digest");
        put(rel, &original);
        assert_eq!(build_script::evaluation_source_from_disk(&dir.0, false).as_deref(), Some(base.as_str()));
    }

    // Only build-output directories (`target`, `target-<name>`) are left out: source whose name
    // merely starts with `target` is hashed like any other, so editing it changes the digest.
    put("crates/doc/target-wt/artifact.bin", "ignored");
    assert_eq!(build_script::evaluation_source_from_disk(&dir.0, false).as_deref(), Some(base.as_str()));
    put("crates/doc/src/target_x.rs", "pub fn target() {}\n");
    let with_file = build_script::evaluation_source_from_disk(&dir.0, false).unwrap();
    assert_ne!(with_file, base, "a source file named target_x.rs is hashed");
    put("crates/doc/src/target_x.rs", "pub fn target_v2() {}\n");
    let edited = build_script::evaluation_source_from_disk(&dir.0, false).unwrap();
    assert_ne!(edited, with_file, "editing target_x.rs changes the digest");
    std::fs::remove_file(dir.0.join("crates/doc/src/target_x.rs")).unwrap();
    assert_eq!(build_script::evaluation_source_from_disk(&dir.0, false).as_deref(), Some(base.as_str()));

    // A vendored package has no source workspace: neither digest path may trust it.
    let missing = dir.0.join("vendored-io");
    std::fs::create_dir_all(&missing).unwrap();
    assert_eq!(build_script::evaluation_source(&missing), None);
    assert_eq!(build_script::evaluation_source_from_disk(&missing, false), None);

    // Missing required inputs fail closed (`None` -> `"unknown"`).
    std::fs::remove_file(dir.0.join("Cargo.lock")).unwrap();
    assert_eq!(build_script::evaluation_source_from_disk(&dir.0, false), None);
}

/// What the model cache's key covers in a git checkout (`apps/solidcraft-cli/evaluation_source.rs`):
/// the source a model is computed from, committed and uncommitted, and nothing else.
#[cfg(not(target_arch = "wasm32"))]
mod evaluation_scope {
    use crate::evaluation_source_script as build_script;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn git_in(root: &Path, args: &[&str]) {
        let out = Command::new("git").arg("-C").arg(root).args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    fn write(root: &Path, path: &str, text: &str) {
        let p = root.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn repo(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("solidcraft-evaluation-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        for krate in build_script::EVALUATION_CRATES {
            write(&root, &format!("crates/{krate}/src/lib.rs"), "pub fn x() {}\n");
        }
        for dir in build_script::EVALUATION_OUTSIDE {
            write(&root, &format!("{dir}/src/lib.rs"), "pub struct Point;\n");
        }
        write(&root, "apps/solidcraft-cli/evaluation_source.rs", "pub fn stamp() {}\n");
        write(&root, "crates/viewport/src/lib.rs", "pub fn camera() {}\n");
        write(&root, "crates/render/src/lib.rs", "pub fn look() {}\n");
        write(&root, "crates/io/src/design/native_cache.rs", "pub fn y() {}\n");
        write(&root, ".cargo/config.toml", "[build]\n");
        write(&root, "crates/kernel/tests/a.rs", "fn t() {}\n");
        write(&root, "vendor/README.md", "notes\n");
        write(&root, "vendor/egui/src/lib.rs", "pub fn e() {}\n");
        write(&root, "Cargo.lock", "version = 4\n");
        write(&root, "Cargo.toml", "[workspace.package]\nversion = \"0.46.2\"\n");
        git_in(&root, &["init", "-q"]);
        commit(&root, "one");
        root
    }

    fn commit(root: &Path, message: &str) {
        git_in(root, &["add", "-A"]);
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com", "commit", "-q", "-m", message])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    /// A change to a file the kernel's model is not computed from keeps the digest, and a change
    /// to one it is computed from moves it; a clean tree has one digest.
    #[test]
    fn only_the_source_the_model_is_computed_from_is_keyed() {
        let root = repo("scope");
        let clean = build_script::evaluation_source(&root).expect("a clean digest");
        assert_eq!(build_script::evaluation_source(&root).as_deref(), Some(clean.as_str()), "a clean tree has one digest");
        for outside in ["crates/viewport/src/lib.rs", "crates/render/src/lib.rs", "vendor/README.md"] {
            write(&root, outside, "changed\n");
            commit(&root, outside);
            assert_eq!(build_script::evaluation_source(&root).as_deref(), Some(clean.as_str()), "{outside} computes no model");
        }
        write(&root, "crates/kernel/src/lib.rs", "pub fn x() { }\n");
        commit(&root, "kernel");
        let kernel = build_script::evaluation_source(&root).expect("a digest");
        assert_ne!(kernel, clean, "the kernel computes the model");
        // A file whose name git would quote (not ASCII) is keyed like any other.
        write(&root, "crates/kernel/src/\u{66f2}\u{7dda}.rs", "pub fn curve() {}\n");
        commit(&root, "curve");
        let curve = build_script::evaluation_source(&root).expect("a digest");
        assert_ne!(curve, kernel, "a new kernel file with a non-ASCII name");
        write(&root, "crates/kernel/src/\u{66f2}\u{7dda}.rs", "pub fn curve() { }\n");
        commit(&root, "curve edited");
        assert_ne!(build_script::evaluation_source(&root).as_deref(), Some(curve.as_str()), "an edit to it");
        let _ = fs::remove_dir_all(&root);
    }

    /// An edit to comments alone, committed or not, keeps the digest: the model it computes is
    /// the same, so every saved cache stays valid after an update (#23132). An edit to code,
    /// a string literal that looks like a comment included, moves it.
    #[test]
    fn comments_alone_keep_the_digest() {
        let root = repo("comments");
        let clean = build_script::evaluation_source(&root).expect("a clean digest");
        let documented = "//! The kernel.\n\n/// Does nothing.\npub fn x() {} // yet\n/* a /* nested */ note */\n";
        write(&root, "crates/kernel/src/lib.rs", documented);
        assert_eq!(build_script::evaluation_source(&root).as_deref(), Some(clean.as_str()), "an uncommitted comment");
        commit(&root, "comments");
        assert_eq!(build_script::evaluation_source(&root).as_deref(), Some(clean.as_str()), "a committed comment");
        write(&root, "crates/geom/src/lib.rs", "/// The maths.\npub fn x() {}\n");
        commit(&root, "geom comment");
        assert_eq!(build_script::evaluation_source(&root).as_deref(), Some(clean.as_str()), "a comment in another crate");
        write(&root, "crates/kernel/src/lib.rs", "pub fn x() { let _ = \"// yet\"; }\n");
        let literal = build_script::evaluation_source(&root).expect("a digest");
        assert_ne!(literal, clean, "a string literal is code, though it reads as a comment");
        commit(&root, "literal");
        let literal = build_script::evaluation_source(&root).expect("a digest");
        assert_ne!(literal, clean, "and so is the commit of it");
        write(&root, "crates/kernel/src/lib.rs", "pub fn x() { let _ = \"// now\"; }\n");
        commit(&root, "literal edited");
        assert_ne!(build_script::evaluation_source(&root).as_deref(), Some(literal.as_str()), "an edit to the literal");
        write(&root, "crates/kernel/Cargo.toml", "# a comment in TOML is hashed as it is\n");
        commit(&root, "manifest");
        let manifest = build_script::evaluation_source(&root).expect("a digest");
        write(&root, "crates/kernel/Cargo.toml", "# edited\n");
        commit(&root, "manifest edited");
        assert_ne!(build_script::evaluation_source(&root).as_deref(), Some(manifest.as_str()), "only Rust files are read without comments");
        let _ = fs::remove_dir_all(&root);
    }

    /// What the digest reads of a Rust file: comments and spacing go, literals stay as written.
    #[test]
    fn rust_code_drops_comments_and_keeps_literals() {
        let code = build_script::rust_code;
        assert_eq!(code("/// Doc.\nfn f() {} // end\n"), "fn f() {}");
        assert_eq!(code("//! Crate.\n/** Block doc. */ fn f() {}"), "fn f() {}");
        assert_eq!(code("a /* one /* two */ still */ b"), "a b");
        assert_eq!(code("a/*x*/b"), "a b", "a comment between tokens still separates them");
        assert_eq!(code("let  s =\n\t\"a  // b\";"), "let s = \"a  // b\";");
        assert_eq!(code("let s = \"a \\\" /* b */\";"), "let s = \"a \\\" /* b */\";", "an escaped quote");
        assert_eq!(code("let s = r#\"a \" // b\"#; // c"), "let s = r#\"a \" // b\"#;");
        assert_eq!(code("let s = br\"/* x */\";"), "let s = br\"/* x */\";");
        assert_eq!(code("let r#type = 1; // c"), "let r#type = 1;", "a raw identifier");
        assert_eq!(code("let c = '\"'; // c\nlet d = '/';"), "let c = '\"'; let d = '/';");
        assert_eq!(code("let q = '\\''; // c"), "let q = '\\'';");
        assert_eq!(code("fn f<'a>(x: &'a str) {} // c"), "fn f<'a>(x: &'a str) {}", "a lifetime is not a character");
        assert_eq!(code("let e = '\u{e9}'; let u = \"\u{2014}\"; // c"), "let e = '\u{e9}'; let u = \"\u{2014}\";");
        assert_ne!(code("fn f() { 1 }"), code("fn f() { 2 }"));
    }

    /// A working tree with uncommitted changes has a digest of its own, and the committed one comes
    /// back when they are reverted: a build from a changed tree cannot write a cache a clean build
    /// of the same commit trusts. Two different changes have different digests, so a build with
    /// one cannot write a cache a build with the other trusts, and a new file a change adds counts.
    #[test]
    fn a_changed_working_tree_has_its_own_digest() {
        let root = repo("dirty");
        let clean = build_script::evaluation_source(&root).expect("a clean digest");
        write(&root, "crates/kernel/src/lib.rs", "pub fn x() { edited }\n");
        let one = build_script::evaluation_source(&root).expect("a digest");
        assert_ne!(one, clean, "a changed working tree is not the commit");
        write(&root, "crates/kernel/src/lib.rs", "pub fn x() { other }\n");
        let other = build_script::evaluation_source(&root).expect("a digest");
        assert_ne!(other, clean, "a changed working tree is not the commit");
        assert_ne!(other, one, "two changes are two digests");
        write(&root, "crates/kernel/src/lib.rs", "pub fn x() {}\n");
        assert_eq!(build_script::evaluation_source(&root).as_deref(), Some(clean.as_str()), "reverting restores the commit's digest");
        write(&root, "crates/kernel/src/new.rs", "pub fn one() {}\n");
        let added = build_script::evaluation_source(&root).expect("a digest");
        assert_ne!(added, clean, "an untracked file in a crate that computes models counts");
        write(&root, "crates/kernel/src/new.rs", "pub fn two() {}\n");
        assert_ne!(build_script::evaluation_source(&root).as_deref(), Some(added.as_str()), "and so does its content");
        fs::remove_file(root.join("crates/kernel/src/new.rs")).unwrap();
        // A change outside what computes models keeps the commit's digest, as a commit of it does.
        write(&root, "crates/render/src/lib.rs", "pub fn look() { edited }\n");
        write(&root, "crates/kernel/tests/a.rs", "fn t() { edited }\n");
        write(&root, "crates/viewport/src/lib.rs", "pub fn camera() { edited }\n");
        assert_eq!(
            build_script::evaluation_source(&root).as_deref(),
            Some(clean.as_str()),
            "the interface, notes, tests and goldens compute no model"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Each working-tree record names its file and length, so the bytes of one changed file can
    /// never read as the next record: two working trees whose records run together into the same
    /// bytes still have two digests, and so do a deleted file and one that holds `deleted`.
    #[test]
    fn working_tree_records_never_run_together() {
        let root = repo("records");
        write(&root, "crates/kernel/a.bin", "a");
        write(&root, "crates/kernel/b.bin", "b");
        commit(&root, "data");
        write(&root, "crates/kernel/a.bin", "xworking crates/kernel/b.bin\ny");
        let one = build_script::evaluation_source(&root).expect("a digest");
        write(&root, "crates/kernel/a.bin", "x");
        write(&root, "crates/kernel/b.bin", "y");
        assert_ne!(build_script::evaluation_source(&root).as_deref(), Some(one.as_str()), "one file's bytes are not the next record");
        write(&root, "crates/kernel/b.bin", "b");
        fs::remove_file(root.join("crates/kernel/a.bin")).unwrap();
        let deleted = build_script::evaluation_source(&root).expect("a digest");
        write(&root, "crates/kernel/a.bin", "deleted\n");
        assert_ne!(build_script::evaluation_source(&root).as_deref(), Some(deleted.as_str()), "a deleted file is not one that says so");
        let _ = fs::remove_dir_all(&root);
    }

    /// The display crates derive plans, and plans are not cached: a change there keeps the model
    /// cache, while a change to a crate that computes the bodies moves it.
    #[test]
    fn a_display_crate_does_not_move_the_digest() {
        let root = repo("display");
        let clean = build_script::evaluation_source(&root).expect("a clean digest");
        for outside in ["crates/viewport/src/lib.rs", "crates/render/src/lib.rs"] {
            write(&root, outside, "pub fn changed() {}\n");
            commit(&root, outside);
            assert_eq!(build_script::evaluation_source(&root).as_deref(), Some(clean.as_str()), "{outside} derives plans, which are not cached");
        }
        write(&root, "crates/kernel/src/lib.rs", "pub fn kernel() { }\n");
        commit(&root, "kernel");
        assert_ne!(build_script::evaluation_source(&root).as_deref(), Some(clean.as_str()), "the kernel computes the bodies");
        let _ = fs::remove_dir_all(&root);
    }
}
