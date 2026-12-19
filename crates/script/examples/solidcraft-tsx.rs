//! Code headless TSX adapter. Only the caller chooses the files and the CLI.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

#[cfg(any(all(target_os = "windows", target_arch = "x86"), target_os = "freebsd"))]
fn main() -> Result<(), String> {
    Err("QuickJS unavailable on this target".into())
}

#[cfg(not(any(all(target_os = "windows", target_arch = "x86"), target_os = "freebsd")))]
fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(any(all(target_os = "windows", target_arch = "x86"), target_os = "freebsd")))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    use craft_script::ts::history;
    use serde_json::{Value, json};
    use std::{
        env, fs,
        io::{Read, Write},
        path::PathBuf,
        process::{Command, Stdio},
        thread,
    };
    let mut args = env::args().skip(1);
    let file =
        args.next().ok_or("usage: solidcraft-tsx plate.tsx|- [--history] [--param name=number] [--asset name=trusted.sc] [--out design.sc]")?;
    let mut out = None;
    let mut static_history = false;
    let mut assets = std::collections::BTreeMap::new();
    let mut values = json!({});
    // The existing desktop driver supplies no optional arguments. A host can
    // explicitly grant one design to all builds in this process for its lifetime.
    let grant = env::var_os("SOLIDCRAFT_TSX_ASSET").map(|value| value.into_string().map_err(|_| "invalid SOLIDCRAFT_TSX_ASSET")).transpose()?;
    if let Some(binding) = &grant
        && !binding.split_once('=').is_some_and(|(_, file)| std::path::Path::new(file).is_absolute())
    {
        return Err("SOLIDCRAFT_TSX_ASSET needs name=absolute-path.sc".into());
    }
    let mut args = args.chain(grant.into_iter().flat_map(|binding| ["--asset".to_string(), binding]));
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--history" => static_history = true,
            "--asset" => {
                let binding = args.next().ok_or("expected name=trusted.sc")?;
                let (key, value) = binding.split_once('=').ok_or("expected name=trusted.sc")?;
                let path = std::path::absolute(value)?;
                if !path.is_file()
                    || !path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ["sc", "scprt", "scasm"].iter().any(|s| ext.eq_ignore_ascii_case(s)))
                {
                    return Err("assets must be existing native .sc, .scprt or .scasm designs".into());
                }
                if assets.insert(key.to_owned(), path.to_str().ok_or("invalid asset path")?.to_owned()).is_some() {
                    return Err(format!("duplicate asset {key}").into());
                }
            }
            "--out" if out.is_none() => out = Some(PathBuf::from(args.next().ok_or("missing .sc output")?)),
            "--param" => {
                let s = args.next().ok_or("expected name=number")?;
                let (k, v) = s.split_once('=').ok_or("expected name=number")?;
                if values.get(k).is_some() {
                    return Err(format!("duplicate override {k}").into());
                }
                values[k] = json!(v.parse::<f64>()?);
            }
            _ => return Err(format!("unexpected option {arg}").into()),
        }
    }
    let mut src = String::new();
    if let Some(ref dest) = out
        && dest.exists()
    {
        let target = dest.canonicalize()?;
        for asset in assets.values() {
            if fs::canonicalize(asset)? == target {
                return Err("output cannot replace an asset".into());
            }
        }
    }
    let reader: Box<dyn Read> = if file == "-" { Box::new(std::io::stdin()) } else { Box::new(fs::File::open(&file)?) };
    reader.take(history::MAX_BYTES as u64 + 1).read_to_string(&mut src)?;
    let mut recipe = thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(move || recipe(src, static_history, &values, &assets))?
        .join()
        .map_err(|_| "TSX worker failed")?
        .map_err(|e| format!("{file}: {e}"))?;
    if let Some(path) = out {
        if path.extension().is_none_or(|ext| ext != "sc") {
            return Err("output must be a .sc file".into());
        }
        let cli = env::var_os("SOLIDCRAFT_CLI").unwrap_or_else(|| "solidcraft-cli".into());
        // Keep the final basename (the native document name) but never ask
        // SolidCraft to save over a previous design or reuse its cache.
        let dir = path.with_file_name(format!(".solidcraft-tsx-{}", std::process::id()));
        let linked = recipe["commands"].as_array().is_some_and(|steps| {
            steps.iter().any(|step| {
                step["command"] == "component.insert_design"
                    || (step["command"] == "code.apply" && step["params"]["assets"].as_object().is_some_and(|m| !m.is_empty()))
            })
        });
        // Linked designs use paths relative to the folder of the saved design.
        let temp = if linked {
            // Save as e.g. bench.sc.sc, so its root display name is bench.sc.
            // Never reuse or overwrite an existing sibling.
            let sibling = path.with_extension("sc.sc");
            fs::File::create_new(&sibling)?;
            sibling
        } else {
            fs::create_dir(&dir)?;
            dir.join(path.file_name().ok_or("missing filename")?)
        };
        struct Temporary(PathBuf, bool);
        impl Drop for Temporary {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
                if self.1
                    && let Some(parent) = self.0.parent()
                {
                    let _ = fs::remove_dir(parent);
                }
            }
        }
        let _cleanup = Temporary(temp.clone(), !linked);
        let script = serde_json::to_vec(&json!({"commands":recipe["commands"]}))?;
        let mut child = Command::new(&cli)
            .args(["run", "-", "--quiet", "--param-check", "strict", "--save"])
            .arg(&temp)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let sent = child.stdin.take().ok_or("missing command pipe")?.write_all(&script);
        let status = child.wait()?;
        if !status.success() {
            return Err("native build failed".into());
        }
        sent?;
        check_cache(fs::File::open(&temp)?)?;
        let result = Command::new(cli).arg("eval").arg(&temp).output()?;
        if !result.status.success() {
            return Err(String::from_utf8_lossy(&result.stderr).into_owned().into());
        }
        let measured: Value = serde_json::from_slice(&result.stdout)?;
        if !measured["timeline"].as_array().is_some_and(|rows| rows.iter().all(|r| r["error"].is_null()))
            || !measured["bodies"].as_array().is_some_and(|b| !b.is_empty() && b.iter().all(|v| v["volume_mm3"].as_f64().is_some_and(|n| n > 0.0)))
        {
            return Err("saved design failed to rebuild to measurable bodies".into());
        }
        fs::rename(&temp, &path)?;
        recipe["out"] = json!(path);
        recipe["bodies"] = measured["bodies"].clone();
        recipe["timeline"] = measured["timeline"].clone();
    }
    serde_json::to_writer_pretty(std::io::stdout().lock(), &recipe)?;
    Ok(())
}

