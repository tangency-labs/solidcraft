//! Stage on-demand compressed message catalogs (`locales/<id>.tbl.z`, plus `<id>.reading.tbl.z`
//! for right-to-left catalogs) into a built web site directory so `apps/solidcraft-web` can fetch
//! a non-English language only when selected instead of embedding all tables in the wasm.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use serde_json::{Map, Value};
use solidcraft_ui_text::{bidi, numbered};

/// Build and write every non-English locale's compressed numbered table (`<dir>/locales/<id>.tbl.z`),
/// plus `<id>.reading.tbl.z` for right-to-left catalogs (`ar`, `fa`, `he`), matching
/// `crates/ui-egui/build.rs`.
pub fn stage(root: &Path, site: &Path) -> Result<usize, String> {
    let dir = root.join("assets/locales");
    let shared = root.join("crates/ui-text/locales");
    let mut catalogs: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    for src in [&dir, &shared] {
        for entry in std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else { continue };
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let map = match serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))? {
                Value::Object(map) => map,
                _ => return Err(format!("{}: a catalog must be a JSON object", path.display())),
            };
            if src == &shared && !catalogs.contains_key(id) {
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
    let pending = dir.join("pending");
    let mut files: Vec<_> = std::fs::read_dir(&pending)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|ext| ext == "json")).collect())
        .unwrap_or_default();
    files.sort();
    for file in files {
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
    if let Some(cyrillic) = catalogs.get("sr") {
        let latin = cyrillic.iter().map(|(id, text)| (id.clone(), Value::String(serbian_latin(text.as_str().unwrap_or_default())))).collect();
        catalogs.entry("sr-Latn".to_string()).or_insert(latin);
    }

    let english = catalogs.get("en").ok_or("web-locales: no English catalog")?;
    let ids: BTreeSet<&str> = english.keys().map(String::as_str).collect();
    let ids: Vec<&str> = ids.into_iter().collect();

    let out = site.join("locales");
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut written = 0usize;
    for (locale, catalog) in &catalogs {
        if locale == "en" {
            continue;
        }
        let right_to_left = catalog.values().filter_map(Value::as_str).any(bidi::has_rtl);
        let mut texts = BTreeMap::new();
        for (id, text) in catalog {
            let Some(text) = text.as_str().filter(|_| english.contains_key(id)) else { continue };
            texts.insert(id.as_str(), if right_to_left { bidi::visual_template(text).into_owned() } else { text.to_string() });
        }
        let bytes =
            numbered::encode(&ids, |id| texts.get(id).map(String::as_str)).ok_or_else(|| format!("web-locales: {locale} does not fit a table"))?;
        write_zlib(&out.join(format!("{locale}.tbl.z")), &bytes)?;
        written += 1;
        if right_to_left {
            let reading = numbered::encode(&ids, |id| catalog.get(id).and_then(Value::as_str))
                .ok_or_else(|| format!("web-locales: {locale} reading table does not fit"))?;
            write_zlib(&out.join(format!("{locale}.reading.tbl.z")), &reading)?;
            written += 1;
        }
    }
    Ok(written)
}

fn write_zlib(path: &Path, raw: &[u8]) -> Result<(), String> {
    let mut packer = ZlibEncoder::new(Vec::new(), Compression::best());
    packer.write_all(raw).map_err(|e| format!("{}: {e}", path.display()))?;
    let packed = packer.finish().map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::write(path, packed).map_err(|e| format!("{}: {e}", path.display()))
}

/// Serbian Cyrillic to Serbian Latin (gajica), matching `crates/ui-egui/build.rs`.
fn serbian_latin(text: &str) -> String {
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
            let previous = i.checked_sub(1).map(|j| chars[j]);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_writes_all_non_english_tables_and_rtl_reading_tables() {
        let dir = std::env::temp_dir().join(format!("solidcraft-web-locales-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let count = stage(&crate::root(), &dir).unwrap();
        // 43 non-English tables (including fa, sk, sr-Latn) + ar/fa/he reading tables.
        assert!(count >= 45, "expected at least 45 staged locale files, got {count}");
        assert!(!dir.join("locales/en.tbl.z").exists(), "English stays embedded in wasm");
        for expected in [
            "fr.tbl.z",
            "ja.tbl.z",
            "sk.tbl.z",
            "sr-Latn.tbl.z",
            "ar.tbl.z",
            "ar.reading.tbl.z",
            "fa.tbl.z",
            "fa.reading.tbl.z",
            "he.tbl.z",
            "he.reading.tbl.z",
        ] {
            assert!(dir.join("locales").join(expected).is_file(), "missing {expected}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
