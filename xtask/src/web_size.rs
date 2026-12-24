//! `cargo xtask web-size [--site DIR] [--budget FILE]`: the shipped web app's wasm sizes against
//! a budget.
//!
//! Pages runs it on the release build it publishes (dist/web), right after building it, so a wasm
//! that grows shows up on the push to main that grew it. It measures every `*_bg.wasm` under the
//! site: the app (`solidcraft-web-<hash>_bg.wasm`, which also runs the Forms compute worker),
//! named without its content hash. For each it prints the raw size, the gzip size (what a browser
//! downloads) and the code section, and, when the wasm still has a name section, the code each
//! crate adds.
//!
//! Budgets live in xtask/web-size-budget.toml, one table per wasm. Going over fails with the
//! lines to put there; a raise is a reviewed line in a diff, never silent. A wasm with no table, or
//! a table whose wasm is missing, fails too, so a new or renamed wasm gets a budget of its own.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::GzEncoder;

/// Chromium cannot cache a file this large in a private window.
const PRIVATE_WINDOW_LIMIT: u64 = 256 * 1024 * 1024;

const BUDGET_FILE: &str = "xtask/web-size-budget.toml";
/// The headroom a new budget line gets over the size it was measured at.
const HEADROOM_PERCENT: u64 = 3;
/// Crates the per-crate table lists, largest first.
const CRATE_ROWS: usize = 25;

pub fn run(root: &Path, rest: &[&str]) -> Result<(), String> {
    let arg = |flag: &str| rest.iter().position(|a| *a == flag).and_then(|i| rest.get(i + 1)).copied();
    let site = root.join(arg("--site").unwrap_or("dist/web"));
    let budget_path = arg("--budget").map_or_else(|| root.join(BUDGET_FILE), PathBuf::from);
    let budget_text = std::fs::read_to_string(&budget_path).map_err(|e| format!("{}: {e}", budget_path.display()))?;
    let budgets = parse_budgets(&budget_text).map_err(|e| format!("{}: {e}", budget_path.display()))?;

    let files = find_wasm(&site)?;
    if files.is_empty() {
        return Err(format!("web-size: no *_bg.wasm under {}: build the web app first", site.display()));
    }
    let mut report = String::new();
    let mut failures = Vec::new();
    let mut measured = BTreeMap::new();
    for (name, path) in &files {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let m = measure(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        let shown = path.strip_prefix(&site).unwrap_or(path).display().to_string();
        if measured.insert(name.clone(), (shown.clone(), m.raw, m.gzip)).is_some() {
            return Err(format!("web-size: two wasm files are both named `{name}` once their hashes are dropped"));
        }
        report.push_str(&format!("{name} ({shown}): raw {}, gzip {}, code section {}\n", mb(m.raw), mb(m.gzip), mb(m.code)));
        if let Some(warning) = private_window_warning(m.raw) {
            report.push_str(&format!("  {warning}\n"));
        }
        if m.crates.is_empty() {
            report.push_str("  no name section (stripped by wasm-opt), so no per-crate table\n");
        } else {
            report.push_str(&crate_table(&m.crates, m.code));
        }
    }
    for (name, (shown, raw, gzip)) in &measured {
        let Some(budget) = budgets.get(name) else {
            failures.push(format!("{shown} has no budget. Add to {BUDGET_FILE}:\n{}", budget_lines(name, *raw, *gzip)));
            continue;
        };
        let over: Vec<String> = [("raw", *raw, budget.raw, budget.baseline_raw), ("gzip", *gzip, budget.gzip, budget.baseline_gzip)]
            .into_iter()
            .filter(|(_, now, limit, _)| now > limit)
            .map(|(kind, now, limit, was)| format!("{kind} {} -> {} (budget {})", mb(was), mb(now), mb(limit)))
            .collect();
        if !over.is_empty() {
            failures.push(format!(
                "{shown} is over its budget: {}.\nIf the growth is intended, replace the [{name}] table in {BUDGET_FILE} with:\n{}",
                over.join(", "),
                budget_lines(name, *raw, *gzip)
            ));
        }
    }
    for name in budgets.keys().filter(|n| !measured.contains_key(*n)) {
        failures.push(format!(
            "{BUDGET_FILE} has a budget for `{name}`, but the site has no such wasm: remove its table, or rename it to the wasm that replaced it"
        ));
    }

    print!("{report}");
    if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        let status = if failures.is_empty() { "within budget" } else { "OVER BUDGET" };
        let text = format!("### Web app size: {status}\n\n```\n{report}{}```\n", failures.join("\n\n"));
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(summary) {
            let _ = f.write_all(text.as_bytes());
        }
    }
    if failures.is_empty() {
        println!("web-size: every wasm is within its budget ({BUDGET_FILE})");
        Ok(())
    } else {
        Err(format!("web-size:\n{}", failures.join("\n\n")))
    }
}

