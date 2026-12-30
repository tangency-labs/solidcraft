//! What a crash draft may show. The report on disk keeps every path and name so it can be
//! replayed here. The draft that is copied or filed replaces the personal parts (#12736).
//!
//! Numbers, booleans, units, command ids, plane names and the app's own default names stay.
//! Another string becomes a numbered placeholder. The same text in one report keeps one number.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

/// The parts of a report a shared draft prints.
pub struct Shared {
    pub message: String,
    pub location: String,
    pub thread: String,
    pub environment: String,
    pub memory: Option<String>,
    pub backtrace: Vec<String>,
    pub command: Value,
    /// Empty when nothing was replaced. Otherwise `Replaced before sharing: 1 path, 2 names`.
    pub replaced: String,
}

fn format_bytes_gib(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes >= (1 << 30) { format!("{:.2} GiB", bytes as f64 / GIB) } else { format!("{:.0} MiB", bytes as f64 / MIB) }
}

/// Purely numeric memory summary from `report["system"]["memory"]` (contains no paths or names).
pub fn format_memory_line(memory: Option<&Value>) -> Option<String> {
    let mem = memory?.as_object()?;
    let get = |k: &str| mem.get(k).and_then(Value::as_u64);
    let mut parts = Vec::new();
    match (get("commit_used_bytes"), get("commit_limit_bytes")) {
        (Some(used), Some(limit)) => {
            let free = limit.saturating_sub(used);
            parts.push(format!("commit {} / {} ({} free)", format_bytes_gib(used), format_bytes_gib(limit), format_bytes_gib(free)));
        }
        (Some(used), None) => parts.push(format!("commit {}", format_bytes_gib(used))),
        (None, Some(limit)) => parts.push(format!("commit limit {}", format_bytes_gib(limit))),
        (None, None) => {}
    }
    if let Some(priv_bytes) = get("process_private_bytes") {
        parts.push(format!("app private {}", format_bytes_gib(priv_bytes)));
    }
    if let (Some(used), Some(limit)) = (get("exit_commit_used_bytes"), get("exit_commit_limit_bytes")) {
        parts.push(format!("at exit {} / {}", format_bytes_gib(used), format_bytes_gib(limit)));
    } else if let Some(limit) = get("exit_commit_limit_bytes") {
        parts.push(format!("exit commit limit {}", format_bytes_gib(limit)));
    }
    (!parts.is_empty()).then(|| format!("Memory: {}", parts.join(", ")))
}

/// Redact `report` for a draft. `report` itself is not changed.
pub fn for_draft(report: &Value) -> Shared {
    let mut share = Share::new();
    let recorded = report.get("command");
    let command = recorded.map(|command| share.command(command)).unwrap_or(Value::Null);
    let unclean_exit = report.get("kind").and_then(Value::as_str) == Some("unclean_exit");
    let unknown_command = recorded.and_then(|c| c.get("command")).and_then(Value::as_str).is_some() && command.is_null();
    // Only the unclean-exit recorder builds its own summary. A panic payload can contain
    // arbitrary user text, including names absent from every command in the report.
    // The recorder embeds the saved command in both its message and its location.
    let message =
        if unclean_exit && !unknown_command { share.prose(report.get("message").and_then(Value::as_str).unwrap_or("")) } else { String::new() };
    let location =
        if unclean_exit && unknown_command { "?".to_string() } else { share.prose(report.get("location").and_then(Value::as_str).unwrap_or("?")) };
    let thread = share.prose(report.get("thread").and_then(Value::as_str).unwrap_or("?"));
    let environment = share.prose(report.pointer("/system/environment").and_then(Value::as_str).unwrap_or("?"));
    let memory = format_memory_line(report.pointer("/system/memory"));
    let backtrace = report
        .get("backtrace")
        .and_then(Value::as_array)
        .map(|frames| frames.iter().filter_map(Value::as_str).take(25).map(|frame| share.prose(frame)).collect())
        .unwrap_or_default();
    Shared { message, location, thread, environment, memory, backtrace, command, replaced: share.summary() }
}

struct Share {
    homes: Vec<String>,
    paths: u32,
    names: u32,
    texts: u32,
    params: u32,
    seen: BTreeMap<String, String>,
    remaining_values: usize,
}

