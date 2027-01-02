//! The path-level half of the solidcore seam (`cargo xtask layers`, issue #15031).
//!
//! The crate-level seam list (xtask/solidcore-seam.txt) lets a crate use the `solidcore` crate
//! at all; it says nothing about how much of the kernel's inside that crate names. This check
//! counts, per SolidCraft crate, every path into a solidcore crate that is not public
//! (xtask/solidcore-public.txt, or solidcore/public-crates.txt once solidcore owns it): each
//! `solidcore::a::b` in code, each leaf of a `use solidcore::a::{b, c::d}` tree, inside macro
//! calls too. Comments and strings are not code and do not count. solidcore's own tree
//! (solidcore/), vendor/ and build output are not scanned.
//!
//! The counts today are in [`BASELINE`], one crate a line, `<crate path> <count>`. A count may
//! only fall: the check fails when a crate names more paths than its line allows, and when it
//! names fewer, so the pull request that removes paths lowers the line to the new count (a crate
//! down to none drops its line), as the seam list and `tests/KNOWN_FAILING_TESTS` do.
//! `cargo xtask layers --paths [crate path]` lists the paths it counts.

use std::collections::BTreeMap;
use std::path::Path;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

/// The committed per-crate counts.
pub const BASELINE: &str = "xtask/solidcore-paths.txt";

/// Top-level directories that are not SolidCraft's code: solidcore's own tree and third-party code.
const SKIPPED_TOP: &[&str] = &["solidcore", "vendor"];

/// One counted path: where it is and what it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub file: String,
    pub line: usize,
    pub path: String,
}

/// The names code uses for solidcore's crates (`solidcore`, `solidcore_ops`, ...): `solidcore`
/// and each `solidcore-*` package under solidcore/ (package names from its manifests), except the
/// open maths crates ([`crate::layers::NEUTRAL_CRATES`]), which any crate may name.
pub fn solidcore_idents(manifests: &[(String, String)]) -> Vec<String> {
    let mut out = vec!["solidcore".to_owned()];
    for (_, text) in manifests {
        let Ok(doc) = text.parse::<toml::Table>() else { continue };
        let Some(name) = doc.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str) else { continue };
        if name.starts_with("solidcore-") && !crate::layers::NEUTRAL_CRATES.contains(&name) {
            out.push(name.replace('-', "_"));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Whether a full path (`solidcore::eval::plan`) is public. A public-list entry is a crate name
/// (`solidcore-ops`, matching every path into that crate) or a module path (`solidcore::foo`,
/// matching that module and everything under it).
pub fn is_public(path: &str, public: &[String]) -> bool {
    let krate = path.split("::").next().unwrap_or(path).replace('_', "-");
    public.iter().any(|p| if p.contains("::") { path == p || path.starts_with(&format!("{p}::")) } else { *p == krate })
}

/// Keywords a crate-root path (`::solidcore::x`) can follow; any other identifier before `::` is a
/// module, so `x::solidcore` is not the crate.
const PATH_KEYWORDS: &[&str] = &[
    "as", "box", "break", "const", "dyn", "else", "for", "if", "impl", "in", "let", "match", "move", "mut", "pub", "ref", "return", "static", "type",
    "unsafe", "use", "where", "while", "yield",
];

fn is_path_sep(tokens: &[TokenTree], i: usize) -> bool {
    matches!((tokens.get(i), tokens.get(i + 1)), (Some(TokenTree::Punct(a)), Some(TokenTree::Punct(b)))
        if a.as_char() == ':' && b.as_char() == ':' && a.spacing() == proc_macro2::Spacing::Joint)
}

/// The paths a `use` brace group expands to, each appended to `prefix`.
fn use_group_leaves(prefix: &str, group: TokenStream, out: &mut Vec<String>) {
    let tokens: Vec<TokenTree> = group.into_iter().collect();
    for item in tokens.split(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ',')) {
        if item.is_empty() {
            continue;
        }
        let mut path = prefix.to_owned();
        let mut i = 0;
        let mut nested = false;
        while i < item.len() {
            match &item[i] {
                TokenTree::Ident(id) if id == "as" => break,
                TokenTree::Ident(id) => path = format!("{path}::{id}"),
                TokenTree::Punct(p) if p.as_char() == '*' => path = format!("{path}::*"),
                TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => {
                    use_group_leaves(&path, g.stream(), out);
                    nested = true;
                    break;
                }
                _ => {}
            }
            i += 1;
        }
        if !nested {
            // `self` names the prefix module itself.
            out.push(path.strip_suffix("::self").map_or(path.clone(), str::to_owned));
        }
    }
}

/// Every path into a solidcore crate in a token stream, with its line: `solidcore::a::b`, and
/// each leaf of a `solidcore::a::{b, c}` tree. Recurses into groups (macro bodies included).
fn scan_tokens(stream: TokenStream, idents: &[String], out: &mut Vec<(usize, String)>) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            TokenTree::Group(g) => scan_tokens(g.stream(), idents, out),
            TokenTree::Ident(id) if idents.iter().any(|n| id == n) => {
                // `x::solidcore::...` is some other module of that name, not the crate.
                // A leading `::solidcore` is still the crate.
                let after_sep = i >= 2 && is_path_sep(&tokens, i - 2);
                let rooted = !after_sep
                    || !(i >= 3
                        && match &tokens[i - 3] {
                            TokenTree::Ident(seg) => !PATH_KEYWORDS.iter().any(|k| seg == k),
                            TokenTree::Group(_) => true,
                            _ => false,
                        });
                let line = id.span().start().line;
                let mut path = id.to_string();
                let mut j = i + 1;
                let mut leaves = Vec::new();
                while is_path_sep(&tokens, j) {
                    match tokens.get(j + 2) {
                        Some(TokenTree::Ident(seg)) => {
                            path = format!("{path}::{seg}");
                            j += 3;
                        }
                        Some(TokenTree::Punct(p)) if p.as_char() == '*' => {
                            path = format!("{path}::*");
                            j += 3;
                            break;
                        }
                        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                            use_group_leaves(&path, g.stream(), &mut leaves);
                            j += 3;
                            break;
                        }
                        // `solidcore::<T>` and the like: the path ends here.
                        _ => break,
                    }
                }
                if rooted {
                    let is_use_of_crate =
                        j == i + 1 && matches!(tokens.get(i.wrapping_sub(1)), Some(TokenTree::Ident(u)) if u == "use" || u == "crate");
                    if !leaves.is_empty() {
                        out.extend(leaves.into_iter().map(|l| (line, l)));
                    } else if j > i + 1 || is_use_of_crate {
                        // A bare `solidcore` counts only as `use solidcore [as x]` / `extern crate solidcore`.
                        out.push((line, path));
                    }
                }
                i = j;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
}

