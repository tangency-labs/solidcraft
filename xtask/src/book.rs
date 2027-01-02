//! `cargo xtask book`: generate the book's command reference and screenshots, then build it.
//!
//! The command reference (`docs/book/src/reference/commands.md`) comes from
//! `solidcraft-cli commands`, so it can't drift from the registry. The pictures in
//! `docs/book/src/generated/` are GPU renders by `solidcraft-cli snapshot` of `examples/bracket.json`
//! and `docs/book/scripts/*.json`, plus copies of the app screenshots in [`SCREENSHOTS`]. Both are
//! gitignored and attributed in ATTRIBUTION.md. The book itself is built by `mdbook` (a separate
//! tool, not a dependency) into `target/book`.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use crate::cargo;

/// Toolbar tabs in toolbar order; commands not on the toolbar come last, grouped by id prefix.
const TABS: &[&str] = &["SOLID", "SKETCH", "SURFACE", "SHEET METAL", "WELDMENTS", "PLASTIC"];
const SNAPSHOT_SIZE: (&str, &str) = ("960", "600");
/// App screenshots the book shows, copied from `docs/screenshots/` into `src/generated/`.
const SCREENSHOTS: &[&str] = &[
    "sample-plate.png",
    "timeline-2d-assembly.png",
    "timeline-2d-corridor-selection.png",
    "timeline-2d-corridor-smart-inset.png",
    "timeline-2d-dock-closeup.png",
    "timeline-2d-group.png",
    "timeline-2d-overview.png",
    "timeline-2d-resize-1row.png",
    "timeline-2d-settings.png",
    "timeline-2d-view-assembly-full.png",
    "timeline-2d-view-modeling-full.png",
];

/// Builds the SolidCraft mdBook documentation and verifies or captures UI screenshots.
pub fn run(root: &Path, build: bool) -> Result<(), String> {
    let book = root.join("docs/book");
    std::fs::copy(root.join("assets/branding/web/source/og.png"), book.join("src/og.png")).map_err(|e| format!("book preview card: {e}"))?;
    // `ci` profile skips release thin-LTO while keeping opt-level 1/2: much faster to build for a
    // documentation-only tool that is not shipped.
    let mut c = cargo();
    c.args(["build", "-q", "--profile", "ci", "-p", "solidcraft-cli"]);
    crate::run(c, "cargo build --profile ci -p solidcraft-cli")?;
    let cli_bin = cli_binary(root);

    let out = std::process::Command::new(&cli_bin).arg("commands").output().map_err(|e| format!("solidcraft-cli: {e}"))?;
    if !out.status.success() {
        return Err(format!("solidcraft-cli commands failed:\n{}", String::from_utf8_lossy(&out.stderr)));
    }
    let cmds: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("commands JSON: {e}"))?;
    let cmds = cmds.as_array().ok_or("commands JSON must be an array")?;
    let guides = load_guides(&book.join("command-guides"), cmds)?;
    let md = reference(cmds, &guides);
    write(&book.join("src/reference/commands.md"), &md)?;

    let gen_dir = book.join("src/generated");
    std::fs::create_dir_all(&gen_dir).map_err(|e| format!("{}: {e}", gen_dir.display()))?;
    let scripts = snapshot_scripts(root)?;
    // Render independent book snapshots in parallel (bounded to 4 to keep lavapipe RAM modest).
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(4).min(scripts.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<(usize, Result<std::path::PathBuf, String>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut local = Vec::new();
                    while let Some(idx) = {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        (i < scripts.len()).then_some(i)
                    } {
                        let s = &scripts[idx];
                        let stem = s.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                        let png = gen_dir.join(format!("{stem}.png"));
                        let mut c = std::process::Command::new(&cli_bin);
                        c.arg("snapshot").arg(s).arg("--out").arg(&png).args(["--width", SNAPSHOT_SIZE.0, "--height", SNAPSHOT_SIZE.1]);
                        let res = match c.output() {
                            Ok(o) if o.status.success() => Ok(png),
                            Ok(o) => Err(format!("snapshot of {} failed:\n{}", s.display(), String::from_utf8_lossy(&o.stderr))),
                            Err(e) => Err(format!("solidcraft-cli snapshot: {e}")),
                        };
                        local.push((idx, res));
                    }
                    local
                })
            })
            .collect();
        let mut all = Vec::with_capacity(scripts.len());
        for h in handles {
            all.extend(h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)));
        }
        all
    });
    let mut ordered = results;
    ordered.sort_by_key(|(idx, _)| *idx);
    for (_, res) in ordered {
        let png = res?;
        println!("book: {}", png.strip_prefix(root).unwrap_or(&png).display());
    }
    for shot in SCREENSHOTS {
        std::fs::copy(root.join("docs/screenshots").join(shot), gen_dir.join(shot)).map_err(|e| format!("{shot}: {e}"))?;
    }

    if build {
        let mut c = std::process::Command::new("mdbook");
        c.arg("build").arg(&book);
        crate::run(c, "mdbook build docs/book").map_err(|e| format!("{e}\n(install mdbook with `cargo install mdbook`)"))?;
        println!("book: built into target/book");
    }
    Ok(())
}

