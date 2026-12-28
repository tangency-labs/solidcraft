//! What a plugin's failure tells the user: the plugin's name first, the file it was opening, and
//! what went wrong. The text comes from the message catalog
//! (`plugin_error.*`) in the window's language; without catalogs (the CLI, MCP) it is the English
//! here, which a test keeps equal to the catalog's.
use craft_plugin::HostError;

/// The `plugin_error.*` messages and their English text.
pub const MESSAGES: &[(&str, &str)] = &[
    ("plugin_error.failed", "{plugin}: {reason}"),
    ("plugin_error.failed_export", "{plugin} could not export {file}: {reason}"),
    ("plugin_error.failed_file", "{plugin} could not open {file}: {reason}"),
    ("plugin_error.folder_option_read_approval", "the option {option} needs read approval for its folder"),
    ("plugin_error.last_log", "The last lines the plugin logged before it stopped:\n{lines}"),
    ("plugin_error.layout_file", "Could not read layout file {file}: {reason}"),
    (
        "plugin_error.out_of_memory",
        "it ran out of memory and was stopped. A plugin may use up to {allowed} MiB, all a 32-bit plugin can address, when the computer has it free.",
    ),
    ("plugin_error.out_of_stack", "it ran out of its {allowed} KiB stack and was stopped. Ask its author to raise its stack size."),
    (
        "plugin_error.stale_revision",
        "the design changed since this edit was calculated (expected {expected}; current {actual}). Run the calculation again.",
    ),
    ("plugin_error.trap", "it stopped on an error inside the plugin ({reason}). Report this to its author."),
    ("plugin_error.unsupported", "{plugin} does not support this: {reason}"),
    ("plugin_error.unsupported_file", "{plugin} does not support {file}: {reason}"),
    (
        "plugin_error.user_storage_conflict",
        "its user settings changed or are being written by another run. Retry the plugin run to load the latest settings.",
    ),
];

/// A plugin's failure: which plugin, the file it was opening (an importer), and what went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginFailure {
    /// The plugin's name, from its manifest.
    pub plugin: String,
    /// The file's name, without its folder.
    pub file: Option<String>,
    /// The file is being exported, rather than opened.
    pub exporting: bool,
    pub error: HostError,
    /// What the plugin logged during the run before it failed, oldest first. A panic or trap
    /// leaves nothing else, so these lines are what its author has to go on.
    pub messages: Vec<crate::schema::plugin::PluginMessage>,
}

/// How many logged lines the message shows, and how long each may be.
const LOG_LINES_SHOWN: usize = 3;
const LOG_LINE_CHARS: usize = 200;

/// `error` from a run that logged `messages` first. A run that logged nothing gives the plain
/// error, and a cancel stays a cancel. The plugin's name is filled in by [`named`].
pub(super) fn with_log(error: HostError, messages: Vec<crate::schema::plugin::PluginMessage>) -> crate::EngineError {
    if messages.is_empty() || matches!(error, HostError::Cancelled) {
        return crate::EngineError::Plugin(error);
    }
    crate::EngineError::PluginFailed(Box::new(PluginFailure { plugin: String::new(), file: None, exporting: false, error, messages }))
}