impl Share {
    fn new() -> Self {
        let mut homes = Vec::new();
        for key in ["USERPROFILE", "HOME"] {
            if let Ok(home) = std::env::var(key)
                && home.len() > 3
            {
                let forward = home.replace('\\', "/");
                if forward != home {
                    homes.push(forward);
                }
                homes.push(home);
            }
        }
        homes.sort_by_key(|home| std::cmp::Reverse(home.len()));
        homes.dedup();
        Self { homes, paths: 0, names: 0, texts: 0, params: 0, seen: BTreeMap::new(), remaining_values: 2048 }
    }

    fn summary(&self) -> String {
        let mut parts = Vec::new();
        for (n, one, many) in
            [(self.paths, "path", "paths"), (self.names, "name", "names"), (self.texts, "text", "texts"), (self.params, "param", "params")]
        {
            if n == 1 {
                parts.push(format!("1 {one}"));
            } else if n > 1 {
                parts.push(format!("{n} {many}"));
            }
        }
        if parts.is_empty() { String::new() } else { format!("Replaced before sharing: {}", parts.join(", ")) }
    }

    fn placeholder(&mut self, kind: Kind, original: &str, extra: &str) -> String {
        if let Some(have) = self.seen.get(original) {
            return have.clone();
        }
        let n = match kind {
            Kind::Path => {
                self.paths += 1;
                self.paths
            }
            Kind::Name => {
                self.names += 1;
                self.names
            }
            Kind::Text => {
                self.texts += 1;
                self.texts
            }
            Kind::Param => {
                self.params += 1;
                self.params
            }
        };
        let text = match kind {
            Kind::Path if !extra.is_empty() => format!("<path #{n} .{extra}>"),
            Kind::Path => format!("<path #{n}>"),
            Kind::Name => format!("<name #{n}>"),
            Kind::Text => format!("<text #{n}, {extra} chars>"),
            Kind::Param => format!("<param #{n}>"),
        };
        self.seen.insert(original.to_owned(), text.clone());
        text
    }

    /// A sentence: home folders become `~`, a Cargo path keeps the crate onward, a loaded
    /// module keeps its file name and where it came from, and a path into someone's files
    /// becomes a placeholder. The rest of the sentence stays.
    fn prose(&mut self, text: &str) -> String {
        let folded = self.fold_home(text);
        let mut out = String::with_capacity(folded.len());
        let mut rest = folded.as_str();
        let mut prose_start = 0;
        while !rest.is_empty() {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let (first, mut after) = rest.split_at(end);
            // `Program Files` is two words. A path keeps its following words until the file or the load offset.
            let mut joined = String::new();
            let token = if let Some((quoted, remaining)) = quoted_path(rest) {
                after = remaining;
                quoted
            } else if path_token(first) {
                joined.push_str(first);
                while let Some((next, rest_after)) = extend_path(&joined, after) {
                    joined = next;
                    after = rest_after;
                }
                joined.as_str()
            } else {
                first
            };
            let (bare, punct) = trim_punct(token);
            let bare = bare.trim_start_matches(['\'', '"', '`', '(', '[', '{']);
            let replacement = if bare.is_empty() {
                None
            } else if let Some(short) = shorten_cargo(bare) {
                Some(self.redact_known_names(&short))
            } else if let Some(module) = native_module(bare) {
                Some(self.redact_known_names(&module))
            } else if user_path(bare) || absolute_path(bare) || !path_ext(bare).is_empty() {
                Some(self.placeholder(Kind::Path, bare, path_ext(bare)))
            } else {
                None
            };
            if let Some(replacement) = replacement {
                let start = folded.len() - rest.len();
                out.push_str(&self.redact_known_names(&folded[prose_start..start]));
                out.push_str(&replacement);
                out.push_str(punct);
                prose_start = folded.len() - after.len();
            }
            rest = after.trim_start();
        }
        out.push_str(&self.redact_known_names(&folded[prose_start..]));
        out
    }