/// Path to the `solidcraft-cli` binary built with `--profile ci`.
fn cli_binary(root: &Path) -> std::path::PathBuf {
    let target = match std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
        Some(dir) => {
            let p = std::path::PathBuf::from(dir);
            if p.is_absolute() { p } else { root.join(p) }
        }
        None => root.join("target"),
    };
    let exe = if cfg!(windows) { "solidcraft-cli.exe" } else { "solidcraft-cli" };
    target.join("ci").join(exe)
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The scripts `run` snapshots, each into `src/generated/<script name>.png`.
fn snapshot_scripts(root: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    let mut scripts = vec![root.join("examples/bracket.json")];
    scripts.extend(json_files(&root.join("docs/book/scripts"))?);
    Ok(scripts)
}

fn json_files(dir: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut v: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    v.sort();
    Ok(v)
}

/// The command reference page: one section per toolbar tab and panel, in registry order.
fn reference(cmds: &[Value], guides: &BTreeMap<String, String>) -> String {
    let mut md = format!(
        "# Command reference\n\nBrowse commands by their names and default keyboard shortcuts. \
         Entries are organized by command group and panel; ungrouped commands follow by area.\n\n\
         For step-by-step instructions, start with the [window tour](../guide/ui-tour.md), \
         [sketching guide](../guide/sketching.md) or [solid features guide](../guide/features.md). \
         Practical command guides below explain prerequisites, options and examples in place. \
         Entries without a practical guide link to an overview instead. \
         [Contribute a guide, tip, demo or model link](../dev/command-guides.md).\n\n\
         Expand **Automation details** for the command ID and parameters used by scripts, the CLI and MCP. \
         In that notation, `?` marks an optional parameter and `expr` means a number or an expression with units.\n\n\
         This catalog is generated from `solidcraft-cli commands` by `cargo xtask book` ({} commands).\n",
        cmds.len()
    );
    let practical: Vec<_> = cmds.iter().filter(|c| guides.contains_key(command_text(c, "id"))).collect();
    if !practical.is_empty() {
        md.push_str("\n**Practical guides:**\n\n");
        for command in practical {
            md.push_str(&format!("- {}\n", command_link(command)));
        }
        md.push('\n');
    }
    let mut sections: Vec<(String, Vec<&Value>)> = Vec::new();
    for tab in TABS {
        for c in cmds.iter().filter(|c| command_text(c, "tab") == *tab) {
            let panel = command_text(c, "panel").trim();
            let title = if panel.is_empty() { tab.to_string() } else { format!("{tab} › {panel}") };
            add(&mut sections, title, c);
        }
    }
    for c in cmds.iter().filter(|c| !TABS.contains(&command_text(c, "tab"))) {
        let prefix = command_text(c, "id").split('.').next().filter(|s| !s.is_empty());
        let title = prefix.map_or_else(|| "Other commands".into(), |area| format!("Other commands: {area}"));
        add(&mut sections, title, c);
    }
    for (title, list) in sections {
        md.push_str(&format!("\n## {}\n\n", prose(&title)));
        for c in list {
            md.push_str(&format!("<a id=\"{}\"></a>\n\n", command_anchor(command_text(c, "id"))));
            let label = command_text(c, "label").trim();
            md.push_str(&format!("### {}\n\n", prose(if label.is_empty() { "Unnamed command" } else { label })));
            let tab = command_text(c, "tab").trim();
            let panel = command_text(c, "panel").trim();
            if !tab.is_empty() {
                let location = if panel.is_empty() { tab.to_string() } else { format!("{tab} › {panel}") };
                md.push_str(&format!("**Command group:** {}\n\n", prose(&location)));
            }
            let shortcut = command_text(c, "shortcut").trim();
            if !shortcut.is_empty() {
                md.push_str(&format!("**Default keyboard shortcut:** {}\n\n", prose(shortcut)));
            }
            if let Some(text) = guides.get(command_text(c, "id")) {
                md.push_str(text);
                md.push_str("\n\n");
            } else if let Some((label, path)) = guide(c) {
                md.push_str(&format!("Read the [{label}]({path}).\n\n"));
            }
            md.push_str(&parameter_table(command_text(c, "params")));
            md.push_str("<details>\n<summary>Automation details</summary>\n\n");
            md.push_str(&format!("<p><strong>Command ID:</strong> <code>{}</code></p>\n\n", html(command_text(c, "id"))));
            let p = command_text(c, "params");
            if !p.is_empty() {
                // HTML code blocks preserve the complete source text, including newlines and
                // arbitrary runs of backticks, without letting it close the details element.
                md.push_str(&format!(
                    "<p><strong>Parameters:</strong></p>\n<pre><code style=\"white-space: pre-wrap; overflow-wrap: anywhere;\">{}</code></pre>\n",
                    html(p)
                ));
            } else {
                md.push_str("<p>No parameter description is provided by the command registry.</p>\n");
            }
            md.push_str("\n</details>\n\n");
        }
    }
    md
}