// A History document is a single data command. Only host-provided CLI bindings
// may carry paths. The engine checks the named parts, their digests and the
// resulting feature graph on a fresh session before saving anything.
#[cfg(not(any(all(target_os = "windows", target_arch = "x86"), target_os = "freebsd")))]
fn recipe(
    source: String,
    history: bool,
    overrides: &serde_json::Value,
    assets: &std::collections::BTreeMap<String, String>,
) -> Result<serde_json::Value, String> {
    use craft_script::{
        Run,
        ts::{history, tsx},
    };
    let mut lines = source.lines();
    let canonical = lines.next() == Some("/** @jsxImportSource solidcraft */")
        && lines.next() == Some("export default (")
        && lines.next().is_some_and(|line| line.starts_with("  <history "));
    if !history && !canonical {
        return tsx::compile_with_assets(&source, overrides, assets, &Run::new());
    }
    if !overrides.as_object().is_some_and(|m| m.is_empty()) {
        return Err("Edit the History parameter expression in source instead of passing --param".into());
    }
    for (key, value) in assets {
        let file = std::path::Path::new(value);
        if !file.is_absolute()
            || file.file_name().and_then(|x| x.to_str()) != Some(key.as_str())
            || !file.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("sc") || x.eq_ignore_ascii_case("scprt"))
        {
            return Err(format!("Bind {key} to a native .sc or .scprt part of the same name"));
        }
    }
    let doc = history::parse(&source)?;
    if let Some(links) = doc.document["links"].as_object() {
        for link in links.values() {
            let key = link["path"].as_str().ok_or("History link lacks a file name")?;
            if !assets.contains_key(key) {
                return Err(format!("Missing --asset binding for {key}"));
            }
        }
    }
    Ok(serde_json::json!({"commands":[{"command":"code.apply","params":{"source":source,"assets":assets}}]}))
}