    /// A parameter name or text can also be quoted verbatim by the crashing operation.
    fn redact_known_names(&self, text: &str) -> String {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let mut matches = Vec::new();
        for (name, replacement) in self.seen.iter().filter(|(name, _)| !name.is_empty() && name.len() <= 256) {
            for (start, found) in text.match_indices(name.as_str()) {
                let end = start + found.len();
                let before = text[..start].chars().next_back();
                let after = text[end..].chars().next();
                if !before.is_some_and(word) && !after.is_some_and(word) {
                    matches.push((start, end, replacement));
                }
            }
        }
        matches.sort_unstable_by_key(|(start, end, _)| (*start, std::cmp::Reverse(*end)));
        let mut out = String::with_capacity(text.len());
        let mut cursor = 0;
        for (start, end, replacement) in matches {
            if start >= cursor {
                out.push_str(&text[cursor..start]);
                out.push_str(replacement);
            }
            cursor = cursor.max(end);
        }
        out.push_str(&text[cursor..]);
        out
    }

    fn fold_home(&self, text: &str) -> String {
        let mut out = text.to_string();
        for home in &self.homes {
            if out.contains(home) {
                out = out.replace(home, "~");
            }
        }
        out
    }

    fn command(&mut self, command: &Value) -> Value {
        let Some(object) = command.as_object() else { return Value::Null };
        let id = object.get("command").and_then(Value::as_str).unwrap_or("");
        let Some(spec) = crate::find_command(id) else { return Value::Null };
        let id = spec.id;
        if object.get("params_omitted").and_then(Value::as_bool) == Some(true) || object.get("params").is_none() {
            return json_command(id);
        }
        let schema = spec.contract.map(|contract| contract.input_schema().as_value().clone());
        let params = object.get("params").map(|params| self.value(params, schema.as_ref(), schema.as_ref())).unwrap_or(Value::Null);
        serde_json::json!({"command": id, "params": params})
    }

    fn value(&mut self, value: &Value, schema: Option<&Value>, root: Option<&Value>) -> Value {
        if self.remaining_values == 0 {
            return Value::Null;
        }
        self.remaining_values -= 1;
        match value {
            Value::Null | Value::Bool(_) | Value::Number(_) => value.clone(),
            Value::String(text) => Value::String(self.param_string(text, schema, root)),
            Value::Array(items) => {
                let item_schema = schema.and_then(|schema| resolve(root, schema).get("items"));
                Value::Array(items.iter().take(256).map(|item| self.value(item, item_schema, root)).collect())
            }
            Value::Object(object) => Value::Object(self.object(object, schema, root)),
        }
    }

    fn object(&mut self, object: &Map<String, Value>, schema: Option<&Value>, root: Option<&Value>) -> Map<String, Value> {
        let resolved = schema.map(|schema| resolve(root, schema));
        let properties = resolved.and_then(|schema| schema.get("properties"));
        let mut out = Map::new();
        for (key, value) in object.iter().take(256) {
            let child = properties.and_then(|properties| properties.get(key));
            let label = if child.is_some() { key.clone() } else { self.placeholder(Kind::Name, key, "") };
            out.insert(label, self.value(value, child, root.or(schema)));
        }
        out
    }

    fn param_string(&mut self, text: &str, schema: Option<&Value>, root: Option<&Value>) -> String {
        let schema = schema.map(|schema| resolve(root, schema));
        if schema.is_some_and(|schema| enum_has(schema, text) || alt_enum_has(schema, root, text))
            || kept_word(text)
            || crate::doc::expr::is_literal(text)
        {
            return text.to_string();
        }
        let folded = self.fold_home(text);
        if absolute_path(&folded) || user_path(&folded) || !path_ext(&folded).is_empty() {
            return self.placeholder(Kind::Path, &folded, path_ext(&folded));
        }
        if let Some(expression) = self.expression(text) {
            return expression;
        }
        if is_path(&folded) {
            return self.placeholder(Kind::Path, &folded, path_ext(&folded));
        }
        let chars = text.chars().count();
        if chars > 24 || text.chars().any(char::is_whitespace) {
            self.placeholder(Kind::Text, text, &chars.to_string())
        } else {
            self.placeholder(Kind::Name, text, "")
        }
    }