/// The parameters of a command as a table a reader can scan: name, type and whether the
/// command needs them. The complete parameter text stays in the automation details.
fn parameter_table(params: &str) -> String {
    let rows = crate::params::parse(params);
    if rows.is_empty() {
        return String::new();
    }
    let mut md = String::from("| Parameter | Type | Required | Description |\n| --- | --- | --- | --- |\n");
    for row in rows {
        let cells =
            [table_cell(&row.name), table_cell(&row.kind), if row.required { "Yes".to_string() } else { "No".to_string() }, prose(&row.description)];
        md.push('|');
        for cell in cells {
            // An empty cell keeps the column, with a single space between the bars.
            if cell.is_empty() {
                md.push(' ');
            } else {
                md.push(' ');
                md.push_str(&cell);
                md.push(' ');
            }
            md.push('|');
        }
        md.push('\n');
    }
    md.push('\n');
    md
}

/// One cell of a parameter table: literal text that cannot break the table or the page.
fn table_cell(text: &str) -> String {
    let mut escaped = String::new();
    for ch in text.chars() {
        match ch {
            '\r' | '\n' => escaped.push(' '),
            '\\' => escaped.push_str("\\\\"),
            '|' => escaped.push_str("\\|"),
            _ => escaped.push(ch),
        }
    }
    html(escaped.trim())
}