/// Advisory only: the reviewed size budget remains the pass/fail criterion.
fn private_window_warning(raw: u64) -> Option<&'static str> {
    (raw >= PRIVATE_WINDOW_LIMIT).then_some(
        "WARNING: wasm reaches Chromium's private-window cache limit of 256 MiB (268,435,456 bytes); offline installation may fail in a private window.",
    )
}

#[derive(Debug, PartialEq, Eq)]
struct Budget {
    raw: u64,
    gzip: u64,
    baseline_raw: u64,
    baseline_gzip: u64,
}

fn parse_budgets(text: &str) -> Result<BTreeMap<String, Budget>, String> {
    let table: toml::Table = text.parse().map_err(|e: toml::de::Error| e.to_string())?;
    let mut out = BTreeMap::new();
    for (name, value) in table {
        let entry = value.as_table().ok_or_else(|| format!("`{name}` is not a table"))?;
        let field = |key: &str| {
            entry
                .get(key)
                .and_then(toml::Value::as_integer)
                .and_then(|v| u64::try_from(v).ok())
                .ok_or_else(|| format!("[{name}] needs a non-negative integer `{key}`"))
        };
        out.insert(
            name.clone(),
            Budget { raw: field("raw")?, gzip: field("gzip")?, baseline_raw: field("baseline-raw")?, baseline_gzip: field("baseline-gzip")? },
        );
    }
    Ok(out)
}

/// The budget table for a wasm measured at `raw` and `gzip` bytes, with the headroom.
fn budget_lines(name: &str, raw: u64, gzip: u64) -> String {
    let limit = |v: u64| v + v * HEADROOM_PERCENT / 100;
    format!("[{name}]\nraw = {}\ngzip = {}\nbaseline-raw = {raw}\nbaseline-gzip = {gzip}", limit(raw), limit(gzip))
}