    fn expression(&mut self, text: &str) -> Option<String> {
        if text.len() > 256 || !text.chars().any(|c| matches!(c, '+' | '-' | '*' | '/')) {
            return None;
        }
        crate::doc::expr::share_formula(text, |name| self.placeholder(Kind::Param, name, ""))
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Path,
    Name,
    Text,
    Param,
}

fn json_command(id: &str) -> Value {
    serde_json::json!({"command": id})
}

fn kept_word(text: &str) -> bool {
    matches!(text, "XY" | "XZ" | "YZ" | "YX" | "ZX" | "ZY" | "Top" | "Front" | "Right" | "Untitled")
        || crate::find_command(text).is_some()
        || default_name(text)
}

fn default_name(text: &str) -> bool {
    for prefix in ["Body", "Sketch", "Component", "Feature", "Plane", "Group"] {
        if let Some(rest) = text.strip_prefix(prefix)
            && !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

fn resolve<'a>(root: Option<&'a Value>, schema: &'a Value) -> &'a Value {
    let Some(reference) = schema.get("$ref").and_then(Value::as_str) else { return schema };
    let Some(name) = reference.strip_prefix("#/$defs/") else { return schema };
    root.and_then(|root| root.get("$defs")).and_then(|defs| defs.get(name)).unwrap_or(schema)
}

fn enum_has(schema: &Value, text: &str) -> bool {
    schema.get("enum").and_then(Value::as_array).is_some_and(|values| values.iter().any(|value| value.as_str() == Some(text)))
}

fn alt_enum_has(schema: &Value, root: Option<&Value>, text: &str) -> bool {
    let Some(alts) = schema.get("anyOf").or_else(|| schema.get("oneOf")).and_then(Value::as_array) else { return false };
    alts.iter().any(|alt| enum_has(resolve(root, alt), text))
}

fn path_token(text: &str) -> bool {
    text.contains('/') || text.contains('\\') || text.starts_with('~') || (text.len() > 2 && text.as_bytes().get(1) == Some(&b':'))
}

fn quoted_path(text: &str) -> Option<(&str, &str)> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let after_open = text.get(1..)?;
    let end = after_open.find(quote)?;
    let path = after_open.get(..end)?;
    if absolute_path(path) || user_path(path) || !path_ext(path).is_empty() {
        let after_close = text.get(end + 2..)?;
        return Some((path, after_close));
    }
    None
}

/// The next word still belongs to the path (`Files\SolidCraft\solidcraft.exe+0x10`).
fn extend_path<'a>(token: &str, after: &'a str) -> Option<(String, &'a str)> {
    if path_finished(token) {
        return None;
    }
    let line = after.split(['\n', '\r']).next()?;
    let mut rest = line;
    while !rest.trim_start().is_empty() {
        rest = rest.trim_start();
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (word, next) = rest.split_at(end);
        rest = next;
        if word.contains(['/', '\\']) || split_load_offset(word).is_some() || !path_ext(word).is_empty() {
            let end = line.len() - rest.len();
            return Some((format!("{token}{}", after.get(..end)?), after.get(end..)?));
        }
    }
    None
}

fn path_finished(token: &str) -> bool {
    let (bare, _) = trim_punct(token);
    split_load_offset(&bare.replace('\\', "/")).is_some() || !path_ext(bare).is_empty()
}

fn is_path(text: &str) -> bool {
    text.contains('/') || text.contains('\\') || (text.len() > 2 && text.as_bytes().get(1) == Some(&b':'))
}

fn absolute_path(text: &str) -> bool {
    let bytes = text.as_bytes();
    text.starts_with(['/', '\\'])
        || text.starts_with("file://")
        || (bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':') && matches!(bytes.get(2).copied(), Some(b'/' | b'\\')))
}

fn user_path(text: &str) -> bool {
    let text = text.trim();
    text.starts_with('~') || text.starts_with("/home/") || text.starts_with("/Users/") || text.contains("\\Users\\") || text.contains("/Users/")
}

/// `C:\Windows\System32\ntdll.dll+0x1234` becomes `ntdll.dll (system)+0x1234`. A bare
/// `driver.dll+0x1234` is already a file name and stays as it was recorded.
fn native_module(token: &str) -> Option<String> {
    let forward = token.replace('\\', "/");
    if !forward.contains('/') {
        return None;
    }
    let (path, offset) = split_load_offset(&forward)?;
    let name = path.rsplit('/').next().filter(|name| !name.is_empty())?;
    let origin = if user_path(token) || user_path(&forward) || forward.starts_with("~/") {
        "user folder"
    } else if system_path(&forward) {
        "system"
    } else {
        "app folder"
    };
    Some(format!("{name} ({origin}){offset}"))
}

