//! Shared build-time catalog merging, Serbian Latin transliteration, and numbered table packing.
//!
//! Called by both `crates/ui-egui/build.rs` (desktop + embedded English) and
//! `xtask/src/web_locales.rs` (on-demand web locale staging) so both targets always produce
//! byte-for-byte identical tables.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use serde_json::{Map, Value};

use crate::{bidi, numbered};

/// Load and merge every message catalog from `locales_dir` (`assets/locales`), `shared_dir`
/// (`crates/ui-text/locales`), and `locales_dir/pending/*.json`, then derive Serbian Latin
/// (`sr-Latn`) letter for letter from Serbian Cyrillic (`sr`).
///
/// `on_input` is invoked for every directory and pending file read (build scripts pass
/// `cargo:rerun-if-changed=...`).
pub fn load_merged_catalogs(
    locales_dir: &Path,
    shared_dir: &Path,
    mut on_input: impl FnMut(&Path),
) -> Result<BTreeMap<String, Map<String, Value>>, String> {
    let mut catalogs: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    for dir in [locales_dir, shared_dir] {
        on_input(dir);
        for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let map = match serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))? {
                Value::Object(map) => map,
                _ => return Err(format!("{}: a catalog must be a JSON object", path.display())),
            };
            if dir == shared_dir && !catalogs.contains_key(id) {
                return Err(format!("{}: `{id}` has no catalog assets/locales/{id}.json", path.display()));
            }
            let merged = catalogs.entry(id.to_string()).or_default();
            for (key, value) in map {
                if merged.insert(key.clone(), value).is_some() {
                    return Err(format!("{}: `{key}` is already in another catalog for {id}", path.display()));
                }
            }
        }
    }
    let pending = locales_dir.join("pending");
    on_input(&pending);
    let mut files: Vec<_> = std::fs::read_dir(&pending)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "json")).collect())
        .unwrap_or_default();
    files.sort();
    for file in files {
        on_input(&file);
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let map: BTreeMap<String, BTreeMap<String, String>> =
            serde_json::from_str(&text).map_err(|e| format!("{}: expected {{\"<locale>\": {{\"<id>\": \"<text>\"}}}}: {e}", file.display()))?;
        for (locale, messages) in map {
            let catalog =
                catalogs.get_mut(&locale).ok_or_else(|| format!("{}: `{locale}` has no catalog assets/locales/{locale}.json", file.display()))?;
            for (id, text) in messages {
                if catalog.insert(id.clone(), Value::String(text)).is_some() {
                    return Err(format!("{}: `{id}` is already in {locale}.json (or another pending file)", file.display()));
                }
            }
        }
    }
    // Serbian in Latin script is not a catalog of its own: it is the Cyrillic catalog (pending
    // messages included) transliterated letter for letter, so the two scripts never drift apart.
    if let Some(cyrillic) = catalogs.get("sr") {
        let latin = cyrillic.iter().map(|(id, text)| (id.clone(), Value::String(serbian_latin(text.as_str().unwrap_or_default())))).collect();
        catalogs.entry("sr-Latn".to_string()).or_insert(latin);
    }
    Ok(catalogs)
}

/// Write zlib-compressed numbered tables (`<locale>.tbl.z`, plus `<locale>.reading.tbl.z` for
/// right-to-left catalogs) into `out_dir`. When `include_english` is `false`, `en` is skipped
/// (web builds keep English embedded in the wasm). Returns the number of `.tbl.z` files written.
pub fn write_numbered_tables(catalogs: &BTreeMap<String, Map<String, Value>>, out_dir: &Path, include_english: bool) -> Result<usize, String> {
    let english = catalogs.get("en").ok_or("no English catalog")?;
    let ids: BTreeSet<&str> = english.keys().map(String::as_str).collect();
    let ids: Vec<&str> = ids.into_iter().collect();
    std::fs::create_dir_all(out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    let mut written = 0usize;
    for (locale, catalog) in catalogs {
        if !include_english && locale == "en" {
            continue;
        }
        let right_to_left = catalog.values().filter_map(Value::as_str).any(bidi::has_rtl);
        let mut texts = BTreeMap::new();
        for (id, text) in catalog {
            let Some(text) = text.as_str().filter(|_| english.contains_key(id)) else { continue };
            texts.insert(id.as_str(), if right_to_left { bidi::visual_template(text).into_owned() } else { text.to_string() });
        }
        write_table(&out_dir.join(format!("{locale}.tbl.z")), &ids, |id| texts.get(id).map(String::as_str))?;
        written += 1;
        if right_to_left {
            write_table(&out_dir.join(format!("{locale}.reading.tbl.z")), &ids, |id| catalog.get(id).and_then(Value::as_str))?;
            written += 1;
        }
    }
    Ok(written)
}

fn write_table<'a>(path: &Path, ids: &[&str], texts: impl Fn(&str) -> Option<&'a str>) -> Result<(), String> {
    let bytes = numbered::encode(ids, texts).ok_or_else(|| format!("{}: the catalog does not fit a table", path.display()))?;
    let mut packer = ZlibEncoder::new(Vec::new(), Compression::best());
    packer.write_all(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let packed = packer.finish().map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::write(path, packed).map_err(|e| format!("{}: {e}", path.display()))
}

/// Serbian Cyrillic to Serbian Latin (gajica), letter for letter. Anything else (Latin brand
/// names, units, `{placeholders}`) is kept. Љ, Њ and Џ become Lj, Nj and Dž, or LJ, NJ and DŽ
/// inside a word written in capitals.
pub fn serbian_latin(text: &str) -> String {
    fn latin(c: char) -> Option<&'static str> {
        Some(match c {
            'а' => "a",
            'б' => "b",
            'в' => "v",
            'г' => "g",
            'д' => "d",
            'ђ' => "đ",
            'е' => "e",
            'ж' => "ž",
            'з' => "z",
            'и' => "i",
            'ј' => "j",
            'к' => "k",
            'л' => "l",
            'љ' => "lj",
            'м' => "m",
            'н' => "n",
            'њ' => "nj",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'с' => "s",
            'т' => "t",
            'ћ' => "ć",
            'у' => "u",
            'ф' => "f",
            'х' => "h",
            'ц' => "c",
            'ч' => "č",
            'џ' => "dž",
            'ш' => "š",
            _ => return None,
        })
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        let lower = c.to_lowercase().next().unwrap_or(c);
        let Some(letters) = latin(lower) else {
            out.push(c);
            continue;
        };
        if c == lower {
            out.push_str(letters);
        } else if letters.chars().count() == 1 {
            out.push_str(&letters.to_uppercase());
        } else {
            let next = chars.get(i + 1).copied();
            let previous = i.checked_sub(1).and_then(|j| chars.get(j).copied());
            let capitals = match next {
                Some(n) if n.is_alphabetic() => n.is_uppercase(),
                _ => previous.is_some_and(|p| p.is_alphabetic() && p.is_uppercase()),
            };
            let mut rest = letters.chars();
            out.extend(rest.next().map(|first| first.to_ascii_uppercase()));
            if capitals {
                out.push_str(&rest.as_str().to_uppercase());
            } else {
                out.push_str(rest.as_str());
            }
        }
    }
    out
}