/// Fast, exact Rust token scanner for [`file_paths`] that avoids building a full `proc_macro2`
/// `TokenStream` (and `span-locations` line map) over megabytes of Rust source. Returns `None` on
/// any unterminated literal/comment or nested-delim edge case so [`file_paths`] falls back to
/// `proc_macro2`.
fn fast_file_paths(source: &str, idents: &[String]) -> Option<Vec<(usize, String)>> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Prev {
        None,
        IdentKeyword,
        IdentOther,
        KwUse,
        KwCrate,
        GroupClose,
        ColonColon,
    }
    let ident_set: std::collections::HashSet<&[u8]> = idents.iter().map(|s| s.as_bytes()).collect();
    let b = source.as_bytes();
    let len = b.len();
    let is_id_start = |c: u8| c.is_ascii_alphabetic() || c == b'_';
    let is_id_cont = |c: u8| c.is_ascii_alphanumeric() || c == b'_';

    let skip_ws_comments = |mut p: usize, line: &mut usize| -> Option<usize> {
        loop {
            while p < len && b[p].is_ascii_whitespace() {
                if b[p] == b'\n' {
                    *line += 1;
                }
                p += 1;
            }
            if p + 1 < len && b[p] == b'/' && b[p + 1] == b'/' {
                p += 2;
                while p < len && b[p] != b'\n' {
                    p += 1;
                }
            } else if p + 1 < len && b[p] == b'/' && b[p + 1] == b'*' {
                p += 2;
                let mut depth = 1usize;
                while p + 1 < len && depth > 0 {
                    if b[p] == b'\n' {
                        *line += 1;
                        p += 1;
                    } else if b[p] == b'/' && b[p + 1] == b'*' {
                        depth += 1;
                        p += 2;
                    } else if b[p] == b'*' && b[p + 1] == b'/' {
                        depth -= 1;
                        p += 2;
                    } else {
                        p += 1;
                    }
                }
                if depth != 0 {
                    return None;
                }
            } else {
                return Some(p);
            }
        }
    };

    fn parse_brace_leaves(source: &str, b: &[u8], start: usize, prefix: &str, out: &mut Vec<String>) -> Option<usize> {
        let len = b.len();
        let is_id_start = |c: u8| c.is_ascii_alphabetic() || c == b'_';
        let is_id_cont = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
        let mut p = start + 1;
        let mut cur = prefix.to_owned();
        let mut has_item = false;
        let mut nested = false;
        let mut after_as = false;
        let flush = |cur: &mut String, has_item: &mut bool, nested: &mut bool, after_as: &mut bool, out: &mut Vec<String>| {
            if *has_item && !*nested {
                out.push(cur.strip_suffix("::self").map_or_else(|| cur.clone(), str::to_owned));
            }
            cur.clear();
            cur.push_str(prefix);
            *has_item = false;
            *nested = false;
            *after_as = false;
        };
        while p < len {
            let c = b[p];
            if c.is_ascii_whitespace() {
                p += 1;
                continue;
            }
            if c == b'/' && b.get(p + 1) == Some(&b'/') {
                p += 2;
                while p < len && b[p] != b'\n' {
                    p += 1;
                }
                continue;
            }
            if c == b'/' && b.get(p + 1) == Some(&b'*') {
                p += 2;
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
                if depth != 0 {
                    return None;
                }
                continue;
            }
            match c {
                b'}' => {
                    flush(&mut cur, &mut has_item, &mut nested, &mut after_as, out);
                    return Some(p + 1);
                }
                b',' => {
                    flush(&mut cur, &mut has_item, &mut nested, &mut after_as, out);
                    p += 1;
                }
                b'{' => {
                    if after_as {
                        return None;
                    }
                    has_item = true;
                    nested = true;
                    p = parse_brace_leaves(source, b, p, &cur, out)?;
                }
                b'*' => {
                    if !after_as {
                        has_item = true;
                        cur.push_str("::*");
                    }
                    p += 1;
                }
                b':' if b.get(p + 1) == Some(&b':') => p += 2,
                c if is_id_start(c) => {
                    let s = p;
                    p += 1;
                    while p < len && is_id_cont(b[p]) {
                        p += 1;
                    }
                    let id = &source[s..p];
                    if id == "as" {
                        after_as = true;
                    } else if !after_as {
                        has_item = true;
                        cur.push_str("::");
                        cur.push_str(id);
                    }
                }
                _ => p += 1,
            }
        }
        None
    }

    let mut out = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut prev = Prev::None;
    let mut prev2 = Prev::None;
    let push_prev = |prev: &mut Prev, prev2: &mut Prev, next: Prev| {
        *prev2 = *prev;
        *prev = next;
    };

    while i < len {
        i = skip_ws_comments(i, &mut line)?;
        if i >= len {
            break;
        }
        let c = b[i];
        // Normal / byte / c string literals.
        if c == b'"' || ((c == b'b' || c == b'c') && b.get(i + 1) == Some(&b'"')) {
            let mut p = if c == b'"' { i + 1 } else { i + 2 };
            while p < len {
                match b[p] {
                    b'\n' => {
                        line += 1;
                        p += 1;
                    }
                    b'\\' => {
                        if b.get(p + 1) == Some(&b'\n') {
                            line += 1;
                        }
                        p += 2;
                    }
                    b'"' => {
                        i = p + 1;
                        push_prev(&mut prev, &mut prev2, Prev::None);
                        break;
                    }
                    _ => p += 1,
                }
            }
            if i <= p && p >= len {
                return None;
            }
            continue;
        }
        // Raw strings `r"..."`, `r#"..."#`, `br#"..."#`, `cr#"..."#`.
        if c == b'r' || ((c == b'b' || c == b'c') && b.get(i + 1) == Some(&b'r')) {
            let mut p = if c == b'r' { i + 1 } else { i + 2 };
            let mut hashes = 0usize;
            while p < len && b[p] == b'#' {
                hashes += 1;
                p += 1;
            }
            if b.get(p) == Some(&b'"') {
                p += 1;
                let mut closed = false;
                while p < len {
                    if b[p] == b'\n' {
                        line += 1;
                    } else if b[p] == b'"' {
                        let mut h = 0usize;
                        while h < hashes && b.get(p + 1 + h) == Some(&b'#') {
                            h += 1;
                        }
                        if h == hashes {
                            i = p + 1 + hashes;
                            closed = true;
                            break;
                        }
                    }
                    p += 1;
                }
                if !closed {
                    return None;
                }
                push_prev(&mut prev, &mut prev2, Prev::None);
                continue;
            }
        }
        // Char / byte literals vs lifetimes.
        if c == b'\'' || (c == b'b' && b.get(i + 1) == Some(&b'\'')) {
            let tick = if c == b'\'' { i } else { i + 1 };
            if tick + 1 < len && b[tick + 1] == b'\\' {
                let mut p = tick + 3;
                let mut closed = false;
                while p < len && p <= tick + 12 {
                    if b[p] == b'\'' {
                        i = p + 1;
                        closed = true;
                        break;
                    }
                    p += 1;
                }
                if closed {
                    push_prev(&mut prev, &mut prev2, Prev::None);
                    continue;
                }
            } else if tick + 1 < len {
                let ch_len = source[tick + 1..].chars().next()?.len_utf8();
                let end = tick + 1 + ch_len;
                if b.get(end) == Some(&b'\'') {
                    if b[tick + 1] == b'\n' {
                        line += 1;
                    }
                    i = end + 1;
                    push_prev(&mut prev, &mut prev2, Prev::None);
                    continue;
                }
            }
            if c == b'\'' {
                i += 1;
                push_prev(&mut prev, &mut prev2, Prev::None);
                continue;
            }
        }

        if c == b':' && b.get(i + 1) == Some(&b':') {
            push_prev(&mut prev, &mut prev2, Prev::ColonColon);
            i += 2;
            continue;
        }
        if matches!(c, b')' | b']' | b'}') {
            push_prev(&mut prev, &mut prev2, Prev::GroupClose);
            i += 1;
            continue;
        }
        if matches!(c, b'(' | b'[' | b'{') {
            // Entering a group resets previous-token context inside that group.
            prev = Prev::None;
            prev2 = Prev::None;
            i += 1;
            continue;
        }
        if is_id_start(c) {
            // Raw identifier `r#ident` falls back to proc_macro2 only if it matches an ident.
            if c == b'r' && b.get(i + 1) == Some(&b'#') && b.get(i + 2).is_some_and(|&x| is_id_start(x)) {
                return None;
            }
            let start = i;
            i += 1;
            while i < len && is_id_cont(b[i]) {
                i += 1;
            }
            let tok = &b[start..i];
            if ident_set.contains(tok) {
                let after_sep = prev == Prev::ColonColon;
                let rooted = !after_sep || !matches!(prev2, Prev::IdentOther | Prev::GroupClose | Prev::KwCrate);
                let id_line = line;
                let mut path = source[start..i].to_owned();
                let mut j = i;
                let mut j_line = line;
                let mut leaves = Vec::new();
                let mut segs = 0usize;
                loop {
                    let next = skip_ws_comments(j, &mut j_line)?;
                    if b.get(next) != Some(&b':') || b.get(next + 1) != Some(&b':') {
                        break;
                    }
                    let after_cc = skip_ws_comments(next + 2, &mut j_line)?;
                    if after_cc >= len {
                        break;
                    }
                    if is_id_start(b[after_cc]) {
                        let s = after_cc;
                        let mut e = s + 1;
                        while e < len && is_id_cont(b[e]) {
                            e += 1;
                        }
                        path.push_str("::");
                        path.push_str(&source[s..e]);
                        segs += 1;
                        j = e;
                    } else if b[after_cc] == b'*' {
                        path.push_str("::*");
                        segs += 1;
                        j = after_cc + 1;
                        break;
                    } else if b[after_cc] == b'{' {
                        let end = parse_brace_leaves(source, b, after_cc, &path, &mut leaves)?;
                        j_line += b[after_cc..end].iter().filter(|&&x| x == b'\n').count();
                        j = end;
                        break;
                    } else {
                        break;
                    }
                }
                if rooted {
                    let is_use_of_crate = segs == 0 && leaves.is_empty() && matches!(prev, Prev::KwUse | Prev::KwCrate);
                    if !leaves.is_empty() {
                        out.extend(leaves.into_iter().map(|l| (id_line, l)));
                    } else if segs > 0 || is_use_of_crate {
                        out.push((id_line, path));
                    }
                }
                if j > i {
                    i = j;
                    line = j_line;
                    push_prev(&mut prev, &mut prev2, Prev::IdentOther);
                    continue;
                }
            }
            let next_prev = if tok == b"use" {
                Prev::KwUse
            } else if tok == b"crate" {
                Prev::KwCrate
            } else if PATH_KEYWORDS.iter().any(|k| k.as_bytes() == tok) {
                Prev::IdentKeyword
            } else {
                Prev::IdentOther
            };
            push_prev(&mut prev, &mut prev2, next_prev);
            continue;
        }
        push_prev(&mut prev, &mut prev2, Prev::None);
        i += 1;
    }
    Some(out)
}