fn split_load_offset(path: &str) -> Option<(&str, &str)> {
    let at = path.rfind("+0x").or_else(|| path.rfind("+0X"))?;
    let offset = path.get(at..)?;
    let hex = offset.get(3..)?;
    if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some((path.get(..at)?, offset))
}

fn system_path(forward: &str) -> bool {
    let lower = forward.to_ascii_lowercase();
    lower.contains("/windows/")
        || lower.contains("/system32/")
        || lower.contains("/syswow64/")
        || lower.contains("/winsxs/")
        || lower.starts_with("/usr/")
        || lower.starts_with("/lib/")
        || lower.starts_with("/lib64/")
        || lower.starts_with("/system/")
        || lower.starts_with("/library/")
}

fn path_ext(text: &str) -> &'static str {
    let name = text.rsplit(['/', '\\']).next().unwrap_or(text);
    let Some(dot) = name.rfind('.') else { return "" };
    let ext = name.get(dot + 1..).unwrap_or_default();
    let ext = ext.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    match ext.to_ascii_lowercase().as_str() {
        "sc" => "sc",
        "solidcraft" => "solidcraft",
        "step" => "step",
        "stp" => "stp",
        "stpz" => "stpz",
        "stepz" => "stepz",
        "stpx" => "stpx",
        // `.gz` alone may end a folder's name, and the path would seem to stop there. Only a
        // packed STEP file is a file for sure.
        "gz" => match name.get(..dot).and_then(|stem| stem.rsplit_once('.')) {
            Some((_, inner)) if inner.eq_ignore_ascii_case("step") => "step.gz",
            Some((_, inner)) if inner.eq_ignore_ascii_case("stp") => "stp.gz",
            _ => "",
        },
        "stl" => "stl",
        "json" => "json",
        "3mf" => "3mf",
        "obj" => "obj",
        "dxf" => "dxf",
        "iges" => "iges",
        "igs" => "igs",
        _ => "",
    }
}

fn shorten_cargo(token: &str) -> Option<String> {
    let forward = token.replace('\\', "/");
    let marker = "registry/src/";
    let at = forward.find(marker)?;
    let rest = forward.get(at + marker.len()..)?;
    let slash = rest.find('/')?;
    rest.get(slash + 1..).filter(|rest| !rest.is_empty()).map(str::to_string)
}

