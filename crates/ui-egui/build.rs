//! Build information for Help › About: the git commit and the build date (UTC). The commit falls
//! back to "unknown" when git is missing (a source tarball), and is `ci` in the `ci` profile. Also
//! one test per UI scenario file (`tests/scenarios/*.json`), so adding a scenario needs no Rust
//! edit, and the built-in keyboard profiles (`keyboard-profiles/*.json`).
// A build script reports to cargo on stderr; nothing else reads it (see print_stderr in Cargo.toml).
#![allow(clippy::print_stderr)]

use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

/// Days since 1970-01-01 to a civil date (proleptic Gregorian).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

mod package_inputs;

/// Whether `out` (a build script's `OUT_DIR`, `<target>/[<triple>/]<profile>/build/<crate>-<hash>/out`)
/// is in the `ci` profile's directory: the tests and lints of `cargo xtask ci` and GitHub CI, never
/// shipped. Such a build stamps `ci` for the commit and does not rerun on a new commit, so a commit,
/// checkout or reset no longer rebuilds this crate and everything above it (#25666).
fn ci_profile(out: &std::path::Path) -> bool {
    out.ancestors().nth(3).and_then(std::path::Path::file_name).is_some_and(|name| name == "ci")
}

fn main() {
    if let Err(error) = package_inputs::prepare() {
        println!("cargo::warning=package inputs: {error}");
        std::process::exit(1);
    }
    let ci = std::env::var_os("OUT_DIR").is_some_and(|out| ci_profile(std::path::Path::new(&out)));
    let commit = if ci { "ci".into() } else { git(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".into()) };
    let dirty = !ci && git(&["status", "--porcelain", "--untracked-files=no"]).is_some();
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (y, m, d) = civil(secs.div_euclid(86_400));
    println!("cargo:rustc-env=SOLIDCRAFT_COMMIT={commit}{}", if dirty { "+" } else { "" });
    println!("cargo:rustc-env=SOLIDCRAFT_BUILD_DATE={y:04}-{m:02}-{d:02}");
    // A new commit in this checkout (or worktree) restamps the build, except in the `ci` profile.
    if let Some(dir) = (!ci).then(|| git(&["rev-parse", "--git-dir"])).flatten() {
        println!("cargo:rerun-if-changed={dir}/logs/HEAD");
    }
    println!("cargo:rerun-if-changed=build.rs");
    scenario_tests();
    if let Err(e) = merged_locales() {
        eprintln!("locales: {e}");
        std::process::exit(1);
    }
    if let Err(e) = keyboard_profiles() {
        eprintln!("keyboard profiles: {e}");
        std::process::exit(1);
    }
}

/// `$OUT_DIR/keyboard_profiles.rs`: `BUILTIN`, `(id, JSON text)` for each file in
/// `keyboard-profiles/`, sorted by id, so adding a profile needs no Rust edit (#15302). Each file
/// says where its keys come from on a `"provenance"` line, kept beside its generated entry.
fn keyboard_profiles() -> Result<(), String> {
    let dir = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?).join("keyboard-profiles");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let mut out = String::from("/// The keyboard profiles shipped with SolidCraft.\npub const BUILTIN: &[(&str, &str)] = &[\n");
    for path in files {
        let id = path.file_stem().and_then(|s| s.to_str()).ok_or("profile file name is not UTF-8")?;
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let provenance = text
            .lines()
            .find(|line| line.trim_start().starts_with("\"provenance\":"))
            .ok_or_else(|| format!("{}: missing provenance", path.display()))?;
        out += &format!("    ({id:?}, include_str!({:?})), // {}\n", path.display().to_string(), provenance.trim());
    }
    out += "];\n";
    let dest = std::path::Path::new(&std::env::var("OUT_DIR").map_err(|e| e.to_string())?).join("keyboard_profiles.rs");
    std::fs::write(dest, out).map_err(|e| e.to_string())
}

/// `$OUT_DIR/locales/<id>.json`, which the tests and the English catalog read, and the tables the
/// app embeds ([`numbered_tables`]): each catalog in `assets/locales` and the shared crates' catalogs
/// in `crates/ui-text/locales` (the words of the kit's Preferences window and pages), merged per
/// language, plus the messages of `assets/locales/pending/*.json` (`{"<locale>": {"<id>": "<text>"}}`,
/// one file per change, folded into the catalogs on main), so a pull request's new strings work
/// before they are folded. An id a catalog already has, or a locale without a catalog, fails the
/// build, as `cargo xtask lists` does.
fn merged_locales() -> Result<(), String> {
    use serde_json::{Map, Value};
    let dir = std::path::Path::new("../../assets/locales");
    let shared = std::path::Path::new("../ui-text/locales");
    let mut catalogs: std::collections::BTreeMap<String, Map<String, Value>> = std::collections::BTreeMap::new();
    for dir in [dir, shared] {
        println!("cargo:rerun-if-changed={}", dir.display());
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
            if dir == shared && !catalogs.contains_key(id) {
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
    println!("cargo:rerun-if-changed={}", pending.display());
    let mut files: Vec<_> = std::fs::read_dir(&pending)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "json")).collect())
        .unwrap_or_default();
    files.sort();
    for file in files {
        println!("cargo:rerun-if-changed={}", file.display());
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let map: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>> =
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
    let out = std::path::Path::new(&std::env::var("OUT_DIR").map_err(|e| e.to_string())?).join("locales");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    numbered_tables(&catalogs, &out)?;
    for (id, catalog) in catalogs {
        let text = serde_json::to_string(&catalog).map_err(|e| e.to_string())?;
        std::fs::write(out.join(format!("{id}.json")), text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Serbian Cyrillic to Serbian Latin (gajica), letter for letter. Anything else (Latin brand
/// names, units, `{placeholders}`) is kept. Љ, Њ and Џ become Lj, Nj and Dž, or LJ, NJ and DŽ
/// inside a word written in capitals.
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

/// `$OUT_DIR/scenario_tests.rs`: a `#[test]` per scenario file, named after it; a scenario with
/// a `{"pending": "why"}` step is `#[ignore]`d with that reason (it waits for a fix).
fn scenario_tests() {
    let dir = std::path::Path::new("tests/scenarios");
    println!("cargo:rerun-if-changed=tests/scenarios");
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "json")).collect())
        .unwrap_or_default();
    files.sort();
    let mut out = String::new();
    for f in files {
        let Some(stem) = f.file_stem().and_then(|s| s.to_str()) else { continue };
        let mut name: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
        if !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
            name.insert_str(0, "s_");
        }
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        let pending = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.as_array().and_then(|a| a.iter().find_map(|s| s.get("pending").map(|p| p.as_str().unwrap_or("pending").to_string()))));
        if let Some(why) = pending {
            out += &format!("#[test]\n#[ignore = {why:?}]\nfn {name}() {{\n    run({stem:?});\n}}\n\n");
        } else {
            out += &format!("#[test]\nfn {name}() {{\n    run({stem:?});\n}}\n\n");
        }
    }
    let path = std::path::Path::new(&std::env::var("OUT_DIR").unwrap_or_else(|_| ".".into())).join("scenario_tests.rs");
    let _ = std::fs::write(path, out);
}