/// The non-public solidcore paths one Rust source names, with their lines.
pub fn file_paths(source: &str, idents: &[String], public: &[String]) -> Result<Vec<(usize, String)>, String> {
    let mut all = if let Some(fast) = fast_file_paths(source, idents) {
        fast
    } else {
        let stream: TokenStream = source.parse().map_err(|e| format!("cannot tokenize Rust source: {e:?}"))?;
        let mut fallback = Vec::new();
        scan_tokens(stream, idents, &mut fallback);
        fallback
    };
    all.retain(|(_, p)| !is_public(p, public));
    Ok(all)
}

/// The crate a file belongs to: its nearest ancestor directory with a Cargo.toml (relative to the
/// root, `.` for the root itself).
pub fn owning_crate(root: &Path, file: &Path) -> String {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d.join("Cargo.toml").is_file() {
            let rel = d.strip_prefix(root).unwrap_or(d).to_string_lossy().replace('\\', "/");
            return if rel.is_empty() { ".".to_owned() } else { rel };
        }
        if d == root {
            break;
        }
        dir = d.parent();
    }
    ".".to_owned()
}

/// Whether [`scan`] reads the Rust file at `rel` (a path relative to the root, `/`-separated): not
/// under solidcore/ or vendor/, and not in a hidden, `target` or `node_modules` directory.
pub fn is_scanned(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    let Some((_, dirs)) = parts.split_last() else { return false };
    rel.ends_with(".rs")
        && !dirs.first().is_some_and(|top| SKIPPED_TOP.contains(top))
        && !dirs.iter().any(|d| d.starts_with('.') || *d == "target" || *d == "node_modules")
}

