//! Scans a crate's library sources for references between modules: a port of the
//! `edges.tsv` path of graph.py, the input of `cargo xtask layers` check 2.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Use-trees nested deeper than this are refused: `parse_tree` recurses on each `{`.
const MAX_USE_DEPTH: usize = 64;

/// Characters before a `crate`/`super`/`self` that the regex's `\b` window covers (graph.py's `pre`).
const PREFIX_WINDOW: usize = 6;

/// graph.py's raw-string test looks at `text[i:i+8]`, so the `#`s and the quote must fit in it.
const RAW_PREFIX_WINDOW: usize = 8;

const REF_KEYWORDS: [&str; 3] = ["crate", "super", "self"];
const MODIFIERS: [&str; 3] = ["unsafe", "const", "async"];
const ITEM_KEYWORDS: [&str; 8] = [
    "fn", "struct", "enum", "trait", "type", "const", "static", "union",
];

/// A reference from a library file to a module of another crate at the same or a higher layer.
pub(crate) struct Violation {
    /// The file relative to the crate's `src`, with `/` separators.
    pub(crate) file: String,
    pub(crate) from_crate: String,
    pub(crate) from_layer: u32,
    /// The module the reference resolves to, joined with `::`.
    pub(crate) to: String,
    pub(crate) to_crate: String,
    pub(crate) to_layer: u32,
    pub(crate) count: u32,
}

/// One source file of the scanned crate: its path, its comment-stripped text and the start of its
/// inline `#[cfg(test)] mod NAME {` region (a char index), if any.
pub(crate) struct SrcFile {
    rel: String,
    text: Vec<char>,
    inline_test: Option<usize>,
}

pub(crate) fn ch(s: &[char], i: usize) -> Option<char> {
    s.get(i).copied()
}

/// True when `pat` occurs at `i`.
pub(crate) fn lit(s: &[char], i: usize, pat: &str) -> bool {
    pat.chars()
        .enumerate()
        .all(|(k, c)| ch(s, i + k) == Some(c))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// True when `word` occurs at `i` and no word character follows it.
pub(crate) fn word(s: &[char], i: usize, word: &str) -> bool {
    lit(s, i, word) && !ch(s, i + word.chars().count()).is_some_and(is_word)
}

pub(crate) fn skip_ws(s: &[char], mut i: usize) -> usize {
    while ch(s, i).is_some_and(char::is_whitespace) {
        i += 1;
    }
    i
}

/// An ASCII identifier at `i`: its end index and its text.
pub(crate) fn ident_at(s: &[char], i: usize) -> Option<(usize, String)> {
    let first = ch(s, i)?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    let mut end = i;
    while ch(s, end).is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
        end += 1;
    }
    let name: String = s.get(i..end)?.iter().collect();
    Some((end, name))
}