/// Every `*_bg.wasm` under `site`, keyed by its name without `_bg.wasm` and Trunk's `-<hash>`.
fn find_wasm(site: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    fn walk(dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
        for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let p = e.map_err(|e| format!("{}: {e}", dir.display()))?.path();
            if p.is_dir() {
                walk(&p, out)?;
            } else if let Some(stem) = p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix("_bg.wasm")) {
                out.push((wasm_name(stem).to_string(), p));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(site, &mut out)?;
    out.sort();
    Ok(out)
}

/// `solidcraft-web-8939e1fc068a0728` -> `solidcraft-web`; a name without a hex hash stays as it is.
fn wasm_name(stem: &str) -> &str {
    match stem.rsplit_once('-') {
        Some((base, hash)) if hash.len() >= 8 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => base,
        _ => stem,
    }
}

struct Measure {
    raw: u64,
    gzip: u64,
    /// The code section's payload.
    code: u64,
    /// Function body bytes by crate, when a name section names them.
    crates: BTreeMap<String, u64>,
}

fn measure(bytes: &[u8]) -> Result<Measure, String> {
    let mut gz = GzEncoder::new(Counter(0), Compression::default());
    gz.write_all(bytes).map_err(|e| e.to_string())?;
    let gzip = gz.finish().map_err(|e| e.to_string())?.0;
    let module = parse(bytes)?;
    let code = module.code.map_or(0, |(start, end)| (end - start) as u64);
    let mut crates = BTreeMap::new();
    if !module.names.is_empty() {
        for (i, size) in module.bodies.iter().enumerate() {
            let index = module.imported_functions + i as u32;
            let krate = module.names.get(&index).map_or("(unnamed)".to_string(), |n| crate_of(n));
            *crates.entry(krate).or_insert(0) += *size;
        }
    }
    Ok(Measure { raw: bytes.len() as u64, gzip, code, crates })
}

/// A writer that only counts.
struct Counter(u64);

impl Write for Counter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len() as u64;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct Module {
    /// The code section's payload range.
    code: Option<(usize, usize)>,
    /// Each defined function's body size, in order.
    bodies: Vec<u64>,
    imported_functions: u32,
    /// Function names from the name section, by function index.
    names: BTreeMap<u32, String>,
}

/// The sections of a wasm module that the sizes need.
fn parse(bytes: &[u8]) -> Result<Module, String> {
    if bytes.get(..8) != Some(b"\0asm\x01\0\0\0".as_slice()) {
        return Err("not a wasm module (version 1)".into());
    }
    let mut module = Module::default();
    let mut r = Reader { bytes, pos: 8 };
    while r.pos < bytes.len() {
        let id = r.byte()?;
        let len = r.leb()? as usize;
        let start = r.pos;
        let end = start.checked_add(len).filter(|e| *e <= bytes.len()).ok_or("a section runs past the end")?;
        let mut s = Reader { bytes: &bytes[..end], pos: start };
        match id {
            0 => {
                let name = s.name()?;
                if name == "name" {
                    // A malformed name section only loses the per-crate table.
                    module.names = function_names(&mut s).unwrap_or_default();
                }
            }
            2 => {
                for _ in 0..s.leb()? {
                    s.name()?;
                    s.name()?;
                    match s.byte()? {
                        0 => {
                            s.leb()?;
                            module.imported_functions += 1;
                        }
                        1 => {
                            s.byte()?;
                            s.limits()?;
                        }
                        2 => s.limits()?,
                        3 => {
                            s.byte()?;
                            s.byte()?;
                        }
                        4 => {
                            s.byte()?;
                            s.leb()?;
                        }
                        kind => return Err(format!("unknown import kind {kind}")),
                    }
                }
            }
            10 => {
                module.code = Some((start, end));
                for _ in 0..s.leb()? {
                    let size = s.leb()?;
                    s.skip(size as usize)?;
                    module.bodies.push(size);
                }
            }
            _ => {}
        }
        r.pos = end;
    }
    Ok(module)
}

fn function_names(s: &mut Reader) -> Result<BTreeMap<u32, String>, String> {
    let mut names = BTreeMap::new();
    while s.pos < s.bytes.len() {
        let id = s.byte()?;
        let len = s.leb()? as usize;
        if id != 1 {
            s.skip(len)?;
            continue;
        }
        for _ in 0..s.leb()? {
            let index = u32::try_from(s.leb()?).map_err(|_| "function index out of range")?;
            names.insert(index, s.name()?.to_string());
        }
    }
    Ok(names)
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Result<u8, String> {
        let b = *self.bytes.get(self.pos).ok_or("unexpected end of the module")?;
        self.pos += 1;
        Ok(b)
    }
    fn leb(&mut self) -> Result<u64, String> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            value |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("LEB128 number too long".into())
    }
    fn skip(&mut self, n: usize) -> Result<(), String> {
        self.pos = self.pos.checked_add(n).filter(|p| *p <= self.bytes.len()).ok_or("unexpected end of the module")?;
        Ok(())
    }
    fn name(&mut self) -> Result<&'a str, String> {
        let len = self.leb()? as usize;
        let start = self.pos;
        self.skip(len)?;
        std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| "a name is not UTF-8".into())
    }
    fn limits(&mut self) -> Result<(), String> {
        let flags = self.byte()?;
        self.leb()?;
        if flags & 1 != 0 {
            self.leb()?;
        }
        Ok(())
    }
}

/// The crate a function name belongs to: `solidcore::x::y::h12` and `<solidcore::A as T>::f`
/// -> `solidcore`; a legacy-mangled `_ZN9solidcore...` too.
fn crate_of(name: &str) -> String {
    if let Some(rest) = name.strip_prefix("_ZN") {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(len) = digits.parse::<usize>()
            && let Some(ident) = rest.get(digits.len()..digits.len() + len)
        {
            return ident.to_string();
        }
    }
    let mut trimmed = name;
    loop {
        let next = trimmed.trim_start_matches(['<', '&', '*', '(', ' ']);
        let next = ["dyn ", "mut ", "const "].iter().fold(next, |n, p| n.strip_prefix(p).unwrap_or(n));
        if next == trimmed {
            break;
        }
        trimmed = next;
    }
    match trimmed.split_once("::") {
        Some((krate, _)) if !krate.is_empty() && krate.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => krate.to_string(),
        _ => "(other)".to_string(),
    }
}

