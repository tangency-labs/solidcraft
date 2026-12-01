//! Auto-discovery of installed local AI agent CLIs on the host machine.
//!
//! Searches `PATH` plus standard user install folders (`~/.local/bin`, `~/.npm-global/bin`,
//! `~/.cargo/bin`, `/usr/local/bin`, etc.) matching the known agents in
//! `crates/ui-egui/src/agent_chat/discover.rs`. Never launches any login flow or prints
//! credentials: only checks executable existence and credential file / key env var presence.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A local AI agent CLI known to SolidCraft.
pub struct KnownCli {
    pub id: &'static str,
    pub name: &'static str,
    /// Executable names to search for, in preference order.
    pub programs: &'static [&'static str],
    /// Default prompt arguments when invoked as a one-shot CLI.
    pub default_args: &'static [&'static str],
    /// Program names that take `default_args` (empty means any matched program takes them).
    pub args_programs: &'static [&'static str],
    /// Credentials file path relative to `$HOME` (`None` if unknown / keyring-backed).
    pub credentials: Option<&'static str>,
    /// Optional env var overriding the config directory and the credentials filename inside it.
    pub config_dir_var: Option<(&'static str, &'static str)>,
    /// Environment variables whose non-empty presence indicates an API key is configured.
    pub key_vars: &'static [&'static str],
    /// One-line installation hint shown when not installed.
    pub install_hint: &'static str,
}

/// Known local AI agent CLIs, matching `crates/ui-egui/src/agent_chat/discover.rs`.
pub const KNOWN_CLIS: &[KnownCli] = &[
    KnownCli {
        id: "claude",
        name: "Claude Code",
        programs: &["claude", "claude-agent-acp", "claude-code-acp"],
        default_args: &["-p", "{prompt}"],
        args_programs: &["claude"],
        credentials: Some(".claude/.credentials.json"),
        config_dir_var: Some(("CLAUDE_CONFIG_DIR", ".credentials.json")),
        key_vars: &["ANTHROPIC_API_KEY"],
        install_hint: "npm install -g @anthropic-ai/claude-code",
    },
    KnownCli {
        id: "codex",
        name: "Codex",
        programs: &["codex", "codex-acp"],
        default_args: &["exec", "{prompt}"],
        args_programs: &["codex"],
        credentials: Some(".codex/auth.json"),
        config_dir_var: Some(("CODEX_HOME", "auth.json")),
        key_vars: &["OPENAI_API_KEY", "CODEX_API_KEY"],
        install_hint: "npm install -g @openai/codex",
    },
    KnownCli {
        id: "antigravity",
        name: "Google Antigravity",
        programs: &["agy", "agy_acp_server.par", "agy_acp_server"],
        default_args: &["-p", "{prompt}"],
        args_programs: &["agy"],
        credentials: Some(".gemini/antigravity-acp/acp_token.json"),
        config_dir_var: None,
        key_vars: &["GEMINI_API_KEY"],
        install_hint: "install the agy CLI or download the Antigravity ACP server (see agentclientprotocol.com/registry)",
    },
    KnownCli {
        id: "opencode",
        name: "OpenCode",
        programs: &["opencode"],
        default_args: &["run", "{prompt}"],
        args_programs: &[],
        credentials: Some(".local/share/opencode/auth.json"),
        config_dir_var: None,
        key_vars: &[],
        install_hint: "npm install -g opencode-ai",
    },
    KnownCli {
        id: "gemini",
        name: "Gemini CLI",
        programs: &["gemini"],
        default_args: &["-p", "{prompt}"],
        args_programs: &[],
        credentials: Some(".gemini/oauth_creds.json"),
        config_dir_var: None,
        key_vars: &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        install_hint: "npm install -g @google/gemini-cli",
    },
    KnownCli {
        id: "grok",
        name: "XAI Grok",
        programs: &["grok"],
        default_args: &["-p", "{prompt}"],
        args_programs: &[],
        credentials: Some(".grok/auth.json"),
        config_dir_var: None,
        key_vars: &["XAI_API_KEY"],
        install_hint: "see https://docs.x.ai/build/overview (Grok Build installer); then run grok login",
    },
    KnownCli {
        id: "copilot",
        name: "GitHub Copilot CLI",
        programs: &["copilot"],
        default_args: &["-p", "{prompt}"],
        args_programs: &[],
        credentials: None,
        config_dir_var: None,
        key_vars: &["GH_TOKEN", "GITHUB_TOKEN"],
        install_hint: "npm install -g @github/copilot",
    },
    KnownCli {
        id: "qwen",
        name: "Qwen Code",
        programs: &["qwen"],
        default_args: &["-p", "{prompt}"],
        args_programs: &[],
        credentials: Some(".qwen/oauth_creds.json"),
        config_dir_var: None,
        key_vars: &["DASHSCOPE_API_KEY"],
        install_hint: "npm install -g @qwen-code/qwen-code",
    },
    KnownCli {
        id: "goose",
        name: "goose",
        programs: &["goose"],
        default_args: &["run", "-t", "{prompt}"],
        args_programs: &[],
        credentials: None,
        config_dir_var: None,
        key_vars: &[],
        install_hint: "see block.github.io/goose (installer script or Homebrew)",
    },
    KnownCli {
        id: "vibe",
        name: "Mistral Vibe",
        programs: &["vibe", "vibe-acp"],
        default_args: &["-p", "{prompt}"],
        args_programs: &["vibe"],
        credentials: None,
        config_dir_var: None,
        key_vars: &["MISTRAL_API_KEY"],
        install_hint: "uv tool install mistral-vibe",
    },
];