/// Blanks `//` and nested `/* */` comments and the contents of string and char literals, keeping
/// every newline (so line numbers hold). A lifetime is not a char literal.
pub(crate) fn strip_comments(text: &str) -> String {
    let s: Vec<char> = text.chars().collect();
    let n = s.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < n {
        let Some(c) = ch(&s, i) else { break };
        if lit(&s, i, "//") {
            i = (i..n).find(|&k| ch(&s, k) == Some('\n')).unwrap_or(n);
        } else if lit(&s, i, "/*") {
            let mut depth = 1usize;
            let mut j = i + 2;
            while j < n && depth > 0 {
                if lit(&s, j, "/*") {
                    depth += 1;
                    j += 2;
                } else if lit(&s, j, "*/") {
                    depth -= 1;
                    j += 2;
                } else {
                    if ch(&s, j) == Some('\n') {
                        out.push('\n');
                    }
                    j += 1;
                }
            }
            i = j;
        } else if c == '"' {
            let mut j = i + 1;
            while j < n && ch(&s, j) != Some('"') {
                if ch(&s, j) == Some('\\') {
                    j += 1;
                }
                if j < n && ch(&s, j) == Some('\n') {
                    out.push('\n');
                }
                j += 1;
            }
            out.push_str("\"\"");
            i = j + 1;
        } else if let Some(hashes) = raw_hashes(&s, i) {
            let close = format!("\"{}", "#".repeat(hashes));
            let from = i + 2 + hashes;
            let j = (from..n).find(|&p| lit(&s, p, &close)).unwrap_or(n);
            for p in i..j {
                if ch(&s, p) == Some('\n') {
                    out.push('\n');
                }
            }
            out.push_str("\"\"");
            i = j + close.chars().count();
        } else if c == '\'' {
            if ch(&s, i + 1) == Some('\\') && ch(&s, i + 2).is_some_and(|x| x != '\n') {
                if let Some(q) = (i + 3..n).find(|&q| ch(&s, q) == Some('\'')) {
                    out.push_str("' '");
                    i = q + 1;
                    continue;
                }
            }
            if ch(&s, i + 1).is_some_and(|x| x != '\'' && x != '\\') && ch(&s, i + 2) == Some('\'')
            {
                out.push_str("' '");
                i += 3;
                continue;
            }
            out.push('\'');
            i += 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// The `#` count of a raw string opening `r#*"` at `i`, when it fits graph.py's window and no word
/// character precedes it.
fn raw_hashes(s: &[char], i: usize) -> Option<usize> {
    if ch(s, i) != Some('r') || i.checked_sub(1).and_then(|p| ch(s, p)).is_some_and(is_word) {
        return None;
    }
    let hashes = (i + 1..s.len())
        .take_while(|&j| ch(s, j) == Some('#'))
        .count();
    (ch(s, i + 1 + hashes) == Some('"') && 1 + hashes < RAW_PREFIX_WINDOW).then_some(hashes)
}

/// Parses a use-tree at `i` into its paths (each a segment list; `*` is a segment). Stops at the
/// first continuation that is not `::`, so `crate::a::b(x)` yields `a::b`.
pub(crate) fn parse_tree(
    s: &[char],
    mut i: usize,
    depth: usize,
) -> io::Result<(Vec<Vec<String>>, usize)> {
    if depth > MAX_USE_DEPTH {
        return Err(io::Error::other(format!(
            "layers: a use tree nests deeper than {MAX_USE_DEPTH}"
        )));
    }
    let mut paths = Vec::new();
    let mut seg: Vec<String> = Vec::new();
    let n = s.len();
    while i < n {
        i = skip_ws(s, i);
        if ch(s, i) == Some('{') {
            i += 1;
            loop {
                while ch(s, i).is_some_and(|c| c.is_whitespace() || c == ',') {
                    i += 1;
                }
                if i >= n || ch(s, i) == Some('}') {
                    i += 1;
                    break;
                }
                let (sub, next) = parse_tree(s, i, depth + 1)?;
                i = next;
                for p in sub {
                    let mut full = seg.clone();
                    full.extend(p);
                    paths.push(full);
                }
            }
            return Ok((paths, i));
        }
        if ch(s, i) == Some('*') {
            let mut full = seg.clone();
            full.push("*".to_string());
            paths.push(full);
            return Ok((paths, i + 1));
        }
        let Some((end, name)) = ident_at(s, i) else {
            break;
        };
        seg.push(name);
        i = end;
        let j = skip_ws(s, i);
        if lit(s, j, "::") {
            let k = skip_ws(s, j + 2);
            if ch(s, k) == Some('{') || ch(s, k) == Some('*') || ident_at(s, k).is_some() {
                i = k;
                continue;
            }
        }
        break;
    }
    paths.push(seg);
    Ok((paths, i))
}

/// The module a file defines: its path under `src` without `.rs`, a trailing `mod` dropped, and
/// `lib` the root.
fn module_of(rel: &str) -> Vec<String> {
    let stem = rel.strip_suffix(".rs").unwrap_or(rel);
    let mut parts: Vec<String> = stem.split('/').map(str::to_string).collect();
    if parts.last().is_some_and(|p| p == "mod") {
        parts.pop();
    }
    if parts.len() == 1 && parts.first().is_some_and(|p| p == "lib") {
        parts.clear();
    }
    parts
}

/// Every `*.rs` under `src`, sorted.
pub(crate) fn rust_files(src: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut pending = vec![src.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// The path of `path` under `src`, with `/` separators.
pub(crate) fn rel_name(src: &Path, path: &Path) -> io::Result<String> {
    let rel = path.strip_prefix(src).map_err(io::Error::other)?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    Ok(parts.join("/"))
}

/// The end of a test-only `cfg` attribute at `i`: `#[cfg(test)]`, or `#[cfg(all(test, ...))]`,
/// which also compiles only under test.
fn cfg_test_attr_end(s: &[char], i: usize) -> Option<usize> {
    if lit(s, i, "#[cfg(test)]") {
        return Some(i + "#[cfg(test)]".chars().count());
    }
    if lit(s, i, "#[cfg(all(test,") {
        return (i..s.len()).find(|&k| ch(s, k) == Some(']')).map(|k| k + 1);
    }
    None
}

/// The index of a test-only `cfg` attribute, `(attrs)*`, `[pub(...)] mod NAME` at `i`: the name
/// and the delimiter that follows it (`;` for a file, `{` for an inline body).
fn cfg_test_mod_at(s: &[char], i: usize) -> Option<(String, char)> {
    let mut j = skip_ws(s, cfg_test_attr_end(s, i)?);
    while lit(s, j, "#[") {
        let close = (j..s.len()).find(|&k| ch(s, k) == Some(']'))?;
        j = skip_ws(s, close + 1);
    }
    if word(s, j, "pub") {
        let mut k = j + 3;
        if ch(s, k) == Some('(') {
            k = (k..s.len()).find(|&p| ch(s, p) == Some(')'))? + 1;
        }
        if !ch(s, k).is_some_and(char::is_whitespace) {
            return None;
        }
        j = skip_ws(s, k);
    }
    if !word(s, j, "mod") {
        return None;
    }
    let (end, name) = ident_at(s, skip_ws(s, j + 3))?;
    let delim = ch(s, skip_ws(s, end))?;
    Some((name, delim))
}

/// Every `#[cfg(test)] mod NAME` declaration in `s`: (start index, name, delimiter).
fn cfg_test_decls(s: &[char]) -> Vec<(usize, String, char)> {
    (0..s.len())
        .filter_map(|i| cfg_test_mod_at(s, i).map(|(name, delim)| (i, name, delim)))
        .collect()
}

/// Names of the `pub` items starting a line of `s` (`pub(...)? (unsafe|const|async)* KEYWORD NAME`).
fn pub_item_names(s: &[char]) -> Vec<String> {
    (0..s.len())
        .filter(|&p| p == 0 || ch(s, p - 1) == Some('\n'))
        .filter_map(|p| pub_item_name(s, skip_ws(s, p)))
        .collect()
}

fn pub_item_name(s: &[char], q: usize) -> Option<String> {
    if !word(s, q, "pub") {
        return None;
    }
    let mut k = q + 3;
    if ch(s, k) == Some('(') {
        k = (k..s.len()).find(|&p| ch(s, p) == Some(')'))? + 1;
    }
    if !ch(s, k).is_some_and(char::is_whitespace) {
        return None;
    }
    let mut cur = skip_ws(s, k);
    // Each modifier can also be the keyword (`pub const X`): the regex backtracks, so every
    // prefix of the modifier run is tried, longest first.
    let mut starts = vec![cur];
    while let Some(len) = MODIFIERS
        .iter()
        .find(|m| word(s, cur, m))
        .map(|m| m.chars().count())
    {
        if !ch(s, cur + len).is_some_and(char::is_whitespace) {
            break;
        }
        cur = skip_ws(s, cur + len);
        starts.push(cur);
    }
    for &at in starts.iter().rev() {
        for kw in ITEM_KEYWORDS {
            let after = at + kw.chars().count();
            if word(s, at, kw) && ch(s, after).is_some_and(char::is_whitespace) {
                if let Some((_, name)) = ident_at(s, skip_ws(s, after)) {
                    return Some(name);
                }
            }
        }
    }
    None
}

/// `pub use` trees of the root file whose first segment is a top module, keyed by their last segment.
fn root_reexports(
    s: &[char],
    tops: &BTreeSet<String>,
) -> io::Result<BTreeMap<String, Vec<String>>> {
    let mut out = BTreeMap::new();
    for p in 0..s.len() {
        if !(lit(s, p, "pub use") && ch(s, p + 7).is_some_and(char::is_whitespace)) {
            continue;
        }
        let (paths, _) = parse_tree(s, skip_ws(s, p + 7), 0)?;
        for path in paths {
            let Some(first) = path.first() else { continue };
            if !tops.contains(first) {
                continue;
            }
            if let Some(last) = path.last() {
                out.insert(last.clone(), path.clone());
            }
        }
    }
    Ok(out)
}

/// The crate's module tree, its definitions and its test modules.
pub(crate) struct Index {
    modules: BTreeSet<Vec<String>>,
    tops: BTreeSet<String>,
    test_mods: BTreeSet<Vec<String>>,
    /// top module -> item name -> the modules defining a `pub` item of that name.
    defs: BTreeMap<String, BTreeMap<String, BTreeSet<Vec<String>>>>,
    root_reexport: BTreeMap<String, Vec<String>>,
}

impl Index {
    fn build(files: &BTreeMap<Vec<String>, SrcFile>) -> io::Result<Self> {
        let modules: BTreeSet<Vec<String>> = files.keys().cloned().collect();
        let tops: BTreeSet<String> = modules.iter().filter_map(|m| m.first().cloned()).collect();
        let mut test_mods = BTreeSet::new();
        let mut defs: BTreeMap<String, BTreeMap<String, BTreeSet<Vec<String>>>> = BTreeMap::new();
        for (m, file) in files {
            for (_, name, delim) in cfg_test_decls(&file.text) {
                if delim == ';' {
                    let mut declared = m.clone();
                    declared.push(name);
                    test_mods.insert(declared);
                }
            }
            if let Some(top) = m.first() {
                for name in pub_item_names(&file.text) {
                    defs.entry(top.clone())
                        .or_default()
                        .entry(name)
                        .or_default()
                        .insert(m.clone());
                }
            }
        }
        let root_key: Vec<String> = Vec::new();
        let root_reexport = match files.get(&root_key) {
            Some(root) => root_reexports(&root.text, &tops)?,
            None => BTreeMap::new(),
        };
        Ok(Index {
            modules,
            tops,
            test_mods,
            defs,
            root_reexport,
        })
    }

    fn is_test_mod(&self, m: &[String]) -> bool {
        (1..=m.len()).any(|k| m.get(..k).is_some_and(|p| self.test_mods.contains(p)))
            || m.last()
                .is_some_and(|l| l == "tests" || l.ends_with("_tests") || l.starts_with("test_"))
    }

    /// The deepest module file an absolute path names; a re-exported item is looked up by name in
    /// the definitions when exactly one non-test module under that prefix defines it. `None` when
    /// the path is empty or its head is neither a top module nor a root re-export.
    fn resolve_full(&self, path: &[String]) -> Option<Vec<String>> {
        let p: Vec<String> = match path.first() {
            None => return None,
            Some(head) if self.tops.contains(head) => path.to_vec(),
            Some(head) => {
                let target = self.root_reexport.get(head)?;
                target.iter().chain(path.iter().skip(1)).cloned().collect()
            }
        };
        let top = p.first()?;
        let mut k = p.len();
        while k > 0 && !self.modules.contains(p.get(..k).unwrap_or(&[])) {
            k -= 1;
        }
        let base: Vec<String> = p.get(..k).unwrap_or(&[]).to_vec();
        let Some(seg) = p.get(k).filter(|s| s.as_str() != "*") else {
            return Some(base);
        };
        let cands: Vec<&Vec<String>> = self
            .defs
            .get(top)
            .and_then(|d| d.get(seg))
            .into_iter()
            .flatten()
            .filter(|c| !self.is_test_mod(c) && c.starts_with(&base))
            .collect();
        Some(match cands.as_slice() {
            [only] => (*only).clone(),
            _ => base,
        })
    }
}

/// True when the reference at `i` is part of a longer path or a `pub(...)`/`in` restriction.
fn is_skipped(text: &[char], i: usize) -> bool {
    let pre: String = text
        .get(i.saturating_sub(PREFIX_WINDOW)..i)
        .unwrap_or(&[])
        .iter()
        .collect();
    pre.trim_end().ends_with("::") || pre.ends_with("pub(") || pre.ends_with("in ")
}

/// Every library reference in one file (not in its inline test region), resolved to the module
/// it names. Test files are not passed here.
fn file_references(
    index: &Index,
    module: &[String],
    text: &[char],
    inline_test: Option<usize>,
) -> io::Result<Vec<Vec<String>>> {
    let n = text.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let Some(kw) = REF_KEYWORDS.iter().find(|k| word_start(text, i, k)) else {
            i += 1;
            continue;
        };
        let after = skip_ws(text, i + kw.len());
        if !lit(text, after, "::") {
            i += 1;
            continue;
        }
        let match_end = after + 2;
        if is_skipped(text, i) || inline_test.is_some_and(|cut| i > cut) {
            i = match_end;
            continue;
        }
        let mut base: Vec<String> = match *kw {
            "crate" => Vec::new(),
            "self" => module.to_vec(),
            _ => {
                let mut climbed = module.to_vec();
                climbed.pop();
                climbed
            }
        };
        let mut pos = match_end;
        if *kw == "super" {
            loop {
                let at = skip_ws(text, pos);
                if !lit(text, at, "super") {
                    break;
                }
                let colons = skip_ws(text, at + "super".len());
                if !lit(text, colons, "::") {
                    break;
                }
                base.pop();
                pos = colons + 2;
            }
        }
        let (paths, _) = parse_tree(text, pos, 0)?;
        for p in paths {
            let mut absolute = base.clone();
            absolute.extend(p);
            if let Some(full) = index.resolve_full(&absolute) {
                out.push(full);
            }
        }
        i = match_end;
    }
    Ok(out)
}

/// `kw` at `i` with no word character before it (the regex's `\b`).
fn word_start(text: &[char], i: usize, kw: &str) -> bool {
    lit(text, i, kw)
        && !i
            .checked_sub(1)
            .and_then(|p| ch(text, p))
            .is_some_and(is_word)
}

/// The layer-matched module of the longest `[modules]` prefix of `module`.
pub(crate) fn crate_of<'a>(modules: &'a [(String, String)], module: &str) -> Option<&'a str> {
    modules
        .iter()
        .filter(|(prefix, _)| {
            module == prefix
                || module
                    .strip_prefix(prefix.as_str())
                    .is_some_and(|rest| rest.starts_with("::"))
        })
        .max_by_key(|(prefix, _)| prefix.len())
        .map(|(_, krate)| krate.as_str())
}

fn layer_of(layer: &BTreeMap<String, u32>, krate: &str) -> io::Result<u32> {
    layer
        .get(krate)
        .copied()
        .ok_or_else(|| io::Error::other(format!("layers: crate {krate} has no layer")))
}

/// Reads and strips every source under `src`; a module defined twice keeps its last file, as in graph.py.
fn read_sources(src: &Path) -> io::Result<BTreeMap<Vec<String>, SrcFile>> {
    let mut files = BTreeMap::new();
    for path in rust_files(src)? {
        let rel = rel_name(src, &path)?;
        let text: Vec<char> = strip_comments(&fs::read_to_string(&path)?)
            .chars()
            .collect();
        let inline_test = cfg_test_decls(&text)
            .into_iter()
            .find(|(_, _, delim)| *delim == '{')
            .map(|(at, _, _)| at);
        files.insert(
            module_of(&rel),
            SrcFile {
                rel,
                text,
                inline_test,
            },
        );
    }
    Ok(files)
}

/// The library references from each module of `src` to a module of a crate at the same or a
/// higher layer than the referring one, one row per (file, target module), sorted.
pub(crate) fn scan(
    src: &Path,
    modules: &[(String, String)],
    layer: &BTreeMap<String, u32>,
) -> io::Result<Vec<Violation>> {
    let files = read_sources(src)?;
    let index = Index::build(&files)?;
    let mut rows: BTreeMap<(String, String), Violation> = BTreeMap::new();
    for (module, file) in &files {
        if index.is_test_mod(module) {
            continue;
        }
        let Some(from) = crate_of(modules, &module.join("::")) else {
            continue;
        };
        for target in file_references(&index, module, &file.text, file.inline_test)? {
            let to = target.join("::");
            let Some(to_crate) = crate_of(modules, &to) else {
                continue;
            };
            if to_crate == from {
                continue;
            }
            let from_layer = layer_of(layer, from)?;
            let to_layer = layer_of(layer, to_crate)?;
            if to_layer < from_layer {
                continue;
            }
            rows.entry((file.rel.clone(), to.clone()))
                .or_insert_with(|| Violation {
                    file: file.rel.clone(),
                    from_crate: from.to_string(),
                    from_layer,
                    to,
                    to_crate: to_crate.to_string(),
                    to_layer,
                    count: 0,
                })
                .count += 1;
        }
    }
    Ok(rows.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(text: &str) -> String {
        strip_comments(text)
    }

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    fn names(paths: &[Vec<String>]) -> Vec<String> {
        paths.iter().map(|p| p.join("::")).collect()
    }

    #[test]
    fn nested_block_comment_is_blanked_keeping_newlines() {
        assert_eq!(strip("a /* x /* y */ z\n */ b"), "a \n b");
    }

    #[test]
    fn raw_string_with_hashes_is_blanked() {
        assert_eq!(strip("let s = r#\"a \" b\"#; x"), "let s = \"\"; x");
    }

    #[test]
    fn char_literal_is_blanked_and_lifetime_kept() {
        assert_eq!(
            strip("let c = 'x'; fn f<'a>(v: &'a str)"),
            "let c = ' '; fn f<'a>(v: &'a str)"
        );
        assert_eq!(strip("'\\n' 'a>"), "' ' 'a>");
    }

    #[test]
    fn escaped_quote_does_not_end_a_string() {
        assert_eq!(strip("\"a\\\"b\" c"), "\"\" c");
        assert_eq!(strip("'\\'' d"), "' ' d");
    }

    #[test]
    fn parse_tree_expands_groups_and_globs() {
        let s = chars("a::{b, c::{d, *}}");
        let (paths, _) = parse_tree(&s, 0, 0).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(names(&paths), ["a::b", "a::c::d", "a::c::*"]);
    }

    #[test]
    fn parse_tree_stops_at_a_call() {
        let s = chars("a::b(x)");
        let (paths, _) = parse_tree(&s, 0, 0).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(names(&paths), ["a::b"]);
    }

    #[test]
    fn parse_tree_refuses_deep_nesting() {
        let text = format!(
            "{}a{}",
            "{".repeat(MAX_USE_DEPTH + 2),
            "}".repeat(MAX_USE_DEPTH + 2)
        );
        assert!(parse_tree(&chars(&text), 0, 0).is_err());
    }

    fn index_of(files: &[(&str, &str)]) -> (Index, BTreeMap<Vec<String>, SrcFile>) {
        let mut map = BTreeMap::new();
        for (rel, text) in files {
            let text: Vec<char> = strip_comments(text).chars().collect();
            map.insert(
                module_of(rel),
                SrcFile {
                    rel: rel.to_string(),
                    text,
                    inline_test: None,
                },
            );
        }
        let index = Index::build(&map).unwrap_or_else(|e| panic!("{e}"));
        (index, map)
    }

    fn refs_of(index: &Index, module: &str, text: &str) -> Vec<String> {
        let m = module_of(module);
        let text: Vec<char> = strip_comments(text).chars().collect();
        let found = file_references(index, &m, &text, None).unwrap_or_else(|e| panic!("{e}"));
        found.iter().map(|p| p.join("::")).collect()
    }

    #[test]
    fn super_climbs_one_module_per_prefix() {
        let (index, _) = index_of(&[
            ("lib.rs", ""),
            ("a.rs", "pub mod b;\n"),
            ("a/b.rs", "pub fn f() {}\n"),
            ("a/b/c.rs", "pub fn g() {}\n"),
            ("a/x.rs", "pub fn h() {}\n"),
        ]);
        assert_eq!(
            refs_of(&index, "a/b/c", "use super::super::x::h;"),
            ["a::x"]
        );
        assert_eq!(refs_of(&index, "a/b/c", "use super::f;"), ["a::b"]);
    }

    #[test]
    fn reference_in_a_string_or_comment_is_not_a_reference() {
        let (index, _) = index_of(&[("lib.rs", ""), ("x.rs", "pub fn h() {}\n")]);
        assert_eq!(
            refs_of(&index, "y", "// use crate::x::h;\nlet s = \"crate::x\";"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn test_module_is_recognised_by_name_and_declaration() {
        let (index, _) = index_of(&[
            ("lib.rs", "#[cfg(test)]\nmod checks;\n"),
            ("checks.rs", ""),
            ("unit_tests.rs", ""),
        ]);
        assert!(index.is_test_mod(&module_of("checks")));
        assert!(index.is_test_mod(&module_of("unit_tests")));
        assert!(!index.is_test_mod(&module_of("blend")));
    }

    /// A module compiled only under `test` and a feature is a test module too.
    #[test]
    fn a_test_module_behind_a_feature_is_a_test_module() {
        let (index, _) = index_of(&[
            (
                "lib.rs",
                "#[cfg(all(test, feature = \"profile\"))]\nmod profile_checks;\n",
            ),
            ("profile_checks.rs", ""),
        ]);
        assert!(index.is_test_mod(&module_of("profile_checks")));
        let s = chars("#[cfg(all(test, feature = \"profile\"))]\nmod t {\n}\n");
        assert_eq!(cfg_test_decls(&s), [(0, "t".to_string(), '{')]);
    }

    #[test]
    fn pub_item_names_skip_modifiers_and_keep_const_items() {
        let s =
            chars("pub unsafe fn f() {}\npub const X: u8 = 1;\npub const fn g() {}\nfn h() {}\n");
        assert_eq!(pub_item_names(&s), ["f", "X", "g"]);
    }

    #[test]
    fn root_reexport_maps_last_segment_to_its_path() {
        let s = chars("pub use blend::fillet::{Fillet, Chamfer};");
        let tops: BTreeSet<String> = ["blend".to_string()].into_iter().collect();
        let map = root_reexports(&s, &tops).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            map.get("Chamfer").map(|p| p.join("::")),
            Some("blend::fillet::Chamfer".to_string())
        );
    }

    #[test]
    fn crate_of_takes_the_longest_prefix() {
        let modules = vec![
            ("blend".to_string(), "solidcore-kernel".to_string()),
            (
                "blend::interval".to_string(),
                "solidcore-numerics".to_string(),
            ),
        ];
        assert_eq!(
            crate_of(&modules, "blend::interval::x"),
            Some("solidcore-numerics")
        );
        assert_eq!(crate_of(&modules, "blend::other"), Some("solidcore-kernel"));
        assert_eq!(crate_of(&modules, "blendx"), None);
    }
}
