//! Native backend; all subprocesses use the same console-free command constructor.
use super::*;
use std::process::Output;

fn output(program: &str, args: &[&str]) -> Result<Output> {
    let mut command = solidcraft_io::process::command(program);
    command.args(args).output().map_err(|e| error(format!("{program}: {e}")))
}
pub struct Native {
    data: PathBuf,
    config: PathBuf,
}
impl Native {
    pub fn new() -> Result<Self> {
        let home = std::env::home_dir().ok_or_else(|| error("no user home directory"))?;
        let dir = |name, fallback| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(fallback));
        Ok(Self { data: dir("XDG_DATA_HOME", ".local/share"), config: dir("XDG_CONFIG_HOME", ".config") })
    }
    pub fn with_paths(data: PathBuf, config: PathBuf) -> Result<Self> {
        if !data.is_absolute() || !config.is_absolute() {
            return Err(error("association paths must be absolute"));
        }
        Ok(Self { data, config })
    }
    pub fn paths(&self) -> (PathBuf, PathBuf) {
        (self.data.clone(), self.config.clone())
    }
    fn file(&self, key: &str) -> Result<PathBuf> {
        match key {
            "mime-package" => Ok(self.data.join("mime/packages/solidcraft-plugins.xml")),
            "desktop" => Ok(self.data.join("applications/solidcraft-plugins.desktop")),
            "zz-default-section" => Ok(self.config.join("mimeapps.list")),
            key if key.starts_with("default:") => Ok(self.config.join("mimeapps.list")),
            _ => Err(error("unknown association resource")),
        }
    }
    fn text(&self, key: &str) -> Result<Option<String>> {
        match std::fs::read_to_string(self.file(key)?) {
            Ok(s) => Ok(Some(s)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(error(e.to_string())),
        }
    }
}
impl Backend for Native {
    fn target(&self, key: &str) -> String {
        if cfg!(windows) {
            return key.into();
        }
        match self.file(key) {
            Ok(path) => format!(
                "{}{}",
                path.display(),
                key.strip_prefix("default:").map(|mime| format!(" [Default Applications] {mime}")).unwrap_or_default()
            ),
            Err(_) => key.into(),
        }
    }
    fn read(&mut self, key: &str) -> Result<Option<String>> {
        if cfg!(windows) {
            validate_registry_key(key)?;
            let (key, name) = key.rsplit_once('|').ok_or_else(|| error("invalid registry resource"))?;
            let args = if name == "~key" {
                vec!["query", key]
            } else if name.is_empty() {
                vec!["query", key, "/ve"]
            } else {
                vec!["query", key, "/v", name]
            };
            let result = output("reg", &args)?;
            if !result.status.success() {
                return Ok(None);
            }
            if name == "~key" {
                return Ok(Some("present".into()));
            }
            return Ok(String::from_utf8_lossy(&result.stdout).lines().find_map(|line| {
                let (_, tail) = line.split_once("REG_")?;
                let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
                Some(format!("REG_{}|{}", &tail[..end], tail[end..].strip_prefix("    ").unwrap_or(&tail[end..])))
            }));
        }
        let text = self.text(key)?;
        if key == "zz-default-section" {
            return Ok(text
                .map(|text| if text.lines().any(|l| l == "[Default Applications]") { "section".into() } else { "no-section-existing-file".into() }));
        }
        if let Some(mime) = key.strip_prefix("default:") {
            let mut in_defaults = false;
            return Ok(text.as_deref().unwrap_or("").lines().find_map(|line| {
                if line.starts_with('[') {
                    in_defaults = line == "[Default Applications]";
                }
                in_defaults.then(|| line.strip_prefix(&format!("{mime}="))).flatten().map(str::to_string)
            }));
        }
        Ok(text)
    }
    fn write(&mut self, key: &str, value: Option<&str>) -> Result<()> {
        if cfg!(windows) {
            validate_registry_key(key)?;
            let (key, name) = key.rsplit_once('|').ok_or_else(|| error("invalid registry resource"))?;
            if name == "~key" {
                if value.is_none() {
                    let result = output("reg", &["query", key])?;
                    if !result.status.success() {
                        return Ok(());
                    }
                    // A value or child added since registration belongs to the user.
                    if String::from_utf8_lossy(&result.stdout).lines().filter(|line| !line.trim().is_empty()).count() > 1 {
                        return Ok(());
                    }
                }
                let result = output("reg", &[if value.is_some() { "add" } else { "delete" }, key, "/f"])?;
                return if result.status.success() { Ok(()) } else { Err(error(String::from_utf8_lossy(&result.stderr))) };
            }
            let mut args = vec![if value.is_some() { "add" } else { "delete" }, key, if name.is_empty() { "/ve" } else { "/v" }];
            if !name.is_empty() {
                args.push(name);
            }
            if let Some(value) = value {
                let (kind, data) = value.split_once('|').ok_or_else(|| error("invalid recorded registry value"))?;
                if !matches!(kind, "REG_SZ" | "REG_EXPAND_SZ" | "REG_NONE" | "REG_BINARY" | "REG_DWORD" | "REG_QWORD" | "REG_MULTI_SZ") {
                    return Err(error("unsupported recorded registry type"));
                }
                args.extend(["/t", kind, "/d", data]);
            }
            args.push("/f");
            let result = output("reg", &args)?;
            return if result.status.success() { Ok(()) } else { Err(error(String::from_utf8_lossy(&result.stderr))) };
        }
        let path = self.file(key)?;
        let value = if key == "zz-default-section" {
            let text = self.text(key)?.unwrap_or_default();
            if value == Some("section") {
                Some(if text.lines().any(|l| l == "[Default Applications]") { text } else { format!("{text}\n[Default Applications]\n") })
            } else {
                let mut lines: Vec<_> = text.lines().collect();
                if let Some(start) = lines.iter().position(|l| *l == "[Default Applications]") {
                    let end = lines.iter().enumerate().skip(start + 1).find(|(_, l)| l.starts_with('[')).map_or(lines.len(), |(i, _)| i);
                    if lines.iter().take(end).skip(start + 1).all(|l| l.trim().is_empty()) {
                        lines.drain(start..end);
                    }
                }
                let text = lines.join("\n");
                if text.trim().is_empty() && value.is_none() { None } else { Some(format!("{text}\n")) }
            }
        } else if let Some(mime) = key.strip_prefix("default:") {
            let mut lines = Vec::new();
            let mut in_defaults = false;
            let mut found = false;
            for line in self.text(key)?.as_deref().unwrap_or("").lines() {
                if line.starts_with('[') {
                    in_defaults = line == "[Default Applications]";
                }
                if in_defaults && line.starts_with(&format!("{mime}=")) {
                    continue;
                }
                lines.push(line.to_string());
                if line == "[Default Applications]" {
                    found = true;
                    if let Some(v) = value {
                        lines.push(format!("{mime}={v}"));
                    }
                }
            }
            if !found && let Some(v) = value {
                lines.extend(["[Default Applications]".into(), format!("{mime}={v}")]);
            }
            Some(format!("{}\n", lines.join("\n")))
        } else {
            value.map(str::to_string)
        };
        if let Some(value) = value {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| error(e.to_string()))?;
            }
            solidcraft_io::safe_write::write_atomic_no_follow(&path, value.as_bytes()).map_err(|e| error(e.to_string()))
        } else {
            match std::fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(error(e.to_string())),
            }
        }
    }
    fn plan(&mut self, extensions: &BTreeSet<String>) -> Result<BTreeMap<String, String>> {
        let mut plan = BTreeMap::new();
        if extensions.is_empty() {
            return Ok(plan);
        }
        let current = std::env::current_exe().map_err(|e| error(e.to_string()))?;
        let executable = if current.file_stem().is_some_and(|n| n == "solidcraft") {
            current
        } else {
            let candidate = current.with_file_name(if cfg!(windows) { "solidcraft.exe" } else { "solidcraft" });
            if !candidate.is_file() {
                return Err(error("SolidCraft desktop executable is not beside this executable"));
            }
            candidate
        };
        let exe = executable.to_string_lossy().into_owned();
        if exe.contains(['"', '\n', '\r', '%']) {
            return Err(error("executable path cannot be quoted for file associations"));
        }
        if cfg!(windows) {
            return Ok(windows_plan(&exe, extensions));
        }
        let mut xml = String::from("<?xml version=\"1.0\"?><mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">");
        let mut types = BTreeSet::new();
        for ext in extensions {
            // Ask the installed MIME database using an inert sample bearing the extension.
            let sample_dir = self.data.join("solidcraft/association-samples");
            std::fs::create_dir_all(&sample_dir).map_err(|e| error(e.to_string()))?;
            let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| error(e.to_string()))?.as_nanos();
            let sample = sample_dir.join(format!("sample-{}-{nonce}.{ext}", std::process::id()));
            let sample_file = std::fs::OpenOptions::new().write(true).create_new(true).open(&sample).map_err(|e| error(e.to_string()))?;
            drop(sample_file);
            let query = output("xdg-mime", &["query", "filetype", &sample.to_string_lossy()]);
            let _ = std::fs::remove_file(sample);
            let mime = query
                .ok()
                .filter(|r| r.status.success())
                .map(|r| String::from_utf8_lossy(&r.stdout).lines().next().unwrap_or("").trim().to_string())
                .filter(|s| s.contains('/') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"/.-+_".contains(&b)))
                .unwrap_or_else(|| format!("application/x-solidcraft-{ext}"));
            let default = output("xdg-mime", &["query", "default", &mime])?;
            if !default.status.success() {
                return Err(error("could not query the existing default application; associations were not changed"));
            }
            let default = String::from_utf8_lossy(&default.stdout).trim().to_string();
            let key = format!("default:{mime}");
            if !default.is_empty()
                && !default.contains(['\n', '\r'])
                && default != "solidcraft-plugins.desktop"
                && !self.read(&key)?.is_some_and(|line| line.split(';').any(|entry| entry == default))
            {
                plan.insert(key, format!("{default};"));
            }
            xml.push_str(&format!("<mime-type type=\"{mime}\"><glob pattern=\"*.{ext}\"/></mime-type>"));
            types.insert(mime);
        }
        if plan.keys().any(|k| k.starts_with("default:")) {
            plan.insert("zz-default-section".into(), "section".into());
        }
        xml.push_str("</mime-info>\n");
        plan.insert("mime-package".into(), xml);
        plan.insert(
            "desktop".into(),
            format!(
                "[Desktop Entry]\nType=Application\nName=SolidCraft\nExec=\"{exe}\" %f\nTerminal=false\nNoDisplay=true\nMimeType={};\n",
                types.into_iter().collect::<Vec<_>>().join(";")
            ),
        );
        Ok(plan)
    }
    fn refresh(&mut self) -> Vec<String> {
        if cfg!(windows) {
            // Use the system executable, never a program found through PATH. Spawning
            // is deliberately asynchronous; a launch failure must not undo registration.
            let refresh_shell = || -> Result<()> {
                let root = std::env::var_os("SystemRoot")
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute())
                    .ok_or_else(|| error("Windows system directory is unavailable"))?;
                let program = root.join("System32/ie4uinit.exe");
                let program = program.to_str().ok_or_else(|| error("Windows system directory is not valid Unicode"))?;
                solidcraft_io::process::command(program)
                    .arg("-show")
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .map_err(|e| error(format!("ie4uinit.exe: {e}")))?;
                Ok(())
            };
            return refresh_shell().err().map(|e| format!("Could not refresh Explorer file associations: {e}")).into_iter().collect();
        }
        [("update-mime-database", self.data.join("mime")), ("update-desktop-database", self.data.join("applications"))]
            .into_iter()
            .filter_map(|(program, path)| match output(program, &[&path.to_string_lossy()]) {
                Ok(r) if r.status.success() => None,
                Ok(_) => Some(format!("{program} failed; refresh the file associations later")),
                Err(e) => Some(e.to_string()),
            })
            .collect()
    }
}