pub fn walk(root: &Path, dir: &Path, out: &mut Vec<std::path::PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in entries {
        let e = e.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let ft = e.file_type().map_err(|e| format!("{}: {e}", path.display()))?;
        if ft.is_dir() {
            if name.starts_with('.') || name == "target" || name == "node_modules" {
                continue;
            }
            if dir == root && SKIPPED_TOP.contains(&name.as_str()) {
                continue;
            }
            walk(root, &path, out)?;
        } else if ft.is_file() && name.ends_with(".rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Minimal set of substring needles covering every identifier in `idents`: any identifier that
/// already contains a shorter identifier is redundant for a coarse substring pre-filter.
fn minimal_ident_needles(idents: &[String]) -> Vec<&str> {
    let mut sorted: Vec<&str> = idents.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    sorted.sort_by_key(|s| (s.len(), *s));
    sorted.dedup();
    let mut needles: Vec<&str> = Vec::new();
    for s in sorted {
        if !needles.iter().any(|n| s.contains(n)) {
            needles.push(s);
        }
    }
    needles
}

/// Lossless pre-filter: `scan_tokens` only emits a path when a standalone identifier in `idents`
/// is followed by `::` (e.g. `solidcore::...`) or preceded by `use`, `crate`, or `::` (e.g.
/// `use solidcore;`, `extern crate solidcore;`, `use ::solidcore;`). Skipping files that only
/// mention `solidcore` in prose comments or as part of another identifier (such as
/// `solidcraft_kernel_solidcore`) avoids unnecessary `proc_macro2` tokenization.
pub(crate) fn may_contain_ident_path(source: &str, idents: &std::collections::HashSet<&[u8]>) -> bool {
    if idents.is_empty() {
        return false;
    }
    let mut first_byte = [false; 128];
    let mut min_len = usize::MAX;
    let mut max_len = 0usize;
    for &id in idents {
        if let Some(&fb) = id.first()
            && (fb as usize) < first_byte.len()
        {
            first_byte[fb as usize] = true;
            min_len = min_len.min(id.len());
            max_len = max_len.max(id.len());
        }
    }
    let b = source.as_bytes();
    let mut i = 0;
    let mut prev_use_or_crate_or_colons = false;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Skip `//` line comments and nested `/* ... */` block comments.
        if c == b'/' && b.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            let mut depth = 1usize;
            while i + 1 < b.len() && depth > 0 {
                if b[i] == b'/' && b[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if b[i] == b'*' && b[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if depth != 0 {
                return true;
            }
            continue;
        }
        // Skip normal / byte / c string literals `"..."`, `b"..."`, `c"..."`.
        if c == b'"' || ((c == b'b' || c == b'c') && b.get(i + 1) == Some(&b'"')) {
            prev_use_or_crate_or_colons = false;
            i += if c == b'"' { 1 } else { 2 };
            let mut closed = false;
            while i < b.len() {
                if b[i] == b'\\' {
                    i += 2;
                } else if b[i] == b'"' {
                    i += 1;
                    closed = true;
                    break;
                } else {
                    i += 1;
                }
            }
            if !closed {
                return true;
            }
            continue;
        }
        // Skip raw string literals `r"..."`, `r#"..."#`, `br#"..."#`, `cr#"..."#`.
        if c == b'r' || ((c == b'b' || c == b'c') && b.get(i + 1) == Some(&b'r')) {
            let mut p = if c == b'r' { i + 1 } else { i + 2 };
            let mut hashes = 0usize;
            while p < b.len() && b[p] == b'#' {
                hashes += 1;
                p += 1;
            }
            if b.get(p) == Some(&b'"') {
                prev_use_or_crate_or_colons = false;
                p += 1;
                let mut closed = false;
                while p < b.len() {
                    if b[p] == b'"' {
                        let mut h = 0usize;
                        while h < hashes && b.get(p + 1 + h) == Some(&b'#') {
                            h += 1;
                        }
                        if h == hashes {
                            i = p + 1 + hashes;
                            closed = true;
                            break;
                        }
                    }
                    p += 1;
                }
                if !closed {
                    return true;
                }
                continue;
            }
        }
        // Skip char and byte literals (`'"'`, `b'"'`, `'\''`, `'\u{22}'`, `'a'`) without
        // confusing `'a` lifetimes or letting `'"'` start a string literal.
        if c == b'\'' || (c == b'b' && b.get(i + 1) == Some(&b'\'')) {
            let tick = if c == b'\'' { i } else { i + 1 };
            if tick + 1 < b.len() && b[tick + 1] == b'\\' {
                let mut p = tick + 3;
                let mut closed = false;
                while p < b.len() && p <= tick + 12 {
                    if b[p] == b'\'' {
                        i = p + 1;
                        closed = true;
                        break;
                    }
                    p += 1;
                }
                if closed {
                    prev_use_or_crate_or_colons = false;
                    continue;
                }
            } else if tick + 1 < b.len() {
                let Some(ch) = source[tick + 1..].chars().next() else {
                    return true;
                };
                let end = tick + 1 + ch.len_utf8();
                if b.get(end) == Some(&b'\'') {
                    i = end + 1;
                    prev_use_or_crate_or_colons = false;
                    continue;
                }
            }
            if c == b'\'' {
                prev_use_or_crate_or_colons = false;
                i += 1;
                continue;
            }
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            i += 1;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let tok = &b[start..i];
            if tok.len() >= min_len && tok.len() <= max_len && (c as usize) < first_byte.len() && first_byte[c as usize] && idents.contains(tok) {
                if prev_use_or_crate_or_colons {
                    return true;
                }
                let mut j = i;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j + 1 < b.len() && b[j] == b':' && b[j + 1] == b':' {
                    return true;
                }
            }
            prev_use_or_crate_or_colons = matches!(tok, b"use" | b"crate");
        } else if c == b':' && b.get(i + 1) == Some(&b':') {
            prev_use_or_crate_or_colons = true;
            i += 2;
        } else {
            prev_use_or_crate_or_colons = false;
            i += 1;
        }
    }
    false
}

/// Every non-public solidcore path SolidCraft's code names, by crate path.
pub fn scan(root: &Path, idents: &[String], public: &[String]) -> Result<BTreeMap<String, Vec<Site>>, String> {
    let mut files = Vec::new();
    walk(root, root, &mut files)?;
    files.sort();
    let ident_bytes: std::collections::HashSet<&[u8]> = idents.iter().map(|s| s.as_bytes()).collect();
    let needles = minimal_ident_needles(idents);
    let scanned = crate::parallel::map(&files, |f| {
        let source = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
        if !needles.iter().any(|n| source.contains(n)) || !may_contain_ident_path(&source, &ident_bytes) {
            return Ok::<_, String>(None);
        }
        let rel = f.strip_prefix(root).unwrap_or(f).to_string_lossy().replace('\\', "/");
        let paths = file_paths(&source, idents, public).map_err(|e| format!("{rel}: {e}"))?;
        if paths.is_empty() {
            return Ok(None);
        }
        let owner = owning_crate(root, f);
        let sites: Vec<Site> = paths.into_iter().map(|(line, path)| Site { file: rel.clone(), line, path }).collect();
        Ok(Some((owner, sites)))
    })?;
    let mut by_crate: BTreeMap<String, Vec<Site>> = BTreeMap::new();
    for item in scanned {
        if let Some((owner, sites)) = item? {
            by_crate.entry(owner).or_default().extend(sites);
        }
    }
    Ok(by_crate)
}

/// The baseline's `crate count` lines.
fn parse_baseline(text: &str) -> (BTreeMap<String, usize>, Vec<String>) {
    let mut counts = BTreeMap::new();
    let mut errors = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split_whitespace();
        match (it.next(), it.next().map(str::parse::<usize>), it.next()) {
            (Some(c), Some(Ok(0)), None) => errors.push(format!("{BASELINE}:{}: `{c}` has a count of 0: remove its line", n + 1)),
            (Some(c), Some(Ok(k)), None) => {
                if counts.insert(c.to_owned(), k).is_some() {
                    errors.push(format!("{BASELINE}:{}: `{c}` is listed twice", n + 1));
                }
            }
            _ => errors.push(format!("{BASELINE}:{}: expected `<crate path> <count>`", n + 1)),
        }
    }
    (counts, errors)
}

/// The ratchet: each crate's count against its baseline line. Returns the messages, sorted.
pub fn check(counts: &BTreeMap<String, usize>, baseline: &str) -> Vec<String> {
    let (allowed, mut errors) = parse_baseline(baseline);
    let crates: std::collections::BTreeSet<&String> = counts.keys().chain(allowed.keys()).collect();
    for c in crates {
        let now = counts.get(c).copied().unwrap_or(0);
        let was = allowed.get(c).copied().unwrap_or(0);
        if now > was {
            errors.push(format!(
                "{c} names {now} paths inside solidcore, {} more than {BASELINE} allows ({was}): call solidcore-ops or solidcore-tess instead (solidcore docs/layers.md, #15031); `cargo xtask layers --paths {c}` lists them",
                now - was
            ));
        } else if now < was && now == 0 {
            errors.push(format!("{c} no longer names any path inside solidcore: remove its line from {BASELINE} in this pull request"));
        } else if now < was {
            errors.push(format!(
                "{c} now names {now} paths inside solidcore (was {was}): lower its line in {BASELINE} to `{c} {now}` in this pull request"
            ));
        }
    }
    errors.sort();
    errors
}

/// The counts of a scan.
pub fn counts(sites: &BTreeMap<String, Vec<Site>>) -> BTreeMap<String, usize> {
    sites.iter().map(|(c, s)| (c.clone(), s.len())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn public() -> Vec<String> {
        ["solidcore-ops", "solidcore-tess", "solidcore-record", "solidcore-step"].map(str::to_owned).to_vec()
    }

    fn idents() -> Vec<String> {
        ["solidcore", "solidcore_convert", "solidcore_ops", "solidcore_tess"].map(str::to_owned).to_vec()
    }

    fn paths(src: &str) -> Vec<String> {
        file_paths(src, &idents(), &public()).unwrap().into_iter().map(|(_, p)| p).collect()
    }

    #[test]
    fn use_trees_count_each_leaf() {
        let src = "use solidcore::blend::fillet_executive::p3::{ErrorInfo, FitKind, NoRoomReason};\n\
                   use solidcore::eval::{plan::basis::{basis_derivatives, local_basis}, self};\n\
                   use solidcore::geom::*;";
        assert_eq!(
            paths(src),
            [
                "solidcore::blend::fillet_executive::p3::ErrorInfo",
                "solidcore::blend::fillet_executive::p3::FitKind",
                "solidcore::blend::fillet_executive::p3::NoRoomReason",
                "solidcore::eval::plan::basis::basis_derivatives",
                "solidcore::eval::plan::basis::local_basis",
                "solidcore::eval",
                "solidcore::geom::*",
            ]
        );
    }

    #[test]
    fn expression_type_and_macro_paths_count() {
        let src = "fn f(x: solidcore::Body) -> solidcore::topo::Face {\n\
                   let y = ::solidcore::eval::point(&x);\n\
                   assert!(solidcore::check::valid(&y));\n\
                   solidcore::topo::Face { id: 1 }\n}";
        assert_eq!(
            paths(src),
            ["solidcore::Body", "solidcore::topo::Face", "solidcore::eval::point", "solidcore::check::valid", "solidcore::topo::Face"]
        );
    }

    #[test]
    fn public_crates_comments_strings_and_other_modules_do_not_count() {
        let src = "use solidcore_ops::Order;\nuse solidcore_tess::{a, b};\n\
                   // solidcore::eval::plan in a comment\n/// docs: solidcore::x\n\
                   const S: &str = \"solidcore::eval\";\nuse crate::solidcore::local;\nlet solidcore = 1;\n\
                   solidcore_paths::scan(); use super::solidcore_extra::X;";
        assert!(paths(src).is_empty(), "{:?}", paths(src));
    }

    #[test]
    fn non_public_solidcore_crates_and_crate_aliases_count() {
        let src = "use solidcore_convert::Order;\nuse solidcore as kernel;\nextern crate solidcore;";
        assert_eq!(paths(src), ["solidcore_convert::Order", "solidcore", "solidcore"]);
        assert_eq!(paths("use ::solidcore::eval::Foo;\nfn f() -> impl ::solidcore::T { x }"), ["solidcore::eval::Foo", "solidcore::T"]);
    }

    #[test]
    fn public_list_may_name_a_module() {
        let mut p = public();
        p.push("solidcore::api".to_owned());
        let got = file_paths("use solidcore::api::{A, b::C}; use solidcore::apis::D;", &idents(), &p).unwrap();
        assert_eq!(got, [(1, "solidcore::apis::D".to_owned())]);
    }

    fn counts_of(pairs: &[(&str, usize)]) -> BTreeMap<String, usize> {
        pairs.iter().map(|(c, n)| ((*c).to_owned(), *n)).collect()
    }

    #[test]
    fn idents_come_from_solidcore_packages() {
        let m = |n: &str| (String::new(), format!("[package]\nname = \"{n}\"\n"));
        let got = solidcore_idents(&[
            m("solidcore"),
            m("solidcore-ops"),
            m("solidcore-weld-values"),
            m("goldens"),
            (String::new(), "[workspace]\n".into()),
        ]);
        assert_eq!(got, ["solidcore", "solidcore_ops"]);
    }

    #[test]
    fn ratchet_passes_at_baseline() {
        assert!(check(&counts_of(&[("crates/smlib", 370), ("crates/geom", 6)]), "# x\ncrates/smlib 370\ncrates/geom 6\n").is_empty());
    }

    #[test]
    fn ratchet_fails_when_a_count_goes_up() {
        let e = check(&counts_of(&[("crates/smlib", 371), ("crates/geom", 6)]), "crates/smlib 370\ncrates/geom 6\n");
        assert_eq!(e.len(), 1);
        assert!(e[0].contains("crates/smlib names 371") && e[0].contains("1 more"), "{e:?}");
        // a crate with no line at all is allowed none
        let e = check(&counts_of(&[("crates/kernel", 1)]), "");
        assert_eq!(e.len(), 1, "{e:?}");
    }

    #[test]
    fn ratchet_fails_until_a_lower_count_is_written_down() {
        let e = check(&counts_of(&[("crates/smlib", 360)]), "crates/smlib 370\ncrates/geom 6\n");
        assert_eq!(e.len(), 2, "{e:?}");
        assert!(e.iter().any(|m| m.contains("`crates/smlib 360`")));
        assert!(e.iter().any(|m| m.contains("crates/geom no longer") && m.contains("remove its line")));
    }

    #[test]
    fn quote_char_and_byte_literals_do_not_hide_following_paths() {
        let id_list = idents();
        let id_set: std::collections::HashSet<&[u8]> = id_list.iter().map(|s| s.as_bytes()).collect();
        for src in ["fn f(c: char) { if c == '\"' { solidcore::x(); } }", "fn f(c: u8) { if c == b'\"' { solidcore::x(); } }"] {
            assert!(may_contain_ident_path(src, &id_set), "pre-filter missed path after quote literal: {src}");
            assert_eq!(file_paths(src, &id_list, &[]).unwrap(), [(1, "solidcore::x".to_owned())], "{src}");
        }
    }

    #[test]
    fn baseline_lines_are_checked() {
        let e = check(&BTreeMap::new(), "crates/smlib\ncrates/geom 1 2\ncrates/a 1\ncrates/a 1\n");
        // three malformed or doubled lines, and crates/a (1) no longer names any path
        assert_eq!(e.len(), 4, "{e:?}");
        let e = check(&BTreeMap::new(), "crates/smlib 0\n");
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].contains("count of 0"), "{e:?}");
    }
}