/// Hand-authored Markdown is reviewed documentation, separate from registry metadata.
/// Unknown filenames fail the build rather than silently dropping a renamed command's guide.
fn load_guides(dir: &Path, cmds: &[Value]) -> Result<BTreeMap<String, String>, String> {
    let mut guides = BTreeMap::new();
    let entries = std::fs::read_dir(dir).map_err(|e| format!("command guides {}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| format!("command guides: {e}"))?.path();
        if path.extension().is_none_or(|ext| ext != "md") {
            continue;
        }
        let id = path.file_stem().and_then(|stem| stem.to_str()).ok_or_else(|| format!("invalid guide filename: {}", path.display()))?;
        if !cmds.iter().any(|c| command_text(c, "id") == id) {
            return Err(format!("command guide {}: unknown command `{id}`", path.display()));
        }
        let text = std::fs::read_to_string(&path).map_err(|e| format!("command guide {}: {e}", path.display()))?;
        if text.trim().is_empty() {
            return Err(format!("command guide {} is empty", path.display()));
        }
        guides.insert(id.to_string(), command_links(&text, cmds).map_err(|e| format!("command guide {}: {e}", path.display()))?);
    }
    Ok(guides)
}

/// A small explicit book directive; ordinary Markdown links, tables and images stay untouched.
fn command_links(text: &str, cmds: &[Value]) -> Result<String, String> {
    let mut output = String::new();
    let mut rest = text;
    while let Some((before, link)) = rest.split_once("{{#command") {
        output.push_str(before);
        // Other directive names (for example {{#commands ...}}) are not ours.
        if link.starts_with(|c: char| !c.is_whitespace() && c != '}') {
            output.push_str("{{#command");
            rest = link;
            continue;
        }
        let (id, after) = link.split_once("}}").ok_or("unterminated {{#command ...}} link")?;
        let id = id.trim();
        if id.is_empty() {
            return Err("missing command ID in {{#command ...}} link".into());
        }
        let command = cmds.iter().find(|c| command_text(c, "id") == id).ok_or_else(|| format!("unknown related command `{id}`"))?;
        output.push_str(&command_link(command));
        rest = after;
    }
    output.push_str(rest);
    Ok(output)
}

fn command_link(command: &Value) -> String {
    let id = command_text(command, "id");
    let label = command_text(command, "label").trim();
    format!("[{}](#{})", prose(if label.is_empty() { id } else { label }), command_anchor(id))
}

/// Keep dotted command IDs readable, with an unambiguous escape for any other input byte.
fn command_anchor(id: &str) -> String {
    let mut anchor = String::from("command-");
    for byte in id.bytes() {
        if byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_') {
            anchor.push(char::from(byte));
        } else {
            anchor.push_str(&format!("-{byte:02x}"));
        }
    }
    anchor
}

fn command_text<'a>(command: &'a Value, key: &str) -> &'a str {
    command.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Text in generated Markdown is literal text, never contributor-provided Markdown or HTML.
fn prose(text: &str) -> String {
    let mut escaped = String::new();
    for ch in text.chars() {
        match ch {
            '\r' | '\n' => escaped.push(' '),
            '\\' | '`' | '*' | '_' | '[' | ']' | '{' | '}' | '(' | ')' | '#' | '+' | '-' | '!' | '|' | '~' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            _ => escaped.push(ch),
        }
    }
    html(&escaped)
}

/// Escape once, including ampersands that already look like HTML entities.
fn html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// Only link to guide pages that exist; parameter descriptions are deliberately not parsed.
fn guide(command: &Value) -> Option<(&'static str, &'static str)> {
    let area = command_text(command, "id").split('.').next().unwrap_or_default();
    match area {
        "parameters" | "expr" | "config" => Some(("parameters and expressions guide", "../guide/parameters.md")),
        "component" | "occurrence" | "joint" | "motion" => Some(("components and joints guide", "../guide/assemblies.md")),
        "file" | "doc" => Some(("import and export guide", "../guide/files.md")),
        "view" | "browser" | "select" => Some(("window tour", "../guide/ui-tour.md")),
        _ => match command_text(command, "tab") {
            "SKETCH" => Some(("sketching and constraints guide", "../guide/sketching.md")),
            "SOLID" | "SURFACE" => Some(("solid features guide", "../guide/features.md")),
            "SHEET METAL" => Some(("sheet metal guide", "../guide/sheet-metal.md")),
            "PLASTIC" => Some(("plastic parts guide", "../guide/plastic.md")),
            _ => None,
        },
    }
}