/// Non-intrusive credential / key presence status for a local CLI agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginStatus {
    LooksLoggedIn,
    KeyInEnv,
    Missing,
    Unknown,
}

impl LoginStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LooksLoggedIn => "looks_logged_in",
            Self::KeyInEnv => "key_in_env",
            Self::Missing => "missing",
            Self::Unknown => "unknown",
        }
    }
}

/// Discovery entry for a known host CLI agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredAgent {
    pub id: &'static str,
    pub name: &'static str,
    pub installed: bool,
    pub login: LoginStatus,
    pub program: Option<String>,
    pub args: Vec<String>,
    pub install_hint: &'static str,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// `v22.14.0` (or `22.14.0`) as `(major, minor, patch)`; `None` when not a semver directory name.
fn node_version(name: &str) -> Option<(u64, u64, u64)> {
    let mut parts = name.strip_prefix('v').unwrap_or(name).split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some((major, minor, patch))
}

/// Search directories: `PATH` followed by standard user and system install locations.
pub fn search_dirs() -> Vec<PathBuf> {
    search_dirs_in(&|name| std::env::var_os(name), cfg!(windows))
}

fn search_dirs_in(var: &dyn Fn(&str) -> Option<OsString>, windows: bool) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = var("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(prefix) = var("NPM_CONFIG_PREFIX").map(PathBuf::from) {
        dirs.push(if windows { prefix } else { prefix.join("bin") });
    }
    if let Some(h) = var(if windows { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).filter(|p| p.is_absolute()) {
        for d in [".local/bin", ".npm-global/bin", ".npm-packages/bin", ".volta/bin", ".bun/bin", ".cargo/bin", ".grok/bin", "bin"] {
            dirs.push(h.join(d));
        }
        if let Ok(rd) = std::fs::read_dir(h.join(".nvm/versions/node")) {
            let mut versions: Vec<(Option<(u64, u64, u64)>, PathBuf)> =
                rd.flatten().map(|e| (e.file_name().to_str().and_then(node_version), e.path().join("bin"))).collect();
            versions.sort_by(|a, b| b.cmp(a));
            dirs.extend(versions.into_iter().take(64).map(|(_, p)| p));
        }
    }
    if windows {
        if let Some(a) = var("APPDATA") {
            dirs.push(PathBuf::from(a).join("npm"));
        }
        for program_files in ["ProgramFiles", "ProgramFiles(x86)"] {
            dirs.extend(var(program_files).map(|d| PathBuf::from(d).join("nodejs")));
        }
        dirs.extend(var("NVM_SYMLINK").map(PathBuf::from));
    } else {
        for d in ["/opt/homebrew/bin", "/usr/local/bin", "/home/linuxbrew/.linuxbrew/bin", "/usr/bin"] {
            dirs.push(PathBuf::from(d));
        }
    }
    let mut seen = HashSet::new();
    dirs.retain(|d| d.is_absolute() && seen.insert(d.clone()));
    dirs
}