fn trim_punct(token: &str) -> (&str, &str) {
    let bare = token.trim_end_matches([',', ';', ':', ')', ']', '}', '.']);
    (bare, token.get(bare.len()..).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::for_draft;

    const CANARY: &str = "zzCanarySecret";

    #[test]
    fn a_shared_draft_keeps_numbers_and_drops_names_and_paths() {
        let report = json!({
            "kind": "unclean_exit",
            "message": format!("could not read /home/ada/parts/{CANARY}.sc"),
            "location": "C:\\Users\\ada\\src\\crash.rs:12",
            "backtrace": ["solidcraft_engine::crash (C:\\Users\\ada\\.cargo\\registry\\src\\index\\solidcraft-engine-0.40.0\\src\\crash.rs:12)"],
            "command": {
                "command": "solid.extrude",
                "params": {
                    "distance": 20,
                    "name": CANARY,
                    "note": format!("made by {CANARY}"),
                    "targets": ["Body3"],
                    "plane": "XY",
                    "expression": format!("width + {CANARY}Two + 2 mm"),
                    (format!("{CANARY}Key")): "C:\\Users\\ada\\bracket.sc"
                }
            }
        });
        let shared = for_draft(&report);
        let shown = format!("{} {} {:?} {}", shared.message, shared.location, shared.backtrace, shared.command);
        assert!(!shown.contains(CANARY), "{shown}");
        assert!(!shown.contains("ada"), "{shown}");
        assert_eq!(shared.command["params"]["distance"].as_i64(), Some(20), "{}", shared.command);
        for expected in ["Body3", "XY", "<param #1> + <param #2> + 2 mm", "<path #"] {
            assert!(shown.contains(expected), "{expected} missing: {shown}");
        }
        let unknown_call = for_draft(&json!({"command":{"command":"solid.extrude","params":{"distance":format!("{CANARY}(2) + 5")}}}));
        assert!(!unknown_call.command.to_string().contains(CANARY));
        assert!(shared.replaced.contains("path") && shared.replaced.contains("name"), "{}", shared.replaced);
        assert!(shared.backtrace[0].contains("solidcraft-engine-0.40.0/src/crash.rs:12"), "{}", shared.backtrace[0]);
    }

    #[test]
    fn every_commands_string_parameter_keeps_a_canary_out_of_the_draft() {
        for spec in crate::command_specs() {
            let mut params = serde_json::Map::new();
            let keys: Vec<String> = spec.contract.map(|contract| contract.allowed_keys().iter().cloned().collect()).unwrap_or_default();
            let keys = if keys.is_empty() { vec!["name".to_string()] } else { keys };
            for key in &keys {
                params.insert(key.clone(), json!(format!("{CANARY}-{key}")));
            }
            let report = json!({"command": {"command": spec.id, "params": params}});
            let shared = for_draft(&report);
            let shown = shared.command.to_string();
            assert!(!shown.contains(CANARY), "{} leaked: {shown}", spec.id);
        }
    }

    #[test]
    fn a_native_module_keeps_its_file_name_and_drops_the_folder() {
        let report = json!({
            "backtrace": [
                "at C:\\Windows\\System32\\ntdll.dll+0x1234",
                "at C:\\Users\\ada\\AppData\\Local\\solidcraft\\driver.dll+0x20",
                "at C:\\Program Files\\SolidCraft\\solidcraft.exe+0x10",
                "driver.dll+0x1234",
                "at C:\\Users\\ada\\Private Alpha Beta Gamma Delta Epsilon Zeta Eta\\driver.dll+0x20 (address 0x120)",
                "at C:\\Program.gz Secret Project\\SolidCraft\\solidcraft.exe+0x10"
            ]
        });
        let shared = for_draft(&report);
        assert_eq!(shared.backtrace[0], "at ntdll.dll (system)+0x1234");
        assert_eq!(shared.backtrace[1], "at driver.dll (user folder)+0x20");
        assert_eq!(shared.backtrace[2], "at solidcraft.exe (app folder)+0x10");
        assert_eq!(shared.backtrace[3], "driver.dll+0x1234");
        assert_eq!(shared.backtrace[4], "at driver.dll (user folder)+0x20 (address 0x120)");
        assert_eq!(shared.backtrace[5], "at solidcraft.exe (app folder)+0x10", "a folder's `.gz` does not end the path");
        assert!(!shared.backtrace.join(" ").contains("ada"));
    }

    #[test]
    fn a_saved_unknown_command_is_absent_from_the_public_summary() {
        let report = json!({
            "kind": "unclean_exit",
            "message": format!("SolidCraft ended without a clean exit while running `{CANARY}`"),
            "location": format!("unclean exit in {CANARY}"),
            "command": {"command": CANARY}
        });
        let shared = for_draft(&report);
        assert!(shared.message.is_empty());
        assert_eq!(shared.location, "?");
        assert!(shared.command.is_null());
    }

    #[test]
    fn original_names_are_replaced_without_rewriting_placeholders() {
        let report = json!({
            "kind": "unclean_exit",
            "message": "unavailable /home/ada/draft.sc for body path",
            "command": {"command": "solid.box", "params": {"body_name": "path"}}
        });
        let shared = for_draft(&report);
        assert_eq!(shared.message, "unavailable <path #1 .sc> for body <name #1>");
    }

    #[test]
    fn a_packed_step_file_ends_the_path_it_is_in() {
        let report = json!({"kind": "unclean_exit", "message": "could not read D:\\Secret Project\\part.STEP.gz again"});
        assert_eq!(for_draft(&report).message, "could not read <path #1 .step.gz> again");
    }

    #[test]
    fn a_step_xml_file_ends_the_path_it_is_in() {
        let report = json!({"kind": "unclean_exit", "message": "could not read D:\\Secret Project\\rig.stpx again"});
        assert_eq!(for_draft(&report).message, "could not read <path #1 .stpx> again");
    }

    #[test]
    fn a_command_whose_parameters_were_not_recorded_shows_its_name_only() {
        let shared = for_draft(&json!({"command": {"command": "file.save", "params_omitted": true}}));
        assert_eq!(shared.command, json!({"command": "file.save"}));
        assert!(shared.replaced.is_empty());
    }
}