/// Pure registry plan; extension default values and machine-wide keys are absent by construction.
pub(super) fn windows_plan(executable: &str, extensions: &BTreeSet<String>) -> BTreeMap<String, String> {
    let mut plan = BTreeMap::new();
    if extensions.is_empty() {
        return plan;
    }
    for extension in extensions {
        let progid = format!("SolidCraft.{extension}");
        for suffix in ["", "\\DefaultIcon", "\\shell", "\\shell\\open", "\\shell\\open\\command"] {
            plan.insert(format!("HKCU\\Software\\Classes\\{progid}{suffix}|~key"), "present".into());
        }
        plan.insert(format!("HKCU\\Software\\Classes\\{progid}\\shell\\open\\command|"), format!("REG_SZ|\"{executable}\" \"%1\""));
        plan.insert(format!("HKCU\\Software\\Classes\\{progid}\\DefaultIcon|"), format!("REG_SZ|\"{executable}\",0"));
        for suffix in ["", "\\OpenWithProgids"] {
            plan.insert(format!("HKCU\\Software\\Classes\\.{extension}{suffix}|~key"), "present".into());
        }
        plan.insert(format!("HKCU\\Software\\Classes\\.{extension}\\OpenWithProgids|{progid}"), "REG_SZ|".into());
    }
    plan
}

