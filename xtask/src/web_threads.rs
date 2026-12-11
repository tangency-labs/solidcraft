//! `cargo xtask web-threads [--site DIR] [--threads DIR]`: put the build with threads into the
//! web site, and have the page start it where it can.
//!
//! The site (`dist/web`, Trunk's release build) runs on one thread. The build with threads
//! (`dist/web-threads`, the same app built with wasm atomics: `packaging/web/build.sh`) can only
//! start where the page is cross-origin isolated, which a page is only when its server (or the
//! app's service worker, `sw.js`) says so. Its script, wasm and snippets go to `threads/` in the
//! site, and Trunk's loader in `index.html` (with its preload links) is replaced by one that starts
//! `threads/` where `crossOriginIsolated` and `SharedArrayBuffer` allow it, and the build without
//! threads otherwise or when that start fails. `sw.js` and `build.json` are then written again
//! (`cargo xtask web-offline`), with `threads/` among the files the service worker keeps.

use std::path::{Path, PathBuf};

/// Where the build with threads goes in the site.
const DIR: &str = "threads";

pub fn run(root: &Path, args: &[&str]) -> Result<(), String> {
    let mut site = root.join("dist/web");
    let mut threads = root.join("dist/web-threads");
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match *arg {
            "--site" => site = PathBuf::from(it.next().ok_or("web-threads: --site needs a directory")?),
            "--threads" => threads = PathBuf::from(it.next().ok_or("web-threads: --threads needs a directory")?),
            other => return Err(format!("web-threads: unknown argument {other}")),
        }
    }
    let index = std::fs::read_to_string(site.join("index.html")).map_err(|e| format!("{}: {e}", site.join("index.html").display()))?;
    let single = Build::of_page(&index).ok_or("web-threads: the site's index.html has no Trunk loader for solidcraft-web")?;
    let threaded_index = std::fs::read_to_string(threads.join("index.html")).map_err(|e| format!("{}: {e}", threads.join("index.html").display()))?;
    let threaded = Build::of_page(&threaded_index).ok_or("web-threads: the build with threads' index.html has no Trunk loader")?;
    let wasm = std::fs::read(threads.join(&threaded.wasm)).map_err(|e| format!("{}: {e}", threads.join(&threaded.wasm).display()))?;
    if !imports_shared_memory(&wasm) {
        return Err(format!(
            "web-threads: {} does not import a shared memory, so its workers could not share the page's: build it with packaging/web/build.sh's flags",
            threaded.wasm
        ));
    }
    let out = site.join(DIR);
    if out.exists() {
        std::fs::remove_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    for file in [&threaded.js, &threaded.wasm] {
        std::fs::copy(threads.join(file), out.join(file)).map_err(|e| format!("{}: {e}", threads.join(file).display()))?;
    }
    if threads.join("snippets").is_dir() {
        copy_dir(&threads.join("snippets"), &out.join("snippets"))?;
    }
    let page = loader_page(&index, &single, &threaded)?;
    std::fs::write(site.join("index.html"), page).map_err(|e| format!("{}: {e}", site.join("index.html").display()))?;
    let (version, n) = crate::web_offline::generate(root, &site)?;
    println!("web-threads: {} and {} in {}/; sw.js keeps {n} files (version {version})", threaded.js, threaded.wasm, DIR);
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for e in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let e = e.map_err(|e| format!("{}: {e}", from.display()))?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
        }
    }
    Ok(())
}

/// One build's files as Trunk's loader names them, and the integrity its preload links give them.
#[derive(Debug, PartialEq)]
struct Build {
    js: String,
    wasm: String,
    js_integrity: Option<String>,
    wasm_integrity: Option<String>,
}

impl Build {
    /// The script and wasm Trunk's loader in `page` starts (`import init, * as bindings from
    /// './solidcraft-web-<hash>.js'` and `module_or_path: './solidcraft-web-<hash>_bg.wasm'`).
    fn of_page(page: &str) -> Option<Self> {
        let js = between(page, "import init, * as bindings from './", "'")?.to_owned();
        let wasm = between(page, "init({ module_or_path: './", "'")?.to_owned();
        let ok = |name: &str, suffix: &str| name.starts_with("solidcraft-web") && name.ends_with(suffix) && !name.contains('/');
        if !ok(&js, ".js") || !ok(&wasm, "_bg.wasm") {
            return None;
        }
        let integrity = |file: &str| link_with(page, file).and_then(|link| between(link, "integrity=\"", "\"").map(str::to_owned));
        Some(Self { js_integrity: integrity(&js), wasm_integrity: integrity(&wasm), js, wasm })
    }
}