fn names_for(program: &str, windows: bool) -> Vec<String> {
    if windows { [".exe", ".cmd", ".bat"].iter().map(|ext| format!("{program}{ext}")).collect() } else { vec![program.to_string()] }
}

/// Find `program` in `dirs`, or check directly if `program` is a path with a directory component.
pub fn find_in(program: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    find_in_platform(program, dirs, cfg!(windows))
}

fn find_in_platform(program: &str, dirs: &[PathBuf], windows: bool) -> Option<PathBuf> {
    let direct = Path::new(program);
    if direct.components().count() > 1 {
        if direct.is_file() {
            return Some(direct.to_path_buf());
        }
        if windows && direct.extension().is_none() {
            for candidate_name in names_for(program, true) {
                let candidate = PathBuf::from(candidate_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        return None;
    }
    let names = names_for(program, windows);
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

/// Check whether a custom command name/path is present on disk or in `search_dirs()`.
pub fn program_exists(program: &str) -> bool {
    let trimmed = program.trim();
    if trimmed.is_empty() {
        return false;
    }
    find_in(trimmed, &search_dirs()).is_some()
}

/// Join `search_dirs()` into a `PATH` value so subprocesses spawned with minimal launcher `PATH`
/// can still locate user-installed runtimes like `node`.
pub fn merged_path_env() -> Option<OsString> {
    std::env::join_paths(search_dirs()).ok()
}

fn args_for(known: &KnownCli, matched_program: &str) -> Vec<String> {
    if known.args_programs.is_empty() || known.args_programs.contains(&matched_program) {
        known.default_args.iter().map(|s| (*s).to_string()).collect()
    } else {
        Vec::new()
    }
}

fn login_of(known: &KnownCli, home: Option<&Path>, var: &dyn Fn(&str) -> Option<OsString>) -> LoginStatus {
    let file = match known
        .config_dir_var
        .and_then(|(env_var, file_name)| var(env_var).filter(|v| !v.is_empty()).map(|dir| PathBuf::from(dir).join(file_name)))
    {
        Some(p) => Some(p),
        None => known.credentials.zip(home).map(|(rel, h)| h.join(rel)),
    };
    if file.as_ref().is_some_and(|f| f.is_file()) {
        return LoginStatus::LooksLoggedIn;
    }
    if known.id == "antigravity"
        && let Some(h) = home
        && h.join(".gemini/antigravity-cli/antigravity-oauth-token").is_file()
    {
        return LoginStatus::LooksLoggedIn;
    }
    let has_key = known.key_vars.iter().any(|v| var(v).is_some_and(|x| !x.is_empty()));
    if has_key {
        return LoginStatus::KeyInEnv;
    }
    if cfg!(target_os = "macos") && known.id == "claude" {
        return LoginStatus::Unknown;
    }
    if file.is_some() { LoginStatus::Missing } else { LoginStatus::Unknown }
}

/// Discover all known local AI agent CLIs on the host machine.
pub fn discover() -> Vec<DiscoveredAgent> {
    let dirs = search_dirs();
    let home = home_dir();
    discover_in(&dirs, home.as_deref(), &|name| std::env::var_os(name))
}

fn discover_in(dirs: &[PathBuf], home: Option<&Path>, var: &dyn Fn(&str) -> Option<OsString>) -> Vec<DiscoveredAgent> {
    KNOWN_CLIS
        .iter()
        .map(|known| {
            let found = known.programs.iter().find_map(|prog| find_in(prog, dirs).map(|path| (*prog, path)));
            let login = login_of(known, home, var);
            match found {
                Some((prog_name, path)) => DiscoveredAgent {
                    id: known.id,
                    name: known.name,
                    installed: true,
                    login,
                    program: Some(path.to_string_lossy().into_owned()),
                    args: args_for(known, prog_name),
                    install_hint: known.install_hint,
                },
                None => DiscoveredAgent {
                    id: known.id,
                    name: known.name,
                    installed: false,
                    login,
                    program: None,
                    args: args_for(known, known.programs[0]),
                    install_hint: known.install_hint,
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_clis_cover_all_expected_agents() {
        let ids: Vec<&str> = KNOWN_CLIS.iter().map(|k| k.id).collect();
        assert_eq!(ids, ["claude", "codex", "antigravity", "opencode", "gemini", "grok", "copilot", "qwen", "goose", "vibe"]);
        for k in KNOWN_CLIS {
            assert!(!k.programs.is_empty(), "{}", k.id);
            assert!(!k.install_hint.is_empty(), "{}", k.id);
        }
    }

    #[test]
    fn search_dirs_includes_standard_user_and_system_folders() {
        let root = std::env::temp_dir().join(format!("sc-serve-discover-dirs-{}", std::process::id()));
        let path_dir = root.join("custom_bin");
        let home_dir = root.join("home");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&path_dir).unwrap();
        std::fs::create_dir_all(home_dir.join(".nvm/versions/node/v22.1.0/bin")).unwrap();
        std::fs::create_dir_all(home_dir.join(".nvm/versions/node/v18.0.0/bin")).unwrap();

        let env = |name: &str| -> Option<OsString> {
            match name {
                "PATH" => Some(path_dir.clone().into_os_string()),
                "HOME" | "USERPROFILE" => Some(home_dir.clone().into_os_string()),
                _ => None,
            }
        };

        let dirs = search_dirs_in(&env, false);
        assert_eq!(dirs.first(), Some(&path_dir));
        assert!(dirs.contains(&home_dir.join(".local/bin")));
        assert!(dirs.contains(&home_dir.join(".npm-global/bin")));
        assert!(dirs.contains(&home_dir.join(".cargo/bin")));
        assert!(dirs.contains(&PathBuf::from("/usr/local/bin")));

        let v22_idx = dirs.iter().position(|d| d == &home_dir.join(".nvm/versions/node/v22.1.0/bin")).unwrap();
        let v18_idx = dirs.iter().position(|d| d == &home_dir.join(".nvm/versions/node/v18.0.0/bin")).unwrap();
        assert!(v22_idx < v18_idx);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn discover_finds_installed_programs_and_assigns_default_args() {
        let root = std::env::temp_dir().join(format!("sc-serve-discover-progs-{}", std::process::id()));
        let bin = root.join("bin");
        let home = root.join("home");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&home).unwrap();

        let write_prog = |name: &str| {
            let file = if cfg!(windows) { format!("{name}.cmd") } else { name.to_string() };
            std::fs::write(bin.join(file), "stub").unwrap();
        };

        write_prog("claude");
        write_prog("codex");
        write_prog("opencode");
        write_prog("goose");
        write_prog("agy_acp_server.par");

        let found = discover_in(std::slice::from_ref(&bin), Some(&home), &|_| None);

        let claude = found.iter().find(|a| a.id == "claude").unwrap();
        assert!(claude.installed);
        assert!(claude.program.as_deref().is_some_and(|p| p.contains("claude")));
        assert_eq!(claude.args, ["-p", "{prompt}"]);

        let codex = found.iter().find(|a| a.id == "codex").unwrap();
        assert!(codex.installed);
        assert_eq!(codex.args, ["exec", "{prompt}"]);

        let opencode = found.iter().find(|a| a.id == "opencode").unwrap();
        assert!(opencode.installed);
        assert_eq!(opencode.args, ["run", "{prompt}"]);

        let goose = found.iter().find(|a| a.id == "goose").unwrap();
        assert!(goose.installed);
        assert_eq!(goose.args, ["run", "-t", "{prompt}"]);

        let agy = found.iter().find(|a| a.id == "antigravity").unwrap();
        assert!(agy.installed);
        assert!(agy.args.is_empty());

        let gemini = found.iter().find(|a| a.id == "gemini").unwrap();
        assert!(!gemini.installed);
        assert_eq!(gemini.program, None);
        assert_eq!(gemini.args, ["-p", "{prompt}"]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn login_status_checks_credentials_and_env_keys_without_reading_secrets() {
        let home = std::env::temp_dir().join(format!("sc-serve-discover-login-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::create_dir_all(home.join(".gemini/antigravity-acp")).unwrap();

        let claude = KNOWN_CLIS.iter().find(|k| k.id == "claude").unwrap();
        let codex = KNOWN_CLIS.iter().find(|k| k.id == "codex").unwrap();
        let agy = KNOWN_CLIS.iter().find(|k| k.id == "antigravity").unwrap();
        let copilot = KNOWN_CLIS.iter().find(|k| k.id == "copilot").unwrap();
        let goose = KNOWN_CLIS.iter().find(|k| k.id == "goose").unwrap();

        // Missing credentials and no env key.
        assert_eq!(login_of(codex, Some(&home), &|_| None), LoginStatus::Missing);
        assert_eq!(login_of(agy, Some(&home), &|_| None), LoginStatus::Missing);
        assert_eq!(login_of(copilot, Some(&home), &|_| None), LoginStatus::Unknown);
        assert_eq!(login_of(goose, Some(&home), &|_| None), LoginStatus::Unknown);
        if !cfg!(target_os = "macos") {
            assert_eq!(login_of(claude, Some(&home), &|_| None), LoginStatus::Missing);
        }

        // Key present in environment.
        let with_keys = |name: &str| -> Option<OsString> {
            match name {
                "ANTHROPIC_API_KEY" | "OPENAI_API_KEY" | "GH_TOKEN" => Some(OsString::from("present")),
                _ => None,
            }
        };
        assert_eq!(login_of(claude, Some(&home), &with_keys), LoginStatus::KeyInEnv);
        assert_eq!(login_of(codex, Some(&home), &with_keys), LoginStatus::KeyInEnv);
        assert_eq!(login_of(copilot, Some(&home), &with_keys), LoginStatus::KeyInEnv);

        // Credentials file present on disk takes precedence.
        std::fs::write(home.join(".claude/.credentials.json"), "not-parsed").unwrap();
        std::fs::write(home.join(".codex/auth.json"), "not-parsed").unwrap();
        std::fs::write(home.join(".gemini/antigravity-acp/acp_token.json"), "not-parsed").unwrap();
        assert_eq!(login_of(claude, Some(&home), &|_| None), LoginStatus::LooksLoggedIn);
        assert_eq!(login_of(codex, Some(&home), &|_| None), LoginStatus::LooksLoggedIn);
        assert_eq!(login_of(agy, Some(&home), &|_| None), LoginStatus::LooksLoggedIn);

        // Custom config dir overrides default home path.
        let custom_codex = home.join("custom-codex");
        std::fs::create_dir_all(&custom_codex).unwrap();
        let custom_env = |name: &str| -> Option<OsString> { (name == "CODEX_HOME").then(|| custom_codex.clone().into_os_string()) };
        assert_eq!(login_of(codex, Some(&home), &custom_env), LoginStatus::Missing);
        std::fs::write(custom_codex.join("auth.json"), "{}").unwrap();
        assert_eq!(login_of(codex, Some(&home), &custom_env), LoginStatus::LooksLoggedIn);

        let _ = std::fs::remove_dir_all(&home);
    }
}