fn validate_registry_key(key: &str) -> Result<()> {
    let tail = key.strip_prefix("HKCU\\Software\\Classes\\").ok_or_else(|| error("association record names a non-user registry key"))?;
    let valid_extension = |extension: &str| {
        !extension.is_empty()
            && extension.len() <= 16
            && extension.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
    };
    if let Some(rest) = tail.strip_prefix("SolidCraft.") {
        let (extension, _) = rest.split_once(['\\', '|']).ok_or_else(|| error("invalid ProgID"))?;
        let suffix = &rest[extension.len()..];
        if valid_extension(extension)
            && matches!(
                suffix,
                "|~key"
                    | "\\DefaultIcon|~key"
                    | "\\shell|~key"
                    | "\\shell\\open|~key"
                    | "\\shell\\open\\command|~key"
                    | "\\shell\\open\\command|"
                    | "\\DefaultIcon|"
            )
        {
            return Ok(());
        }
    }
    if let Some((extension, progid)) = tail.strip_prefix('.').and_then(|s| s.split_once("\\OpenWithProgids|"))
        && valid_extension(extension)
        && progid == format!("SolidCraft.{extension}")
    {
        return Ok(());
    }
    if let Some(path) = tail.strip_suffix("|~key") {
        if [
            "SolidCraft.PluginFile",
            "SolidCraft.PluginFile\\shell",
            "SolidCraft.PluginFile\\shell\\open",
            "SolidCraft.PluginFile\\shell\\open\\command",
        ]
        .contains(&path)
        {
            return Ok(());
        }
        let extension =
            path.strip_prefix('.').unwrap_or("").strip_suffix("\\OpenWithProgids").unwrap_or_else(|| path.strip_prefix('.').unwrap_or(""));
        if !extension.is_empty()
            && extension.len() <= 16
            && extension.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
        {
            return Ok(());
        }
    }
    if tail == "SolidCraft.PluginFile\\shell\\open\\command|" {
        return Ok(());
    }
    if let Some(extension) = tail.strip_prefix('.').and_then(|s| s.strip_suffix("\\OpenWithProgids|SolidCraft.PluginFile"))
        && !extension.is_empty()
        && extension.len() <= 16
        && extension.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
    {
        return Ok(());
    }
    Err(error("association record names an unrelated registry value"))
}