/// Whether the wasm module `bytes` imports a shared memory (its import section, id 2, has a memory
/// import whose limits have the shared flag), as a build with threads must.
fn imports_shared_memory(bytes: &[u8]) -> bool {
    fn leb(bytes: &[u8], at: &mut usize) -> Option<u64> {
        let (mut value, mut shift) = (0u64, 0);
        loop {
            let byte = *bytes.get(*at)?;
            *at += 1;
            value |= u64::from(byte & 0x7f).checked_shl(shift)?;
            if byte & 0x80 == 0 {
                return Some(value);
            }
            shift += 7;
        }
    }
    fn name(bytes: &[u8], at: &mut usize) -> Option<()> {
        let len = usize::try_from(leb(bytes, at)?).ok()?;
        *at = at.checked_add(len)?;
        Some(())
    }
    let scan = || -> Option<bool> {
        let mut at = 8;
        while at < bytes.len() {
            let id = *bytes.get(at)?;
            at += 1;
            let len = usize::try_from(leb(bytes, &mut at)?).ok()?;
            let end = at.checked_add(len)?;
            if id == 2 {
                for _ in 0..leb(bytes, &mut at)? {
                    name(bytes, &mut at)?;
                    name(bytes, &mut at)?;
                    let kind = *bytes.get(at)?;
                    at += 1;
                    match kind {
                        0 => {
                            leb(bytes, &mut at)?;
                        }
                        1 => {
                            at += 1;
                            let flags = leb(bytes, &mut at)?;
                            leb(bytes, &mut at)?;
                            if flags & 1 != 0 {
                                leb(bytes, &mut at)?;
                            }
                        }
                        2 => {
                            let flags = leb(bytes, &mut at)?;
                            if flags & 2 != 0 {
                                return Some(true);
                            }
                            leb(bytes, &mut at)?;
                            if flags & 1 != 0 {
                                leb(bytes, &mut at)?;
                            }
                        }
                        3 => at += 2,
                        4 => {
                            at += 1;
                            leb(bytes, &mut at)?;
                        }
                        _ => return Some(false),
                    }
                }
                return Some(false);
            }
            at = end;
        }
        Some(false)
    };
    bytes.starts_with(b"\0asm") && scan().unwrap_or(false)
}

/// The text between the first `start` in `s` and the next `end` after it.
fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let from = s.find(start)? + start.len();
    let len = s.get(from..)?.find(end)?;
    s.get(from..from + len)
}

/// The `<link ...>` tag in `page` whose href is `./<file>`.
fn link_with<'a>(page: &'a str, file: &str) -> Option<&'a str> {
    let at = page.find(&format!("href=\"./{file}\""))?;
    let open = page.get(..at)?.rfind("<link")?;
    let close = at + page.get(at..)?.find('>')? + 1;
    page.get(open..close)
}

/// A JavaScript string literal of `s` (the names are file names and base64 digests).
fn js_str(s: &str) -> String {
    serde_json::Value::from(s).to_string()
}