/// A successful eval alone also accepts plain JSON or a design with a stale cache.
/// Check the native cache's SHA-256 bindings before publishing the candidate.
#[cfg(any(test, not(any(all(target_os = "windows", target_arch = "x86"), target_os = "freebsd"))))]
fn check_cache(reader: impl std::io::Read + std::io::Seek) -> Result<(), Box<dyn std::error::Error>> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut archive = zip::ZipArchive::new(reader).map_err(|_| "expected a native .sc archive from solidcraft-cli run --save")?;
    let mut metadata = Vec::new();
    archive.by_name("cache/model.json").map_err(|_| "missing cache/model.json")?.take((32 << 20) + 1).read_to_end(&mut metadata)?;
    if metadata.len() > 32 << 20 {
        return Err("model cache metadata exceeds 32 MiB".into());
    }
    let cache: serde_json::Value = serde_json::from_slice(&metadata)?;
    if !cache["model"]["model_bodies"].as_array().is_some_and(|b| !b.is_empty()) {
        return Err("saved design has no cached model bodies".into());
    }
    for (entry, key) in [("document.json", "document"), ("cache/bodies.bin", "payload")] {
        let mut input = archive.by_name(entry).map_err(|_| format!("missing {entry}"))?;
        let mut hash = Sha256::new();
        let bytes = std::io::copy(&mut input, &mut hash)?;
        if bytes == 0 || cache[key] != format!("{:x}", hash.finalize()) {
            return Err(format!("empty or mismatched {entry} in native design").into());
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    #[cfg(not(any(all(target_os = "windows", target_arch = "x86"), target_os = "freebsd")))]
    #[test]
    fn history_is_static_and_only_binds_explicit_native_parts() {
        use super::recipe;
        use std::collections::BTreeMap;
        let doc = json!({"format":"solidcraft/96","units":"mm","params":[],"features":[],"links":{"1":{"path":"Part.scprt"}}});
        let text = craft_script::ts::history::emit(&doc).unwrap();
        let empty = BTreeMap::new();
        let path = std::path::absolute("Part.scprt").unwrap().to_string_lossy().into_owned();
        let grant = BTreeMap::from([("Part.scprt".into(), path.clone())]);
        let build = |s, assets: &BTreeMap<String, String>| recipe(s, false, &json!({}), assets);
        let got = build(text.clone(), &grant).unwrap();
        assert_eq!(got["commands"], json!([{"command":"code.apply","params":{"source":text,"assets":{"Part.scprt":path}}}]));
        assert!(build(text.clone(), &empty).unwrap_err().contains("Missing --asset"));
        assert!(build(text.replace("Part.scprt", "../Part.scprt"), &grant).is_err());
        assert!(build(text.replace("<history ", "<history extra={alert(1)} "), &grant).is_err());
        assert!(recipe(text.clone(), true, &json!({"v":1}), &grant).is_err());
        assert!(recipe(text.clone(), true, &json!({}), &BTreeMap::from([("Part.scprt".into(), "Part.scprt".into())])).is_err());
        assert!(
            recipe(
                text.replace("Part.scprt", "Part.scasm"),
                true,
                &json!({}),
                &BTreeMap::from([("Part.scasm".into(), path.replace("scprt", "scasm"))])
            )
            .is_err()
        );
    }

    use super::check_cache;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::io::{Cursor, Write};
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn archive(document: &[u8], bodies: Option<&[u8]>, with_model: bool) -> Cursor<Vec<u8>> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let mut add = |name: &str, data: &[u8]| {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        };
        add("document.json", document);
        if with_model {
            let cache = json!({
                "document": format!("{:x}", Sha256::digest(b"{}")),
                "payload": format!("{:x}", Sha256::digest(b"body")),
                "model": {"model_bodies":[{}]}
            });
            add("cache/model.json", cache.to_string().as_bytes());
        }
        if let Some(data) = bodies {
            add("cache/bodies.bin", data);
        }
        zip.finish().unwrap()
    }

    #[test]
    fn plain_json_and_partial_caches_cannot_replace_the_design() {
        assert!(check_cache(Cursor::new(b"{}")).is_err());
        assert!(check_cache(archive(b"{}", None, true)).is_err());
        assert!(check_cache(archive(b"{}", Some(b"body"), false)).is_err());
        assert!(check_cache(archive(b"{}", Some(b""), true)).is_err());
    }

    #[test]
    fn both_document_and_body_hashes_must_match() {
        assert!(check_cache(archive(b"{}", Some(b"body"), true)).is_ok());
        assert!(check_cache(archive(b"{ }", Some(b"body"), true)).is_err());
        assert!(check_cache(archive(b"{}", Some(b"stale"), true)).is_err());
    }
}
