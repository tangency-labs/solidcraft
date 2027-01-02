//! A Form may save `"target_features"` and a Frame Cope may save `"tool_features"`: upstream
//! feature ids whose live created bodies are resolved dynamically on rebuild alongside explicit
//! `"targets"` / `"tools"`. Only features given feature picks save them; designs saved before
//! them have none and keep their explicit body lists. The last release opens a design that has
//! them with a warning about the newer format number, keeps the fields it doesn't read, and
//! uses only the explicit lists.