/// `$OUT_DIR/locales/<id>.tbl.z`: each catalog as a table of its texts in the order of the English
/// catalog's sorted ids (`solidcraft_ui_text::numbered`), for messages named by their place
/// (`msg!`) and for the catalogs that are embedded without their JSON. A text is stored as it is
/// shown: a right-to-left catalog's in display order, as `Catalog::shown` gives them.
fn numbered_tables(
    catalogs: &std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
    out: &std::path::Path,
) -> Result<(), String> {
    use solidcraft_ui_text::{bidi, numbered};
    let english = catalogs.get("en").ok_or("no English catalog")?;
    // In the order of their bytes, as `msg!` counts them.
    let ids: std::collections::BTreeSet<&str> = english.keys().map(String::as_str).collect();
    let ids: Vec<&str> = ids.into_iter().collect();
    for (locale, catalog) in catalogs {
        let right_to_left = catalog.values().filter_map(|text| text.as_str()).any(bidi::has_rtl);
        let mut texts = std::collections::BTreeMap::new();
        for (id, text) in catalog {
            let Some(text) = text.as_str().filter(|_| english.contains_key(id)) else { continue };
            texts.insert(id.as_str(), if right_to_left { bidi::visual_template(text).into_owned() } else { text.to_string() });
        }
        let bytes =
            numbered::encode(&ids, |id| texts.get(id).map(String::as_str)).ok_or_else(|| format!("{locale}: the catalog does not fit a table"))?;
        // Deflated: a run reads one or two of the catalogs, and packed they take a fraction of
        // the program's size.
        let mut packer = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        std::io::Write::write_all(&mut packer, &bytes).map_err(|e| e.to_string())?;
        std::fs::write(out.join(format!("{locale}.tbl.z")), packer.finish().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    Ok(())
}