/// The last few logged lines, one `level: text` per line, each cut short when it is long.
fn last_log_lines(messages: &[crate::schema::plugin::PluginMessage]) -> String {
    let skip = messages.len().saturating_sub(LOG_LINES_SHOWN);
    messages
        .iter()
        .skip(skip)
        .map(|line| {
            let text: String = line.message.chars().take(LOG_LINE_CHARS).collect();
            let more = if line.message.chars().nth(LOG_LINE_CHARS).is_some() { "…" } else { "" };
            format!("{}: {text}{more}", line.level)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `id`'s text in this thread's language, or its English when no catalog has it.
pub(super) fn say(id: &str, args: &[(&str, &str)]) -> String {
    let text = solidcraft_ui_text::format(id, args);
    if text != id {
        return text;
    }
    let english = MESSAGES.iter().find(|(known, _)| *known == id).map_or(id, |(_, english)| english);
    fill(english, args)
}

/// Fills the `{name}` placeholders in `template` in one pass, so the text put in for one (a file
/// named `part{reason}.smp`) is never read as another.
fn fill(template: &str, args: &[(&str, &str)]) -> String {
    let mut text = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let (before, after) = rest.split_at(open);
        text.push_str(before);
        let filled = after.find('}').and_then(|close| {
            let name = after.get(1..close)?;
            args.iter().find(|(known, _)| *known == name).map(|(_, value)| (*value, close))
        });
        match filled {
            Some((value, close)) => {
                text.push_str(value);
                rest = after.get(close + 1..).unwrap_or_default();
            }
            None => {
                text.push('{');
                rest = after.get(1..).unwrap_or_default();
            }
        }
    }
    text.push_str(rest);
    text
}

impl PluginFailure {
    /// What went wrong, in this thread's language and without the plugin's name.
    pub fn reason(&self) -> String {
        let number = |n: u64| n.to_string();
        match &self.error {
            HostError::StaleRevision { expected, actual } => {
                let token = |token: &craft_plugin::DesignToken| format!("{}@{}", token.document_id, token.revision);
                say("plugin_error.stale_revision", &[("expected", &token(expected)), ("actual", &token(actual))])
            }
            HostError::Exhausted { limit, allowed } => match limit.as_str() {
                "memory_mib" => say("plugin_error.out_of_memory", &[("allowed", &number(*allowed))]),
                "stack_kib" => say("plugin_error.out_of_stack", &[("allowed", &number(*allowed))]),
                _ => self.error.to_string(),
            },
            HostError::Trap { reason } => say("plugin_error.trap", &[("reason", reason)]),
            HostError::UserStorageConflict { .. } => say("plugin_error.user_storage_conflict", &[]),
            // What the plugin or the host said about the input, without the field's name.
            HostError::InvalidInput { reason, .. } | HostError::Unsupported { reason } => reason.clone(),
            error => error.to_string(),
        }
    }

    /// The whole message, in this thread's language.
    pub fn text(&self) -> String {
        let reason = self.reason();
        let unsupported = matches!(self.error, HostError::Unsupported { .. });
        let text = match (&self.file, unsupported) {
            (Some(file), true) => say("plugin_error.unsupported_file", &[("plugin", &self.plugin), ("file", file), ("reason", &reason)]),
            (Some(file), false) => say(
                if self.exporting { "plugin_error.failed_export" } else { "plugin_error.failed_file" },
                &[("plugin", &self.plugin), ("file", file), ("reason", &reason)],
            ),
            (None, true) => say("plugin_error.unsupported", &[("plugin", &self.plugin), ("reason", &reason)]),
            (None, false) => say("plugin_error.failed", &[("plugin", &self.plugin), ("reason", &reason)]),
        };
        if self.messages.is_empty() {
            return text;
        }
        format!("{text}\n{}", say("plugin_error.last_log", &[("lines", &last_log_lines(&self.messages))]))
    }
}

/// Names the plugin, and the file it was opening or exporting, in a failure.
pub(crate) fn named(plugin: &str, file: Option<&str>, exporting: bool) -> impl Fn(crate::EngineError) -> crate::EngineError {
    move |error| match error {
        crate::EngineError::Plugin(HostError::Cancelled) => crate::EngineError::Plugin(HostError::Cancelled),
        crate::EngineError::Plugin(error) => crate::EngineError::PluginFailed(Box::new(PluginFailure {
            plugin: plugin.into(),
            file: file.map(String::from),
            exporting,
            error,
            messages: Vec::new(),
        })),
        // A failure that kept the plugin's log ([`with_log`]); it has no name yet.
        crate::EngineError::PluginFailed(mut failure) if failure.plugin.is_empty() => {
            failure.plugin = plugin.into();
            failure.file = file.map(String::from);
            failure.exporting = exporting;
            crate::EngineError::PluginFailed(failure)
        }
        e @ (crate::EngineError::Other(_) | crate::EngineError::Feature(_) | crate::EngineError::RefusedFaces(_)) => {
            let text = e.to_string();
            let text = text.strip_prefix("plugin: ").unwrap_or(&text);
            match file {
                Some(file) => crate::EngineError::Other(say(
                    if exporting { "plugin_error.failed_export" } else { "plugin_error.failed_file" },
                    &[("plugin", plugin), ("file", file), ("reason", text)],
                )),
                None => crate::EngineError::Other(say("plugin_error.failed", &[("plugin", plugin), ("reason", text)])),
            }
        }
        error => error,
    }
}
