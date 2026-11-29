//! The agent chat's backends, with no window: the Agent Client Protocol client that drives an
//! agent the user already has (Claude Code, Codex, OpenCode, …), the OpenAI- and
//! Anthropic-compatible API client, the agent process, agent discovery, the agents' plain
//! configuration and the Markdown the conversation is parsed into. The panel that shows the
//! conversation, and everything that reads the app, is `solidcraft-ui-egui`'s `agent_chat`.

// The web build has no agent processes: the process side is desktop only.
#![cfg_attr(target_arch = "wasm32", allow(dead_code, unused_imports))]

pub mod acp;
#[cfg(not(target_arch = "wasm32"))]
pub mod acp_client;
pub mod agents;
#[cfg(not(target_arch = "wasm32"))]
pub mod api_client;
pub mod backend;
#[cfg(not(target_arch = "wasm32"))]
pub mod discover;
pub mod markdown;
#[cfg(not(target_arch = "wasm32"))]
mod process;

/// Most models kept for a picker, whether listed or typed.
pub const MODEL_LIST_CAP: usize = 2000;
/// Longest model id kept from a listing or sent to an agent.
pub const MODEL_ID_CAP: usize = 256;

/// Whether a model id can go to an agent: not empty, not too long, no control characters.
pub fn model_id_valid(id: &str) -> bool {
    !id.is_empty() && id.chars().count() <= MODEL_ID_CAP && !id.chars().any(char::is_control)
}

#[cfg(test)]
mod test_support {
    /// The English catalog the backends' messages are read from in this crate's tests.
    static ENGLISH: solidcraft_ui_text::Catalog = solidcraft_ui_text::Catalog::new("en", "English", include_str!("../../../assets/locales/en.json"));
    static CATALOGS: [&solidcraft_ui_text::Catalog; 1] = [&ENGLISH];

    /// Install the English catalog (once per process) and read the system language as English.
    pub fn install_catalog() {
        solidcraft_ui_text::pin_system_language();
        solidcraft_ui_text::install(&CATALOGS);
    }
}
