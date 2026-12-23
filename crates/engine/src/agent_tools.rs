//! What an agent's MCP tools are called to a person: the command a tool stands for, or (for a
//! tool that is no command) a catalog message `ui.agent_tool.<tool>`. The UI reads both
//! (`solidcraft_ui_egui::agent_label`); the MCP server's tests check that every tool it offers is
//! listed here.

/// Tools that are one command: the tool reads as that command's label.
pub const TOOL_COMMANDS: &[(&str, &str)] = &[
    ("checkpoint", "edit.checkpoint"),
    ("crash_reports", "diagnostics.crash_reports"),
    ("export", "file.export"),
    ("inspect_design", "document.inspect"),
    ("measure", "inspect.measure"),
    ("new_design", "file.new"),
    ("open", "doc.open"),
    ("redo", "edit.redo"),
    ("restore_checkpoint", "edit.restore_checkpoint"),
    ("save", "file.save"),
    ("set_parameter", "parameters.change"),
    ("undo", "edit.undo"),
];

/// Tools that are no command: each has a message `ui.agent_tool.<tool>`.
pub const MESSAGE_TOOLS: &[&str] = &[
    "agent_cursor",
    "assistant_list",
    "assistant_read",
    "assistant_reset",
    "assistant_send",
    "assistant_stop",
    "assistant_wait",
    "batch",
    "body_topology",
    "call_command",
    "cancel",
    "capture_views",
    "check_parameters",
    "compare_picture",
    "conjure_mode",
    "cross_section",
    "describe_command",
    "documents",
    "execute",
    "finalize_part",
    "find_commands",
    "list_commands",
    "pending",
    "preferences",
    "quit_app",
    "run_script",
    "running",
    "screenshot",
    "skill_reference",
    "version",
];

/// What a script uses in place of a tool of [`MESSAGE_TOOLS`], where commands do the same: an
/// agent that sends the tool's name as a command is told them (#38024).
pub fn commands_instead(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "body_topology" => "`model.edges` {body} and `model.faces` {body}",
        "check_parameters" => "`inspect.parameter_variants` {variants: [{name, set}]}",
        "compare_picture" => "`inspect.compare_picture` {reference}",
        "describe_command" => "`engine.describe` {command}",
        "documents" => "`document.list` and `document.activate` {document_id}",
        "find_commands" | "list_commands" => "`engine.commands`",
        _ => return None,
    })
}

/// The command a tool stands for, when it is one.
pub fn tool_command(tool: &str) -> Option<&'static str> {
    TOOL_COMMANDS.iter().find(|(t, _)| *t == tool).map(|(_, command)| *command)
}