fn crate_table(crates: &BTreeMap<String, u64>, code: u64) -> String {
    let mut rows: Vec<(&String, &u64)> = crates.iter().collect();
    rows.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let mut out = String::from("  code by crate (function bodies):\n");
    for (krate, size) in rows.iter().take(CRATE_ROWS) {
        let share = if code == 0 { 0.0 } else { **size as f64 * 100.0 / code as f64 };
        out.push_str(&format!("  {:>10}  {share:5.1}%  {krate}\n", mb(**size)));
    }
    if rows.len() > CRATE_ROWS {
        let rest: u64 = rows.iter().skip(CRATE_ROWS).map(|(_, s)| **s).sum();
        out.push_str(&format!("  {:>10}         {} more crates\n", mb(rest), rows.len() - CRATE_ROWS));
    }
    out
}

/// Bytes in decimal megabytes, with the exact count.
fn mb(bytes: u64) -> String {
    format!("{:.1} MB ({bytes})", bytes as f64 / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_at_the_private_window_limit() {
        assert_eq!(private_window_warning(PRIVATE_WINDOW_LIMIT - 1), None);
        for bytes in [PRIVATE_WINDOW_LIMIT, PRIVATE_WINDOW_LIMIT + 1] {
            let warning = private_window_warning(bytes).unwrap();
            assert!(warning.contains("WARNING"));
            assert!(warning.contains("private-window"));
            assert!(warning.contains("256 MiB (268,435,456 bytes)"));
        }
    }

    fn leb(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }

    fn section(id: u8, payload: &[u8], out: &mut Vec<u8>) {
        out.push(id);
        leb(payload.len() as u64, out);
        out.extend_from_slice(payload);
    }

    fn name(s: &str, out: &mut Vec<u8>) {
        leb(s.len() as u64, out);
        out.extend_from_slice(s.as_bytes());
    }

    /// One imported function, two defined ones (bodies of 3 and 5 bytes), and optionally a name
    /// section naming them.
    fn module(with_names: bool) -> Vec<u8> {
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        let mut imports = vec![1];
        name("env", &mut imports);
        name("f", &mut imports);
        imports.extend([0, 0]);
        section(2, &imports, &mut m);
        let code = [2, 3, 0, 0x01, 0x0b, 5, 0, 0x01, 0x01, 0x01, 0x0b];
        section(10, &code, &mut m);
        if with_names {
            let mut funcs = vec![2];
            leb(1, &mut funcs);
            name("solidcore::ops::fillet::h0123", &mut funcs);
            leb(2, &mut funcs);
            name("<egui::Ui as core::fmt::Debug>::fmt", &mut funcs);
            let mut custom = Vec::new();
            name("name", &mut custom);
            custom.push(1);
            leb(funcs.len() as u64, &mut custom);
            custom.extend(funcs);
            section(0, &custom, &mut m);
        }
        m
    }

    #[test]
    fn measures_code_section_and_crates_from_the_name_section() {
        let m = measure(&module(true)).unwrap();
        assert_eq!(m.code, 11);
        assert_eq!(m.crates.get("solidcore"), Some(&3));
        assert_eq!(m.crates.get("egui"), Some(&5));
        assert!(m.gzip > 0);
        let stripped = measure(&module(false)).unwrap();
        assert_eq!(stripped.code, 11);
        assert!(stripped.crates.is_empty());
    }

    #[test]
    fn names_drop_the_content_hash_only() {
        assert_eq!(wasm_name("solidcraft-web-8939e1fc068a0728"), "solidcraft-web");
        assert_eq!(wasm_name("solidcraft-web"), "solidcraft-web");
        assert_eq!(crate_of("_ZN9solidcore3ops6fillet17h0123E"), "solidcore");
        assert_eq!(crate_of("&mut dyn egui::Widget"), "egui");
        assert_eq!(crate_of("memcpy"), "(other)");
    }

    #[test]
    fn budget_lines_parse_back_with_headroom() {
        let lines = budget_lines("solidcraft-web", 1_000, 400);
        let parsed = parse_budgets(&lines).unwrap();
        assert_eq!(parsed["solidcraft-web"], Budget { raw: 1_030, gzip: 412, baseline_raw: 1_000, baseline_gzip: 400 });
    }

    #[test]
    fn the_committed_budget_parses() {
        let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("web-size-budget.toml")).unwrap();
        let budgets = parse_budgets(&text).unwrap();
        assert!(budgets.contains_key("solidcraft-web"));
        assert_eq!(budgets.len(), 1, "one wasm: the app, which also runs the Forms compute worker");
    }
}