/// `index` with Trunk's loader and its two preload links replaced by the loader that picks a build.
fn loader_page(index: &str, single: &Build, threaded: &Build) -> Result<String, String> {
    let script_start = index.find("<script type=\"module\">\nimport init, * as bindings").ok_or("web-threads: no Trunk loader script")?;
    let script_len = index.get(script_start..).and_then(|s| s.find("</script>")).ok_or("web-threads: the Trunk loader script never ends")?;
    let script_end = script_start + script_len + "</script>".len();
    let build = |b: &Build, dir: &str| {
        let opt = |v: &Option<String>| v.as_deref().map_or("null".to_owned(), js_str);
        format!(
            "{{ js: {}, wasm: {}, jsIntegrity: {}, wasmIntegrity: {} }}",
            js_str(&format!("./{dir}{}", b.js)),
            js_str(&format!("./{dir}{}", b.wasm)),
            opt(&b.js_integrity),
            opt(&b.wasm_integrity)
        )
    };
    let loader = format!(
        r#"<script type="module">
// Which build starts (`cargo xtask web-threads`): the one with threads (threads/) where the page is
// cross-origin isolated (sw.js or the server says so) and the browser shares memory, else the one
// without; when the one with threads fails to start, the one without. `?threads=0` asks for the
// one without.
const single = {single}, threaded = {threaded};
const link = (attributes) => {{
  const element = document.createElement("link");
  for (const [name, value] of Object.entries(attributes)) if (value) element.setAttribute(name, value);
  document.head.append(element);
  return element;
}};
async function start(build) {{
  const links = [
    link({{ rel: "modulepreload", href: build.js, crossorigin: "anonymous", integrity: build.jsIntegrity }}),
    link({{ rel: "preload", href: build.wasm, crossorigin: "anonymous", integrity: build.wasmIntegrity, as: "fetch", type: "application/wasm" }}),
  ];
  try {{
    const bindings = await import(build.js);
    const wasm = await bindings.default({{ module_or_path: build.wasm }});
    window.wasmBindings = bindings;
    dispatchEvent(new CustomEvent("TrunkApplicationStarted", {{ detail: {{ wasm }} }}));
  }} catch (error) {{
    for (const element of links) element.remove();
    throw error;
  }}
}}
const withThreads = self.crossOriginIsolated === true && typeof SharedArrayBuffer === "function" && !/[?&]threads=0(?:&|$)/.test(location.search);
if (withThreads) {{
  try {{
    await start(threaded);
  }} catch (error) {{
    console.warn("SolidCraft: the build with threads did not start, starting the one without", error);
    await start(single);
  }}
}} else {{
  await start(single);
}}
</script>"#,
        single = build(single, ""),
        threaded = build(threaded, &format!("{DIR}/")),
    );
    let mut page = String::with_capacity(index.len() + loader.len());
    page.push_str(index.get(..script_start).unwrap_or_default());
    page.push_str(&loader);
    page.push_str(index.get(script_end..).unwrap_or_default());
    for file in [&single.js, &single.wasm] {
        if let Some(tag) = link_with(&page, file).map(str::to_owned) {
            page = page.replacen(&tag, "", 1);
        }
    }
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRUNK: &str = "<head>\n<script type=\"module\">\nimport init, * as bindings from './solidcraft-web-1a.js';\nconst wasm = await init({ module_or_path: './solidcraft-web-1a_bg.wasm' });\n\n\nwindow.wasmBindings = bindings;\n</script>\n<link rel=\"modulepreload\" href=\"./solidcraft-web-1a.js\" crossorigin=\"anonymous\" integrity=\"sha384-J\"><link rel=\"preload\" href=\"./solidcraft-web-1a_bg.wasm\" crossorigin=\"anonymous\" integrity=\"sha384-W\" as=\"fetch\" type=\"application/wasm\"></head>";

    #[test]
    fn a_build_with_threads_imports_a_shared_memory() {
        // (module (import "env" "memory" (memory 1 2 shared))), and the same not shared
        let module = |flags: u8| {
            let mut m = b"\0asm\x01\0\0\0".to_vec();
            m.extend([2, 16, 1, 3, b'e', b'n', b'v', 6, b'm', b'e', b'm', b'o', b'r', b'y', 2, flags, 1, 2]);
            m
        };
        assert!(imports_shared_memory(&module(3)));
        assert!(!imports_shared_memory(&module(1)));
        assert!(!imports_shared_memory(b"\0asm\x01\0\0\0"));
        assert!(!imports_shared_memory(b"not wasm"));
    }

    #[test]
    fn reads_trunks_loader() {
        let b = Build::of_page(TRUNK).unwrap();
        assert_eq!(b.js, "solidcraft-web-1a.js");
        assert_eq!(b.wasm, "solidcraft-web-1a_bg.wasm");
        assert_eq!(b.js_integrity.as_deref(), Some("sha384-J"));
        assert_eq!(b.wasm_integrity.as_deref(), Some("sha384-W"));
        assert!(Build::of_page("<head></head>").is_none());
    }

    #[test]
    fn the_page_picks_a_build_and_preloads_only_that_one() {
        let single = Build::of_page(TRUNK).unwrap();
        let threaded =
            Build { js: "solidcraft-web-2b.js".into(), wasm: "solidcraft-web-2b_bg.wasm".into(), js_integrity: None, wasm_integrity: None };
        let page = loader_page(TRUNK, &single, &threaded).unwrap();
        assert!(!page.contains("<link rel=\"modulepreload\""), "no build is preloaded before the page picks one: {page}");
        assert!(!page.contains("import init, * as bindings"));
        assert!(page.contains("\"./threads/solidcraft-web-2b.js\""));
        assert!(page.contains("\"./solidcraft-web-1a_bg.wasm\"") && page.contains("\"sha384-W\""));
        assert!(page.contains("crossOriginIsolated") && page.ends_with("</script>\n</head>"));
    }
}