fn add<'a>(sections: &mut Vec<(String, Vec<&'a Value>)>, title: String, c: &'a Value) {
    match sections.iter_mut().find(|(t, _)| *t == title) {
        Some((_, v)) => v.push(c),
        None => sections.push((title, vec![c])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reference(cmds: &[Value]) -> String {
        super::reference(cmds, &BTreeMap::new())
    }

    fn decoded_code(text: &str) -> String {
        text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
    }

    /// The book's Markdown pages under `dir`, leaving out the command reference `run` writes.
    fn markdown_files(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
        for path in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
            if path.is_dir() {
                markdown_files(&path, found);
            } else if path.extension().is_some_and(|x| x == "md") && !path.ends_with("reference/commands.md") {
                found.push(path);
            }
        }
    }

    /// The targets of a page's links and pictures: `[…](target)`, `![…](target)` and `src="target"`.
    fn link_targets(text: &str) -> Vec<&str> {
        let mut targets = Vec::new();
        for (open, close) in [("](", ')'), ("src=\"", '"')] {
            targets.extend(text.split(open).skip(1).filter_map(|tail| tail.split(close).next()?.split_whitespace().next()));
        }
        targets
    }

    /// The file a relative link from the folder `base` reaches, as a browser follows it.
    fn follow(base: &Path, target: &str) -> std::path::PathBuf {
        let mut path = base.to_path_buf();
        for part in target.split(['#', '?']).next().unwrap_or_default().split('/') {
            match part {
                ".." => {
                    path.pop();
                }
                "" | "." => {}
                _ => path.push(part),
            }
        }
        path
    }

    #[test]
    fn every_command_has_one_entry_with_its_complete_automation_details() {
        let cmds = [
            json!({"id":"file.export","label":"Export","params":"path: text","tab":"","panel":""}),
            json!({"id":"solid.extrude","label":"Extrude","params":"distance: expr","tab":"SOLID","panel":"CREATE","shortcut":"E"}),
            json!({"id":"sketch.line","label":"Line","params":"points: [x,y]","tab":"SKETCH","panel":"CREATE"}),
            json!({"id":"future.action","label":"Future action","params":"option?: text","tab":"NEW WORKSPACE","panel":"TOOLS"}),
        ];
        let md = reference(&cmds);
        let ids: Vec<&str> = md.split("<strong>Command ID:</strong> <code>").skip(1).map(|tail| tail.split("</code>").next().unwrap()).collect();
        assert_eq!(ids, ["solid.extrude", "sketch.line", "file.export", "future.action"]);
        assert_eq!(md.matches("<details>").count(), cmds.len());
        assert_eq!(md.matches("### ").count(), cmds.len());
        assert!(md.contains("### Extrude\n\n**Command group:** SOLID › CREATE\n\n**Default keyboard shortcut:** E"));
        assert!(md.contains("## Other commands: future"));
        assert!(md.contains("**Command group:** NEW WORKSPACE › TOOLS"));
        for cmd in &cmds {
            assert!(md.contains(&format!(
                "<pre><code style=\"white-space: pre-wrap; overflow-wrap: anywhere;\">{}</code></pre>",
                command_text(cmd, "params")
            )));
        }
    }

    #[test]
    fn source_markup_cannot_add_links_headings_or_close_automation_details() {
        let params = "path: id|name\n```html\n</code></pre></details><script>alert('x')</script>\n``````\n&amper; &lt;  \n";
        let md = reference(&[json!({
            "id":"odd.<tag>&id",
            "label":"[Follow](javascript:alert(1)) <img src=x>\n### Injected",
            "tab":"UNKNOWN <script>",
            "panel":"[Panel](https://invalid.example)",
            "shortcut":"Ctrl+<b>&`",
            "params":params
        })]);
        assert_eq!(md.matches("<details>").count(), 1);
        assert_eq!(md.matches("</details>").count(), 1);
        assert_eq!(md.lines().filter(|line| line.starts_with("### ")).count(), 1);
        assert!(!md.contains("<script>"));
        assert!(!md.contains("<img"));
        assert!(!md.contains("[Follow]("));
        assert!(!md.contains("[Panel]("));
        let stored =
            md.split("<pre><code style=\"white-space: pre-wrap; overflow-wrap: anywhere;\">").nth(1).unwrap().split("</code></pre>").next().unwrap();
        assert_eq!(decoded_code(stored), params, "every parameter byte, including newlines and backticks, stays readable");
        assert!(md.contains("<code>odd.&lt;tag&gt;&amp;id</code>"));
    }

    #[test]
    fn command_parameters_are_listed_as_a_table_with_their_type_and_whether_they_are_required() {
        // The registry's own notation, as crates/engine/src/cmd/features.rs writes it.
        let params = "length, width, height: expr; corner?: [x,y,z] | center?: [x,y,z] (numbers in mm or length expressions; default: the origin); operation?, targets?: [body], name?, body_name?";
        let md = reference(&[json!({"id":"solid.box","label":"Box","tab":"SOLID","params":params})]);
        assert!(md.contains("| Parameter | Type | Required | Description |\n| --- | --- | --- | --- |\n"));
        for row in [
            "| length | expr | Yes | |",
            "| width | expr | Yes | |",
            "| height | expr | Yes | |",
            "| corner | [x,y,z] | No | |",
            "| center | [x,y,z] | No | numbers in mm or length expressions; default: the origin |",
            "| operation | | No | |",
            "| targets | [body] | No | |",
            "| name | | No | |",
            "| body_name | | No | |",
        ] {
            assert!(md.contains(row), "missing row {row}");
        }
    }

    #[test]
    fn a_description_with_inline_markdown_stays_literal_in_the_table() {
        // crates/engine/src/cmd/sketch.rs: a description may carry backticks and emphasis.
        let md = reference(&[json!({"id":"solid.box","label":"Box","params":"size: expr (a parameter with `backticks` and *bold* text)"})]);
        let row = md.lines().find(|line| line.starts_with("| size |")).expect("a row for the size parameter");
        assert!(
            row.contains(r"| size | expr | Yes | a parameter with \`backticks\` and \*bold\* text |"),
            "the description shows its Markdown literally: {row}"
        );
        assert!(!row.contains("`backticks`"), "the backticks must not open a code span: {row}");
        assert!(!row.contains("*bold*"), "the emphasis markers must not start emphasis: {row}");
    }

    #[test]
    fn a_pipe_in_the_name_position_lists_alternative_names_and_one_after_the_colon_is_a_type() {
        // crates/engine/src/cmd/features.rs: `radius | diameter: expr` and `direction?: positive|negative|symmetric`.
        let md = reference(&[
            json!({"id":"solid.sphere","label":"Sphere","params":"radius | diameter: expr; center?: [x,y,z] (numbers in mm or length expressions; default: the origin)"}),
            json!({"id":"solid.extrude","label":"Extrude","params":"direction?: positive|negative|symmetric (distance is total thickness, split evenly around the start plane)"}),
        ]);
        assert!(md.contains("| radius | expr | Yes | |\n"));
        assert!(md.contains("| diameter | expr | Yes | |\n"));
        assert!(
            md.contains("| direction | positive\\|negative\\|symmetric | No | distance is total thickness, split evenly around the start plane |\n")
        );
    }

    #[test]
    fn a_reply_after_an_arrow_is_not_a_parameter() {
        // crates/engine/src/cmd/parts.rs: `cloud: id or name → deleted`.
        let md = reference(&[json!({"id":"pointcloud.delete","label":"Delete","params":"cloud: id or name → deleted"})]);
        assert!(md.contains("| cloud | id or name | Yes | |\n"));
        assert!(!md.contains("| deleted |"));
    }

    #[test]
    fn missing_optional_metadata_does_not_invent_a_toolbar_shortcut_or_guide() {
        for cmd in [
            json!({"id":"future.unlisted","label":"Unlisted"}),
            json!({"id":"future.unlisted","label":"Unlisted","tab":false,"panel":42,"shortcut":false,"params":null}),
            json!({"id":"future.unlisted","label":"Unlisted","tab":" ","panel":" ","shortcut":" \n"}),
        ] {
            let md = reference(&[cmd]);
            assert!(md.contains("### Unlisted"));
            assert!(md.contains("<code>future.unlisted</code>"));
            assert!(!md.contains("**Command group:**"));
            assert!(!md.contains("**Default keyboard shortcut:**"));
            assert!(!md.contains("Read the ["));
            assert!(md.contains("No parameter description is provided"));
        }
    }

    #[test]
    fn related_guides_are_existing_pages_and_cover_commands_without_a_toolbar() {
        let samples = [
            json!({"id":"parameters.change"}),
            json!({"id":"joint.drive"}),
            json!({"id":"file.export"}),
            json!({"id":"view.home"}),
            json!({"id":"sketch.line","tab":"SKETCH"}),
            json!({"id":"solid.extrude","tab":"SOLID"}),
            json!({"id":"surface.patch","tab":"SURFACE"}),
            json!({"id":"sheet.flange","tab":"SHEET METAL"}),
            json!({"id":"plastic.boss","tab":"PLASTIC"}),
        ];
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/book/src/reference");
        for cmd in samples {
            let (label, path) = guide(&cmd).expect("a related user guide");
            assert!(base.join(path).is_file(), "missing guide {path}");
            assert!(reference(&[cmd]).contains(&format!("Read the [{label}]({path}).")));
        }
        assert!(guide(&json!({"id":"future.unlisted","tab":"NEW WORKSPACE"})).is_none());
    }

    #[test]
    fn every_generated_picture_the_book_shows_is_one_the_book_command_makes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let src = root.join("docs/book/src");
        let generated = src.join("generated");
        // What `run` writes to src/generated/: a snapshot of each script, and a copy of each screenshot.
        let mut made: Vec<String> =
            snapshot_scripts(root).unwrap().iter().map(|s| format!("{}.png", s.file_stem().unwrap().to_string_lossy())).collect();
        for shot in SCREENSHOTS {
            assert!(root.join("docs/screenshots").join(shot).is_file(), "docs/screenshots/{shot} is missing");
            made.push(shot.to_string());
        }
        // Each page with the folder its links start from: a command guide is read from reference/commands.md.
        let (mut pages, mut guides) = (Vec::new(), Vec::new());
        markdown_files(&src, &mut pages);
        markdown_files(&root.join("docs/book/command-guides"), &mut guides);
        let pages = pages.into_iter().map(|p| (p.parent().unwrap().to_path_buf(), p)).chain(guides.into_iter().map(|p| (src.join("reference"), p)));
        let mut shown = Vec::new();
        for (base, page) in pages {
            let text = std::fs::read_to_string(&page).unwrap();
            for target in link_targets(&text).into_iter().filter(|t| t.split('/').any(|part| part == "generated")) {
                let path = follow(&base, target);
                if !path.starts_with(&src) {
                    continue; // a link out of the book, to another folder named generated
                }
                let name = path.strip_prefix(&generated).ok().and_then(|name| name.to_str()).unwrap_or_default();
                assert!(
                    made.iter().any(|m| m == name),
                    "{} shows {target}, which is not a picture `cargo xtask book` makes in src/generated/",
                    page.display()
                );
                shown.push(name.to_string());
            }
        }
        assert!(shown.iter().any(|name| name == "timeline-2d-settings.png"), "the scan found only {shown:?}");
    }

    #[test]
    fn practical_content_is_inline_and_automation_stays_complete() {
        let cmds = [
            json!({"id":"solid.extrude","label":"Extrude","tab":"SOLID","params":"distance: expr"}),
            json!({"id":"sheet.hem","label":"Hem","tab":"SHEET METAL","params":"edges; length"}),
        ];
        let text = "Choose a closed region.\n\n#### Options\n\n| Choice | Effect |\n|---|---|\n| Distance | Size of the block |\n\nSee {{#command sheet.hem}}.\n\n![Example](../generated/bracket.png)";
        let guides = BTreeMap::from([("solid.extrude".into(), command_links(text, &cmds).unwrap())]);
        let md = super::reference(&cmds, &guides);
        assert!(md.contains("<a id=\"command-solid.extrude\"></a>"));
        assert!(md.contains("| Distance | Size of the block |"));
        assert!(md.contains("See [Hem](#command-sheet.hem)."));
        assert!(md.contains("![Example](../generated/bracket.png)"));
        assert!(!md.contains("Read the [solid features guide]"), "an inline guide replaces the generic overview link");
        assert!(md.contains("Read the [sheet metal guide]"), "unwritten entries keep their overview");
        assert!(md.find("Choose a closed region.").unwrap() < md.find("<details>").unwrap());
        assert!(md.contains("<code>solid.extrude</code>"));
        assert!(md.contains("distance: expr</code></pre>"));
        assert_eq!(md.matches("<details>").count(), 2);
    }

    #[test]
    fn related_command_links_use_current_labels_and_refuse_stale_ids() {
        let cmds = [json!({"id":"sheet.hem","label":"Hem [updated]"})];
        assert_eq!(
            command_links("Use {{#command sheet.hem}} twice: {{#command sheet.hem}}.", &cmds).unwrap(),
            "Use [Hem \\[updated\\]](#command-sheet.hem) twice: [Hem \\[updated\\]](#command-sheet.hem)."
        );
        assert!(command_links("{{#command missing.tool}}", &cmds).unwrap_err().contains("unknown related command"));
        assert!(command_links("{{#command sheet.hem", &cmds).unwrap_err().contains("unterminated"));
        for unfinished in ["{{#command", "{{#command\t", "{{#command sheet.hem}"] {
            assert!(command_links(unfinished, &cmds).unwrap_err().contains("unterminated"));
        }
        for empty in ["{{#command}}", "{{#command }}", "{{#command\n}}"] {
            assert!(command_links(empty, &cmds).unwrap_err().contains("missing command ID"));
        }
        assert_eq!(command_links("{{#command\t sheet.hem\n}}", &cmds).unwrap(), "[Hem \\[updated\\]](#command-sheet.hem)");
        let other = "{{#commands sheet.hem}} then {{#command sheet.hem}}";
        assert_eq!(command_links(other, &cmds).unwrap(), "{{#commands sheet.hem}} then [Hem \\[updated\\]](#command-sheet.hem)");
        let ordinary = "[Demo](https://example.com/demo) and `distance: 20`";
        assert_eq!(command_links(ordinary, &cmds).unwrap(), ordinary);
    }

    #[test]
    fn practical_index_lists_only_available_guides_with_current_safe_labels() {
        let cmds = [
            json!({"id":"solid.extrude","label":"Extrude [updated]"}),
            json!({"id":"sheet.flange","label":"Flange"}),
            json!({"id":"sheet.hem","label":" "}),
        ];
        let guides = BTreeMap::from([("sheet.hem".into(), "Hem guide".into()), ("solid.extrude".into(), "Extrude guide".into())]);
        let md = super::reference(&cmds, &guides);
        let index = md.split("**Practical guides:**\n\n").nth(1).unwrap().split("\n## ").next().unwrap();
        assert_eq!(index, "- [Extrude \\[updated\\]](#command-solid.extrude)\n- [sheet.hem](#command-sheet.hem)\n\n");
        assert!(!reference(&cmds).contains("**Practical guides:**"));
    }

    #[test]
    fn stable_command_anchors_cannot_inject_markup_or_collide_with_escaped_ids() {
        assert_eq!(command_anchor("solid.extrude"), "command-solid.extrude");
        assert_eq!(command_anchor("odd.<tag>&id"), "command-odd.-3ctag-3e-26id");
        assert_ne!(command_anchor("odd.<tag>"), command_anchor("odd.-3ctag-3e"));
    }

    #[test]
    fn guide_files_load_without_a_hardcoded_list_and_refuse_orphaned_or_empty_entries() {
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("solidcraft-book-guides-{}-{stamp}", std::process::id()));
        // Atomic creation establishes ownership of this fresh directory before cleanup.
        std::fs::create_dir(&path).unwrap();
        let dir = Fixture(path);
        let cmds = [json!({"id":"solid.extrude","label":"Extrude"}), json!({"id":"sheet.hem","label":"Hem"})];
        let source = "A readable guide.\n\nSee {{#command sheet.hem}}.";
        std::fs::write(dir.0.join("solid.extrude.md"), source).unwrap();
        std::fs::write(dir.0.join("notes.txt"), "not a guide").unwrap();
        let guides = load_guides(&dir.0, &cmds).unwrap();
        assert_eq!(guides.len(), 1);
        assert_eq!(guides.get("solid.extrude").unwrap(), "A readable guide.\n\nSee [Hem](#command-sheet.hem).");
        assert!(load_guides(&dir.0, &[]).unwrap_err().contains("unknown command"));
        assert!(load_guides(&dir.0.join("missing-directory"), &cmds).is_err());
        std::fs::write(dir.0.join("solid.extrude.md"), " \n").unwrap();
        assert!(load_guides(&dir.0, &cmds).unwrap_err().contains("is empty"));
    }
}
