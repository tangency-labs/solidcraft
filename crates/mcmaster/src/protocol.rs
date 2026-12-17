//! The lines the browser window and the app send each other: one JSON object per line, the
//! browser's on its standard output, the app's on the browser's standard input.

use serde::{Deserialize, Serialize};

/// What the browser tells the app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// A 3-D STEP download finished in the parts folder: insert it.
    Saved {
        /// The file, in the parts folder.
        path: String,
        /// The name for the part in the design (`91251A540 Socket Head Screw`).
        name: String,
        part_number: Option<String>,
        description: Option<String>,
        /// The page it was downloaded from.
        page: Option<String>,
    },
    /// Another download finished (a PDF, a drawing): saved to the Downloads folder, not inserted.
    Downloaded { path: String },
    /// A download failed or was cancelled.
    Failed { file: String },
    /// A link that leaves mcmaster.com: the app opens it in the system's browser.
    External { url: String },
    /// Sent by the launcher, not the window: the window ended at once without a word (on Linux,
    /// most often WebKitGTK is not installed). The app opens the site in the system's browser.
    NoWindow,
}

/// What the app tells the browser.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Request {
    /// Bring the window to the front.
    Show,
    /// Close the window and end.
    Quit,
}

/// One line of the protocol, without its newline.
pub fn line<T: Serialize>(message: &T) -> String {
    serde_json::to_string(message).unwrap_or_default()
}

/// Read one line; anything that is not a message is ignored (`None`).
pub fn parse<T: for<'de> Deserialize<'de>>(line: &str) -> Option<T> {
    serde_json::from_str(line.trim()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_round_trip_one_per_line() {
        let saved = Event::Saved {
            path: "/p/91251A540_Screw.STEP".into(),
            name: "91251A540 Screw".into(),
            part_number: Some("91251A540".into()),
            description: Some("Screw".into()),
            page: None,
        };
        let text = line(&saved);
        assert!(!text.contains('\n'));
        assert_eq!(parse::<Event>(&text), Some(saved));
        assert_eq!(parse::<Request>(r#"{"do":"show"}"#), Some(Request::Show));
        assert_eq!(parse::<Event>("Gtk-WARNING: not a message"), None);
    }
}
